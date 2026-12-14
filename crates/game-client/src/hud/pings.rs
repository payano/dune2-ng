//! Pings: a marker on a map point that pulses for a few seconds, on the ground and on the
//! minimap, to draw the eye there.
//!
//! The player pings with Ctrl+left click on the ground (or on the minimap, `minimap.rs`), or
//! with G at the ground under the cursor. Space moves the camera to the latest ping. Later
//! events (an attack on the base, a finished unit) push pings the same way ([`Pings::push`]).
//! Pings are the player's view, not simulation state; in multiplayer they will travel as chat
//! does, outside the lockstep commands.

use std::f32::consts::FRAC_PI_2;

use bevy::light::NotShadowCaster;
use bevy::prelude::*;

use super::{HudHover, HudInputSet, HudPanelsSet};
use crate::camera::MapView;
use crate::picking::Pointer;
use crate::sim::Sim;
use crate::terrain::{self};

/// How long a ping lasts, seconds.
pub const LIFETIME: f32 = 4.0;
/// One pulse, seconds.
pub const PULSE: f32 = 1.0;
/// Largest ring radius on the ground, tiles.
pub const GROUND_RADIUS: f32 = 3.0;
/// Most pings kept; older ones go first.
const MAX_PINGS: usize = 8;
const PING_KEY: KeyCode = KeyCode::KeyG;
const JUMP_KEY: KeyCode = KeyCode::Space;
/// Attack warnings on the map, the minimap and the alert text.
pub const PING_COLOUR: Color = Color::srgb(1.0, 0.85, 0.15);
const RING_LIFT: f32 = 0.06;

/// Warns the player where they are attacked.
pub(super) struct PingsPlugin;

impl Plugin for PingsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Pings>()
            .add_systems(Startup, spawn_assets)
            .add_systems(
                Update,
                (
                    ping_input.in_set(HudInputSet).in_set(HudPanelsSet),
                    draw.after(HudInputSet),
                ),
            );
    }
}

/// One ping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ping {
    /// Map point, tile units.
    pub at: Vec2,
    /// Real time it was made, seconds since start.
    pub born: f32,
    /// Never expires (screenshots, where real time runs on while frames render slowly).
    pub pinned: bool,
}

impl Ping {
    /// Seconds since it was made; for a pinned ping, a fixed age mid-pulse.
    pub fn age(&self, now: f32) -> f32 {
        if self.pinned {
            PULSE * 0.4
        } else {
            now - self.born
        }
    }
}

/// The pings shown now, oldest first.
#[derive(Resource, Debug, Default)]
pub struct Pings(pub Vec<Ping>);

impl Pings {
    /// Pings `at` (map point) at real time `now`.
    pub fn push(&mut self, at: Vec2, now: f32) {
        if self.0.len() >= MAX_PINGS {
            self.0.remove(0);
        }
        self.0.push(Ping {
            at,
            born: now,
            pinned: false,
        });
    }

    /// Drops the pings older than [`LIFETIME`].
    pub fn expire(&mut self, now: f32) {
        self.0.retain(|p| p.age(now) < LIFETIME);
    }

    /// The newest ping's map point.
    pub fn latest(&self) -> Option<Vec2> {
        self.0.last().map(|p| p.at)
    }
}

/// A ring of a ping `age` seconds old: its size as a share of the largest (it grows over each
/// pulse) and its opacity (fading over the pulse and over the ping's life). `None` once over.
pub fn ring(age: f32) -> Option<(f32, f32)> {
    if !(0.0..LIFETIME).contains(&age) {
        return None;
    }
    let phase = (age % PULSE) / PULSE;
    let life = 1.0 - age / LIFETIME;
    Some((0.25 + 0.75 * phase, (1.0 - phase) * (0.4 + 0.6 * life)))
}

/// Screenshot mode: a pinned ping at this map point (`--ping`).
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct ShotPing(pub Vec2);

/// A ground ring, one of a pool of [`MAX_PINGS`]: the `n`th shows the `n`th ping.
#[derive(Component)]
struct PingRing(usize);

fn spawn_assets(
    mut commands: Commands,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
    screen: Option<Res<ShotPing>>,
    mut pings: ResMut<Pings>,
) {
    if let (Some(mut meshes), Some(mut materials)) = (meshes, materials) {
        let mesh = meshes.add(Annulus::new(0.88, 1.0).mesh().resolution(48));
        for n in 0..MAX_PINGS {
            commands.spawn((
                Name::new("ping"),
                PingRing(n),
                Mesh3d(mesh.clone()),
                MeshMaterial3d(materials.add(StandardMaterial {
                    base_color: PING_COLOUR,
                    unlit: true,
                    alpha_mode: AlphaMode::Blend,
                    ..default()
                })),
                Transform::default(),
                Visibility::Hidden,
                NotShadowCaster,
            ));
        }
    }
    if let Some(screen) = screen {
        pings.0.push(Ping {
            at: screen.0,
            born: 0.0,
            pinned: true,
        });
    }
}

fn ping_input(
    keys: Res<ButtonInput<KeyCode>>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    pointer: Res<Pointer>,
    hover: Res<HudHover>,
    time: Res<Time<Real>>,
    mut pings: ResMut<Pings>,
    camera: Option<Single<&mut MapView>>,
) {
    let now = time.elapsed_secs();
    let ground = pointer
        .pick
        .terrain
        .map(|hit| Vec2::new(hit.point.x, hit.point.z));
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    if ctrl
        && !hover.0
        && buttons.just_pressed(MouseButton::Left)
        && let Some(at) = ground
    {
        buttons.clear_just_pressed(MouseButton::Left);
        pings.push(at, now);
    }
    if keys.just_pressed(PING_KEY)
        && !hover.0
        && let Some(at) = ground
    {
        pings.push(at, now);
    }
    if keys.just_pressed(JUMP_KEY)
        && let Some(at) = pings.latest()
        && let Some(mut camera) = camera
    {
        let rig = &mut camera.0;
        let pose = rig.target();
        rig.set_target(crate::camera::Pose { focus: at, ..pose });
    }
}

/// One ground ring per ping, growing and fading.
fn draw(
    time: Res<Time<Real>>,
    sim: Res<Sim>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut pings: ResMut<Pings>,
    mut rings: Query<(
        &PingRing,
        &mut Transform,
        &mut Visibility,
        &MeshMaterial3d<StandardMaterial>,
    )>,
) {
    let now = time.elapsed_secs();
    pings.expire(now);
    let world = sim.world();
    for (ring_of, mut transform, mut visibility, material) in &mut rings {
        let shown = pings
            .0
            .get(ring_of.0)
            .and_then(|ping| ring(ping.age(now)).map(|r| (ping.at, r)));
        let Some((at, (size, alpha))) = shown else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        visibility.set_if_neq(Visibility::Inherited);
        let ground = terrain::ground_height(world, at);
        *transform = Transform {
            translation: Vec3::new(at.x, ground + RING_LIFT, at.y),
            rotation: Quat::from_rotation_x(-FRAC_PI_2),
            scale: Vec3::splat(GROUND_RADIUS * size),
        };
        if let Some(materials) = materials.as_mut()
            && let Some(mut m) = materials.get_mut(&material.0)
        {
            m.base_color = PING_COLOUR.with_alpha(alpha);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rings_grow_and_fade_and_end() {
        let (small, bright) = ring(0.0).unwrap();
        let (big, faint) = ring(PULSE * 0.9).unwrap();
        assert!(small < big && bright > faint);
        // Later pulses are fainter than the first.
        let (_, later) = ring(PULSE * 2.0).unwrap();
        assert!(later < bright);
        assert_eq!(ring(LIFETIME), None);
        assert_eq!(ring(-1.0), None);
    }

    #[test]
    fn pings_expire_and_the_oldest_go_first() {
        let mut pings = Pings::default();
        for i in 0..10 {
            pings.push(Vec2::splat(i as f32), 0.0);
        }
        assert_eq!(pings.0.len(), MAX_PINGS);
        assert_eq!(pings.0[0].at, Vec2::splat(2.0));
        assert_eq!(pings.latest(), Some(Vec2::splat(9.0)));
        pings.push(Vec2::ZERO, 3.0);
        pings.expire(LIFETIME + 1.0);
        assert_eq!(pings.0.len(), 1);
        pings.0.push(Ping {
            at: Vec2::ONE,
            born: 0.0,
            pinned: true,
        });
        pings.expire(1000.0);
        assert_eq!(pings.0.len(), 1, "a pinned ping stays");
    }
}
