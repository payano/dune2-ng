//! The small fields the model form is made of: a labelled grid row, a choice from a list
//! (red when the value is not in it), and numbers dragged and rounded to thousandths so the
//! file stays readable.

use bevy_egui::egui;

use crate::designer::BAD;

/// A labelled row of a grid.
pub(super) fn row(ui: &mut egui::Ui, label: &str, hint: &str, field: impl FnOnce(&mut egui::Ui)) {
    let response = ui.label(label);
    if !hint.is_empty() {
        response.on_hover_text(hint);
    }
    ui.horizontal(field);
    ui.end_row();
}

pub(super) fn choice(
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
pub(super) fn drag(
    ui: &mut egui::Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    speed: f64,
) {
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

pub(super) fn xyz(
    ui: &mut egui::Ui,
    v: &mut [f32; 3],
    range: std::ops::RangeInclusive<f32>,
    speed: f64,
) {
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
pub(super) fn round(x: f32) -> f32 {
    (x * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_round_to_thousandths() {
        assert_eq!(round(0.123_456), 0.123);
        assert_eq!(round(-1.000_6), -1.001);
        assert_eq!(round(2.0), 2.0);
    }

    #[test]
    fn fields_lay_out_and_leave_good_values_alone() {
        let ctx = egui::Context::default();
        let mut name = "steel".to_owned();
        let mut at = [0.1, 0.25, -0.5];
        let mut size = 0.2;
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::Grid::new("fields").show(ui, |ui| {
                row(ui, "paint", "a hint", |ui| {
                    choice(ui, "paint", &mut name, &["steel".to_owned()]);
                });
                row(ui, "at", "", |ui| xyz(ui, &mut at, -1.0..=1.0, 0.01));
                row(ui, "size", "", |ui| drag(ui, &mut size, 0.0..=1.0, 0.01));
            });
        });
        assert_eq!((name.as_str(), at, size), ("steel", [0.1, 0.25, -0.5], 0.2));
    }
}
