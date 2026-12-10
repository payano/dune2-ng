//! The model side of the designer's Units tab (X-19): the turntable preview (`preview.rs`), its options,
//! and a form for the selected unit's recipe in `models.ron`: ring, parts, every shape's
//! form, place, turn, size, paint and copies, the extras, and the palette all models share.
//! Numbers are dragged (and rounded to thousandths, so the file stays readable).

//!
//! By concern: one shape's form ([`shape`]) and the small fields both are made of
//! ([`fields`]).

mod fields;
mod shape;

use bevy::color::ColorToPacked;
use game_client::models::TeamColour;
use game_client::models::recipe::{Colour, Form, Recipe, Shape};

use bevy_egui::egui;

use super::Status;
use super::doc::DataDoc;
use super::preview::Preview;
use fields::{drag, round, xyz};
use shape::{form_name, shape_form};

/// The preview image's size on screen, in points.
const IMAGE: f32 = 400.0;

/// The preview and the model form for the unit type `unit`.
pub fn model_panel(
    ui: &mut egui::Ui,
    doc: &mut DataDoc,
    unit: &str,
    preview: &mut Preview,
    status: &mut Status,
) {
    ui.heading("Model");
    if let Some(texture) = preview.texture {
        ui.add(egui::Image::from_texture(egui::load::SizedTexture::new(
            texture,
            egui::vec2(IMAGE, IMAGE),
        )));
    }
    ui.horizontal(|ui| {
        for team in TeamColour::ALL {
            let [r, g, b, _] = team.colour().to_srgba().to_u8_array();
            let text = egui::RichText::new(format!("{team:?}")).color(egui::Color32::from_rgb(
                r.saturating_add(40),
                g.saturating_add(40),
                b.saturating_add(40),
            ));
            if ui.selectable_label(preview.team == team, text).clicked() {
                preview.team = team;
            }
        }
        ui.separator();
        ui.checkbox(&mut preview.turning, "turn");
        if !preview.turning {
            let mut degrees = preview.yaw.to_degrees().round();
            if ui
                .add(
                    egui::DragValue::new(&mut degrees)
                        .range(-360.0..=360.0)
                        .suffix("°"),
                )
                .changed()
            {
                preview.yaw = degrees.to_radians();
            }
        }
    });
    ui.separator();

    let Some(index) = doc.model_of(unit) else {
        no_model(ui, doc, unit, status);
        return;
    };
    let palette: Vec<String> = doc.models.colours.keys().cloned().collect();
    let pieces: Vec<String> = doc.models.pieces.keys().cloned().collect();
    let recipe = &mut doc.models.models[index];
    recipe_form(ui, recipe, &palette, &pieces, preview);
    ui.add_space(8.0);
    egui::CollapsingHeader::new("Palette (shared by every model)")
        .id_salt("palette")
        .show(ui, |ui| palette_form(ui, &mut doc.models.colours));
}

/// The unit has no model of its own: it is drawn with the first. Offers a copy of one.
fn no_model(ui: &mut egui::Ui, doc: &mut DataDoc, unit: &str, status: &mut Status) {
    let first = doc.models.models.first().map(|m| m.name.clone());
    ui.label(format!(
        "`{unit}` has no model of its own: it is drawn with `{}`.",
        first.as_deref().unwrap_or("?")
    ));
    let id = egui::Id::new("model to copy");
    let mut from: usize = ui.data_mut(|d| d.get_temp(id)).unwrap_or(0);
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("copy model from")
            .selected_text(doc.models.models.get(from).map_or("", |m| m.name.as_str()))
            .show_ui(ui, |ui| {
                for (i, model) in doc.models.models.iter().enumerate() {
                    ui.selectable_value(&mut from, i, &model.name);
                }
            });
        if ui.button("Give it a copy of this model").clicked() {
            doc.copy_model(unit, from);
            *status = None;
        }
    });
    ui.data_mut(|d| d.insert_temp(id, from));
}

fn recipe_form(
    ui: &mut egui::Ui,
    recipe: &mut Recipe,
    palette: &[String],
    pieces: &[String],
    preview: &mut Preview,
) {
    egui::Grid::new("model").num_columns(2).show(ui, |ui| {
        ui.label("ring")
            .on_hover_text("radius of the selection ring under the unit, in tiles");
        drag(ui, &mut recipe.ring, 0.05..=2.0, 0.005);
        ui.end_row();
    });
    for (p, part) in recipe.parts.iter_mut().enumerate() {
        let title = format!("{:?}: {} shapes", part.name, part.shapes.len());
        egui::CollapsingHeader::new(title)
            .id_salt(("part", p))
            .default_open(p == 0)
            .show(ui, |ui| {
                if p > 0 {
                    egui::Grid::new(("part at", p))
                        .num_columns(2)
                        .show(ui, |ui| {
                            ui.label("at").on_hover_text(
                                "where the part's origin (a turret's pivot) sits in the model",
                            );
                            xyz(ui, &mut part.at, -1.0..=1.0, 0.005);
                            ui.end_row();
                        });
                }
                if !part.mounts.is_empty() {
                    egui::Grid::new(("mounts", p))
                        .num_columns(2)
                        .show(ui, |ui| {
                            for (name, at) in &mut part.mounts {
                                ui.label(format!("mount {name}")).on_hover_text(
                                    "a point in the part's frame where extras attach",
                                );
                                xyz(ui, at, -1.0..=1.0, 0.005);
                                ui.end_row();
                            }
                        });
                }
                shapes_form(ui, &mut part.shapes, palette, pieces, ("part", p));
            });
    }
    for (e, extra) in recipe.extras.iter_mut().enumerate() {
        let mut shown = preview.extras.contains(&extra.name);
        ui.horizontal(|ui| {
            if ui
                .checkbox(&mut shown, format!("show extra `{}`", extra.name))
                .on_hover_text("extras are shapes added later by upgrades and levels")
                .changed()
            {
                if shown {
                    preview.extras.push(extra.name.clone());
                } else {
                    preview.extras.retain(|n| *n != extra.name);
                }
            }
        });
        let title = format!("extra {} on {}", extra.name, extra.mount);
        egui::CollapsingHeader::new(title)
            .id_salt(("extra", e))
            .show(ui, |ui| {
                shapes_form(ui, &mut extra.shapes, palette, pieces, ("extra", e));
            });
    }
}

/// A list of shapes, each in a section of its own, with add, duplicate and remove.
fn shapes_form(
    ui: &mut egui::Ui,
    shapes: &mut Vec<Shape>,
    palette: &[String],
    pieces: &[String],
    salt: (&str, usize),
) {
    let mut remove = None;
    let mut duplicate = None;
    for (i, shape) in shapes.iter_mut().enumerate() {
        let title = format!(
            "{i}: {} {}",
            form_name(&shape.form),
            shape.paint.as_deref().unwrap_or("")
        );
        egui::CollapsingHeader::new(title)
            .id_salt((salt, i))
            .show(ui, |ui| {
                shape_form(ui, shape, palette, pieces, (salt, i));
                ui.horizontal(|ui| {
                    if ui.button("Duplicate").clicked() {
                        duplicate = Some(i);
                    }
                    if ui.button("Remove").clicked() {
                        remove = Some(i);
                    }
                });
            });
    }
    if let Some(i) = duplicate {
        let copy = shapes[i].clone();
        shapes.insert(i + 1, copy);
    }
    if let Some(i) = remove {
        shapes.remove(i);
    }
    if ui.small_button("Add a shape").clicked() {
        shapes.push(Shape {
            form: Form::Box {
                size: [0.2; 3],
                bevel: 0.0,
            },
            at: [0.0, 0.1, 0.0],
            rot: [0.0; 3],
            scale: [1.0; 3],
            paint: palette.first().cloned(),
            shading: None,
            mirror: false,
            copies: Vec::new(),
        });
    }
}

/// The palette: fixed colours as colour pickers, team shades as numbers.
fn palette_form(ui: &mut egui::Ui, colours: &mut std::collections::BTreeMap<String, Colour>) {
    egui::Grid::new("palette").num_columns(2).show(ui, |ui| {
        for (name, colour) in colours.iter_mut() {
            ui.label(name);
            match colour {
                Colour::Rgb(r, g, b) => {
                    let mut rgb = [*r, *g, *b];
                    if ui.color_edit_button_rgb(&mut rgb).changed() {
                        [*r, *g, *b] = rgb.map(round);
                    }
                }
                Colour::Team(shade) => {
                    ui.horizontal(|ui| {
                        ui.label("team ×");
                        drag(ui, shade, 0.0..=1.5, 0.005);
                    });
                }
            }
            ui.end_row();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::designer::doc::Table;
    use crate::designer::tests::preview;

    #[test]
    fn a_unit_without_a_model_is_offered_a_copy_and_nothing_changes_until_asked() {
        let dir = game_data::find_data_dir().expect("shipped data");
        let mut doc = DataDoc::load(&dir).expect("loads");
        let i = doc.add(Table::Units, None);
        let unit = doc.units.units[i].name.clone();
        let model = doc.model_of(&unit).expect("a copy came with it");
        doc.models.models.remove(model);
        let before = doc.models.clone();
        let mut status = Some(("kept".to_owned(), true));
        let mut preview = preview();
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            model_panel(ui, &mut doc, &unit, &mut preview, &mut status);
        });
        assert_eq!(doc.models, before);
        assert!(status.is_some());
        // What its button does.
        assert_eq!(doc.copy_model(&unit, 0), Some(doc.models.models.len() - 1));
        assert_eq!(doc.copy_model(&unit, 0), None, "once");
    }
}
