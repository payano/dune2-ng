//! The unit designer (X-17): the game's unit, building and weapon types as lists with a form
//! per entry, checked live the way the game loads them, and saved into the data files with
//! their comments kept ([`doc`]). A running game picks saved changes up by itself (hot reload,
//! M4-02); new, renamed or removed types need a new game. A name typed into a form renames
//! the entry when the field is left (Enter, or a click elsewhere), and with it everything that
//! names it (X-18). The Buildings tab also has the base levels (#30, [`levels_form`]). The
//! Units tab also shows the selected unit's model on a turntable, with a form for its recipe
//! in `models.ron` (X-19, [`model_form`], [`preview`]), and the test fight:
//! N of the selected unit against N of another, run by the sim and shown live in a view of its
//! own (X-20, [`fight`], [`fight_view`]).
//!
//! It is a view of `game-editor` beside the map editor ([`EditorView`]): its panels cover the
//! window while it is shown.

pub mod doc;
mod entry_forms;
mod fight;
mod fight_view;
mod form;
mod levels_form;
mod model_form;
mod panel;
mod preview;

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};

use doc::DataDoc;
use doc::Table;
use doc::error::LoadError;
use fight_view::FightView;
use panel::panel;

/// A message for the status line: its text and whether it is good news.
type Status = Option<(String, bool)>;

/// Which view of the editor program shows.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorView {
    #[default]
    Map,
    Designer,
    /// The designer's test fight, in the 3D view.
    Fight,
}

/// The designer's state.
#[derive(Resource)]
pub struct Designer {
    /// The files, or why they could not be read.
    doc: Result<DataDoc, LoadError>,
    table: Table,
    /// The selected entry of each table.
    selected: [usize; Table::ALL.len()],
    /// The last save's outcome.
    status: Status,
}

impl Designer {
    /// Reads the shipped data files.
    pub fn load() -> Designer {
        let doc = game_data::find_data_dir()
            .ok_or(LoadError::NoDataDir)
            .and_then(|dir| DataDoc::load(&dir));
        Designer {
            doc,
            table: Table::Units,
            selected: [0; Table::ALL.len()],
            status: None,
        }
    }
}

/// The view switch and the designer.
pub struct DesignerPlugin;

impl Plugin for DesignerPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<EditorView>()
            .insert_resource(Designer::load())
            .add_plugins(fight_view::plugin)
            .add_systems(
                Startup,
                (
                    preview::setup,
                    fight_at_start.run_if(resource_exists::<FightAtStart>),
                ),
            )
            .add_systems(Update, (preview::rebuild, preview::turn).chain())
            .add_systems(
                EguiPrimaryContextPass,
                (
                    view_bar,
                    preview::register,
                    panel.run_if(resource_equals(EditorView::Designer)),
                    fight_view::window.run_if(resource_equals(EditorView::Fight)),
                )
                    .chain(),
            );
    }
}

/// `--fight`: start with a test fight of the first unit type against itself, as
/// the test fight form in the panel would.
#[derive(Resource)]
pub struct FightAtStart;

fn fight_at_start(designer: Res<Designer>, mut fight: ResMut<FightView>) {
    let Ok(doc) = &designer.doc else {
        return;
    };
    let units = doc.names(Table::Units);
    let (Ok(rules), Ok(recipes), Some(first)) = (doc.check(), doc.recipes(), units.first()) else {
        warn!("--fight: the data files do not pass the check");
        return;
    };
    fight.opponent = first.clone();
    fight.start(rules, recipes, first);
}

/// The switch between the map editor and the designer, at the top right of both.
pub fn view_bar(mut contexts: EguiContexts, mut view: ResMut<EditorView>) -> Result {
    egui::Area::new(egui::Id::new("view switch"))
        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-8.0, 6.0))
        .order(egui::Order::Foreground)
        .show(contexts.ctx_mut()?, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let views = [
                        (EditorView::Map, "Map editor"),
                        (EditorView::Designer, "Unit designer"),
                        (EditorView::Fight, "Test fight"),
                    ];
                    // The fight is started from the designer, and shown only while it runs.
                    let shown = if *view == EditorView::Fight { 3 } else { 2 };
                    for (v, label) in views.into_iter().take(shown) {
                        if ui.selectable_label(*view == v, label).clicked() {
                            *view = v;
                        }
                    }
                });
            });
        });
    Ok(())
}

const GOOD: egui::Color32 = egui::Color32::from_rgb(140, 220, 130);
const BAD: egui::Color32 = egui::Color32::from_rgb(255, 120, 100);
const NEUTRAL: egui::Color32 = egui::Color32::from_rgb(235, 210, 120);

#[cfg(test)]
pub(super) mod tests {
    use super::preview::{self, Preview};
    use bevy::prelude::*;

    /// A turntable preview as the designer sets it up, taken out of a minimal app.
    pub(in crate::designer) fn preview() -> Preview {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<Image>()
            .add_systems(Startup, preview::setup);
        app.update();
        app.world_mut()
            .remove_resource::<Preview>()
            .expect("set up")
    }
}
