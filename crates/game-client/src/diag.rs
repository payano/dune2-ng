//! Debug keys that switch costly rendering features off while the game runs, so their cost
//! shows in the performance overlay (F3) on the machine at hand:
//!
//! - F5: sun shadows
//! - F6: ore crystals
//! - F7: anti-aliasing (SMAA)
//! - F8: terrain detail: chosen by distance, then forced to level 0, 1, 2
//! - F9: soft shadow edges (Bevy's Gaussian filter) or the cheapest hardware 2×2 filter
//! - F10: the terrain shader's fine detail (bump, dune ripples, ramp ruts)
//!
//! Everything starts on; these keys only exist to measure. `--bench` (see `bench.rs`) goes
//! through the same settings on its own.

use bevy::anti_alias::smaa::Smaa;
use bevy::light::ShadowFilteringMethod;
use bevy::prelude::*;

use crate::terrain::{self, ForceLevel, LEVELS, OreCrystals, TerrainMaterial};

pub struct DiagPlugin;

impl Plugin for DiagPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Toggles>().add_systems(
            Update,
            (
                keys,
                apply.run_if(resource_changed::<Toggles>),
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
}

impl Default for Toggles {
    fn default() -> Toggles {
        Toggles {
            shadows: true,
            ore: true,
            smaa: true,
            soft_shadows: true,
            terrain_detail: true,
        }
    }
}

/// The overlay line describing the toggles and the terrain level setting.
pub fn describe(toggles: &Toggles, level: Option<usize>) -> String {
    let on = |b: bool| if b { "on" } else { "OFF" };
    let level = level.map_or("auto".to_owned(), |l| l.to_string());
    format!(
        "F5 shadows {}   F6 ore {}   F7 SMAA {}   F8 terrain level {level}\n\
         F9 soft shadows {}   F10 terrain detail {}",
        on(toggles.shadows),
        on(toggles.ore),
        on(toggles.smaa),
        on(toggles.soft_shadows),
        on(toggles.terrain_detail)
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

/// F5–F8 change the settings; [`apply`] carries them out.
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
    cameras: Query<(Entity, Has<Smaa>), With<Camera3d>>,
    mut materials: ResMut<Assets<TerrainMaterial>>,
) {
    terrain::set_fine_detail(&mut materials, toggles.terrain_detail);
    for mut light in &mut lights {
        light.shadow_maps_enabled = toggles.shadows;
    }
    for mut visibility in &mut ore {
        *visibility = ore_visibility(toggles.ore);
    }
    for (camera, has_smaa) in &cameras {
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
             F9 soft shadows on   F10 terrain detail on"
        );
    }
}
