//! Storms on screen (M3-08): the sim's storm ([`World::storm`](game_core::World::storm)) as a swirling cloud of dust.
//!
//! One cloud of `PUFFS` dust puffs stands ready, hidden while there is no storm. While there
//! is one, the cloud follows its centre (drawn between ticks like a unit) and fills its reach:
//! puffs spread over the whole radius, low at the rim and piling up toward the middle, so the
//! edge of the cloud is where the storm stops hurting. They circle the centre, the inner ones
//! faster, in game time, so the swirl pauses and speeds up with the game. A storm grows out of
//! nothing as it forms and thins away before it blows out (`strength`).
//!
//! Weather shows through the fog of war: every player sees every storm.

use std::f32::consts::TAU;

use bevy::prelude::*;
use game_core::{Storm, TICKS_PER_SECOND};

use crate::sim::{self, Sim, ticks_to_seconds};
use crate::terrain::over_ground;
use crate::view::jitter;
use crate::view::units::interpolate;

/// Dust puffs in the cloud.
const PUFFS: u32 = 72;
/// How long a storm takes to grow when it forms and to thin away before it ends, seconds of
/// game time.
const FADE_SECONDS: f32 = 2.5;
/// How high the cloud piles up at its middle, world units.
const PEAK: f32 = 2.6;
/// How fast a puff at the rim circles the centre, radians per second of game time; inner
/// puffs turn faster, as in a whirl.
const SPIN: f32 = 0.5;
/// The smallest and largest puff, world units across.
const PUFF_SIZE: (f32, f32) = (1.2, 2.6);
/// How see-through the dust is at full strength: the alpha of its colour.
const DUST_ALPHA: f32 = 0.18;
/// The dust's two tones (linear RGB): pale and dark, every other puff.
const DUST: [(f32, f32, f32); 2] = [(0.60, 0.42, 0.24), (0.36, 0.25, 0.15)];
/// How tall a puff is for its width: flattened, so the cloud lies low and wide.
const PUFF_HEIGHT: f32 = 0.6;
/// Seeds the puffs' layout (looks only).
const LAYOUT_SEED: u32 = 0x5701_2a3b;

pub struct StormPlugin;

impl Plugin for StormPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_cloud)
            .add_systems(Update, show_storm);
    }
}

/// The cloud's root, at the storm's centre on the ground.
#[derive(Component, Debug)]
struct StormCloud {
    /// The dust materials, whose alpha follows the storm's strength.
    dust: [Handle<StandardMaterial>; 2],
}

/// A dust puff of the cloud, laid out relative to the storm's radius.
#[derive(Component, Debug, Clone, Copy)]
struct Swirl {
    /// Distance from the centre, as a share of the radius (`0..1`).
    reach: f32,
    /// Its angle around the centre at game time zero, radians.
    phase: f32,
    /// Height of its centre over the ground, world units.
    height: f32,
    /// Its size at full strength, world units across.
    size: f32,
}

/// The puff `i` of the cloud: spread evenly over the disc, highest toward the middle.
fn swirl(i: u32) -> Swirl {
    let reach = jitter(LAYOUT_SEED, 3 * i).sqrt();
    let height = 0.3 + (1.0 - reach) * PEAK * jitter(LAYOUT_SEED, 3 * i + 1);
    let size = PUFF_SIZE.0 + (PUFF_SIZE.1 - PUFF_SIZE.0) * jitter(LAYOUT_SEED, 3 * i + 2);
    #[expect(clippy::cast_precision_loss, reason = "a few dozen puffs")]
    let phase = i as f32 * TAU * 0.618_034;
    Swirl {
        reach,
        phase,
        height,
        size,
    }
}

/// How much of the storm shows, `0..=1`: growing over [`FADE_SECONDS`] from when it formed
/// and thinning over as many before it ends, `overstep` of a tick after the latest step.
fn strength(storm: &Storm, tick: u64, overstep: f32) -> f32 {
    let since = |from: u64, to: u64| {
        ticks_to_seconds(i64::try_from(to.saturating_sub(from)).unwrap_or(i64::MAX))
    };
    let step = overstep / TICKS_PER_SECOND as f32;
    let age = since(storm.formed, tick) + step;
    let left = since(tick, storm.ends) - step;
    (age.min(left) / FADE_SECONDS).clamp(0.0, 1.0)
}

/// Where puff `swirl` is around the centre at game time `now` in a storm of `radius` tiles,
/// at `strength`: its offset from the centre on the ground and its scale.
fn puff_place(swirl: &Swirl, radius: f32, now: f32, strength: f32) -> (Vec3, f32) {
    let r = swirl.reach * radius;
    let angle = swirl.phase + SPIN * now / swirl.reach.max(0.25);
    let offset = Vec3::new(r * angle.cos(), swirl.height * strength, r * angle.sin());
    (offset, swirl.size * strength)
}

fn spawn_cloud(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let ball = meshes.add(Sphere::new(0.5).mesh().ico(2).expect("small subdivision"));
    let dust = DUST.map(|(r, g, b)| {
        materials.add(StandardMaterial {
            base_color: Color::linear_rgba(r, g, b, DUST_ALPHA),
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 1.0,
            ..default()
        })
    });
    let puffs: Vec<_> = (0..PUFFS)
        .map(|i| {
            let tone = dust[usize::from(i % 2 == 1)].clone();
            (
                swirl(i),
                Mesh3d(ball.clone()),
                MeshMaterial3d(tone),
                Transform::default(),
            )
        })
        .collect();
    commands
        .spawn((
            StormCloud { dust },
            Transform::default(),
            Visibility::Hidden,
        ))
        .with_children(|cloud| {
            for puff in puffs {
                cloud.spawn(puff);
            }
        });
}

/// Shows the cloud where the storm is, at its strength, or hides it when there is none.
fn show_storm(
    sim: Res<Sim>,
    fixed: Res<Time<Fixed>>,
    time: Res<Time<Virtual>>,
    mut clouds: Query<(&StormCloud, &mut Transform, &mut Visibility), Without<Swirl>>,
    mut puffs: Query<(&Swirl, &mut Transform), Without<StormCloud>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let Ok((cloud, mut root, mut visibility)) = clouds.single_mut() else {
        return;
    };
    let world = sim.world();
    let (Some(storm), Some(stats)) = (world.storm(), world.rules().storm.as_ref()) else {
        visibility.set_if_neq(Visibility::Hidden);
        return;
    };
    visibility.set_if_neq(Visibility::Inherited);
    let overstep = fixed.overstep_fraction();
    let centre = interpolate(
        sim::to_vec2(storm.prev_pos),
        sim::to_vec2(storm.pos),
        overstep,
    );
    root.set_if_neq(Transform::from_translation(over_ground(world, centre, 0.0)));
    let strength = strength(storm, world.tick(), overstep);
    set_dust_alpha(&mut materials, &cloud.dust, DUST_ALPHA * strength);
    let radius = sim::from_fx(stats.radius);
    let now = time.elapsed_secs();
    for (swirl, mut transform) in &mut puffs {
        let (offset, scale) = puff_place(swirl, radius, now, strength);
        let size = Vec3::new(scale, scale * PUFF_HEIGHT, scale);
        *transform = Transform::from_translation(offset).with_scale(size);
    }
}

/// Sets the alpha of the `dust` materials, touching them only when it changes.
fn set_dust_alpha(
    materials: &mut Assets<StandardMaterial>,
    dust: &[Handle<StandardMaterial>; 2],
    alpha: f32,
) {
    for handle in dust {
        let changed = materials
            .get(handle)
            .is_some_and(|m| (m.base_color.alpha() - alpha).abs() > 1e-3);
        if changed && let Some(mut material) = materials.get_mut(handle) {
            material.base_color.set_alpha(alpha);
        }
    }
}

#[cfg(test)]
mod tests {
    use game_core::{Fx, FxVec, Map, Rules, StormType, World};

    use super::*;

    /// Rules with only a storm: 3 tiles, lasting 100 ticks after a calm of 50.
    fn rules() -> Rules {
        Rules {
            storm: Some(StormType {
                radius: Fx::from_int(3),
                speed: Fx::from_ratio(1, 10),
                damage: 1,
                interval: 20,
                versus: Vec::new(),
                duration: 100,
                calm: 50,
            }),
            ..Rules::default()
        }
    }

    /// The world's storm centre on the ground, as of the latest step.
    fn centre_of(world: &World) -> Option<Vec3> {
        world
            .storm()
            .map(|s| over_ground(world, sim::to_vec2(s.pos), 0.0))
    }

    fn app(storms: bool) -> App {
        let mut world = World::new(rules(), Map::new(24, 24), 3);
        world.set_storms(storms);
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .insert_resource(Sim::new(world, 3))
            .add_plugins(StormPlugin);
        app.update();
        app
    }

    fn step(app: &mut App, ticks: u32) {
        let mut sim = app.world_mut().resource_mut::<Sim>();
        for _ in 0..ticks {
            sim.step(&[]);
        }
    }

    fn cloud(app: &mut App) -> (Visibility, Vec3) {
        let mut query = app
            .world_mut()
            .query_filtered::<(&Visibility, &Transform), With<StormCloud>>();
        let (visibility, transform) = query.single(app.world()).expect("one cloud");
        (*visibility, transform.translation)
    }

    #[test]
    fn the_cloud_is_hidden_without_a_storm() {
        let mut app = app(false);
        step(&mut app, 10);
        app.update();
        assert_eq!(cloud(&mut app).0, Visibility::Hidden);
    }

    #[test]
    fn the_cloud_follows_the_storm_and_hides_when_it_ends() {
        let mut app = app(true);
        step(&mut app, 60);
        app.update();
        let world = app.world().resource::<Sim>().world();
        let centre = centre_of(world).expect("a storm after the calm");
        let (visibility, at) = cloud(&mut app);
        assert_eq!(visibility, Visibility::Inherited);
        assert!(at.distance(centre) < 0.2, "{at} vs {centre}");
        step(&mut app, 100);
        app.update();
        assert_eq!(
            cloud(&mut app).0,
            Visibility::Hidden,
            "blown out, calm again"
        );
    }

    #[test]
    fn a_storm_grows_as_it_forms_and_thins_before_it_ends() {
        let storm = Storm {
            pos: FxVec::ZERO,
            prev_pos: FxVec::ZERO,
            goal: FxVec::ZERO,
            formed: 100,
            ends: 400,
        };
        assert_eq!(strength(&storm, 100, 0.0), 0.0);
        assert!((strength(&storm, 125, 0.0) - 0.5).abs() < 1e-4);
        assert_eq!(strength(&storm, 250, 0.5), 1.0);
        assert!((strength(&storm, 375, 0.0) - 0.5).abs() < 1e-4);
        assert_eq!(strength(&storm, 400, 0.0), 0.0);
    }

    #[test]
    fn puffs_fill_the_reach_and_pile_up_in_the_middle() {
        let swirls: Vec<_> = (0..PUFFS).map(swirl).collect();
        assert!(swirls.iter().all(|s| (0.0..1.0).contains(&s.reach)));
        assert!(swirls.iter().any(|s| s.reach > 0.9), "some reach the rim");
        assert!(swirls.iter().any(|s| s.reach < 0.3), "some fill the middle");
        let tallest = swirls
            .iter()
            .max_by(|a, b| a.height.total_cmp(&b.height))
            .unwrap();
        assert!(tallest.reach < 0.5 && tallest.height > 1.0, "{tallest:?}");
        let (offset, scale) = puff_place(&swirls[0], 3.0, 0.0, 1.0);
        assert!((offset.xz().length() - swirls[0].reach * 3.0).abs() < 1e-4);
        assert_eq!(scale, swirls[0].size);
        let (offset, scale) = puff_place(&swirls[0], 3.0, 0.0, 0.0);
        assert_eq!((offset.y, scale), (0.0, 0.0), "nothing before it forms");
    }
}
