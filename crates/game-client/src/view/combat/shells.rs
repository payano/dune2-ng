//! Shells in flight and the flashes where they land (see the module docs of
//! [`combat`](super)).

use bevy::prelude::*;
use game_core::{Event, Projectile, ProjectileId};

use super::StreakGizmos;
use crate::fog::{self, Fog};
use crate::sim::{self, Sim, SimEvents};
use crate::terrain::STEP_HEIGHT;

/// A shell's radius, world units.
const SHELL_RADIUS: f32 = 0.07;
/// Length of the streak behind a shell, world units.
const STREAK: f32 = 0.45;
/// How long an impact flash lasts, seconds of game time.
const FLASH_SECONDS: f32 = 0.3;
/// An impact flash's largest radius, world units.
const FLASH_RADIUS: f32 = 0.32;
/// Loads the shared assets and keeps shells and flashes in step with the sim.
pub(super) fn plugin(app: &mut App) {
    app.add_systems(Startup, load_assets).add_systems(
        Update,
        (sync_shells, start_flashes, animate_flashes)
            .after(crate::view::units::UnitsSet)
            .after(crate::camera::apply),
    );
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

/// Where projectile `p` is drawn between ticks (`alpha` 0 is the previous tick, 1 the
/// latest), and where it was a tick before: world units, at its sim height.
fn shell_points(p: &Projectile, alpha: f32) -> (Vec3, Vec3) {
    let point = |pos, height| {
        let at = sim::to_vec2(pos);
        Vec3::new(at.x, sim::from_fx(height) * STEP_HEIGHT, at.y)
    };
    let (prev, pos) = (point(p.prev_pos, p.prev_height), point(p.pos, p.height));
    (prev.lerp(pos, alpha.clamp(0.0, 1.0)), prev)
}

/// Keeps one shell per sim projectile, placed between ticks at its height in the air, with a
/// streak behind it along its flight.
fn sync_shells(
    mut commands: Commands,
    sim: Res<Sim>,
    assets: Option<Res<CombatAssets>>,
    fixed: Res<Time<Fixed>>,
    fog: Option<Res<Fog>>,
    mut shells: Query<(Entity, &ShellView, &mut Transform, &mut Visibility)>,
    mut gizmos: Gizmos<StreakGizmos>,
) {
    let Some(assets) = assets else {
        return;
    };
    let world = sim.world();
    let alpha = fixed.overstep_fraction();
    let fog = fog.as_deref();
    let find = |id: ProjectileId| {
        world
            .projectiles()
            .binary_search_by_key(&id, |p| p.id)
            .ok()
            .map(|i| &world.projectiles()[i])
    };
    let seen = |at: Vec3| fog::sees_point(fog, world, Vec2::new(at.x, at.z));

    let mut shown = Vec::new();
    for (entity, view, mut transform, mut visibility) in &mut shells {
        let Some(p) = find(view.id) else {
            commands.entity(entity).despawn();
            continue;
        };
        shown.push(view.id);
        let (at, _) = shell_points(p, alpha);
        transform.translation = at;
        visibility.set_if_neq(if seen(at) {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
    shown.sort_unstable();
    for p in world.projectiles() {
        let (at, prev) = shell_points(p, alpha);
        let visible = seen(at);
        if visible {
            let tail = at + (prev - at).normalize_or_zero() * STREAK;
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
            if visible {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            },
        ));
    }
}

/// Starts a flash where each shell that landed in the frame's ticks came down: on its
/// target, where the target was, or on the ground that caught it.
fn start_flashes(
    mut commands: Commands,
    sim: Res<Sim>,
    events: Res<SimEvents>,
    assets: Option<Res<CombatAssets>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    time: Res<Time<Virtual>>,
    fog: Option<Res<Fog>>,
) {
    let Some(assets) = assets else {
        return;
    };
    let world = sim.world();
    for event in &events.0 {
        let Event::ShellLanded { pos, height, .. } = *event else {
            continue;
        };
        let at = sim::to_vec2(pos);
        if !fog::sees_point(fog.as_deref(), world, at) {
            continue;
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
            Transform::from_translation(Vec3::new(at.x, sim::from_fx(height) * STEP_HEIGHT, at.y))
                .with_scale(Vec3::splat(radius)),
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

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::{Course, Fx, FxVec, PlayerId, Target, WeaponKind};

    #[test]
    fn shells_are_drawn_at_their_sim_height_between_ticks() {
        let p = Projectile {
            id: ProjectileId(0),
            owner: PlayerId(0),
            weapon: WeaponKind(0),
            from: FxVec::tile_center(0, 0),
            pos: FxVec::tile_center(2, 0),
            prev_pos: FxVec::tile_center(1, 0),
            height: Fx::from_int(8),
            prev_height: Fx::from_int(4),
            target: Target::Unit(game_core::UnitId(1)),
            aim: FxVec::tile_center(5, 0),
            course: Course::Guided,
        };
        let (at, prev) = shell_points(&p, 0.5);
        assert_eq!(prev, Vec3::new(1.5, 4.0 * STEP_HEIGHT, 0.5));
        assert_eq!(at, Vec3::new(2.0, 6.0 * STEP_HEIGHT, 0.5));
        assert_eq!(
            shell_points(&p, 2.0).0,
            Vec3::new(2.5, 8.0 * STEP_HEIGHT, 0.5)
        );
    }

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
}
