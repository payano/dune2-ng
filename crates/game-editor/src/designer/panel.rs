//! The designer's panels (egui): the bar with Save, Revert and the check, the list of the
//! table's entries with New, Duplicate and Delete, the selected entry's form with the rules
//! for every type below it (on the Buildings tab after the base levels), and for a unit the test
//! fight and its model on the right.

use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};

use super::doc::error::CheckError;
use super::doc::{DataDoc, Table};
use super::entry_forms::{Lists, armour_form, building_form, rules_form, unit_form, weapon_form};
use super::fight_view::FightView;
use super::form::Rename;
use super::levels_form::levels_form;
use super::preview::Preview;
use super::{BAD, Designer, GOOD, Status, fight, model_form};

/// Width of the list of entries, in logical pixels.
const LIST_WIDTH: f32 = 220.0;
/// Width of the test fight and model panel, in logical pixels.
const MODEL_WIDTH: f32 = 430.0;
/// Room kept below the list of entries for its buttons, in logical pixels.
const LIST_BUTTONS: f32 = 40.0;

/// Shows the designer over the whole window.
pub(super) fn panel(
    mut contexts: EguiContexts,
    mut designer: ResMut<Designer>,
    mut preview: ResMut<Preview>,
    mut fight: ResMut<FightView>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let mut root = egui::Ui::new(
        ctx.clone(),
        "designer".into(),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );
    designer_ui(&mut root, &mut designer, &mut preview, &mut fight);
    Ok(())
}

/// The designer's panels inside `root`.
fn designer_ui(
    root: &mut egui::Ui,
    designer: &mut Designer,
    preview: &mut Preview,
    fight: &mut FightView,
) {
    let Designer {
        doc,
        table,
        selected,
        status,
    } = designer;
    let doc = match doc {
        Ok(doc) => doc,
        Err(why) => {
            let why = why.to_string();
            egui::CentralPanel::default().show(root, |ui| {
                ui.colored_label(BAD, format!("cannot read the data files: {why}"));
            });
            return;
        }
    };
    let check = doc.check();
    let problem = check
        .as_ref()
        .err()
        .and_then(|why| doc.entry_in(why, *table));

    egui::Panel::top("designer bar").show(root, |ui| top_bar(ui, doc, check.as_ref(), status));
    egui::Panel::left("designer list")
        .resizable(false)
        .exact_size(LIST_WIDTH)
        .show(root, |ui| {
            if let Some(t) = table_tabs(ui, *table) {
                *table = t;
            }
            ui.separator();
            let selected = &mut selected[*table as usize];
            entry_list(ui, doc, *table, selected, problem, status);
        });
    // Indexed after the tabs: a click on one shows the new table's selected entry.
    let selected = &mut selected[*table as usize];
    if *table == Table::Units
        && let Some(unit) = doc.units.units.get(*selected)
    {
        let unit = unit.name.clone();
        egui::Panel::right("designer model")
            .resizable(false)
            .exact_size(MODEL_WIDTH)
            .show(root, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("model scroll")
                    .show(ui, |ui| {
                        fight_form(ui, doc, &unit, check.as_ref().ok(), fight, status);
                        ui.separator();
                        model_form::model_panel(ui, doc, &unit, preview, status);
                    });
            });
    }
    egui::CentralPanel::default().show(root, |ui| {
        egui::ScrollArea::vertical().show(ui, |ui| {
            entry_form(ui, doc, *table, *selected, status);
            if *table == Table::Buildings {
                ui.add_space(16.0);
                ui.separator();
                levels_form(ui, doc, status);
            }
            ui.add_space(16.0);
            ui.separator();
            rules_form(ui, doc);
        });
    });
}

/// Save, Revert, whether the files pass the check, and the last save's outcome.
fn top_bar(
    ui: &mut egui::Ui,
    doc: &mut DataDoc,
    check: Result<&game_core::Rules, &CheckError>,
    status: &mut Status,
) {
    ui.horizontal(|ui| {
        let save = ui.add_enabled(doc.dirty() && check.is_ok(), egui::Button::new("Save"));
        if save.clicked() {
            *status = Some(match doc.save() {
                Ok(()) => (
                    "saved: a running game takes the new values now".to_owned(),
                    true,
                ),
                Err(why) => (format!("not saved: {why}"), false),
            });
        }
        if ui
            .add_enabled(doc.dirty(), egui::Button::new("Revert"))
            .clicked()
        {
            doc.revert();
            *status = None;
        }
        match check {
            Ok(_) if doc.dirty() => ui.colored_label(GOOD, "valid, not saved"),
            Ok(_) => ui.colored_label(GOOD, "valid, saved"),
            Err(why) => ui.colored_label(BAD, why.to_string()),
        };
    });
    if let Some((text, ok)) = &*status {
        ui.colored_label(if *ok { GOOD } else { BAD }, text);
    }
}

/// A tab per table; the one clicked, if any.
fn table_tabs(ui: &mut egui::Ui, shown: Table) -> Option<Table> {
    let mut pick = None;
    ui.horizontal_wrapped(|ui| {
        for t in Table::ALL {
            if ui.selectable_label(shown == t, t.label()).clicked() {
                pick = Some(t);
            }
        }
    });
    pick
}

/// The entries of `table` (`problem`, the one the check fails on, in red) to pick from, with
/// New, Duplicate and Delete below.
fn entry_list(
    ui: &mut egui::Ui,
    doc: &mut DataDoc,
    table: Table,
    selected: &mut usize,
    problem: Option<usize>,
    status: &mut Status,
) {
    let names = doc.names(table);
    egui::ScrollArea::vertical()
        .max_height(ui.available_height() - LIST_BUTTONS)
        .show(ui, |ui| {
            for (i, name) in names.iter().enumerate() {
                let text = if problem == Some(i) {
                    egui::RichText::new(name).color(BAD)
                } else {
                    egui::RichText::new(name)
                };
                if ui.selectable_label(*selected == i, text).clicked() {
                    *selected = i;
                }
            }
        });
    ui.separator();
    ui.horizontal(|ui| {
        if ui.button("New").clicked() {
            *selected = doc.add(table, None);
        }
        if ui
            .add_enabled(!names.is_empty(), egui::Button::new("Duplicate"))
            .clicked()
        {
            *selected = doc.add(table, Some(*selected));
        }
        if ui
            .add_enabled(!names.is_empty(), egui::Button::new("Delete"))
            .clicked()
        {
            *status = match doc.remove(table, *selected) {
                Ok(()) => None,
                Err(why) => Some((format!("not deleted: {why}"), false)),
            };
            let left = doc.names(table).len();
            *selected = (*selected).min(left.saturating_sub(1));
        }
    });
}

/// The form of entry `i` of `table`, and the rename asked for in it carried out.
fn entry_form(ui: &mut egui::Ui, doc: &mut DataDoc, table: Table, i: usize, status: &mut Status) {
    let lists = Lists::of(doc);
    let rename = match table {
        Table::Units => (doc.units.units.get_mut(i)).and_then(|unit| unit_form(ui, unit, &lists)),
        Table::Buildings => (doc.buildings.buildings.get_mut(i))
            .and_then(|building| building_form(ui, building, &lists)),
        Table::Weapons => {
            (doc.weapons.weapons.get_mut(i)).and_then(|weapon| weapon_form(ui, weapon, &lists))
        }
        Table::Armours => {
            (doc.weapons.armours.get(i)).and_then(|armour| armour_form(ui, armour, &lists))
        }
    };
    if let Some(Rename { table, from, to }) = rename
        && let Some(i) = doc.names(table).iter().position(|n| *n == from)
    {
        *status = match doc.rename(table, i, &to) {
            Ok(()) => None,
            Err(why) => Some((format!("not renamed: {why}"), false)),
        };
    }
}

/// The test fight's setup for the selected `unit`: how many, against what, the seed; Fight
/// starts it with the rules and models as they are now (`rules`: `None` while the check
/// fails).
fn fight_form(
    ui: &mut egui::Ui,
    doc: &DataDoc,
    unit: &str,
    rules: Option<&game_core::Rules>,
    fight: &mut FightView,
    status: &mut Status,
) {
    // Clear of the view switch above.
    ui.add_space(18.0);
    ui.strong("Test fight");
    let units = doc.names(Table::Units);
    if !units.contains(&fight.opponent) {
        // Another armed unit if there is one, else itself.
        fight.opponent = (doc.units.units.iter())
            .find(|u| u.name != unit && u.weapon.is_some())
            .map_or(unit, |u| u.name.as_str())
            .to_owned();
    }
    ui.horizontal(|ui| {
        ui.label(format!("{unit} ×"));
        ui.add(egui::DragValue::new(&mut fight.count).range(1..=fight::MAX_COUNT));
        ui.label("against as many");
        egui::ComboBox::from_id_salt("fight opponent")
            .selected_text(fight.opponent.as_str())
            .show_ui(ui, |ui| {
                for name in &units {
                    ui.selectable_value(&mut fight.opponent, name.clone(), name);
                }
            });
    });
    ui.horizontal(|ui| {
        ui.label("seed")
            .on_hover_text("places the units; the same seed gives the same fight");
        ui.add(egui::DragValue::new(&mut fight.seed));
        let start = ui
            .add_enabled(rules.is_some(), egui::Button::new("Fight"))
            .on_hover_text("run it in a small arena, shown live; the values need not be saved")
            .on_disabled_hover_text("the values must pass the check first");
        if start.clicked()
            && let Some(rules) = rules
        {
            match doc.recipes() {
                Ok(recipes) => fight.start(rules.clone(), recipes, unit),
                Err(why) => *status = Some((format!("no fight: {why}"), false)),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::designer::tests::preview;

    #[test]
    fn every_entry_of_every_table_lays_out_and_changes_nothing() {
        let mut designer = Designer::load();
        let mut preview = preview();
        let mut fight = FightView::default();
        let ctx = egui::Context::default();
        for table in Table::ALL {
            designer.table = table;
            let count = designer
                .doc
                .as_ref()
                .expect("shipped data")
                .names(table)
                .len();
            for i in 0..count {
                designer.selected[table as usize] = i;
                let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                    designer_ui(ui, &mut designer, &mut preview, &mut fight);
                });
                let doc = designer.doc.as_ref().expect("shipped data");
                assert!(!doc.dirty(), "{table:?} {i}");
                assert_eq!(designer.status, None, "{table:?} {i}");
            }
        }
        // The fight form picked an armed opponent for the last unit shown.
        assert!(!fight.opponent.is_empty());
    }

    #[test]
    fn unreadable_files_say_why() {
        let mut designer = Designer {
            doc: Err(crate::designer::doc::error::LoadError::NoDataDir),
            ..Designer::load()
        };
        let ctx = egui::Context::default();
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            designer_ui(ui, &mut designer, &mut preview(), &mut FightView::default());
        });
        assert!(!output.shapes.is_empty());
    }
}
