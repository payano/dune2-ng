//! Debug keys that switch costly rendering features off while the game runs, so their cost
//! shows in the performance overlay (F3) on the machine at hand:
//!
//! - F5: sun shadows
//! - F6: ore crystals
//! - F7: anti-aliasing (SMAA)
//! - F8: terrain detail: chosen by distance, then forced to level 0, 1, 2
//! - F9: soft shadow edges (Bevy's Gaussian filter) or the cheapest hardware 2×2 filter
//! - F10: the terrain shader's fine detail (bump, dune ripples, ramp ruts)
//! - F12: render scale: auto (full resolution up to 1920×1200 pixels), 100 %, 85 %, 70 %
//!
//! `--bench` also measures settings without a key: shadow map size, the earlier fixed shadow
//! cascades and a depth prepass.
//!
//! Everything starts on, the render scale on auto; these keys only exist to measure. `--bench` (see [`bench`](crate::app::debug::bench)) goes
//! through the same settings on its own.

use bevy::anti_alias::smaa::Smaa;
use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::light::{DirectionalLightShadowMap, ShadowFilteringMethod};
use bevy::prelude::*;

use crate::camera::scale::{CurrentScale, RenderScale};
use crate::terrain::{self, ForceLevel, LEVELS, OreCrystals, TerrainMaterial};

pub struct DiagPlugin;

impl Plugin for DiagPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Toggles>().add_systems(
            Update,
            (
                keys,
                (apply, apply_scale).run_if(resource_changed::<Toggles>),
                hide_new_ore,
            )
                .chain(),
        );
    }
}

/// Which features are on.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct Toggles {
    pub shadows: bool,
    pub ore: bool,
    pub smaa: bool,
    /// Gaussian shadow filtering; off is hardware 2×2.
    pub soft_shadows: bool,
    /// The terrain shader's fine detail.
    pub terrain_detail: bool,
    /// Sun shadow map size 2048; off is 1024.
    pub large_shadow_map: bool,
    /// Two shadow cascades whose range follows the camera's distance (see
    /// [`crate::app::sun_cascades`]); off is the old four fixed cascades out to 250 tiles.
    pub fitted_cascades: bool,
    /// A depth-only pass before the main pass, so each pixel is shaded once.
    pub depth_prepass: bool,
    /// How many pixels the 3D scene is drawn with, compared with the screen.
    pub render_scale: RenderScale,
}

/// Shadow map side for [`Toggles::large_shadow_map`] on and off.
const SHADOW_MAP_SIZE: [usize; 2] = [1024, 2048];

impl Toggles {
    /// The game's normal settings.
    pub const DEFAULT: Toggles = Toggles {
        shadows: true,
        ore: true,
        smaa: true,
        soft_shadows: true,
        terrain_detail: true,
        large_shadow_map: false,
        fitted_cascades: true,
        depth_prepass: false,
        render_scale: RenderScale::Auto,
    };
}

impl Default for Toggles {
    fn default() -> Toggles {
        Toggles::DEFAULT
    }
}

/// The overlay line describing the toggles and the terrain level setting.
pub fn describe(toggles: &Toggles, level: Option<usize>) -> String {
    let on = |b: bool| if b { "on" } else { "OFF" };
    let level = level.map_or("auto".to_owned(), |l| l.to_string());
    format!(
        "F5 shadows {}   F6 ore {}   F7 SMAA {}   F8 terrain level {level}\n\
         F9 soft shadows {}   F10 terrain detail {}   F12 render scale {}",
        on(toggles.shadows),
        on(toggles.ore),
        on(toggles.smaa),
        on(toggles.soft_shadows),
        on(toggles.terrain_detail),
        toggles.render_scale.label()
    )
}

/// The next terrain level setting for F8: auto, 0, 1, …, then auto again.
fn next_level(level: Option<usize>) -> Option<usize> {
    match level {
        None => Some(0),
        Some(l) if l + 1 < LEVELS => Some(l + 1),
        Some(_) => None,
    }
}

/// F5–F12 change the settings; [`apply`] carries them out.
fn keys(
    keys: Res<ButtonInput<KeyCode>>,
    mut toggles: ResMut<Toggles>,
    force: Option<Res<ForceLevel>>,
    mut commands: Commands,
) {
    if keys.just_pressed(KeyCode::F5) {
        toggles.shadows = !toggles.shadows;
    }
    if keys.just_pressed(KeyCode::F6) {
        toggles.ore = !toggles.ore;
    }
    if keys.just_pressed(KeyCode::F7) {
        toggles.smaa = !toggles.smaa;
    }
    if keys.just_pressed(KeyCode::F9) {
        toggles.soft_shadows = !toggles.soft_shadows;
    }
    if keys.just_pressed(KeyCode::F10) {
        toggles.terrain_detail = !toggles.terrain_detail;
    }
    if keys.just_pressed(KeyCode::F12) {
        toggles.render_scale = toggles.render_scale.next();
    }
    if keys.just_pressed(KeyCode::F8) {
        match next_level(force.map(|f| f.0)) {
            Some(level) => commands.insert_resource(ForceLevel(level)),
            None => commands.remove_resource::<ForceLevel>(),
        }
    }
}

/// Switches the features to match [`Toggles`] (from the keys, or from the benchmark).
fn apply(
    toggles: Res<Toggles>,
    mut commands: Commands,
    mut lights: Query<&mut DirectionalLight>,
    mut ore: Query<&mut Visibility, With<OreCrystals>>,
    cameras: Query<(Entity, Has<Smaa>, Has<DepthPrepass>), With<Camera3d>>,
    mut materials: ResMut<Assets<TerrainMaterial>>,
    mut shadow_map: ResMut<DirectionalLightShadowMap>,
) {
    terrain::set_fine_detail(&mut materials, toggles.terrain_detail);
    let size = SHADOW_MAP_SIZE[usize::from(toggles.large_shadow_map)];
    if shadow_map.size != size {
        shadow_map.size = size;
    }
    for mut light in &mut lights {
        light.shadow_maps_enabled = toggles.shadows;
    }
    for mut visibility in &mut ore {
        *visibility = ore_visibility(toggles.ore);
    }
    for (camera, has_smaa, has_prepass) in &cameras {
        if toggles.depth_prepass && !has_prepass {
            commands.entity(camera).insert(DepthPrepass);
        } else if !toggles.depth_prepass && has_prepass {
            commands.entity(camera).remove::<DepthPrepass>();
        }
        commands.entity(camera).insert(if toggles.soft_shadows {
            ShadowFilteringMethod::Gaussian
        } else {
            ShadowFilteringMethod::Hardware2x2
        });
        if toggles.smaa && !has_smaa {
            commands.entity(camera).insert(Smaa::default());
        } else if !toggles.smaa && has_smaa {
            commands.entity(camera).remove::<Smaa>();
        }
    }
}

/// Hands the render scale to the scene ([`CurrentScale`]; absent in apps without a map).
fn apply_scale(toggles: Res<Toggles>, scale: Option<ResMut<CurrentScale>>) {
    if let Some(mut scale) = scale {
        scale.set_if_neq(CurrentScale(toggles.render_scale));
    }
}

/// Crystal meshes are respawned when ore changes; keep new ones hidden while F6 hides ore.
fn hide_new_ore(toggles: Res<Toggles>, mut ore: Query<&mut Visibility, Added<OreCrystals>>) {
    for mut visibility in &mut ore {
        *visibility = ore_visibility(toggles.ore);
    }
}

fn ore_visibility(shown: bool) -> Visibility {
    if shown {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f8_cycles_through_auto_and_every_level() {
        let mut level = None;
        let mut seen = vec![level];
        for _ in 0..LEVELS + 1 {
            level = next_level(level);
            seen.push(level);
        }
        assert_eq!(seen, [None, Some(0), Some(1), Some(2), None]);
    }

    #[test]
    fn description() {
        let toggles = Toggles {
            ore: false,
            ..Toggles::default()
        };
        assert_eq!(
            describe(&toggles, Some(1)),
            "F5 shadows on   F6 ore OFF   F7 SMAA on   F8 terrain level 1\n\
             F9 soft shadows on   F10 terrain detail on   F12 render scale auto"
        );
    }
}
