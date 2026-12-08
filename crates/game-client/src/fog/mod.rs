//! Fog of war on screen (M3-04): what the local player has explored and sees, from the sim's
//! [`game_core::Vision`].
//!
//! - **Fog texture**: one texel per tile ([`FOG_TEXTURE`]): red is how visible the tile is,
//!   green how explored, each easing toward the sim's state over about a quarter second, so
//!   sight fades in and out instead of snapping. The terrain shader and [`FoggedMaterial`]
//!   (models, ore crystals) read it: unexplored ground is near black, explored ground out of
//!   sight darkened and desaturated, with soft edges (bilinear filtering plus a small blur in
//!   the shader).
//! - **Hidden things**: enemy units, shells, impact flashes, explosions, wrecks and health
//!   bars show only where the local player sees them now. Hidden units cannot be picked.
//! - **Remembered buildings** ([`known_buildings`], from the sim's
//!   [`game_core::Vision::remembered`]): an enemy building is drawn from the moment the local
//!   player first sees it, and stays as last seen while out of sight, even if it was
//!   destroyed meanwhile, until its footprint is seen again. The fog darkens it like the
//!   ground around it.
//!
//! F2 switches the fog off and on (to look at the whole map while testing); `--no-fog` starts
//! with it off. Off, everything is drawn as if seen.

use bevy::asset::{RenderAssetUsages, embedded_asset, embedded_path, uuid_handle};
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, Extent3d, TextureDimension, TextureFormat};
use bevy::shader::ShaderRef;
use game_core::{Remembered, Sight, Target, World};

use crate::scenario::LOCAL_PLAYER;
use crate::sim::Sim;
use crate::units::UnitView;

/// The fog texture, at a fixed handle so materials can point at it before the map is known.
pub const FOG_TEXTURE: Handle<Image> = uuid_handle!("6f2b8a64-3c1e-4d7a-9b55-0e8c1f4a7d21");

/// Switches the fog off and on.
const TOGGLE_KEY: KeyCode = KeyCode::F2;

/// How fast the drawn fog follows the sim's, per second (about a quarter second to settle).
const EASE_RATE: f32 = 10.0;

/// A standard material whose lit colour is fogged like the ground under it.
pub type FoggedMaterial = ExtendedMaterial<StandardMaterial, FogExtension>;

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct FogExtension {
    #[texture(100)]
    #[sampler(101)]
    pub fog: Handle<Image>,
}

impl MaterialExtension for FogExtension {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(
            bevy::asset::AssetPath::from_path_buf(embedded_path!("fogged.wesl"))
                .with_source("embedded"),
        )
    }
}

/// `base`, fogged.
pub fn fogged(base: StandardMaterial) -> FoggedMaterial {
    ExtendedMaterial {
        base,
        extension: FogExtension { fog: FOG_TEXTURE },
    }
}

/// Whether the fog is drawn and hides what the local player does not see.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fog {
    pub enabled: bool,
}

impl Default for Fog {
    fn default() -> Fog {
        Fog { enabled: true }
    }
}

/// The drawn fog per tile, as it eases toward the sim's.
#[derive(Resource, Debug, Default)]
struct FogTexture {
    generation: Option<u32>,
    size: (u32, u32),
    /// Visible and explored, 0 to 1, row-major.
    values: Vec<[f32; 2]>,
}

/// Runs after the sim's state is final for the frame; views that ask about the fog run after.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct FogSet;

pub struct FogPlugin;

impl Plugin for FogPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "fogged.wesl");
        app.add_plugins(MaterialPlugin::<FoggedMaterial>::default())
            .init_resource::<Fog>()
            .init_resource::<FogTexture>()
            .add_systems(Startup, blank_texture)
            .add_systems(Update, (toggle, update_texture).chain().in_set(FogSet))
            .add_systems(
                PostUpdate,
                hide_units.before(bevy::camera::visibility::VisibilitySystems::VisibilityPropagate),
            );
    }
}

/// Whether the local player sees tile `(x, y)`; always without fog (`None` or off).
pub fn sees_tile(fog: Option<&Fog>, world: &World, x: i32, y: i32) -> bool {
    !fog.is_some_and(|f| f.enabled) || world.sees_tile(LOCAL_PLAYER, x, y)
}

/// Whether the local player sees the map point `p` (tile units).
pub fn sees_point(fog: Option<&Fog>, world: &World, p: Vec2) -> bool {
    #[expect(clippy::cast_possible_truncation, reason = "map points are small")]
    let (x, y) = (p.x.floor() as i32, p.y.floor() as i32);
    sees_tile(fog, world, x, y)
}

/// Whether the local player sees `target` (it exists, and is theirs or in sight).
pub fn sees(fog: Option<&Fog>, world: &World, target: Target) -> bool {
    if fog.is_some_and(|f| f.enabled) {
        world.sees(LOCAL_PLAYER, target)
    } else {
        match target {
            Target::Unit(id) => world.unit(id).is_some(),
            Target::Building(id) => world.building(id).is_some(),
        }
    }
}

/// The buildings to draw: the local player's and the enemy buildings they remember (as
/// last seen, see [`game_core::Vision::remembered`]); all of the world's without fog. By id.
pub fn known_buildings(fog: Option<&Fog>, world: &World) -> Vec<Remembered> {
    let record = |b: &game_core::Building| Remembered {
        id: b.id,
        owner: b.owner,
        kind: b.kind,
        origin: b.origin,
        size: b.size,
    };
    if !fog.is_some_and(|f| f.enabled) {
        return world.buildings().iter().map(record).collect();
    }
    let mut out: Vec<_> = world
        .buildings()
        .iter()
        .filter(|b| b.owner == LOCAL_PLAYER)
        .map(record)
        .chain(
            world
                .vision(LOCAL_PLAYER)
                .map_or(&[][..], |v| v.remembered())
                .iter()
                .copied(),
        )
        .collect();
    out.sort_unstable_by_key(|r| r.id);
    out
}

fn toggle(keys: Option<Res<ButtonInput<KeyCode>>>, mut fog: ResMut<Fog>) {
    if keys.is_some_and(|k| k.just_pressed(TOGGLE_KEY)) {
        fog.enabled = !fog.enabled;
        info!("fog of war {}", if fog.enabled { "on" } else { "off" });
    }
}

/// What the fog texture eases toward for one tile: (visible, explored).
fn target(sight: Sight) -> [f32; 2] {
    match sight {
        Sight::Unexplored => [0.0, 0.0],
        Sight::Explored => [0.0, 1.0],
        Sight::Visible => [1.0, 1.0],
    }
}

/// Moves `value` toward `goal` by the share `k` (0 to 1) of the way; snaps when close.
fn ease(value: f32, goal: f32, k: f32) -> f32 {
    let next = value + (goal - value) * k;
    if (goal - next).abs() < 0.01 {
        goal
    } else {
        next
    }
}

fn fog_image(width: u32, height: u32, data: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rg8Unorm,
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

/// A clear 1×1 fog texture until the map is known.
fn blank_texture(images: Option<ResMut<Assets<Image>>>) {
    if let Some(mut images) = images {
        let _ = images.insert(&FOG_TEXTURE, fog_image(1, 1, vec![255, 255]));
    }
}

/// Eases the drawn fog toward the local player's vision and uploads it.
fn update_texture(
    sim: Res<Sim>,
    fog: Res<Fog>,
    time: Res<Time<Real>>,
    mut texture: ResMut<FogTexture>,
    images: Option<ResMut<Assets<Image>>>,
) {
    let Some(mut images) = images else {
        return;
    };
    let world = sim.world();
    let map = world.map();
    let size = (map.width().unsigned_abs(), map.height().unsigned_abs());
    let fresh = texture.generation != Some(sim.generation()) || texture.size != size;
    let vision = world.vision(LOCAL_PLAYER);
    let goal = |i: usize| {
        if !fog.enabled {
            return [1.0, 1.0];
        }
        vision.map_or([0.0, 0.0], |v| target(v.tiles()[i]))
    };
    let mut changed = fresh;
    if fresh {
        texture.generation = Some(sim.generation());
        texture.size = size;
        texture.values = (0..(size.0 * size.1) as usize).map(goal).collect();
    } else {
        let k = (time.delta_secs() * EASE_RATE).min(1.0);
        for (i, value) in texture.values.iter_mut().enumerate() {
            let g = goal(i);
            let next = [ease(value[0], g[0], k), ease(value[1], g[1], k)];
            if next != *value {
                *value = next;
                changed = true;
            }
        }
    }
    if !changed {
        return;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "0 to 255"
    )]
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let data = texture
        .values
        .iter()
        .flat_map(|v| [byte(v[0]), byte(v[1])])
        .collect();
    let _ = images.insert(&FOG_TEXTURE, fog_image(size.0, size.1, data));
}

/// Hides enemy units the local player does not see (also from picking, which skips hidden
/// units). Runs after the frame's spawns, so a new unit never shows for a frame.
fn hide_units(
    sim: Res<Sim>,
    fog: Option<Res<Fog>>,
    mut units: Query<(&UnitView, &mut Visibility)>,
) {
    let world = sim.world();
    for (view, mut visibility) in &mut units {
        let seen = sees(fog.as_deref(), world, Target::Unit(view.id));
        visibility.set_if_neq(if seen {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

#[cfg(test)]
mod tests {
    use game_core::{FxVec, Map, PlayerId};

    use super::*;

    #[test]
    fn easing_reaches_its_goal() {
        let mut v = 0.0;
        for _ in 0..40 {
            v = ease(v, 1.0, 0.2);
        }
        assert_eq!(v, 1.0);
        assert_eq!(ease(0.5, 0.0, 1.0), 0.0);
        assert!(ease(0.0, 1.0, 0.1) > 0.0);
    }

    #[test]
    fn the_texture_targets_follow_the_sight() {
        assert_eq!(target(Sight::Unexplored), [0.0, 0.0]);
        assert_eq!(target(Sight::Explored), [0.0, 1.0]);
        assert_eq!(target(Sight::Visible), [1.0, 1.0]);
    }

    #[test]
    fn without_fog_everything_is_seen() {
        let rules = game_data::load_shipped_rules().expect("shipped data");
        let tank = rules.unit_kind("tank").expect("a tank");
        let mut world = World::new(rules, Map::new(40, 10), 1);
        world.spawn_unit(LOCAL_PLAYER, tank, FxVec::tile_center(2, 2));
        let enemy = world.spawn_unit(PlayerId(1), tank, FxVec::tile_center(35, 5));
        let on = Fog { enabled: true };
        let off = Fog { enabled: false };
        assert!(!sees(Some(&on), &world, Target::Unit(enemy)));
        assert!(sees(Some(&off), &world, Target::Unit(enemy)));
        assert!(sees(None, &world, Target::Unit(enemy)));
        assert!(sees_tile(Some(&on), &world, 3, 3));
        assert!(!sees_point(Some(&on), &world, Vec2::new(35.5, 5.5)));
        assert!(sees_point(Some(&off), &world, Vec2::new(35.5, 5.5)));
    }
}
