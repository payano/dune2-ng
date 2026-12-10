//! The designer's two-column forms ([`form`], [`Form`]): a label with a hover hint, then the
//! field. The name field renames the entry when it is left ([`Rename`]); a decimal field
//! keeps text that does not read as a number (in red) while it is typed.

use bevy_egui::egui;
use game_data::Decimal;

use super::BAD;
use super::doc::Table;

/// A rename asked for in a form's name field.
#[derive(Clone, Debug)]
pub(super) struct Rename {
    pub(super) table: Table,
    pub(super) from: String,
    pub(super) to: String,
}

/// The text in the name field, for the entry named `from` of `table`. One for all forms, so
/// a name typed and left by picking another entry is still committed.
#[derive(Clone, Debug)]
struct NameEdit {
    table: Table,
    from: String,
    text: String,
}

/// A two-column form: label (with a hover hint), then the field. Returns the rename asked for
/// in its name field, if any.
pub(super) fn form(
    ui: &mut egui::Ui,
    id: &str,
    rows: impl FnOnce(&mut Form<'_>),
) -> Option<Rename> {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([16.0, 6.0])
        .show(ui, |ui| {
            let mut f = Form { ui, rename: None };
            rows(&mut f);
            f.rename
        })
        .inner
}

pub(super) struct Form<'a> {
    pub(super) ui: &'a mut egui::Ui,
    rename: Option<Rename>,
}

impl Form<'_> {
    pub(super) fn label(&mut self, label: &str, hint: &str) {
        self.ui.label(label).on_hover_text(hint);
    }

    /// The entry's name: typing edits a copy (red while empty or taken), which renames the
    /// entry when the field is left.
    pub(super) fn name(&mut self, table: Table, current: &str, taken: &[String], hint: &str) {
        self.label("name", hint);
        let id = egui::Id::new("designer name");
        let stored: Option<NameEdit> = self.ui.data_mut(|d| d.get_temp(id));
        let fresh = || NameEdit {
            table,
            from: current.to_owned(),
            text: current.to_owned(),
        };
        let mut edit = match stored {
            Some(edit) if edit.table == table && edit.from == current => edit,
            Some(left) => {
                // Typed into while another entry was shown, and left by picking this one.
                if left.text.trim() != left.from {
                    self.rename = Some(Rename {
                        table: left.table,
                        from: left.from,
                        to: left.text,
                    });
                }
                fresh()
            }
            None => fresh(),
        };
        let name = edit.text.trim();
        let bad = name.is_empty() || (name != current && taken.iter().any(|n| n == name));
        let response = self
            .ui
            .add(egui::TextEdit::singleline(&mut edit.text).text_color_opt(bad.then_some(BAD)));
        if response.lost_focus() && edit.text.trim() != current {
            self.rename = Some(Rename {
                table,
                from: current.to_owned(),
                to: edit.text.clone(),
            });
            // Shown again from the name the entry has after the rename (or kept, if refused).
            edit = fresh();
        }
        self.ui.data_mut(|d| d.insert_temp(id, edit));
        self.ui.end_row();
    }

    pub(super) fn number<N: egui::emath::Numeric>(
        &mut self,
        label: &str,
        hint: &str,
        value: &mut N,
        range: std::ops::RangeInclusive<N>,
    ) {
        self.label(label, hint);
        self.ui.add(egui::DragValue::new(value).range(range));
        self.ui.end_row();
    }

    pub(super) fn decimal(&mut self, label: &str, hint: &str, value: &mut Decimal) {
        self.label(label, hint);
        decimal_field(self.ui, label, value);
        self.ui.end_row();
    }

    pub(super) fn flag(&mut self, label: &str, hint: &str, value: &mut bool) {
        self.label(label, hint);
        self.ui.checkbox(value, "");
        self.ui.end_row();
    }

    pub(super) fn choice(
        &mut self,
        label: &str,
        hint: &str,
        value: &mut String,
        options: &[String],
    ) {
        self.label(label, hint);
        egui::ComboBox::from_id_salt(label)
            .selected_text(value.as_str())
            .show_ui(self.ui, |ui| {
                for option in options {
                    ui.selectable_value(value, option.clone(), option);
                }
            });
        self.ui.end_row();
    }

    pub(super) fn optional_choice(
        &mut self,
        label: &str,
        hint: &str,
        value: &mut Option<String>,
        options: &[String],
    ) {
        self.label(label, hint);
        egui::ComboBox::from_id_salt(label)
            .selected_text(value.as_deref().unwrap_or("none"))
            .show_ui(self.ui, |ui| {
                ui.selectable_value(value, None, "none");
                for option in options {
                    ui.selectable_value(value, Some(option.clone()), option);
                }
            });
        self.ui.end_row();
    }

    pub(super) fn heading(&mut self, text: &str) {
        self.ui.add_space(6.0);
        self.ui.strong(text);
        self.ui.end_row();
    }
}

/// A text field for a decimal: the value changes once the text reads as one; text that does
/// not stays (in red) while it is typed.
fn decimal_field(ui: &mut egui::Ui, salt: &str, value: &mut Decimal) {
    let id = ui.make_persistent_id(("decimal", salt));
    let mut text: String = ui
        .data_mut(|d| d.get_temp::<String>(id))
        .filter(|t| t.parse::<Decimal>().ok() == Some(*value))
        .unwrap_or_else(|| value.to_string());
    let valid = text.parse::<Decimal>().is_ok();
    let edit = egui::TextEdit::singleline(&mut text)
        .desired_width(80.0)
        .text_color_opt((!valid).then_some(BAD));
    if ui.add(edit).changed()
        && let Ok(parsed) = text.parse()
    {
        *value = parsed;
    }
    ui.data_mut(|d| d.insert_temp(id, text));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A form with a name row for the unit `current`, laid out once on `ctx`.
    fn name_row(ctx: &egui::Context, current: &str) -> Option<Rename> {
        let mut rename = None;
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            rename = form(ui, "test", |f| {
                f.name(Table::Units, current, &[], "");
            });
        });
        rename
    }

    fn typed(ctx: &egui::Context, from: &str, text: &str) {
        let edit = NameEdit {
            table: Table::Units,
            from: from.to_owned(),
            text: text.to_owned(),
        };
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("designer name"), edit));
    }

    #[test]
    fn a_name_typed_and_left_by_picking_another_entry_is_renamed() {
        let ctx = egui::Context::default();
        assert!(name_row(&ctx, "tank").is_none());
        typed(&ctx, "tank", "big_tank");
        assert!(name_row(&ctx, "tank").is_none(), "still in the field");
        // Another entry shown: the text typed for the tank is committed.
        let rename = name_row(&ctx, "harvester").expect("renamed");
        assert_eq!(
            (rename.table, rename.from.as_str(), rename.to.as_str()),
            (Table::Units, "tank", "big_tank")
        );
        assert!(name_row(&ctx, "harvester").is_none(), "once");
        // Left unchanged (spaces aside): nothing to rename.
        typed(&ctx, "harvester", " harvester ");
        assert!(name_row(&ctx, "tank").is_none());
    }
}
