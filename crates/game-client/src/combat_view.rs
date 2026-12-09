//! Draws combat (M3-01): shells in flight, a flash where each lands, and health bars.
//!
//! - **Shells**: one small glowing ball per sim projectile, placed between ticks like units
//!   ([`crate::units::interpolate`]) at muzzle height over the ground, with a short streak
//!   behind it.
//! - **Impacts**: when a projectile is gone from the sim (it hit, or its target was destroyed
//!   first), a puff of fire bursts where it was heading: it swells quickly, turns from white
//!   hot to dark orange and fades out over [`FLASH_SECONDS`] of game time.
//! - **Health bars**: over every damaged unit and building and every selected unit: a dark
//!   back and a fill (green, amber below half, red below a quarter), lying along the
//!   screen's horizontal so they read from any view angle. Drawn as gizmos over everything.
//! - **Slowed turrets** (M3-20): while the local player is short of power, a blinking amber
//!   lightning bolt over each of their armed buildings, which then reload at the production
//!   speed ([`slowed_guns`]). Only the owner sees it.
//!
//! All of it only where the local player sees it (see `fog/mod.rs`). Explosions on
//! destruction and wrecks are in `wrecks.rs` (M3-03); sounds come later.

use std::collections::BTreeMap;

use bevy::prelude::*;
use game_core::{Building, PlayerId, ProjectileId, Target, World};

use crate::camera::MapView;
use crate::fog::{self, Fog};
use crate::scenario::LOCAL_PLAYER;
use crate::selection::Selection;
use crate::sim::{self, Sim};
use crate::terrain::STEP_HEIGHT;
use crate::units::interpolate;

/// How high over the ground shells fly, in world units (about a turret's height).
const MUZZLE: f32 = 0.42;
/// A shell's radius, world units.
const SHELL_RADIUS: f32 = 0.07;
/// Length of the streak behind a shell, world units.
const STREAK: f32 = 0.45;
/// How long an impact flash lasts, seconds of game time.
const FLASH_SECONDS: f32 = 0.3;
/// An impact flash's largest radius, world units.
const FLASH_RADIUS: f32 = 0.32;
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

pub struct CombatViewPlugin;

impl Plugin for CombatViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_gizmo_group::<BarBackGizmos>()
            .init_gizmo_group::<BarGizmos>()
            .init_gizmo_group::<StreakGizmos>()
            .add_systems(Startup, (configure_gizmos, load_assets))
            .add_systems(
                Update,
                (
                    sync_shells,
                    animate_flashes,
                    draw_health_bars,
                    draw_slowed_guns,
                )
                    .after(crate::units::UnitsSet)
                    .after(crate::camera::apply),
            );
    }
}

/// Dark backs of health bars, wider than the fill so they frame it.
#[derive(Default, Reflect, GizmoConfigGroup)]
struct BarBackGizmos;

/// Health bar fills, drawn in front of their backs.
#[derive(Default, Reflect, GizmoConfigGroup)]
struct BarGizmos;

/// Streaks behind shells.
#[derive(Default, Reflect, GizmoConfigGroup)]
struct StreakGizmos;

fn configure_gizmos(mut store: ResMut<GizmoConfigStore>) {
    let (back, _) = store.config_mut::<BarBackGizmos>();
    back.depth_bias = -0.98;
    back.line.width = 7.0;
    let (fill, _) = store.config_mut::<BarGizmos>();
    fill.depth_bias = -1.0;
    fill.line.width = 4.0;
    let (streak, _) = store.config_mut::<StreakGizmos>();
    streak.line.width = 3.0;
}

/// Shared mesh and material for shells and flashes (each flash has its own material, which
/// fades).
#[derive(Resource)]
struct CombatAssets {
    ball: Handle<Mesh>,
    shell: Handle<StandardMaterial>,
}

fn load_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let glow = |color: Color| StandardMaterial {
        base_color: color,
        unlit: true,
        ..default()
    };
    commands.insert_resource(CombatAssets {
        ball: meshes.add(Sphere::new(1.0).mesh().ico(2).expect("small subdivision")),
        shell: materials.add(glow(Color::srgb(1.0, 0.42, 0.08))),
    });
}

/// On a shell's entity: which sim projectile it shows.
#[derive(Component, Debug, Clone, Copy)]
struct ShellView {
    id: ProjectileId,
}

/// On an impact flash: when it started (game time, seconds).
#[derive(Component, Debug, Clone, Copy)]
struct Flash {
    start: f32,
}

/// A map point at `lift` world units over the sim's ground.
fn over_ground(world: &World, p: Vec2, lift: f32) -> Vec3 {
    Vec3::new(
        p.x,
        sim::ground_steps(world, p.x, p.y) * STEP_HEIGHT + lift,
        p.y,
    )
}

/// The radius and colour of an impact flash `age` seconds old: it swells fast and slows,
/// cooling from white-yellow to dark orange while it fades out.
fn flash_look(age: f32) -> (f32, Color) {
    let t = (age / FLASH_SECONDS).clamp(0.0, 1.0);
    let swell = 1.0 - (1.0 - t).powi(3);
    let radius = FLASH_RADIUS * (0.35 + 0.65 * swell);
    let hot = Vec3::new(1.0, 0.95, 0.7);
    let cool = Vec3::new(0.85, 0.32, 0.08);
    let c = hot.lerp(cool, t.sqrt());
    (radius, Color::srgba(c.x, c.y, c.z, (1.0 - t).powi(2)))
}

/// Keeps one shell per sim projectile, placed between ticks with a streak behind it, and
/// starts a flash where each vanished one was heading.
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: one parameter per resource it reads"
)]
fn sync_shells(
    mut commands: Commands,
    sim: Res<Sim>,
    assets: Option<Res<CombatAssets>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    fixed: Res<Time<Fixed>>,
    time: Res<Time<Virtual>>,
    fog: Option<Res<Fog>>,
    mut shells: Query<(Entity, &ShellView, &mut Transform, &mut Visibility)>,
    mut gizmos: Gizmos<StreakGizmos>,
    mut last: Local<(Option<u32>, BTreeMap<ProjectileId, Vec2>)>,
) {
    let Some(assets) = assets else {
        return;
    };
    let world = sim.world();
    let (generation, heading) = &mut *last;
    let fresh = *generation != Some(sim.generation());
    *generation = Some(sim.generation());
    if fresh {
        heading.clear();
    }
    let alpha = fixed.overstep_fraction();
    let fog = fog.as_deref();
    let find = |id: ProjectileId| {
        world
            .projectiles()
            .binary_search_by_key(&id, |p| p.id)
            .ok()
            .map(|i| &world.projectiles()[i])
    };

    // Flashes where projectiles that are gone were heading.
    heading.retain(|&id, aim| {
        if find(id).is_some() {
            return true;
        }
        if !fog::sees_point(fog, world, *aim) {
            return false;
        }
        let (radius, color) = flash_look(0.0);
        let material = materials.add(StandardMaterial {
            base_color: color,
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            ..default()
        });
        commands.spawn((
            Flash {
                start: time.elapsed_secs(),
            },
            Mesh3d(assets.ball.clone()),
            MeshMaterial3d(material),
            Transform::from_translation(over_ground(world, *aim, MUZZLE))
                .with_scale(Vec3::splat(radius)),
        ));
        false
    });

    let mut shown = Vec::new();
    for (entity, view, mut transform, mut visibility) in &mut shells {
        let projectile = if fresh { None } else { find(view.id) };
        let Some(p) = projectile else {
            commands.entity(entity).despawn();
            continue;
        };
        shown.push(view.id);
        let (prev, pos) = (sim::to_vec2(p.prev_pos), sim::to_vec2(p.pos));
        let drawn = interpolate(prev, pos, alpha);
        transform.translation = over_ground(world, drawn, MUZZLE);
        visibility.set_if_neq(if fog::sees_point(fog, world, drawn) {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
    shown.sort_unstable();
    for p in world.projectiles() {
        heading.insert(p.id, sim::to_vec2(p.aim));
        let (prev, pos) = (sim::to_vec2(p.prev_pos), sim::to_vec2(p.pos));
        let drawn = interpolate(prev, pos, alpha);
        let seen = fog::sees_point(fog, world, drawn);
        let at = over_ground(world, drawn, MUZZLE);
        let back = (prev - pos).normalize_or_zero();
        let tail = at + Vec3::new(back.x, 0.0, back.y) * STREAK;
        if seen {
            gizmos.line_gradient(
                at,
                tail,
                Color::srgba(1.0, 0.35, 0.05, 0.95),
                Color::srgba(1.0, 0.25, 0.05, 0.0),
            );
        }
        if shown.binary_search(&p.id).is_ok() {
            continue;
        }
        commands.spawn((
            ShellView { id: p.id },
            Mesh3d(assets.ball.clone()),
            MeshMaterial3d(assets.shell.clone()),
            Transform::from_translation(at).with_scale(Vec3::splat(SHELL_RADIUS)),
            if seen {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            },
        ));
    }
}

fn animate_flashes(
    mut commands: Commands,
    time: Res<Time<Virtual>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut flashes: Query<(
        Entity,
        &Flash,
        &mut Transform,
        &MeshMaterial3d<StandardMaterial>,
    )>,
) {
    for (entity, flash, mut transform, material) in &mut flashes {
        let age = time.elapsed_secs() - flash.start;
        if age >= FLASH_SECONDS {
            commands.entity(entity).despawn();
            continue;
        }
        let (radius, color) = flash_look(age);
        transform.scale = Vec3::splat(radius);
        if let Some(mut m) = materials.get_mut(&material.0) {
            m.base_color = color;
        }
    }
}

/// The fill colour of a health bar `fraction` full.
pub fn bar_color(fraction: f32) -> Color {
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
            fill.line(a, a.lerp(b, f), bar_color(f));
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
        #[expect(clippy::cast_precision_loss, reason = "map coordinates are small")]
        let centre = Vec2::new(
            building.origin.0 as f32 + building.size.0 as f32 / 2.0,
            building.origin.1 as f32 + building.size.1 as f32 / 2.0,
        );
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
    fn flashes_swell_cool_and_fade() {
        let (r0, c0) = flash_look(0.0);
        let (r1, c1) = flash_look(FLASH_SECONDS / 2.0);
        let (r2, c2) = flash_look(FLASH_SECONDS);
        assert!(r0 < r1 && r1 < r2 && (r2 - FLASH_RADIUS).abs() < 1e-5);
        assert_eq!(c0.alpha(), 1.0);
        assert!(c1.alpha() < 1.0 && c2.alpha() < 1e-5);
        // Cools: less green (yellow to orange) as it ages.
        assert!(c0.to_srgba().green > c2.to_srgba().green);
        assert_eq!(flash_look(FLASH_SECONDS * 2.0), flash_look(FLASH_SECONDS));
    }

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
        assert_eq!(bar_color(0.9), bar_color(0.5));
        assert_ne!(bar_color(0.49), bar_color(0.5));
        assert_ne!(bar_color(0.24), bar_color(0.49));
    }
}
