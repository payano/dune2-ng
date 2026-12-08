//! Destruction on screen (M3-03): explosions when units and buildings are destroyed, and the
//! wrecks and ruins they leave.
//!
//! - **Explosions** come from the sim's destruction events ([`SimEvents`]): a cluster of
//!   fireballs that swell, cool from white-hot to dark red and fade, a short orange light, and
//!   dark smoke that rises, spreads and thins out. A building's explosion is a chain of them
//!   over its footprint.
//! - **Wrecks** mirror the sim's [`World::wrecks`] by id, like units: a destroyed unit's model
//!   in charred colours ([`spawn_wreck`]), keeping the heading and turret angle it had (a
//!   little askew), or a building's burnt stump ([`spawn_ruin`]). A fresh wreck smoulders for
//!   a while; in its last seconds it sinks into the ground and is gone when the sim clears it.
//!
//! Every look is a function of age in game time, so effects pause and speed up with the game.
//! Explosions, wrecks and smoke show only where the local player sees them (see
//! `fog/mod.rs`).

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use bevy::prelude::*;
use game_core::{Event, TICKS_PER_SECOND, UnitId, World, Wreck, WreckId, Wrecked};

use crate::buildings::{footprint_centre, footprint_placement};
use crate::fog::{self, Fog};
use crate::models::{ModelLibrary, spawn_ruin, spawn_wreck};
use crate::scenario::Roster;
use crate::sim::{self, Sim, SimEvents};
use crate::terrain::STEP_HEIGHT;
use crate::units::{UnitView, UnitsSet, placement};

/// How long a fireball burns, seconds of game time.
const FIRE_SECONDS: f32 = 0.7;
/// How long a smoke puff lasts, seconds of game time.
const SMOKE_SECONDS: f32 = 2.6;
/// How fast smoke rises, world units per second.
const SMOKE_RISE: f32 = 0.55;
/// How long an explosion's light shines, seconds of game time.
const LIGHT_SECONDS: f32 = 0.45;
/// How long a fresh wreck smoulders, seconds of game time.
const SMOULDER_SECONDS: f32 = 12.0;
/// Seconds between smoke puffs from a smouldering wreck.
const SMOULDER_EVERY: f32 = 0.55;
/// How long a wreck takes to sink away at the end of its time, seconds of game time.
const SINK_SECONDS: f32 = 3.0;
/// How deep a wreck sinks (world units): below the ground by the end.
const SINK_DEPTH: f32 = 0.8;
/// How deep a ruin sinks, per tile of its shorter side.
const RUIN_SINK_PER_TILE: f32 = 0.5;

pub struct WrecksPlugin;

impl Plugin for WrecksPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WreckPoses>()
            .add_systems(Startup, load_assets)
            .add_systems(
                Update,
                (
                    // Reads the unit views before units.rs removes the destroyed ones.
                    remember_poses.before(UnitsSet),
                    (
                        explode,
                        sync_wrecks,
                        smoulder,
                        animate_puffs,
                        animate_lights,
                    )
                        .chain()
                        .after(UnitsSet),
                ),
            );
    }
}

/// Destruction events from before the app started (screenshot mode's `--ticks`), with the
/// tick each happened in; shown once at their age, then removed.
#[derive(Resource, Default)]
pub struct StartEvents(pub Vec<(u64, Event)>);

/// The heading and turret angle (relative to the hull) of destroyed units, by their wreck, so
/// the wreck lies the way the unit stood. Taken when the destruction event arrives.
#[derive(Resource, Default)]
struct WreckPoses(BTreeMap<WreckId, (f32, f32)>);

/// On a wreck or ruin's root: which sim wreck it shows and where it rests.
#[derive(Component, Debug, Clone, Copy)]
struct WreckView {
    id: WreckId,
    rest: Transform,
}

/// What a puff of an explosion or smoke is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PuffKind {
    Fire,
    Smoke,
}

/// A fireball or smoke puff: starts `delay` after `start` (game seconds), at `at`, growing to
/// `size` world units across.
#[derive(Component, Debug, Clone, Copy)]
struct Puff {
    kind: PuffKind,
    start: f32,
    at: Vec3,
    size: f32,
    /// Sideways drift per second (smoke).
    drift: Vec3,
}

/// An explosion's light: `power` at the start, gone after [`LIGHT_SECONDS`].
#[derive(Component, Debug, Clone, Copy)]
struct Flare {
    start: f32,
    power: f32,
}

#[derive(Resource)]
struct WreckAssets {
    ball: Handle<Mesh>,
}

fn load_assets(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>) {
    commands.insert_resource(WreckAssets {
        ball: meshes.add(Sphere::new(0.5).mesh().ico(2).expect("small subdivision")),
    });
}

/// A repeatable pseudo-random number in `[0, 1)` from `seed` and `i` (looks only).
fn jitter(seed: u32, i: u32) -> f32 {
    let mut x = seed.wrapping_mul(0x9E37_79B9) ^ i.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    #[expect(clippy::cast_precision_loss, reason = "24 bits fit a float exactly")]
    let v = (x >> 8) as f32 / (1u32 << 24) as f32;
    v
}

/// The scale and colour of a fireball `age` seconds old: swells fast and slows while it
/// cools from yellow through orange to dark red and fades. `None` before it starts or
/// once it is gone.
fn fire_look(age: f32) -> Option<(f32, Color)> {
    if !(0.0..FIRE_SECONDS).contains(&age) {
        return None;
    }
    let t = age / FIRE_SECONDS;
    let swell = 1.0 - (1.0 - t).powi(3);
    // Deep and saturated: pale yellow (or anything bright, which tonemapping washes out)
    // would vanish against the sand.
    let hot = Vec3::new(1.0, 0.62, 0.08);
    let warm = Vec3::new(0.95, 0.26, 0.02);
    let cool = Vec3::new(0.35, 0.05, 0.02);
    let c = if t < 0.35 {
        hot.lerp(warm, t / 0.35)
    } else {
        warm.lerp(cool, (t - 0.35) / 0.65)
    };
    Some((
        0.4 + 0.6 * swell,
        Color::srgba(c.x, c.y, c.z, (1.0 - t).powf(1.5)),
    ))
}

/// The scale, rise (world units) and colour of a smoke puff `age` seconds old: grows and
/// rises, dark grey thinning out. `None` before it starts or once it is gone.
fn smoke_look(age: f32) -> Option<(f32, f32, Color)> {
    if !(0.0..SMOKE_SECONDS).contains(&age) {
        return None;
    }
    let t = age / SMOKE_SECONDS;
    let grow = 0.35 + 0.65 * (1.0 - (1.0 - t).powi(2));
    // Fades in quickly, then thins out.
    let alpha = 0.75 * (t / 0.08).min(1.0) * (1.0 - t).powi(2);
    let g = 0.12 + 0.2 * t;
    Some((
        grow,
        SMOKE_RISE * age,
        Color::srgba(g, g * 0.97, g * 0.94, alpha),
    ))
}

/// How far a wreck has sunk (0 to 1) with `left` seconds of its time to go.
fn sink(left: f32) -> f32 {
    let t = (1.0 - left / SINK_SECONDS).clamp(0.0, 1.0);
    t * t
}

/// Ticks as seconds of game time.
#[expect(clippy::cast_precision_loss, reason = "game ticks stay far below 2^24")]
fn ticks_to_seconds(ticks: i64) -> f32 {
    ticks as f32 / TICKS_PER_SECOND as f32
}

/// A map point at `lift` world units over the sim's ground.
fn over_ground(world: &World, p: Vec2, lift: f32) -> Vec3 {
    Vec3::new(
        p.x,
        sim::ground_steps(world, p.x, p.y) * STEP_HEIGHT + lift,
        p.y,
    )
}

fn remember_poses(events: Res<SimEvents>, units: Query<&UnitView>, mut poses: ResMut<WreckPoses>) {
    let mut wrecked: BTreeMap<UnitId, WreckId> = BTreeMap::new();
    for event in &events.0 {
        if let Event::UnitDestroyed {
            unit,
            wreck: Some(wreck),
            ..
        } = *event
        {
            wrecked.insert(unit, wreck);
        }
    }
    if wrecked.is_empty() {
        return;
    }
    for view in &units {
        if let Some(&wreck) = wrecked.get(&view.id) {
            poses.0.insert(wreck, (view.yaw, view.turret - view.yaw));
        }
    }
}

/// Spawns an explosion for every destruction event this frame (and, once, those from before
/// the start).
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: one parameter per resource it reads"
)]
fn explode(
    mut commands: Commands,
    sim: Res<Sim>,
    events: Res<SimEvents>,
    start_events: Option<Res<StartEvents>>,
    assets: Option<Res<WreckAssets>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    fixed: Res<Time<Fixed>>,
    time: Res<Time<Virtual>>,
    fog: Option<Res<Fog>>,
) {
    let Some(assets) = assets else {
        return;
    };
    let world = sim.world();
    let fog = fog.as_deref();
    let now = time.elapsed_secs();
    // The latest tick ran `overstep` of a tick ago; earlier ones a whole tick more each.
    let ago = |tick: u64| {
        let behind = i64::try_from(world.tick().saturating_sub(tick + 1)).unwrap_or(i64::MAX);
        ticks_to_seconds(behind) + fixed.overstep_fraction() / TICKS_PER_SECOND as f32
    };
    let mut all: Vec<(f32, &Event)> = events.0.iter().map(|e| (0.0, e)).collect();
    if let Some(start) = &start_events {
        all.extend(start.0.iter().map(|(tick, e)| (ago(*tick), e)));
        commands.remove_resource::<StartEvents>();
    }
    for (age, event) in all {
        debug!("explosion {age:.2} s ago: {event:?}");
        let start = now - age;
        match *event {
            Event::UnitDestroyed { unit, pos, .. } => {
                let p = sim::to_vec2(pos);
                if !fog::sees_point(fog, world, p) {
                    continue;
                }
                blast(
                    &mut commands,
                    &assets,
                    &mut materials,
                    world,
                    (p, 1.0, start),
                    unit.0,
                );
            }
            Event::BuildingDestroyed {
                building,
                origin,
                size,
                ..
            } => {
                // One blast per tile, a little apart in time, biggest in the middle.
                let seed = building.0 ^ 0x5555_0000;
                let centre = footprint_centre(origin, size);
                let mut i = 0;
                for dy in 0..size.1 {
                    for dx in 0..size.0 {
                        if !fog::sees_tile(fog, world, origin.0 + dx, origin.1 + dy) {
                            i += 3;
                            continue;
                        }
                        #[expect(clippy::cast_precision_loss, reason = "tile coordinates")]
                        let tile = Vec2::new((origin.0 + dx) as f32, (origin.1 + dy) as f32);
                        let p = tile + Vec2::new(jitter(seed, i), jitter(seed, i + 1));
                        let near = 1.0 - (p - centre).length() / size.0.max(size.1) as f32;
                        let delay = 0.6 * jitter(seed, i + 2);
                        blast(
                            &mut commands,
                            &assets,
                            &mut materials,
                            world,
                            (p, 1.2 + 0.6 * near.max(0.0), start + delay),
                            seed.wrapping_add(i),
                        );
                        i += 3;
                    }
                }
            }
            Event::PlayerDefeated { .. } => {}
        }
    }
}

/// One explosion at map point `p`, `scale` times a unit's, starting at game time `start`:
/// fireballs, smoke and a flash of light, laid out by `seed`.
fn blast(
    commands: &mut Commands,
    assets: &WreckAssets,
    materials: &mut Assets<StandardMaterial>,
    world: &World,
    (p, scale, start): (Vec2, f32, f32),
    seed: u32,
) {
    let base = over_ground(world, p, 0.25 * scale);
    let mut puff = |commands: &mut Commands, puff: Puff, unlit: bool| {
        let material = materials.add(StandardMaterial {
            base_color: Color::NONE,
            unlit,
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 1.0,
            ..default()
        });
        commands.spawn((
            puff,
            Mesh3d(assets.ball.clone()),
            MeshMaterial3d(material),
            Transform::from_translation(puff.at).with_scale(Vec3::splat(0.001)),
        ));
    };
    for i in 0..4 {
        let angle = TAU * jitter(seed, i);
        let reach = 0.25 * scale * jitter(seed, i + 10);
        let offset = Vec3::new(
            angle.cos() * reach,
            0.2 * scale * jitter(seed, i + 20),
            angle.sin() * reach,
        );
        let fire = Puff {
            kind: PuffKind::Fire,
            start: start + 0.12 * jitter(seed, i + 30),
            at: base + offset,
            size: scale * (0.55 + 0.4 * jitter(seed, i + 40)),
            drift: Vec3::ZERO,
        };
        puff(commands, fire, true);
    }
    for i in 0..5 {
        let angle = TAU * jitter(seed, i + 50);
        let drift = Vec3::new(angle.cos(), 0.0, angle.sin()) * 0.18 * jitter(seed, i + 60);
        let smoke = Puff {
            kind: PuffKind::Smoke,
            start: start + 0.15 + 0.35 * jitter(seed, i + 70),
            at: base + drift * 1.5 + Vec3::Y * 0.1 * scale,
            size: scale * (0.7 + 0.5 * jitter(seed, i + 80)),
            drift,
        };
        puff(commands, smoke, false);
    }
    commands.spawn((
        Flare {
            start,
            power: 60_000.0 * scale,
        },
        PointLight {
            color: Color::srgb(1.0, 0.55, 0.2),
            intensity: 0.0,
            range: 6.0 * scale,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_translation(base + Vec3::Y * 0.5),
    ));
}

/// Where a wreck rests and its turret angle: a unit's at its last position, facing
/// the way the unit did (from `poses`, or a heading of its own) and a little askew; a ruin on
/// its footprint.
fn rest_of(world: &World, wreck: &Wreck, pose: Option<(f32, f32)>) -> (Transform, f32) {
    let seed = wreck.id.0;
    match wreck.of {
        Wrecked::Unit(_) => {
            let (yaw, turret) = pose.unwrap_or((TAU * jitter(seed, 0), 0.0));
            let mut rest = placement(world, sim::to_vec2(wreck.pos), yaw);
            let tilt = Quat::from_euler(
                EulerRot::XZY,
                0.12 * (jitter(seed, 1) - 0.5),
                0.12 * (jitter(seed, 2) - 0.5),
                0.0,
            );
            rest.rotation *= tilt;
            rest.translation.y -= 0.04;
            (rest, turret + 0.9 * (jitter(seed, 3) - 0.5))
        }
        Wrecked::Building { origin, size, .. } => (footprint_placement(world, origin, size), 0.0),
    }
}

/// How deep a wreck sinks by the end of its time, world units.
fn depth_of(wreck: &Wreck) -> f32 {
    match wreck.of {
        Wrecked::Unit(_) => SINK_DEPTH,
        #[expect(clippy::cast_precision_loss, reason = "footprints are a few tiles")]
        Wrecked::Building { size, .. } => RUIN_SINK_PER_TILE * size.0.min(size.1) as f32,
    }
}

/// Keeps one wreck or ruin model per sim wreck, sinking it in its last seconds.
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: one parameter per resource it reads"
)]
fn sync_wrecks(
    mut commands: Commands,
    sim: Res<Sim>,
    roster: Res<Roster>,
    library: Option<Res<ModelLibrary>>,
    fixed: Res<Time<Fixed>>,
    fog: Option<Res<Fog>>,
    mut poses: ResMut<WreckPoses>,
    mut views: Query<(Entity, &WreckView, &mut Transform, &mut Visibility)>,
    mut generation: Local<Option<u32>>,
) {
    let Some(library) = library else {
        return;
    };
    let world = sim.world();
    let fresh = *generation != Some(sim.generation());
    *generation = Some(sim.generation());
    let find = |id: WreckId| {
        let wrecks = world.wrecks();
        wrecks
            .binary_search_by_key(&id, |w| w.id)
            .ok()
            .map(|i| &wrecks[i])
    };
    let now = world.tick();
    let left = |wreck: &Wreck| {
        ticks_to_seconds(i64::try_from(wreck.expires.saturating_sub(now)).unwrap_or(i64::MAX))
            - fixed.overstep_fraction() / TICKS_PER_SECOND as f32
    };

    let mut shown = Vec::new();
    let seen = |wreck: &Wreck| fog::sees_point(fog.as_deref(), world, sim::to_vec2(wreck.pos));
    for (entity, view, mut transform, mut visibility) in &mut views {
        let wreck = if fresh { None } else { find(view.id) };
        let Some(wreck) = wreck else {
            commands.entity(entity).despawn();
            continue;
        };
        shown.push(view.id);
        visibility.set_if_neq(if seen(wreck) {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        let mut at = view.rest;
        at.translation.y -= depth_of(wreck) * sink(left(wreck));
        if *transform != at {
            *transform = at;
        }
    }
    shown.sort_unstable();
    if fresh {
        poses.0.clear();
    }

    for wreck in world.wrecks() {
        if shown.binary_search(&wreck.id).is_ok() {
            continue;
        }
        let pose = poses.0.remove(&wreck.id);
        let (rest, turret) = rest_of(world, wreck, pose);
        let entity = match wreck.of {
            Wrecked::Unit(kind) => Some(spawn_wreck(
                &mut commands,
                &library,
                roster.model(kind),
                rest,
                turret,
            )),
            Wrecked::Building { kind, .. } => spawn_ruin(&mut commands, &library, kind, rest),
        };
        if let Some(entity) = entity {
            let visibility = if seen(wreck) {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
            commands
                .entity(entity)
                .insert((WreckView { id: wreck.id, rest }, visibility));
        }
    }
    // Poses of wrecks that never showed up (cleared at once, or none left).
    let first = world.wrecks().first().map_or(WreckId(u32::MAX), |w| w.id);
    poses.0.retain(|&id, _| id >= first);
}

/// Smoke puffs from fresh wrecks, every [`SMOULDER_EVERY`] seconds for their first
/// [`SMOULDER_SECONDS`].
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: one parameter per resource it reads"
)]
fn smoulder(
    mut commands: Commands,
    sim: Res<Sim>,
    assets: Option<Res<WreckAssets>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    time: Res<Time<Virtual>>,
    fog: Option<Res<Fog>>,
    views: Query<&WreckView>,
    mut next: Local<BTreeMap<WreckId, f32>>,
) {
    let Some(assets) = assets else {
        return;
    };
    let world = sim.world();
    let rules = world.rules();
    let now = time.elapsed_secs();
    let mut live = Vec::new();
    for view in &views {
        let Ok(i) = world.wrecks().binary_search_by_key(&view.id, |w| w.id) else {
            continue;
        };
        let wreck = &world.wrecks()[i];
        let (lifetime, size) = match wreck.of {
            Wrecked::Unit(_) => (rules.wreck_ticks, 0.55),
            Wrecked::Building { size, .. } => {
                #[expect(clippy::cast_precision_loss, reason = "footprints are a few tiles")]
                let s = size.0.min(size.1) as f32;
                (rules.ruin_ticks, 0.5 + 0.35 * s)
            }
        };
        let born = wreck.expires.saturating_sub(u64::from(lifetime));
        let age = ticks_to_seconds(i64::try_from(world.tick().saturating_sub(born)).unwrap_or(0));
        if age > SMOULDER_SECONDS {
            continue;
        }
        live.push(view.id);
        if !fog::sees_point(fog.as_deref(), world, sim::to_vec2(wreck.pos)) {
            continue;
        }
        let due = next.entry(view.id).or_insert(now);
        if now < *due {
            continue;
        }
        let seed = view.id.0.wrapping_mul(31).wrapping_add((now * 10.0) as u32);
        *due = now + SMOULDER_EVERY * (0.7 + 0.6 * jitter(seed, 0));
        // Thinner as the fire dies down.
        let strength = 1.0 - age / SMOULDER_SECONDS;
        let angle = TAU * jitter(seed, 1);
        let drift = Vec3::new(angle.cos(), 0.0, angle.sin()) * 0.12;
        let base = view.rest.translation + Vec3::Y * 0.35;
        let material = materials.add(StandardMaterial {
            base_color: Color::NONE,
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 1.0,
            ..default()
        });
        commands.spawn((
            Puff {
                kind: PuffKind::Smoke,
                start: now,
                at: base + drift,
                size: size * (0.5 + 0.5 * strength),
                drift,
            },
            Mesh3d(assets.ball.clone()),
            MeshMaterial3d(material),
            Transform::from_translation(base).with_scale(Vec3::splat(0.001)),
        ));
    }
    live.sort_unstable();
    next.retain(|id, _| live.binary_search(id).is_ok());
}

fn animate_puffs(
    mut commands: Commands,
    time: Res<Time<Virtual>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut puffs: Query<(
        Entity,
        &Puff,
        &mut Transform,
        &mut Visibility,
        &MeshMaterial3d<StandardMaterial>,
    )>,
) {
    let now = time.elapsed_secs();
    for (entity, puff, mut transform, mut visibility, material) in &mut puffs {
        let age = now - puff.start;
        let look = match puff.kind {
            PuffKind::Fire => fire_look(age).map(|(s, c)| (s, Vec3::ZERO, c)),
            PuffKind::Smoke => {
                smoke_look(age).map(|(s, rise, c)| (s, Vec3::Y * rise + puff.drift * age, c))
            }
        };
        let Some((scale, offset, color)) = look else {
            if age < 0.0 {
                *visibility = Visibility::Hidden;
            } else {
                commands.entity(entity).despawn();
            }
            continue;
        };
        *visibility = Visibility::Inherited;
        transform.translation = puff.at + offset;
        transform.scale = Vec3::splat(puff.size * scale);
        if let Some(mut m) = materials.get_mut(&material.0) {
            m.base_color = color;
        }
    }
}

fn animate_lights(
    mut commands: Commands,
    time: Res<Time<Virtual>>,
    mut lights: Query<(Entity, &Flare, &mut PointLight)>,
) {
    let now = time.elapsed_secs();
    for (entity, flare, mut light) in &mut lights {
        let age = now - flare.start;
        if age >= LIGHT_SECONDS {
            commands.entity(entity).despawn();
            continue;
        }
        let t = (age / LIGHT_SECONDS).max(0.0);
        light.intensity = flare.power * (1.0 - t).powi(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jitter_is_repeatable_and_spread() {
        assert_eq!(jitter(7, 3), jitter(7, 3));
        let values: Vec<f32> = (0..1000).map(|i| jitter(42, i)).collect();
        assert!(values.iter().all(|v| (0.0..1.0).contains(v)));
        let mean = values.iter().sum::<f32>() / 1000.0;
        assert!((mean - 0.5).abs() < 0.05, "{mean}");
        assert_ne!(jitter(1, 0), jitter(2, 0));
    }

    #[test]
    fn fire_swells_cools_and_fades() {
        assert!(fire_look(-0.01).is_none());
        assert!(fire_look(FIRE_SECONDS).is_none());
        let (s0, c0) = fire_look(0.0).unwrap();
        let (s1, c1) = fire_look(FIRE_SECONDS * 0.5).unwrap();
        let (s2, c2) = fire_look(FIRE_SECONDS * 0.99).unwrap();
        assert!(s0 < s1 && s1 < s2);
        assert!(c0.alpha() > c1.alpha() && c2.alpha() < 0.01);
        // Cools: less green, then less red.
        assert!(c0.to_srgba().green > c1.to_srgba().green);
        assert!(c1.to_srgba().red > c2.to_srgba().red);
    }

    #[test]
    fn smoke_grows_rises_and_thins() {
        assert!(smoke_look(-0.01).is_none());
        assert!(smoke_look(SMOKE_SECONDS).is_none());
        let (s0, r0, c0) = smoke_look(0.0).unwrap();
        let (s1, r1, c1) = smoke_look(0.5).unwrap();
        let (s2, r2, c2) = smoke_look(SMOKE_SECONDS * 0.99).unwrap();
        assert!(s0 < s1 && s1 < s2 && r0 < r1 && r1 < r2);
        assert_eq!(c0.alpha(), 0.0, "fades in");
        assert!(c1.alpha() > 0.3 && c2.alpha() < 0.01);
    }

    #[test]
    fn wrecks_sink_only_at_the_end() {
        assert_eq!(sink(60.0), 0.0);
        assert_eq!(sink(SINK_SECONDS), 0.0);
        assert!(sink(SINK_SECONDS / 2.0) > 0.0 && sink(SINK_SECONDS / 2.0) < 1.0);
        assert_eq!(sink(0.0), 1.0);
        assert_eq!(sink(-1.0), 1.0);
    }
}
