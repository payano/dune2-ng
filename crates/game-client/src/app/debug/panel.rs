//! Debug and tweak panel (M4-01), the first egui window and the base the editor builds on.
//!
//! F1 shows and hides it (`--debug-panel` starts it open). It switches what the debug keys
//! switch (fog F2, rendering F5–F10, see [`diag`](crate::app::debug::diag)), plus the settings that only `--bench`
//! reached so far, and shows the simulation's tick, speed, seed and checksum.
//!
//! egui takes the mouse and keyboard while it wants them (pointer over a window, a text field
//! focused): bevy_egui's input absorbing clears Bevy's button state and input messages for
//! that frame, so a click on the panel never also selects, orders or pans in the game.

use bevy::prelude::*;
use bevy_egui::{
    EguiContexts, EguiGlobalSettings, EguiPlugin, EguiPrimaryContextPass, PrimaryEguiContext, egui,
};

use crate::app::debug::diag::Toggles;
use crate::camera::scale::{RenderScale, ScreenCamera};
use crate::fog::Fog;
use crate::input::speed::GameSpeed;
use crate::sim::Sim;
use crate::terrain::{ForceLevel, LEVELS};

/// Shows and hides the panel.
const TOGGLE_KEY: KeyCode = KeyCode::F1;

/// egui and the debug panel. Every mode that shows the game adds it, so the editor can rely
/// on egui being there.
pub struct DebugPanelPlugin {
    /// The panel starts open (`--debug-panel`).
    pub open: bool,
}

impl Plugin for DebugPanelPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(EguiPlugin::default())
            .insert_resource(DebugPanel { open: self.open })
            .add_systems(Startup, absorb_input)
            .add_observer(egui_on_screen)
            .add_systems(Update, toggle)
            .add_systems(EguiPrimaryContextPass, show);
    }
}

/// Whether the panel is showing.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DebugPanel {
    pub open: bool,
}

fn absorb_input(mut settings: ResMut<EguiGlobalSettings>) {
    settings.enable_absorb_bevy_input_system = true;
    // On the screen camera ([`egui_on_screen`]), not the first camera: that is the map
    // camera, which draws into the scene image at the render scale.
    settings.auto_create_primary_context = false;
}

/// egui draws with the screen camera, at the screen's full resolution.
fn egui_on_screen(add: On<Add<ScreenCamera>>, mut commands: Commands) {
    commands.entity(add.entity).insert(PrimaryEguiContext);
}

fn toggle(keys: Res<ButtonInput<KeyCode>>, mut panel: ResMut<DebugPanel>) {
    if keys.just_pressed(TOGGLE_KEY) {
        panel.open = !panel.open;
    }
}

/// The terrain detail choices: chosen by distance, or one level forced.
fn level_choices() -> impl Iterator<Item = (Option<usize>, String)> {
    std::iter::once((None, "auto".to_owned())).chain((0..LEVELS).map(|l| (Some(l), l.to_string())))
}

/// The rendering settings as (label, field) pairs, in the order the panel lists them.
fn toggle_rows(toggles: &mut Toggles) -> [(&'static str, &mut bool); 8] {
    [
        ("Sun shadows (F5)", &mut toggles.shadows),
        ("Soft shadow edges (F9)", &mut toggles.soft_shadows),
        ("Large shadow map", &mut toggles.large_shadow_map),
        ("Fitted shadow cascades", &mut toggles.fitted_cascades),
        ("Ore crystals (F6)", &mut toggles.ore),
        ("Anti-aliasing (F7)", &mut toggles.smaa),
        ("Terrain shader detail (F10)", &mut toggles.terrain_detail),
        ("Depth prepass", &mut toggles.depth_prepass),
    ]
}

#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: one parameter per resource it reads"
)]
fn show(
    mut contexts: EguiContexts,
    mut panel: ResMut<DebugPanel>,
    mut toggles: Option<ResMut<Toggles>>,
    mut fog: Option<ResMut<Fog>>,
    force: Option<Res<ForceLevel>>,
    sim: Option<Res<Sim>>,
    speed: Option<Res<GameSpeed>>,
    mut commands: Commands,
) -> Result {
    if !panel.open {
        return Ok(());
    }
    let mut open = true;
    egui::Window::new("Debug  (F1)")
        .open(&mut open)
        .default_pos([12.0, 150.0])
        .resizable(false)
        .show(contexts.ctx_mut()?, |ui| {
            if let Some(sim) = &sim {
                let world = sim.world();
                egui::Grid::new("sim").num_columns(2).show(ui, |ui| {
                    ui.label("Tick");
                    ui.label(world.tick().to_string());
                    ui.end_row();
                    ui.label("Speed");
                    ui.label(
                        speed
                            .as_ref()
                            .map_or_else(|| "1×".to_owned(), |s| s.label()),
                    );
                    ui.end_row();
                    ui.label("Seed");
                    ui.label(sim.seed().to_string());
                    ui.end_row();
                    ui.label("Checksum");
                    ui.monospace(format!("{:016x}", world.checksum()));
                    ui.end_row();
                });
                ui.separator();
            }
            if let Some(fog) = &mut fog {
                // Through a copy, so the resource only reads as changed when it did change.
                let mut enabled = fog.enabled;
                if ui.checkbox(&mut enabled, "Fog of war (F2)").changed() {
                    fog.enabled = enabled;
                }
            }
            if let Some(toggles) = &mut toggles {
                let mut edited = **toggles;
                for (label, value) in toggle_rows(&mut edited) {
                    ui.checkbox(value, label);
                }
                if edited != **toggles {
                    **toggles = edited;
                }
                ui.horizontal(|ui| {
                    ui.label("Render scale (F12)");
                    for scale in RenderScale::CHOICES {
                        if ui
                            .radio(toggles.render_scale == scale, scale.label())
                            .clicked()
                            && toggles.render_scale != scale
                        {
                            toggles.render_scale = scale;
                        }
                    }
                });
                let current = force.as_ref().map(|f| f.0);
                ui.horizontal(|ui| {
                    ui.label("Terrain detail (F8)");
                    for (level, label) in level_choices() {
                        if ui.radio(current == level, label).clicked() && current != level {
                            match level {
                                Some(level) => commands.insert_resource(ForceLevel(level)),
                                None => commands.remove_resource::<ForceLevel>(),
                            }
                        }
                    }
                });
            }
        });
    if !open {
        panel.open = false;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rendering_toggle_has_a_row() {
        // Each row flips a different field: turning all on from all off sets every field.
        let mut toggles = Toggles {
            shadows: false,
            ore: false,
            smaa: false,
            soft_shadows: false,
            terrain_detail: false,
            large_shadow_map: false,
            fitted_cascades: false,
            depth_prepass: false,
            render_scale: RenderScale::Auto,
        };
        for (_, value) in toggle_rows(&mut toggles) {
            assert!(!*value);
            *value = true;
        }
        assert_eq!(
            toggles,
            Toggles {
                shadows: true,
                ore: true,
                smaa: true,
                soft_shadows: true,
                terrain_detail: true,
                large_shadow_map: true,
                fitted_cascades: true,
                depth_prepass: true,
                render_scale: RenderScale::Auto,
            }
        );
    }

    #[test]
    fn terrain_detail_offers_auto_and_every_level() {
        let levels: Vec<_> = level_choices().map(|(level, _)| level).collect();
        assert_eq!(levels, [None, Some(0), Some(1), Some(2)]);
    }

    #[test]
    fn f1_opens_and_closes_the_panel() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(DebugPanel { open: false })
            .add_systems(Update, toggle);
        for expected in [true, false] {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.release(TOGGLE_KEY);
            keys.clear();
            keys.press(TOGGLE_KEY);
            app.update();
            assert_eq!(app.world().resource::<DebugPanel>().open, expected);
        }
    }
}
