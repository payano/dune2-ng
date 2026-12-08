//! 3D picking: mouse ray → terrain point and → unit, screen-space box select (M1-25).
//!
//! The maths lives in [`ray`] (pure and tested). This module holds the Bevy side:
//! - [`Picker`], a system parameter that turns a cursor position into a ray, a terrain hit and
//!   a hovered unit, and selects the units inside a screen rectangle ([`Picker::box_select`]).
//! - [`Pointer`], the cursor's picks, updated every frame after the camera has moved.
//! - A debug marker on the pick (F4), and [`ScreenPick`]: a fixed screen point to pick in
//!   screenshot mode (`--pick`), where there is no cursor; the pick is logged and marked.
//!
//! # What the terrain hit is
//! Rays meet the *simulation's* ground ([`crate::sim::ground_steps`]: bilinear over each
//! tile's corners), which is what commands act on. The drawn ground matches it exactly on
//! walkable tiles; on cliff tiles the drawn face is reshaped (`terrain/surface.rs`: rounded
//! outlines, terraced faces, mountain peaks), so a ray at a drawn cliff face or peak lands on
//! the sim's slope through that tile instead, which is at most a tile off and never on a tile
//! a unit could be sent to by mistake: those tiles are impassable either way.
//!
//! # Units
//! Every entity with a [`Model`] is a unit; hidden ones (enemies out of sight, see
//! `fog/mod.rs`) cannot be picked. Its bounds are the box around the bounding boxes
//! ([`Aabb`]) of all the meshes under it, in the model's own space, so they follow whatever
//! the model is built from (today [`crate::models`]' kit, later glTF) and turn with it.

mod ray;

use bevy::camera::primitives::Aabb;
use bevy::ecs::system::SystemParam;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use game_core::World;

pub use ray::{Bounds, Eye, Ground, TerrainHit};

use crate::camera::{self, Lens, MapView};
use crate::models::Model;
use crate::sim::{self, Sim};
use crate::terrain::STEP_HEIGHT;

/// Toggles the debug marker on the pick.
const MARKER_KEY: KeyCode = KeyCode::F4;
/// Radius of the marker's ball and height of its pole, in tiles.
const MARKER_RADIUS: f32 = 0.12;
const MARKER_POLE: f32 = 1.2;
/// Marker colours on the ground and on a unit.
const MARKER_GROUND: Color = Color::srgb(1.0, 0.9, 0.1);
const MARKER_UNIT: Color = Color::srgb(1.0, 0.15, 0.85);

/// Registers the picking systems.
pub struct PickingPlugin;

impl Plugin for PickingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Pointer>()
            .add_systems(Startup, spawn_marker)
            .add_systems(
                Update,
                (update_pointer, (toggle_marker, place_marker, log_pick))
                    .chain()
                    .in_set(PickingSet)
                    .after(camera::apply),
            );
    }
}

/// Updates [`Pointer`]; systems that read it run after this set.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PickingSet;

/// The ground the simulation stands on, for [`Ground::hit`]: heights in world units.
pub fn ground(world: &World) -> Ground<impl Fn(Vec2) -> f32 + '_> {
    let map = world.map();
    let layer = map.height_layer();
    let step = |h: Option<&u8>| f32::from(h.copied().unwrap_or(0)) * STEP_HEIGHT;
    Ground {
        size: Vec2::new(map.width() as f32, map.height() as f32),
        heights: (step(layer.iter().min()), step(layer.iter().max())),
        height: move |p: Vec2| sim::ground_steps(world, p.x, p.y) * STEP_HEIGHT,
    }
}

/// A unit under a ray.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnitHit {
    /// The unit's root entity (the one with [`Model`]).
    pub entity: Entity,
    /// Where the ray enters its bounds.
    pub point: Vec3,
}

/// What lies under a screen point.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pick {
    pub terrain: Option<TerrainHit>,
    /// The nearest unit the ray hits before the ground.
    pub unit: Option<UnitHit>,
}

/// What lies under the cursor this frame (or under [`ScreenPick`] in screenshot mode).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Default)]
pub struct Pointer {
    /// The cursor in the camera's viewport, logical pixels from the top left; `None` when it
    /// is outside the window.
    pub cursor: Option<Vec2>,
    pub pick: Pick,
}

/// A screen point (pixels from the top left) to pick instead of the cursor: `--pick` in
/// screenshot mode. Its pick is marked in the image and logged.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct ScreenPick(pub Vec2);

/// Picking from the map camera: rays through screen points, what they hit, and box select.
#[derive(SystemParam)]
pub struct Picker<'w, 's> {
    sim: Res<'w, Sim>,
    camera:
        Query<'w, 's, (&'static Camera, &'static Transform, &'static Projection), With<MapView>>,
    units: Query<'w, 's, (Entity, &'static GlobalTransform, &'static Visibility), With<Model>>,
    children: Query<'w, 's, &'static Children>,
    meshes: Query<'w, 's, (&'static Aabb, &'static GlobalTransform)>,
}

impl Picker<'_, '_> {
    /// The camera as it is this frame and its viewport size in logical pixels; `None` before
    /// the camera has a render target.
    ///
    /// Reads the camera's `Transform`, which [`camera::apply`] has already set this frame,
    /// rather than its `GlobalTransform`, which is only updated after `Update`.
    pub fn eye(&self) -> Option<(Eye, Vec2)> {
        let (camera, transform, projection) = self.camera.single().ok()?;
        let viewport = camera.logical_viewport_size()?;
        let lens = match projection {
            Projection::Perspective(p) => Lens {
                fov: p.fov,
                aspect: p.aspect_ratio,
            },
            _ => return None,
        };
        Some((
            Eye {
                transform: *transform,
                lens,
            },
            viewport,
        ))
    }

    /// What lies under `cursor` (logical pixels from the viewport's top left).
    pub fn pick(&self, cursor: Vec2) -> Pick {
        let Some((eye, viewport)) = self.eye() else {
            return Pick::default();
        };
        let ray = eye.ray(camera::to_ndc(cursor, viewport));
        let terrain = ground(self.sim.world()).hit(ray);
        let limit = terrain.map_or(f32::INFINITY, |hit| hit.distance);
        let unit = ray::nearest_unit(ray, self.unit_bounds(), limit).map(|(entity, t)| UnitHit {
            entity,
            point: ray.at(t),
        });
        Pick { terrain, unit }
    }

    /// The units whose bounds' centres show inside the screen rectangle with corners `a` and
    /// `b` (logical pixels, in any order), in no particular order. For the selection box.
    pub fn box_select(&self, a: Vec2, b: Vec2) -> Vec<Entity> {
        let Some((eye, viewport)) = self.eye() else {
            return Vec::new();
        };
        let centres = self
            .unit_bounds()
            .map(|(entity, bounds)| (entity, bounds.centre()));
        ray::box_select(&eye, viewport, a, b, centres)
    }

    /// Every unit with its bounds; units whose meshes have no bounds yet, and hidden ones
    /// (enemies out of sight), are left out.
    pub fn unit_bounds(&self) -> impl Iterator<Item = (Entity, Bounds)> + '_ {
        self.units
            .iter()
            .filter_map(|(entity, placement, visibility)| {
                if visibility == Visibility::Hidden {
                    return None;
                }
                let world = placement.affine();
                let to_local = world.inverse();
                let corners = self
                    .children
                    .iter_descendants(entity)
                    .filter_map(|part| self.meshes.get(part).ok())
                    .flat_map(|(aabb, mesh)| {
                        let local = to_local * mesh.affine();
                        let (min, max) = (Vec3::from(aabb.min()), Vec3::from(aabb.max()));
                        (0..8).map(move |i| {
                            let pick =
                                |bit: usize, lo: f32, hi: f32| if i & bit == 0 { lo } else { hi };
                            local.transform_point3(Vec3::new(
                                pick(1, min.x, max.x),
                                pick(2, min.y, max.y),
                                pick(4, min.z, max.z),
                            ))
                        })
                    });
                let local = Aabb::enclosing(corners)?;
                Some((
                    entity,
                    Bounds {
                        world,
                        min: local.min().into(),
                        max: local.max().into(),
                    },
                ))
            })
    }
}

fn update_pointer(
    window: Option<Single<&Window, With<PrimaryWindow>>>,
    screen_pick: Option<Res<ScreenPick>>,
    picker: Picker,
    mut pointer: ResMut<Pointer>,
) {
    let cursor = match screen_pick {
        Some(at) => Some(at.0),
        None => window.and_then(|w| w.cursor_position()),
    };
    let pick = cursor.map_or_else(Pick::default, |c| picker.pick(c));
    pointer.set_if_neq(Pointer { cursor, pick });
}

/// The debug marker: a ball on a pole, at the pick.
#[derive(Component)]
struct Marker {
    ground: Handle<StandardMaterial>,
    unit: Handle<StandardMaterial>,
}

fn spawn_marker(
    mut commands: Commands,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
    screen_pick: Option<Res<ScreenPick>>,
) {
    let (Some(mut meshes), Some(mut materials)) = (meshes, materials) else {
        return;
    };
    let mut material = |color: Color| {
        materials.add(StandardMaterial {
            base_color: color,
            unlit: true,
            ..default()
        })
    };
    let (ground, unit) = (material(MARKER_GROUND), material(MARKER_UNIT));
    let ball = meshes.add(Sphere::new(MARKER_RADIUS));
    let pole = meshes.add(Cylinder::new(MARKER_RADIUS / 4.0, MARKER_POLE));
    // Shown from the start when there is a fixed point to pick (screenshots).
    let visibility = if screen_pick.is_some() {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    commands
        .spawn((
            Name::new("pick marker"),
            Marker {
                ground: ground.clone(),
                unit,
            },
            Transform::default(),
            visibility,
        ))
        .with_children(|marker| {
            marker.spawn((
                Mesh3d(ball),
                MeshMaterial3d(ground.clone()),
                NotShadowCaster,
            ));
            marker.spawn((
                Mesh3d(pole),
                MeshMaterial3d(ground),
                Transform::from_xyz(0.0, MARKER_POLE / 2.0, 0.0),
                NotShadowCaster,
            ));
        });
}

fn toggle_marker(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut marker: Query<&mut Visibility, With<Marker>>,
) {
    if keys.is_some_and(|k| k.just_pressed(MARKER_KEY)) {
        for mut visibility in &mut marker {
            visibility.toggle_inherited_hidden();
        }
    }
}

/// Puts the marker on the hovered unit, else on the ground under the cursor, coloured by which.
fn place_marker(
    pointer: Res<Pointer>,
    mut marker: Query<(&Marker, &mut Transform, &Children)>,
    mut parts: Query<&mut MeshMaterial3d<StandardMaterial>>,
) {
    let Ok((marker, mut transform, children)) = marker.single_mut() else {
        return;
    };
    let pick = pointer.pick;
    let (point, material) = match (pick.unit, pick.terrain) {
        (Some(unit), _) => (unit.point, &marker.unit),
        (None, Some(hit)) => (hit.point, &marker.ground),
        // Off the map: out of sight below it.
        (None, None) => (Vec3::NEG_Y * 1000.0, &marker.ground),
    };
    transform.translation = point;
    for &child in children {
        if let Ok(mut m) = parts.get_mut(child)
            && m.0 != *material
        {
            m.0 = material.clone();
        }
    }
}

/// Logs what [`ScreenPick`] hits whenever that changes (in screenshot mode, once).
fn log_pick(
    screen_pick: Option<Res<ScreenPick>>,
    pointer: Res<Pointer>,
    models: Query<&Model>,
    mut last: Local<Option<Pick>>,
) {
    let Some(at) = screen_pick else {
        return;
    };
    let pick = pointer.pick;
    if *last == Some(pick) {
        return;
    }
    *last = Some(pick);
    let terrain = pick.terrain.map_or_else(
        || "no terrain".to_owned(),
        |hit| format!("tile {} at {:.3}", hit.tile, hit.point),
    );
    let unit = pick.unit.map_or_else(
        || "no unit".to_owned(),
        |hit| match models.get(hit.entity) {
            Ok(model) => format!(
                "unit {} ({:?} {:?}) at {:.3}",
                hit.entity, model.team, model.kind, hit.point
            ),
            Err(_) => format!("unit {} at {:.3}", hit.entity, hit.point),
        },
    );
    info!("pick at pixel {}: {terrain}; {unit}", at.0);
}

#[cfg(test)]
mod tests {
    use game_core::Map;

    use super::*;
    use ray::Ray;

    #[test]
    fn rays_hit_the_simulation_ground_at_a_cliff() {
        // Low ground in the west, a plateau one level up from corner x = 8: tile 7 is the
        // cliff, tile 8 the first one on top.
        let mut map = Map::new(16, 16);
        for cy in 0..=16 {
            for cx in 8..=16 {
                map.set_corner_height(cx, cy, Map::STEPS_PER_LEVEL);
            }
        }
        let world = World::new(game_core::Rules::default(), map, 1);
        let g = ground(&world);
        let top = f32::from(Map::STEPS_PER_LEVEL) * STEP_HEIGHT;
        assert_eq!(g.heights, (0.0, top));
        let eye = Vec3::new(2.0, 6.0, 12.5);
        let at = |target: Vec3| g.hit(Ray::new(eye, target - eye)).unwrap();
        // Aimed at the top just past the edge: on top.
        let hit = at(Vec3::new(8.2, top, 4.5));
        assert_eq!(hit.tile, IVec2::new(8, 4), "{hit:?}");
        assert!((hit.point.y - top).abs() < 1e-3);
        // Aimed at the foot: the low tile in front.
        let hit = at(Vec3::new(6.5, 0.0, 4.5));
        assert_eq!(hit.tile, IVec2::new(6, 4), "{hit:?}");
        // From above the plateau looking west, over the edge: down at the foot.
        let eye = Vec3::new(14.0, 6.0, 4.5);
        let hit = g
            .hit(Ray::new(eye, Vec3::new(5.5, 0.0, 4.5) - eye))
            .unwrap();
        assert_eq!(hit.tile, IVec2::new(5, 4), "{hit:?}");
    }
}
