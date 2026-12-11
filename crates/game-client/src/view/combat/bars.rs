//! Health bars and the slowed-turret bolt (see the module docs of [`combat`](super)).

use bevy::prelude::*;
use game_core::{Building, PlayerId, Target, World};

use super::{BarBackGizmos, BarGizmos, over_ground};
use crate::camera::MapView;
use crate::fog::{self, Fog};
use crate::input::selection::Selection;
use crate::sim::{self, LOCAL_PLAYER, Sim};
use crate::view::buildings::footprint_centre;
use crate::view::units::interpolate;

/// Health bars over units: height over the ground and half length, world units.
const UNIT_BAR: (f32, f32) = (0.95, 0.34);
/// Health bars over buildings: height over the ground, and half length per tile of width.
const BUILDING_BAR: (f32, f32) = (2.5, 0.32);
/// The slowed-turret bolt: height of its middle over the ground and half its height, world
/// units.
const BOLT: (f32, f32) = (1.55, 0.3);
/// The bolt's outline, in units of its half height: x to the screen's right, y up.
const BOLT_SHAPE: [(f32, f32); 7] = [
    (0.25, 1.0),
    (-0.35, -0.05),
    (0.05, -0.05),
    (-0.25, -1.0),
    (0.35, 0.1),
    (-0.05, 0.1),
    (0.25, 1.0),
];
/// The bolt's colour (amber, like a tight power meter).
const BOLT_COLOR: Color = Color::srgb(1.0, 0.72, 0.1);
/// Blinks of the bolt per second.
const BOLT_BLINKS: f32 = 1.2;

/// Draws the bars and bolts each frame.
pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (draw_health_bars, draw_slowed_guns)
            .after(crate::view::units::UnitsSet)
            .after(crate::camera::apply),
    );
}

/// The fill colour of a health bar `fraction` full.
pub fn bar_colour(fraction: f32) -> Color {
    if fraction < 0.25 {
        Color::srgb(0.95, 0.2, 0.15)
    } else if fraction < 0.5 {
        Color::srgb(1.0, 0.75, 0.15)
    } else {
        Color::srgb(0.3, 0.9, 0.3)
    }
}

/// How full a bar is for `health` of `max`, from 0 to 1.
#[expect(clippy::cast_precision_loss, reason = "hit points are far below 2^24")]
fn fraction(health: u32, max: u32) -> f32 {
    if max == 0 {
        0.0
    } else {
        (health as f32 / max as f32).clamp(0.0, 1.0)
    }
}

fn draw_health_bars(
    sim: Res<Sim>,
    selection: Res<Selection>,
    fixed: Res<Time<Fixed>>,
    fog: Option<Res<Fog>>,
    camera: Query<&GlobalTransform, With<MapView>>,
    mut back: Gizmos<BarBackGizmos>,
    mut fill: Gizmos<BarGizmos>,
) {
    let Ok(camera) = camera.single() else {
        return;
    };
    let right = camera.right().as_vec3();
    let right = Vec3::new(right.x, 0.0, right.z).normalize_or(Vec3::X);
    let world = sim.world();
    let rules = world.rules();
    let alpha = fixed.overstep_fraction();
    let mut bar = |centre: Vec3, half: f32, f: f32| {
        let (a, b) = (centre - right * half, centre + right * half);
        back.line(a, b, Color::srgba(0.05, 0.05, 0.05, 0.85));
        if f > 0.0 {
            fill.line(a, a.lerp(b, f), bar_colour(f));
        }
    };
    for unit in world.units() {
        let Some(max) = rules.unit(unit.kind).map(|t| t.health) else {
            continue;
        };
        if unit.health >= max && !selection.0.contains(&unit.id)
            || !fog::sees(fog.as_deref(), world, Target::Unit(unit.id))
        {
            continue;
        }
        let p = interpolate(sim::to_vec2(unit.prev_pos), sim::to_vec2(unit.pos), alpha);
        bar(
            over_ground(world, p, UNIT_BAR.0),
            UNIT_BAR.1,
            fraction(unit.health, max),
        );
    }
    for building in world.buildings() {
        let Some(max) = rules.building(building.kind).map(|t| t.health) else {
            continue;
        };
        if building.health >= max
            || !fog::sees(fog.as_deref(), world, Target::Building(building.id))
        {
            continue;
        }
        #[expect(clippy::cast_precision_loss, reason = "map coordinates are small")]
        let (x, y, w, h) = (
            building.origin.0 as f32,
            building.origin.1 as f32,
            building.size.0 as f32,
            building.size.1 as f32,
        );
        let centre = Vec2::new(x + w / 2.0, y + h / 2.0);
        bar(
            over_ground(world, centre, BUILDING_BAR.0),
            BUILDING_BAR.1 * w,
            fraction(building.health, max),
        );
    }
}

/// `player`'s armed buildings, in id order.
pub fn armed_buildings(world: &World, player: PlayerId) -> impl Iterator<Item = &Building> {
    let rules = world.rules();
    world.buildings().iter().filter(move |b| {
        b.owner == player && rules.building(b.kind).is_some_and(|t| t.weapon.is_some())
    })
}

/// `player`'s armed buildings reloading slowly because the player is short of power: all of
/// them while short, else none.
pub fn slowed_guns(world: &World, player: PlayerId) -> Vec<&Building> {
    if !world.power(player).is_short() {
        return Vec::new();
    }
    armed_buildings(world, player).collect()
}

/// How strongly the bolt shows `seconds` in: from 0.25 to 1, [`BOLT_BLINKS`] times a second.
fn bolt_alpha(seconds: f32) -> f32 {
    0.625 + 0.375 * (seconds * BOLT_BLINKS * std::f32::consts::TAU).cos()
}

fn draw_slowed_guns(
    sim: Res<Sim>,
    time: Res<Time<Real>>,
    camera: Query<&GlobalTransform, With<MapView>>,
    mut back: Gizmos<BarBackGizmos>,
    mut fill: Gizmos<BarGizmos>,
) {
    let world = sim.world();
    let guns = slowed_guns(world, LOCAL_PLAYER);
    if guns.is_empty() {
        return;
    }
    let Ok(camera) = camera.single() else {
        return;
    };
    let (right, up) = (camera.right().as_vec3(), camera.up().as_vec3());
    let alpha = bolt_alpha(time.elapsed_secs());
    for building in guns {
        let centre = footprint_centre(building.origin, building.size);
        let middle = over_ground(world, centre, BOLT.0);
        let points = BOLT_SHAPE.map(|(x, y)| middle + (right * x + up * y) * BOLT.1);
        back.linestrip(points, Color::srgba(0.05, 0.05, 0.05, 0.85 * alpha));
        fill.linestrip(points, BOLT_COLOR.with_alpha(alpha));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bolt_marks_own_turrets_only_while_short_of_power() {
        use game_core::{Map, Terrain};
        let rules = game_data::load_shipped_rules().expect("shipped data");
        let mut map = Map::new(16, 16);
        for y in 0..16 {
            for x in 0..16 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        let mut world = World::new(rules, map, 0);
        let yard = world.rules().building_kind("construction_yard").unwrap();
        let turret = world.rules().building_kind("gun_turret").unwrap();
        let (p0, p1) = (PlayerId(0), PlayerId(1));
        world.spawn_building(p0, yard, (2, 2)).unwrap();
        world.spawn_building(p1, yard, (10, 10)).unwrap();
        // The yard supplies 20, a turret uses 15.
        let first = world.spawn_building(p0, turret, (6, 3)).unwrap();
        world.spawn_building(p1, turret, (9, 9)).unwrap();
        assert!(!world.power(p0).is_short());
        assert!(slowed_guns(&world, p0).is_empty());
        let ids = |w: &World| slowed_guns(w, p0).iter().map(|b| b.id).collect::<Vec<_>>();
        let second = world.spawn_building(p0, turret, (6, 5)).unwrap();
        assert!(world.power(p0).is_short());
        assert_eq!(ids(&world), [first, second]);
        assert_eq!(armed_buildings(&world, p1).count(), 1);
    }

    #[test]
    fn the_bolt_blinks_but_never_vanishes() {
        assert!((bolt_alpha(0.0) - 1.0).abs() < 1e-5);
        assert!((bolt_alpha(0.5 / BOLT_BLINKS) - 0.25).abs() < 1e-5);
        assert!((0..100).all(|i| (0.25 - 1e-5..=1.0).contains(&bolt_alpha(i as f32 * 0.037))));
    }

    #[test]
    fn bars_fill_by_health_and_change_colour() {
        assert_eq!(fraction(50, 200), 0.25);
        assert_eq!(fraction(300, 200), 1.0);
        assert_eq!(fraction(1, 0), 0.0);
        assert_eq!(bar_colour(0.9), bar_colour(0.5));
        assert_ne!(bar_colour(0.49), bar_colour(0.5));
        assert_ne!(bar_colour(0.24), bar_colour(0.49));
    }
}
