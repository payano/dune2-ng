//! The model side of the designer's Units tab (X-19): the turntable preview (`preview.rs`), its options,
//! and a form for the selected unit's recipe in `models.ron`: ring, parts, every shape's
//! form, place, turn, size, paint and copies, the extras, and the palette all models share.
//! Numbers are dragged (and rounded to thousandths, so the file stays readable).

use bevy::color::ColorToPacked;
use game_client::models::TeamColour;
use game_client::models::recipe::{Colour, Form, Recipe, ShadingName, Shape};

use bevy_egui::egui;

use super::doc::DataDoc;
use super::preview::Preview;
use super::{BAD, Status};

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

fn form_name(form: &Form) -> &'static str {
    match form {
        Form::Box { .. } => "box",
        Form::Wedge { .. } => "wedge",
        Form::Prism { .. } => "prism",
        Form::Cylinder { .. } => "cylinder",
        Form::Piece(_) => "piece",
    }
}

/// One shape's fields.
fn shape_form(
    ui: &mut egui::Ui,
    shape: &mut Shape,
    palette: &[String],
    pieces: &[String],
    salt: ((&str, usize), usize),
) {
    egui::Grid::new(("shape", salt))
        .num_columns(2)
        .spacing([10.0, 4.0])
        .show(ui, |ui| {
            ui.label("form");
            let mut kind = form_name(&shape.form);
            egui::ComboBox::from_id_salt(("form", salt))
                .selected_text(kind)
                .show_ui(ui, |ui| {
                    for k in ["box", "wedge", "prism", "cylinder", "piece"] {
                        if k != "piece" || !pieces.is_empty() {
                            ui.selectable_value(&mut kind, k, k);
                        }
                    }
                });
            if kind != form_name(&shape.form) {
                shape.form = switch_form(&shape.form, kind, pieces);
                if matches!(shape.form, Form::Piece(_)) {
                    shape.paint = None;
                    shape.shading = None;
                } else if shape.paint.is_none() {
                    shape.paint = palette.first().cloned();
                }
            }
            ui.end_row();
            match &mut shape.form {
                Form::Box { size, bevel } => {
                    row(ui, "size", "full extent, x y z", |ui| {
                        xyz(ui, size, 0.0..=2.0, 0.002);
                    });
                    row(ui, "bevel", "edges chamfered by this much", |ui| {
                        drag(ui, bevel, 0.0..=0.2, 0.001);
                    });
                }
                Form::Wedge { size, low } => {
                    row(ui, "size", "full extent, x y z", |ui| {
                        xyz(ui, size, 0.0..=2.0, 0.002);
                    });
                    row(ui, "low", "height of the top at +Z (full at -Z)", |ui| {
                        drag(ui, low, 0.0..=2.0, 0.002);
                    });
                }
                Form::Prism {
                    sides,
                    bottom,
                    top,
                    height,
                } => {
                    row(ui, "sides", "", |ui| {
                        ui.add(egui::DragValue::new(sides).range(3..=32));
                    });
                    row(ui, "bottom", "radius at the bottom", |ui| {
                        drag(ui, bottom, 0.0..=1.0, 0.002);
                    });
                    row(ui, "top", "radius at the top", |ui| {
                        drag(ui, top, 0.0..=1.0, 0.002);
                    });
                    row(ui, "height", "along +Y from `at`", |ui| {
                        drag(ui, height, 0.0..=2.0, 0.002);
                    });
                }
                Form::Cylinder {
                    segments,
                    radius,
                    height,
                } => {
                    row(ui, "segments", "", |ui| {
                        ui.add(egui::DragValue::new(segments).range(3..=48));
                    });
                    row(ui, "radius", "", |ui| drag(ui, radius, 0.0..=1.0, 0.002));
                    row(ui, "height", "along +Y from `at`", |ui| {
                        drag(ui, height, 0.0..=2.0, 0.002);
                    });
                }
                Form::Piece(name) => {
                    row(ui, "piece", "a group of shapes from `pieces`", |ui| {
                        choice(ui, ("piece", salt), name, pieces);
                    });
                }
            }
            row(ui, "at", "position in the part's frame", |ui| {
                xyz(ui, &mut shape.at, -1.5..=1.5, 0.002);
            });
            row(
                ui,
                "rot",
                "degrees about X, then Y, then Z; (-90, 0, 0) points +Y forward",
                |ui| {
                    xyz(ui, &mut shape.rot, -180.0..=180.0, 0.5);
                },
            );
            row(ui, "scale", "", |ui| {
                xyz(ui, &mut shape.scale, 0.0..=4.0, 0.005);
            });
            if let Some(paint) = &mut shape.paint {
                row(ui, "paint", "a colour of the palette", |ui| {
                    choice(ui, ("paint", salt), paint, palette);
                });
            }
            if !matches!(shape.form, Form::Piece(_)) {
                row(
                    ui,
                    "shading",
                    "soft smooths normals over shallow edges",
                    |ui| {
                        let text = match shape.shading {
                            None => "default",
                            Some(ShadingName::Flat) => "flat",
                            Some(ShadingName::Soft) => "soft",
                        };
                        egui::ComboBox::from_id_salt(("shading", salt))
                            .selected_text(text)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut shape.shading, None, "default");
                                ui.selectable_value(
                                    &mut shape.shading,
                                    Some(ShadingName::Flat),
                                    "flat",
                                );
                                ui.selectable_value(
                                    &mut shape.shading,
                                    Some(ShadingName::Soft),
                                    "soft",
                                );
                            });
                    },
                );
            }
            row(ui, "mirror", "also mirrored left to right", |ui| {
                ui.checkbox(&mut shape.mirror, "");
            });
            let mut remove = None;
            for (c, at) in shape.copies.iter_mut().enumerate() {
                row(ui, &format!("copy {}", c + 1), "another position", |ui| {
                    xyz(ui, at, -1.5..=1.5, 0.002);
                    if ui.small_button("x").clicked() {
                        remove = Some(c);
                    }
                });
            }
            if let Some(c) = remove {
                shape.copies.remove(c);
            }
            row(ui, "", "", |ui| {
                if ui.small_button("Add a copy").clicked() {
                    shape.copies.push(shape.at);
                }
            });
        });
}

/// The form `kind`, keeping what sizes carry over from `old`.
fn switch_form(old: &Form, kind: &str, pieces: &[String]) -> Form {
    let (w, h, d) = match *old {
        Form::Box { size, .. } | Form::Wedge { size, .. } => (size[0], size[1], size[2]),
        Form::Prism { bottom, height, .. } => (bottom * 2.0, height, bottom * 2.0),
        Form::Cylinder { radius, height, .. } => (radius * 2.0, height, radius * 2.0),
        Form::Piece(_) => (0.2, 0.2, 0.2),
    };
    match kind {
        "box" => Form::Box {
            size: [w, h, d],
            bevel: 0.0,
        },
        "wedge" => Form::Wedge {
            size: [w, h, d],
            low: round(h / 3.0),
        },
        "prism" => Form::Prism {
            sides: 6,
            bottom: round(w / 2.0),
            top: round(w / 2.0),
            height: h,
        },
        "cylinder" => Form::Cylinder {
            segments: 8,
            radius: round(w / 2.0),
            height: h,
        },
        _ => Form::Piece(pieces.first().cloned().unwrap_or_default()),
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

/// A labelled row of a grid.
fn row(ui: &mut egui::Ui, label: &str, hint: &str, field: impl FnOnce(&mut egui::Ui)) {
    let response = ui.label(label);
    if !hint.is_empty() {
        response.on_hover_text(hint);
    }
    ui.horizontal(field);
    ui.end_row();
}

fn choice(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    value: &mut String,
    options: &[String],
) {
    let known = options.contains(value);
    let text = egui::RichText::new(value.as_str());
    egui::ComboBox::from_id_salt(salt)
        .selected_text(if known { text } else { text.color(BAD) })
        .show_ui(ui, |ui| {
            for option in options {
                ui.selectable_value(value, option.clone(), option);
            }
        });
}

/// A number dragged within `range`, rounded to thousandths.
fn drag(ui: &mut egui::Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, speed: f64) {
    if ui
        .add(
            egui::DragValue::new(value)
                .range(range)
                .speed(speed)
                .max_decimals(3),
        )
        .changed()
    {
        *value = round(*value);
    }
}

fn xyz(ui: &mut egui::Ui, v: &mut [f32; 3], range: std::ops::RangeInclusive<f32>, speed: f64) {
    for (x, axis) in v.iter_mut().zip(["x ", "y ", "z "]) {
        if ui
            .add(
                egui::DragValue::new(x)
                    .range(range.clone())
                    .speed(speed)
                    .max_decimals(3)
                    .prefix(axis),
            )
            .changed()
        {
            *x = round(*x);
        }
    }
}

/// `x` to thousandths: what the file shows.
fn round(x: f32) -> f32 {
    (x * 1000.0).round() / 1000.0
}
