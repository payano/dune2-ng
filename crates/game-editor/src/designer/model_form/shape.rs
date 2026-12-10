//! One shape's form in the model form: its form (box, wedge, prism, cylinder or a piece) with
//! that form's sizes, where it sits, how it is turned and scaled, its paint and shading,
//! mirroring and copies.

use bevy_egui::egui;
use game_client::models::recipe::{Form, ShadingName, Shape};

use super::fields::{choice, drag, round, row, xyz};

/// The id salt of a shape: its list's salt and its index in the list.
pub(super) type ShapeSalt<'a> = ((&'a str, usize), usize);

/// The forms offered, by the names [`form_name`] gives.
const FORM_NAMES: [&str; 5] = ["box", "wedge", "prism", "cylinder", "piece"];

/// What the form is called in the form list.
pub(super) fn form_name(form: &Form) -> &'static str {
    match form {
        Form::Box { .. } => "box",
        Form::Wedge { .. } => "wedge",
        Form::Prism { .. } => "prism",
        Form::Cylinder { .. } => "cylinder",
        Form::Piece(_) => "piece",
    }
}

/// One shape's fields.
pub(super) fn shape_form(
    ui: &mut egui::Ui,
    shape: &mut Shape,
    palette: &[String],
    pieces: &[String],
    salt: ShapeSalt<'_>,
) {
    egui::Grid::new(("shape", salt))
        .num_columns(2)
        .spacing([10.0, 4.0])
        .show(ui, |ui| {
            form_kind_row(ui, shape, palette, pieces, salt);
            size_rows(ui, &mut shape.form, pieces, salt);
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
            look_rows(ui, shape, palette, salt);
            copies_rows(ui, shape);
        });
}

/// The form picked from a list (a piece only if there are pieces); a new form keeps what
/// sizes carry over, and a piece has no paint or shading of its own.
fn form_kind_row(
    ui: &mut egui::Ui,
    shape: &mut Shape,
    palette: &[String],
    pieces: &[String],
    salt: ShapeSalt<'_>,
) {
    ui.label("form");
    let mut kind = form_name(&shape.form);
    egui::ComboBox::from_id_salt(("form", salt))
        .selected_text(kind)
        .show_ui(ui, |ui| {
            for k in FORM_NAMES {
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
}

/// The sizes of `form`, or the piece it is.
fn size_rows(ui: &mut egui::Ui, form: &mut Form, pieces: &[String], salt: ShapeSalt<'_>) {
    match form {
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
}

/// Paint and shading (a piece has neither of its own), and mirroring.
fn look_rows(ui: &mut egui::Ui, shape: &mut Shape, palette: &[String], salt: ShapeSalt<'_>) {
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
                        ui.selectable_value(&mut shape.shading, Some(ShadingName::Flat), "flat");
                        ui.selectable_value(&mut shape.shading, Some(ShadingName::Soft), "soft");
                    });
            },
        );
    }
    row(ui, "mirror", "also mirrored left to right", |ui| {
        ui.checkbox(&mut shape.mirror, "");
    });
}

/// The shape's copies at other positions, each with a button to take it away, and one to
/// add a copy where the shape is.
fn copies_rows(ui: &mut egui::Ui, shape: &mut Shape) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_form_is_offered_by_its_name() {
        let pieces = ["bolt".to_owned()];
        let start = Form::Box {
            size: [0.4, 0.3, 0.2],
            bevel: 0.0,
        };
        for name in FORM_NAMES {
            assert_eq!(form_name(&switch_form(&start, name, &pieces)), name);
        }
    }

    #[test]
    fn a_new_form_keeps_the_sizes_that_carry_over() {
        let cylinder = Form::Cylinder {
            segments: 12,
            radius: 0.15,
            height: 0.5,
        };
        assert_eq!(
            switch_form(&cylinder, "box", &[]),
            Form::Box {
                size: [0.3, 0.5, 0.3],
                bevel: 0.0
            }
        );
        let wedge = switch_form(&cylinder, "wedge", &[]);
        assert!(
            matches!(wedge, Form::Wedge { low, .. } if low == 0.167),
            "a third of the height, rounded: {wedge:?}"
        );
        assert_eq!(
            switch_form(&wedge, "prism", &[]),
            Form::Prism {
                sides: 6,
                bottom: 0.15,
                top: 0.15,
                height: 0.5
            }
        );
        // A piece names the first piece there is, or none.
        assert_eq!(
            switch_form(&wedge, "piece", &[]),
            Form::Piece(String::new())
        );
    }

    #[test]
    fn a_piece_lays_out_and_nothing_changes_until_clicked() {
        let ctx = egui::Context::default();
        let mut shape = Shape {
            form: Form::Piece("bolt".to_owned()),
            at: [0.0; 3],
            rot: [0.0; 3],
            scale: [1.0; 3],
            paint: None,
            shading: None,
            mirror: false,
            copies: vec![[0.1, 0.0, 0.0]],
        };
        let before = shape.clone();
        let palette = ["steel".to_owned()];
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            shape_form(
                ui,
                &mut shape,
                &palette,
                &["bolt".to_owned()],
                (("t", 0), 0),
            );
        });
        assert_eq!(shape, before, "laid out, nothing clicked: unchanged");
    }
}
