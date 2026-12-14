//! The map editor's side panel (egui): the map's name and size, the toolbox, the file, undo
//! and redo, New and the generator, the live checks, Play and Quit, and the status line.
//! Buttons queue an [`Action`].

use std::path::Path;

use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use game_client::hud::HudHover;
use game_client::models::TeamColour;
use game_core::Rules;

use super::actions::{Action, Actions};
use super::edit::{NEW_MAX_SIDE, NEW_MIN_SIDE};
use super::files::file_label;
use super::tools::brush::{Brush, MAX_RADIUS, ORE_RANGE};
use super::tools::place::Piece;
use super::tools::{TOOL_KEYS, TOOLS, Tool};
use super::{Editor, checks, generator};

/// Width of the side panel, in logical pixels.
const PANEL_WIDTH: f32 = 260.0;

/// The side panel.
pub(super) fn panel(
    mut contexts: EguiContexts,
    mut editor: ResMut<Editor>,
    mut actions: ResMut<Actions>,
    mut hover: ResMut<HudHover>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let mut root = egui::Ui::new(
        ctx.clone(),
        "editor".into(),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );
    egui::Panel::left("editor_panel")
        .resizable(false)
        .exact_size(PANEL_WIDTH)
        .show(&mut root, |ui| {
            // A long list of checks would run off the screen.
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| panel_contents(ui, &mut editor, &mut actions.0));
        });
    // Also while a drag that began on the panel (a slider) goes on over the map.
    hover.set_if_neq(HudHover(
        ctx.is_pointer_over_egui() || ctx.egui_is_using_pointer(),
    ));
    Ok(())
}

fn panel_contents(ui: &mut egui::Ui, ed: &mut Editor, actions: &mut Vec<Action>) {
    ui.heading("Map editor");
    let (w, h) = (ed.data().map.width(), ed.data().map.height());
    let dirty = if ed.doc.is_dirty() { "  (unsaved)" } else { "" };
    ui.label(format!("{}{dirty}", ed.source));
    ui.label(format!(
        "{w} × {h} tiles, {} starts",
        ed.data().starts.len()
    ));
    ui.separator();
    toolbox(ui, &mut ed.brush);
    if ed.brush.tool == Tool::Place {
        place_ui(ui, &mut ed.brush, &ed.rules, ed.doc.data().starts.len());
    }
    ui.separator();

    file_ui(ui, ed, actions);
    ui.separator();
    history_ui(ui, ed, actions);
    ui.separator();
    new_map_ui(ui, ed, actions);
    ui.separator();
    checks::checks_ui(ui, ed);
    ui.separator();
    play_ui(ui, ed, actions);
    status_ui(ui, ed);
}

/// The map's file: its name, saving and opening, and the maps there are.
fn file_ui(ui: &mut egui::Ui, ed: &mut Editor, actions: &mut Vec<Action>) {
    ui.label("File");
    ui.add(egui::TextEdit::singleline(&mut ed.file).desired_width(f32::INFINITY));
    ui.horizontal(|ui| {
        if ui.button("Save  (Ctrl+S)").clicked() {
            actions.push(Action::Save);
        }
        if ui.button("Open").clicked() {
            actions.push(Action::Open);
        }
    });
    if !ed.maps.is_empty() {
        egui::CollapsingHeader::new("Maps")
            .default_open(true)
            .show(ui, |ui| {
                for path in &ed.maps {
                    let label = file_label(path);
                    if ui
                        .selectable_label(Path::new(ed.file.trim()) == path, label)
                        .clicked()
                    {
                        ed.file = path.display().to_string();
                        actions.push(Action::Open);
                    }
                }
            });
    }
}

/// Undo and redo.
fn history_ui(ui: &mut egui::Ui, ed: &Editor, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.add_enabled_ui(ed.doc.undo_count() > 0, |ui| {
            if ui
                .button(format!("Undo ({})", ed.doc.undo_count()))
                .clicked()
            {
                actions.push(Action::Undo);
            }
        });
        ui.add_enabled_ui(ed.doc.redo_count() > 0, |ui| {
            if ui
                .button(format!("Redo ({})", ed.doc.redo_count()))
                .clicked()
            {
                actions.push(Action::Redo);
            }
        });
    });
}

/// A new map: empty at a size, or from the generator.
fn new_map_ui(ui: &mut egui::Ui, ed: &mut Editor, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        let side = NEW_MIN_SIDE..=NEW_MAX_SIDE;
        ui.add(egui::DragValue::new(&mut ed.new_size.0).range(side.clone()));
        ui.label("×");
        ui.add(egui::DragValue::new(&mut ed.new_size.1).range(side));
        if ui.button("New").clicked() {
            actions.push(Action::New(ed.new_size.0, ed.new_size.1));
        }
    });
    egui::CollapsingHeader::new("Generator")
        .default_open(true)
        .show(ui, |ui| {
            generator::generator_ui(ui, &mut ed.generator, actions);
        });
}

/// Playing the map, and leaving.
fn play_ui(ui: &mut egui::Ui, ed: &Editor, actions: &mut Vec<Action>) {
    let playing = ed.game.is_some();
    ui.add_enabled_ui(!playing, |ui| {
        let label = if playing {
            "Game running…"
        } else {
            "Play this map"
        };
        if ui.button(label).clicked() {
            actions.push(Action::Play);
        }
    });
    if ui.button("Quit").clicked() {
        actions.push(Action::Quit);
    }
}

/// What the last action came to.
fn status_ui(ui: &mut egui::Ui, ed: &Editor) {
    if !ed.status.text.is_empty() {
        ui.separator();
        let color = if ed.status.error {
            egui::Color32::from_rgb(230, 90, 70)
        } else {
            ui.visuals().text_color()
        };
        ui.colored_label(color, &ed.status.text);
    }
}

/// The toolbox: a button per tool (number keys 1 to 9 and 0), the brush size and the ore
/// amount.
fn toolbox(ui: &mut egui::Ui, brush: &mut Brush) {
    ui.strong("Toolbox");
    egui::Grid::new("toolbox")
        .num_columns(2)
        .spacing([4.0, 4.0])
        .show(ui, |ui| {
            for (i, (tool, key)) in TOOLS.into_iter().zip(TOOL_KEYS).enumerate() {
                let [r, g, b] = tool.swatch();
                let text = egui::RichText::new(format!("{}  {}", (i + 1) % 10, tool.label()));
                let swatch = egui::RichText::new("■").color(egui::Color32::from_rgb(r, g, b));
                ui.horizontal(|ui| {
                    ui.label(swatch);
                    if ui
                        .selectable_label(brush.tool == tool, text)
                        .on_hover_text(format!("{key:?}"))
                        .clicked()
                    {
                        brush.tool = tool;
                    }
                });
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
        });
    ui.horizontal(|ui| {
        ui.label("Brush");
        ui.add(
            egui::Slider::new(&mut brush.radius, 0..=MAX_RADIUS).custom_formatter(|r, _| {
                let side = 2.0 * r + 1.0;
                format!("{side:.0}")
            }),
        )
        .on_hover_text("Tiles across  ([ and ])");
    });
    ui.add_enabled_ui(brush.tool == Tool::Ore, |ui| {
        ui.horizontal(|ui| {
            ui.label("Ore");
            ui.add(egui::Slider::new(&mut brush.ore, ORE_RANGE).step_by(50.0))
                .on_hover_text("Ore per tile; 300 shows as one crystal cluster");
        });
    });
    ui.weak(format!(
        "{} · middle drag moves the view",
        brush.tool.hint()
    ));
}

/// The Place tool's choices: the player it places for and the building or unit type.
fn place_ui(ui: &mut egui::Ui, brush: &mut Brush, rules: &Rules, starts: usize) {
    ui.horizontal_wrapped(|ui| {
        ui.label("For");
        if starts == 0 {
            ui.weak("no starts yet");
        }
        for player in 0..u8::try_from(starts).unwrap_or(u8::MAX) {
            let [r, g, b, _] = TeamColour::ALL[usize::from(player) % TeamColour::ALL.len()]
                .colour()
                .to_srgba()
                .to_u8_array();
            let text = egui::RichText::new(format!("Player {}", player + 1))
                .color(egui::Color32::from_rgb(r, g, b));
            if ui.selectable_label(brush.owner == player, text).clicked() {
                brush.owner = player;
            }
        }
    });
    let current = brush.piece.name(rules).unwrap_or("?").to_owned();
    egui::ComboBox::from_id_salt("place_piece")
        .selected_text(current)
        .width(PANEL_WIDTH - 24.0)
        .show_ui(ui, |ui| {
            ui.weak("Buildings");
            for (i, b) in rules.buildings.iter().enumerate() {
                ui.selectable_value(&mut brush.piece, Piece::Building(i), &b.name);
            }
            ui.separator();
            ui.weak("Units");
            for (i, u) in rules.units.iter().enumerate() {
                ui.selectable_value(&mut brush.piece, Piece::Unit(i), &u.name);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Status;
    use crate::editor::tests::editor;

    /// Lays out the panel once, headless, and returns the actions it asked for.
    fn lay_out(ed: &mut Editor) -> Vec<Action> {
        let ctx = egui::Context::default();
        let mut actions = Vec::new();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            panel_contents(ui, ed, &mut actions);
        });
        actions
    }

    #[test]
    fn the_panel_lays_out_for_every_tool_without_asking_anything() {
        let mut ed = editor();
        for tool in TOOLS {
            ed.brush.tool = tool;
            assert_eq!(lay_out(&mut ed), [], "{tool:?}");
        }
        ed.status = Status::error("shown in red");
        assert_eq!(lay_out(&mut ed), []);
        assert_eq!(
            ed.brush.tool,
            Tool::Place,
            "the panel leaves the brush alone"
        );
    }
}
