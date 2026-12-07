//! A basic perspective map camera: a focus point on the ground, seen from a distance.
//!
//! This is the starting point for the full RTS camera of M1-22 (rotation, edge scroll, drag,
//! smooth zoom toward the cursor). The maths in [`MapView`] is pure and tested; the systems
//! below only feed it input and copy it into the Bevy camera.

use bevy::anti_alias::smaa::Smaa;
use bevy::camera::RenderTarget;
use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::prelude::*;
use bevy::render::view::NoIndirectDrawing;

use crate::sim::{self, Sim};
use crate::terrain::STEP_HEIGHT;

/// Closest and farthest camera distance from the focus, in tiles.
pub const MIN_DISTANCE: f32 = 5.0;
pub const MAX_DISTANCE: f32 = 150.0;
/// Starting distance unless `--zoom` says otherwise.
pub const DEFAULT_DISTANCE: f32 = 40.0;

/// Vertical field of view.
const FOV_DEGREES: f32 = 40.0;
/// Pitch below the horizon when closest and when farthest away; it steepens in between.
const PITCH_NEAR_DEGREES: f32 = 38.0;
const PITCH_FAR_DEGREES: f32 = 62.0;
/// Panning speed in distances per second, so it feels the same at every zoom.
const PAN_SPEED: f32 = 0.9;
/// Distance factor per wheel notch toward the map.
const ZOOM_PER_NOTCH: f32 = 0.88;

/// Where the camera looks, in map coordinates (tile units, x east, y south), and from how far.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct MapView {
    focus: Vec2,
    distance: f32,
    map_size: Vec2,
}

impl MapView {
    /// A view of a `map_size` map; `focus` and `distance` are clamped to their ranges.
    pub fn new(map_size: Vec2, focus: Vec2, distance: f32) -> MapView {
        MapView {
            focus: focus.clamp(Vec2::ZERO, map_size),
            distance: distance.clamp(MIN_DISTANCE, MAX_DISTANCE),
            map_size,
        }
    }

    pub fn focus(&self) -> Vec2 {
        self.focus
    }

    pub fn distance(&self) -> f32 {
        self.distance
    }

    /// Angle below the horizon: shallow close up, steeper from far away.
    pub fn pitch(&self) -> f32 {
        let k = (self.distance - MIN_DISTANCE) / (MAX_DISTANCE - MIN_DISTANCE);
        let (near, far) = (
            PITCH_NEAR_DEGREES.to_radians(),
            PITCH_FAR_DEGREES.to_radians(),
        );
        near + (far - near) * k.sqrt()
    }

    /// Moves the focus by `delta` tiles, staying on the map.
    pub fn pan(&mut self, delta: Vec2) {
        self.focus = (self.focus + delta).clamp(Vec2::ZERO, self.map_size);
    }

    /// Zooms by wheel `notches`; positive moves closer.
    pub fn zoom(&mut self, notches: f32) {
        self.distance =
            (self.distance * ZOOM_PER_NOTCH.powf(notches)).clamp(MIN_DISTANCE, MAX_DISTANCE);
    }

    /// The camera transform when the ground under the focus is at height `ground`. The camera
    /// sits south of the focus looking north, so the map's y axis points down the screen.
    pub fn transform(&self, ground: f32) -> Transform {
        let target = Vec3::new(self.focus.x, ground, self.focus.y);
        let pitch = self.pitch();
        let eye = target + Vec3::new(0.0, pitch.sin(), pitch.cos()) * self.distance;
        Transform::from_translation(eye).looking_at(target, Vec3::Y)
    }
}

/// Spawns the camera showing `view`, rendering to `target` (the primary window by default).
pub fn spawn(commands: &mut Commands, view: MapView, target: Option<RenderTarget>) {
    let mut camera = commands.spawn((
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: FOV_DEGREES.to_radians(),
            far: 1000.0,
            ..default()
        }),
        view,
        view.transform(0.0),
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
        camera.insert(target);
    }
}

/// Keyboard panning (WASD, arrows) and wheel zoom.
pub fn control(
    keys: Res<ButtonInput<KeyCode>>,
    scroll: Res<AccumulatedMouseScroll>,
    time: Res<Time>,
    mut view: Single<&mut MapView>,
) {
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
    if dir != Vec2::ZERO {
        let speed = view.distance() * PAN_SPEED * time.delta_secs();
        view.pan(dir.normalize() * speed);
    }
    if scroll.delta.y != 0.0 {
        view.zoom(scroll.delta.y);
    }
}

/// Places the Bevy camera according to its [`MapView`], on the ground under the focus.
pub fn apply(sim: Res<Sim>, mut camera: Single<(&MapView, &mut Transform)>) {
    let (view, ref mut transform) = *camera;
    let focus = view.focus();
    let ground = sim::ground_steps(sim.world(), focus.x, focus.y) * STEP_HEIGHT;
    **transform = view.transform(ground);
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: Vec2 = Vec2::new(128.0, 64.0);

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn new_clamps_focus_and_distance() {
        let view = MapView::new(MAP, Vec2::new(-5.0, 100.0), 1000.0);
        assert_eq!(view.focus(), Vec2::new(0.0, 64.0));
        assert_eq!(view.distance(), MAX_DISTANCE);
        assert_eq!(MapView::new(MAP, Vec2::ZERO, 0.0).distance(), MIN_DISTANCE);
    }

    #[test]
    fn pitch_steepens_with_distance() {
        let pitch = |d| MapView::new(MAP, Vec2::ZERO, d).pitch().to_degrees();
        assert!(close(pitch(MIN_DISTANCE), PITCH_NEAR_DEGREES));
        assert!(close(pitch(MAX_DISTANCE), PITCH_FAR_DEGREES));
        assert!(pitch(20.0) < pitch(40.0) && pitch(40.0) < pitch(80.0));
    }

    #[test]
    fn pan_stays_on_the_map() {
        let mut view = MapView::new(MAP, Vec2::new(10.0, 10.0), 40.0);
        view.pan(Vec2::new(5.0, -3.0));
        assert_eq!(view.focus(), Vec2::new(15.0, 7.0));
        view.pan(Vec2::new(500.0, -500.0));
        assert_eq!(view.focus(), Vec2::new(128.0, 0.0));
    }

    #[test]
    fn zoom_moves_closer_and_clamps() {
        let mut view = MapView::new(MAP, Vec2::ZERO, 40.0);
        view.zoom(1.0);
        assert!(close(view.distance(), 40.0 * ZOOM_PER_NOTCH));
        view.zoom(-1.0);
        assert!(close(view.distance(), 40.0));
        view.zoom(100.0);
        assert_eq!(view.distance(), MIN_DISTANCE);
        view.zoom(-100.0);
        assert_eq!(view.distance(), MAX_DISTANCE);
    }

    #[test]
    fn camera_looks_north_at_the_focus_from_the_distance() {
        let view = MapView::new(MAP, Vec2::new(30.0, 20.0), 40.0);
        let transform = view.transform(2.0);
        let target = Vec3::new(30.0, 2.0, 20.0);
        assert!(close(transform.translation.distance(target), 40.0));
        // South of the focus and above it.
        assert!(transform.translation.z > target.z && transform.translation.y > target.y);
        assert!(close(transform.translation.x, target.x));
        // Looking straight at it.
        let forward = transform.forward();
        let to_target = (target - transform.translation).normalize();
        assert!(forward.dot(to_target) > 0.9999);
    }
}
