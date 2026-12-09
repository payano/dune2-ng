//! The RTS camera: a perspective view of a focus point on the terrain, from a distance and a
//! compass direction.
//!
//! The maths lives in `rig` (pure and tested). This module holds the Bevy side: the
//! [`MapView`] component wrapping a [`Rig`], the input system that sets its target, and the
//! system that eases it and places the Bevy camera.
//!
//! A future cutscene script drives the camera the same way input does: it sets the target pose
//! with [`Rig::set_target`] (eased) or follows that with [`Rig::snap`] (a cut).

mod ray;
mod rig;

use std::f32::consts::PI;

use bevy::anti_alias::smaa::Smaa;
use bevy::camera::RenderTarget;
use bevy::input::mouse::{AccumulatedMouseScroll, MouseScrollUnit};
use bevy::prelude::*;
use bevy::render::view::NoIndirectDrawing;
use bevy::window::PrimaryWindow;

pub(crate) use ray::slab;
pub use ray::{Eye, Ground, Ray, TerrainHit, ground};
pub use rig::{DEFAULT_DISTANCE, Lens, MAX_DISTANCE, MIN_DISTANCE, Pose, Rig, ZoomAnchor, to_ndc};

use crate::sim::Sim;
use crate::terrain::{self};

/// Vertical field of view.
const FOV_DEGREES: f32 = 40.0;
/// Keyboard rotation speed, in degrees per second.
const ROTATE_DEGREES_PER_SECOND: f32 = 100.0;
/// Alt+drag rotation: a drag across the full window width turns this far.
const DRAG_TURN_PER_WIDTH: f32 = PI;
/// Edge scrolling starts this many logical pixels from the window's edge.
const EDGE_MARGIN: f32 = 4.0;
/// Pixels of touchpad scrolling that count as one wheel notch.
const PIXELS_PER_NOTCH: f32 = 100.0;

/// The camera's state, on the camera entity.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct MapView(pub Rig);

impl MapView {
    /// A view of a `map_size` map looking at `focus` from `distance`, `yaw` radians clockwise
    /// from north; clamped to the map and the distance range.
    pub fn new(map_size: Vec2, focus: Vec2, distance: f32, yaw: f32) -> MapView {
        MapView(Rig::new(
            map_size,
            Pose {
                focus,
                distance,
                yaw,
            },
        ))
    }
}

/// Spawns the camera showing `view`, rendering to `target` (the primary window by default).
pub fn spawn(commands: &mut Commands, view: MapView, target: Option<RenderTarget>) {
    let pose = view.0.current();
    let mut camera = commands.spawn((
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: FOV_DEGREES.to_radians(),
            far: 1000.0,
            ..default()
        }),
        view,
        pose.transform(0.0, f32::NEG_INFINITY),
        // Bevy's GPU culling with indirect draws makes whole terrain chunks flicker on Mesa's
        // Intel Vulkan driver (seen on Iris Xe under sway); culling on the CPU is reliable
        // and costs nothing measurable with a few dozen large meshes.
        NoIndirectDrawing,
        // SMAA instead of Bevy's default 4x MSAA: same look on the terrain, and MSAA was the
        // largest single cost when zoomed out, where triangles are about a pixel in size.
        Msaa::Off,
        Smaa::default(),
    ));
    if let Some(target) = target {
        // UI goes to a window's camera by default; an offscreen camera must ask for it.
        camera.insert((target, IsDefaultUiCamera));
    }
}

/// Where a drag with the middle mouse button (or Alt and the left one) last was.
#[derive(Default)]
pub struct Drag {
    last: Option<Vec2>,
}

/// Player input: panning (WASD, arrows, window edges, middle-drag), wheel zoom toward the
/// cursor (keeping the terrain point under it in place), rotation (Q/E, Alt+drag) and Home to
/// face north again.
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: one parameter per resource it reads"
)]
pub fn control(
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    scroll: Res<AccumulatedMouseScroll>,
    sim: Res<Sim>,
    time: Res<Time<Real>>,
    window: Option<Single<&Window, With<PrimaryWindow>>>,
    mut drag: Local<Drag>,
    mut camera: Single<(&mut MapView, &Projection)>,
) {
    let (ref mut view, projection) = *camera;
    let rig = &mut view.0;
    let dt = time.delta_secs();
    let window: Option<&Window> = window.as_deref().copied();
    let size = window.map_or(Vec2::ONE, Window::size);
    let cursor = window.and_then(Window::cursor_position);
    let lens = Lens::of(projection).unwrap_or(Lens {
        fov: FOV_DEGREES.to_radians(),
        aspect: size.x / size.y,
    });

    // Dragging: the middle button grabs the ground; with Alt (or Alt and the left button) it
    // turns the view instead.
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    let dragging =
        buttons.pressed(MouseButton::Middle) || alt && buttons.pressed(MouseButton::Left);
    match (dragging, cursor, drag.last) {
        (true, Some(now), Some(last)) if now != last => {
            if alt {
                rig.turn_now(-(now.x - last.x) / size.x * DRAG_TURN_PER_WIDTH);
            } else {
                rig.drag(lens, to_ndc(last, size), to_ndc(now, size));
            }
        }
        _ => {}
    }
    drag.last = if dragging { cursor } else { None };

    // Panning by keys and by holding the cursor at the window's edge.
    let mut dir = Vec2::ZERO;
    for (keys_for, step) in [
        ([KeyCode::KeyW, KeyCode::ArrowUp], Vec2::NEG_Y),
        ([KeyCode::KeyS, KeyCode::ArrowDown], Vec2::Y),
        ([KeyCode::KeyA, KeyCode::ArrowLeft], Vec2::NEG_X),
        ([KeyCode::KeyD, KeyCode::ArrowRight], Vec2::X),
    ] {
        if keys.any_pressed(keys_for) {
            dir += step;
        }
    }
    if let (Some(cursor), Some(window)) = (cursor, window)
        && window.focused
        && !dragging
    {
        dir += rig::edge_direction(cursor, size, EDGE_MARGIN);
    }
    if dir != Vec2::ZERO {
        let speed = rig::pan_speed(rig.target().distance);
        rig.pan(dir.clamp(Vec2::NEG_ONE, Vec2::ONE).normalize() * speed * dt);
    }

    // Rotation by keys, and back to north.
    let mut turn = 0.0;
    if keys.pressed(KeyCode::KeyQ) {
        turn -= 1.0;
    }
    if keys.pressed(KeyCode::KeyE) {
        turn += 1.0;
    }
    if turn != 0.0 {
        rig.rotate(turn * ROTATE_DEGREES_PER_SECOND.to_radians() * dt);
    }
    if keys.just_pressed(KeyCode::Home) {
        rig.reset_north();
    }

    // Wheel zoom toward the cursor.
    let notches = match scroll.unit {
        MouseScrollUnit::Line => scroll.delta.y,
        MouseScrollUnit::Pixel => scroll.delta.y / PIXELS_PER_NOTCH,
    };
    // The interface clears the wheel while the cursor is over it (`hud::consume_wheel`).
    if notches != 0.0 {
        let anchor = cursor.map(|c| {
            let ndc = to_ndc(c, size);
            ZoomAnchor {
                lens,
                ndc,
                height: anchor_height(rig, &sim, lens, ndc),
            }
        });
        rig.zoom(notches, anchor);
    }
}

/// Height above the focus ground of the terrain under `ndc` in the target view, so a wheel
/// zoom keeps that very point under the cursor; 0 (the plane through the focus) when the ray
/// misses the map.
fn anchor_height(rig: &Rig, sim: &Sim, lens: Lens, ndc: Vec2) -> f32 {
    let Some(focus_height) = rig.ground() else {
        return 0.0;
    };
    let eye = Eye {
        transform: rig.target().transform(focus_height, f32::NEG_INFINITY),
        lens,
    };
    ground(sim.world())
        .hit(eye.ray(ndc))
        .map_or(0.0, |hit| hit.point.y - focus_height)
}

/// Eases the camera toward its target and places the Bevy camera, resting on the terrain.
/// Real time, like [`control`]: the camera keeps working while the game is paused.
pub fn apply(
    sim: Res<Sim>,
    time: Res<Time<Real>>,
    mut camera: Single<(&mut MapView, &mut Transform)>,
) {
    let (ref mut view, ref mut transform) = *camera;
    let world = sim.world();
    let height = |p: Vec2| terrain::ground_height(world, p);
    **transform = view.0.update(time.delta_secs(), height);
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;
    use game_core::{Map, Rules, World};

    use super::*;

    const MAP: i32 = 64;
    const START: Pose = Pose {
        focus: Vec2::new(32.0, 32.0),
        distance: 30.0,
        yaw: 0.0,
    };

    /// An app with no window running [`control`] then [`apply`] on a camera at [`START`] over a
    /// flat map, 100 ms of real time per update.
    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(Sim::new(
                World::new(Rules::default(), Map::new(MAP, MAP), 0),
                0,
            ))
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseScroll>()
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .add_systems(Update, (control, apply).chain());
        #[expect(clippy::cast_precision_loss, reason = "a small map")]
        let size = Vec2::splat(MAP as f32);
        app.world_mut().spawn((
            MapView(Rig::new(size, START)),
            Projection::Perspective(PerspectiveProjection::default()),
            Transform::default(),
        ));
        // The first update has no time step yet.
        app.update();
        app
    }

    /// Holds `key` down for one update.
    fn hold(app: &mut App, key: KeyCode) {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(key);
        app.update();
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release(key);
        keys.clear();
    }

    fn rig(app: &mut App) -> Rig {
        app.world_mut()
            .query::<&MapView>()
            .single(app.world())
            .expect("one camera")
            .0
    }

    #[test]
    fn keys_pan_north_and_turn_and_home_faces_north() {
        let mut app = app();
        hold(&mut app, KeyCode::KeyW);
        let target = rig(&mut app).target();
        assert!(target.focus.y < START.focus.y, "{target:?}");
        assert!((target.focus.x - START.focus.x).abs() < 1e-4, "{target:?}");
        hold(&mut app, KeyCode::KeyE);
        let turned = rig(&mut app).target().yaw;
        assert!(turned > 0.0, "{turned}");
        hold(&mut app, KeyCode::Home);
        assert!(rig(&mut app).target().yaw.abs() < 1e-6);
    }

    #[test]
    fn the_wheel_zooms_in_and_out() {
        let mut app = app();
        app.world_mut()
            .resource_mut::<AccumulatedMouseScroll>()
            .delta
            .y = 1.0;
        app.update();
        let closer = rig(&mut app).target().distance;
        assert!(
            (closer - START.distance * rig::ZOOM_PER_NOTCH).abs() < 1e-3,
            "{closer}"
        );
        app.world_mut()
            .resource_mut::<AccumulatedMouseScroll>()
            .delta
            .y = -2.0;
        app.update();
        assert!(rig(&mut app).target().distance > START.distance);
    }

    #[test]
    fn apply_places_the_camera_where_the_rig_is() {
        let mut app = app();
        hold(&mut app, KeyCode::KeyD);
        let (view, transform) = app
            .world_mut()
            .query::<(&MapView, &Transform)>()
            .single(app.world())
            .expect("one camera");
        let current = view.0.current();
        assert!(current.focus.x > START.focus.x, "eased toward the target");
        let expected = current.transform(0.0, f32::NEG_INFINITY);
        assert!(
            transform.translation.distance(expected.translation) < 1e-3,
            "{transform:?} vs {expected:?}"
        );
    }
}
