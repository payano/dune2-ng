//! The form of the base levels (#30), shown on the Buildings tab: where the upgrades are
//! made, each upgrade's cost, time and needed buildings, and buttons that add a level on top
//! or remove the top one ([`DataDoc::add_base_level`]).

use bevy_egui::egui;

use super::Status;
use super::doc::DataDoc;
use super::form::form;

/// The base levels' form, below the selected building's. A removed level that units or
/// buildings needed says so in `status`.
pub(super) fn levels_form(ui: &mut egui::Ui, doc: &mut DataDoc, status: &mut Status) {
    ui.heading("Base levels");
    // Walls cannot make upgrades nor be needed by them.
    let standing: Vec<String> = (doc.buildings.buildings.iter())
        .filter(|b| !b.wall)
        .map(|b| b.name.clone())
        .collect();
    match &mut doc.buildings.base_levels {
        None => {
            ui.label("none: every base stays at level 1");
        }
        Some(levels) => {
            form(ui, "base levels", |f| {
                f.choice(
                    "made at",
                    "the building whose queue makes the upgrades; a player who loses the last \
                     one drops back to level 1",
                    &mut levels.at,
                    &standing,
                );
            });
            for (upgrade, level) in levels.upgrades.iter_mut().zip(2_u16..) {
                // An id per upgrade: their fields share labels.
                ui.push_id(level, |ui| {
                    ui.add_space(6.0);
                    ui.strong(format!("To level {level}"));
                    form(ui, "upgrade", |f| {
                        f.number("cost", "credits", &mut upgrade.cost, 0..=1_000_000);
                        f.decimal("time", "seconds at 1x game speed", &mut upgrade.time);
                        f.multi_choice(
                            "needs",
                            "buildings that must stand to make it",
                            &mut upgrade.needs,
                            &standing,
                        );
                    });
                });
            }
        }
    }
    ui.add_space(6.0);
    level_buttons(ui, doc, status);
}

/// Add a level on top, remove the top one.
fn level_buttons(ui: &mut egui::Ui, doc: &mut DataDoc, status: &mut Status) {
    let top = doc.top_base_level();
    ui.horizontal(|ui| {
        let add = egui::Button::new(format!("Add level {}", top.saturating_add(1)));
        if ui.add_enabled(top < u8::MAX, add).clicked() {
            doc.add_base_level();
        }
        let remove = egui::Button::new(format!("Remove level {top}"));
        if ui
            .add_enabled(top > game_core::BaseLevel::FIRST.0, remove)
            .on_hover_text("what needs it then needs the level below")
            .clicked()
        {
            let lowered = doc.remove_top_base_level();
            *status = (!lowered.is_empty()).then(|| {
                let names = lowered.join(", ");
                let message = format!("level {top} removed: {names} now need level {}", top - 1);
                (message, true)
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lay_out(doc: &mut DataDoc, status: &mut Status) {
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| levels_form(ui, doc, status));
    }

    #[test]
    fn the_levels_lay_out_unchanged_with_and_without_upgrades() {
        let dir = game_data::find_data_dir().expect("shipped data");
        let mut doc = DataDoc::load(&dir).expect("loads");
        let mut status = None;
        // A needed building that is no longer a choice stays, to be unticked.
        let levels = doc.buildings.base_levels.as_mut().expect("shipped");
        levels.upgrades[0].needs.push("wall".into());
        let before = doc.buildings.clone();
        lay_out(&mut doc, &mut status);
        assert_eq!(doc.buildings, before);

        doc.buildings.base_levels = None;
        let before = doc.buildings.clone();
        lay_out(&mut doc, &mut status);
        assert_eq!(doc.buildings, before);
        assert_eq!(status, None);
    }
}
