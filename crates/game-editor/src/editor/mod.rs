//! The map editor (M4-06 on): `game-editor [file]` opens a map with no game running.
//!
//! The map being edited is a [`Doc`] ([`edit`]): a `MapData` changed only by operations, with
//! undo and redo. The editor shows it through the usual views by putting a world built from
//! the map, never stepped, into the [`Sim`](game_client::sim::Sim): an edit gives a fresh world on the edited map
//! ([`Sim::show_edit`](game_client::sim::Sim::show_edit), the terrain re-meshes only what changed), a map of another size a new
//! one ([`Sim::replace`](game_client::sim::Sim::replace)) and a new camera. No sim state is ever changed by the editor
//! (determinism rule 4): a game on the map starts from the map file.
//!
//! The side panel (egui, [`panel`](mod@panel)) starts with the toolbox ([`tools`]): terrain, ore and
//! clear-ore brushes painted with the left mouse button, a Height tool that raises and lowers
//! plateau levels, a Ramp tool that puts ramps down cliffs, a brush outline (or ramp ghost)
//! under the cursor, and a Start tool that places, moves and takes away start positions. Below
//! it, the live checks ([`checks`]): what would keep the map from playing, or play badly,
//! listed per start and shown on the map. Then the map's file ([`files`]), New (size), Open,
//! the generator ([`generator`]: size, seed and terrain shares as sliders, the map made again
//! as they move), Save, Undo, Redo and "Play this map", which saves the map to a scratch file
//! and starts the game on it in a process of its own (the `game-client` program beside this
//! one), so the editor stays open behind it. Buttons and keys queue an
//! [`Action`](actions::Action); [`actions::perform`] carries them out in `Update`. The 3D view
//! is kept on the edited map by [`view`].

pub mod actions;
pub mod checks;
pub mod edit;
mod files;
mod fit_error;
mod generate_error;
pub mod generator;
mod panel;
mod play;
pub mod tools;
mod view;

use std::path::PathBuf;
use std::process::Child;

use bevy::prelude::*;
use bevy_egui::EguiPrimaryContextPass;
use game_core::{Rules, World};
use game_data::{MapData, StartBases};

use crate::designer::{EditorView, view_bar};
use actions::{Actions, keys, perform, watch_game};
use edit::{Doc, NEW_MAX_SIDE, NEW_MIN_SIDE};
use files::{file_label, list_maps, maps_dir};
use game_client::hud::HudHover;
use game_client::picking::PickingSet;
use panel::panel;
use tools::brush::Brush;
use view::{draw_starts, show_doc};

/// What the editor starts on, set up by `main`.
pub struct EditorStart {
    pub data: MapData,
    /// The file it came from, if any: where Save writes.
    pub path: Option<PathBuf>,
    /// The seed of the generated map, and of the worlds shown and played.
    pub seed: u64,
    /// The editor runs fullscreen; a game started from it does too.
    pub fullscreen: bool,
}

/// The editor's state. The map it edits always has [`StartBases::Placed`]: maps come in
/// through [`Editor::new`] and [`Editor::replace_map`], which place standard bases as pieces.
#[derive(Resource)]
pub struct Editor {
    doc: Doc,
    rules: Rules,
    /// The file Save writes and Open reads, as typed in the panel.
    file: String,
    /// What the map is: a file's name, "generated from seed N" or "new".
    source: String,
    seed: u64,
    /// The size New makes.
    new_size: (i32, i32),
    status: Status,
    fullscreen: bool,
    /// The game started by "Play this map", while it runs.
    game: Option<Child>,
    /// Quit was clicked with unsaved changes: a second click quits.
    quit_armed: bool,
    /// The map files offered under Open.
    maps: Vec<PathBuf>,
    /// The [`Doc::revision`] the [`Sim`](game_client::sim::Sim) shows.
    shown: u64,
    /// The [`Sim`](game_client::sim::Sim) shows another world (the designer's test fight): the map's goes back in
    /// as a new world, with a new camera.
    away: bool,
    /// The tool in hand.
    brush: Brush,
    /// The stroke being painted, while a button is held.
    stroke: Option<tools::Stroke>,
    /// The live checks on the map.
    checks: checks::Checks,
    /// A world on the map, for the Start tool to ask where a yard fits.
    placer: Option<World>,
    /// The map generator's settings and work.
    generator: generator::Generator,
}

/// The last thing worth telling: what an action did, or why it could not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Status {
    text: String,
    error: bool,
}

impl Status {
    fn ok(text: impl Into<String>) -> Status {
        Status {
            text: text.into(),
            error: false,
        }
    }

    fn error(text: impl Into<String>) -> Status {
        Status {
            text: text.into(),
            error: true,
        }
    }
}

impl Editor {
    pub fn new(start: EditorStart, rules: Rules) -> Editor {
        let source = match &start.path {
            Some(path) => file_label(path),
            None => format!("generated from seed {}", start.seed),
        };
        let file = start.path.as_ref().map_or_else(
            || maps_dir().join("untitled.ron").display().to_string(),
            |p| p.display().to_string(),
        );
        let (w, h) = (start.data.map.width(), start.data.map.height());
        let data = placed_bases(start.data, start.seed, &rules);
        let checks = checks::Checks::new(&data, 0, start.seed, &rules);
        Editor {
            doc: Doc::new(data),
            rules,
            file,
            source,
            seed: start.seed,
            new_size: (
                w.clamp(NEW_MIN_SIDE, NEW_MAX_SIDE),
                h.clamp(NEW_MIN_SIDE, NEW_MAX_SIDE),
            ),
            status: Status::default(),
            fullscreen: start.fullscreen,
            game: None,
            quit_armed: false,
            maps: list_maps(&maps_dir()),
            shown: 0,
            away: false,
            brush: Brush::default(),
            stroke: None,
            checks,
            placer: None,
            generator: generator::Generator::new(game_setup::default_params(start.seed)),
        }
    }

    /// The map being edited.
    pub fn data(&self) -> &MapData {
        self.doc.data()
    }

    /// Puts `data` in place of the map being edited (an undo step, or part of the stroke open),
    /// its standard bases turned into placed pieces ([`placed_bases`]).
    pub fn replace_map(&mut self, data: MapData) {
        let data = placed_bases(data, self.seed, &self.rules);
        self.doc.apply(edit::Op::Replace(Box::new(data)));
    }

    /// The seed of the worlds shown and played.
    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// A world on the edited map, as the views show it: never stepped, with a construction
    /// yard on every start and the buildings and units the map places
    /// ([`game_setup::editor_world`]).
    pub fn world(&self) -> World {
        game_setup::editor_world(self.data(), self.seed, &self.rules)
    }

    /// The [`Sim`](game_client::sim::Sim) was given another world: show the map's again when the map editor or
    /// designer shows.
    pub fn sim_taken(&mut self) {
        self.away = true;
    }

    /// A world on the edited map with nothing on it.
    pub fn bare_world(&self) -> World {
        World::new(self.rules.clone(), self.data().map.clone(), self.seed)
    }
}

pub struct EditorPlugin;

impl Plugin for EditorPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Actions>()
            .init_resource::<HudHover>()
            .insert_gizmo_config(tools::draw::BrushGizmos, tools::draw::brush_gizmos())
            .add_systems(
                Update,
                (
                    keys.run_if(map_view),
                    // The wheel over the panel scrolls the panel, not the map.
                    game_client::hud::consume_wheel.before(game_client::camera::control),
                    perform,
                    show_doc.before(game_client::camera::apply).run_if(
                        |view: Option<Res<EditorView>>| {
                            view.is_none_or(|v| *v != EditorView::Fight)
                        },
                    ),
                    watch_game,
                    draw_starts.run_if(map_view),
                )
                    .chain(),
            )
            .add_systems(
                Update,
                (
                    tools::input::tool_keys.run_if(map_view),
                    tools::input::paint.run_if(map_view),
                    generator::run_generator,
                    checks::run_checks,
                    tools::draw::draw_brush.run_if(map_view),
                    checks::draw_checks.run_if(map_view),
                )
                    .chain()
                    .after(perform)
                    .after(PickingSet),
            )
            .add_systems(
                EguiPrimaryContextPass,
                panel.after(view_bar).run_if(map_view),
            );
    }
}

/// `data` with its bases as placed pieces: a map of [`StartBases::Standard`] gets every start's
/// standard base placed ([`game_setup::standard_bases`]) with `seed`, as a game would set it
/// up, so its yards, refineries and starting groups can be edited like any piece and the map
/// saved plays as before.
fn placed_bases(data: MapData, seed: u64, rules: &Rules) -> MapData {
    match data.bases {
        StartBases::Placed => data,
        StartBases::Standard => game_setup::standard_bases(&data, &[], seed, rules),
    }
}

/// Whether the map editor shows (not the designer); always, in an app without views.
fn map_view(view: Option<Res<EditorView>>) -> bool {
    view.is_none_or(|v| *v == EditorView::Map)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::PathBuf;

    use super::*;
    use actions::{Action, run};

    /// An editor on a new 64 × 64 map, seed 3, with the shipped rules.
    pub(crate) fn editor() -> Editor {
        let rules = game_data::load_shipped_rules().expect("rules");
        Editor::new(
            EditorStart {
                data: edit::new_map(64, 64),
                path: None,
                seed: 3,
                fullscreen: false,
            },
            rules,
        )
    }

    /// A file `name` in this test run's scratch directory.
    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("editor-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir.join(name)
    }

    #[test]
    fn a_map_made_from_scratch_plays() {
        use game_core::{Relief, Terrain};
        use tools::{Press, Tool, stroke};
        let mut ed = editor();
        // A blank sand map: no rock, no ore, no starts.
        let blank = MapData::new(
            game_core::Map::new(64, 64),
            Relief::flat(64, 64),
            Vec::new(),
        );
        ed.replace_map(blank);
        let click = |ed: &mut Editor, tool: Tool, at: (i32, i32)| {
            ed.brush.tool = tool;
            let press = Press {
                started: true,
                held: true,
                tile: Some(at),
                ..Press::default()
            };
            stroke(ed, press);
            stroke(ed, Press::default());
        };
        // Two rock pads, an ore field beside each, a start on each pad.
        ed.brush.radius = 10;
        click(&mut ed, Tool::Terrain(Terrain::Rock), (14, 46));
        click(&mut ed, Tool::Terrain(Terrain::Rock), (49, 17));
        ed.brush.radius = 3;
        click(&mut ed, Tool::Ore, (14, 30));
        click(&mut ed, Tool::Ore, (49, 33));
        click(&mut ed, Tool::Start, (14, 46));
        click(&mut ed, Tool::Start, (49, 17));
        assert_eq!(ed.data().starts, [(14, 46), (49, 17)], "{:?}", ed.status);

        let found = game_setup::check::check(ed.data(), ed.seed, &ed.rules);
        assert!(found.clean(), "{found:#?}");
        // It saves, opens again unchanged, and a game starts on it.
        let path = scratch("from_scratch.ron");
        ed.file = path.display().to_string();
        run(&mut ed, Action::Save);
        assert!(!ed.status.error, "{:?}", ed.status);
        let loaded = game_data::load_map(&path).expect("loads");
        assert_eq!(&loaded, ed.data());
        let world = game_setup::start_on_map(&loaded, ed.seed, &ed.rules)
            .expect("plays")
            .world;
        assert_eq!(world.buildings().len(), 4);
    }

    #[test]
    fn a_pre_placed_base_saves_loads_and_plays() {
        use game_data::map_file::Placed;
        use tools::place::Piece;
        use tools::{Press, Tool, stroke};
        let mut ed = editor();
        let rules = ed.rules.clone();
        let building = |name: &str| {
            Piece::Building(rules.buildings.iter().position(|b| b.name == name).unwrap())
        };
        let unit =
            |name: &str| Piece::Unit(rules.units.iter().position(|u| u.name == name).unwrap());
        ed.brush.tool = Tool::Place;
        let place = |ed: &mut Editor, owner: u8, piece: Piece, at: (i32, i32)| {
            ed.brush.owner = owner;
            ed.brush.piece = piece;
            let press = Press {
                started: true,
                held: true,
                tile: Some(at),
                ..Press::default()
            };
            stroke(ed, press);
            stroke(ed, Press::default());
            assert!(!ed.status.error, "{at:?}: {:?}", ed.status);
        };
        // Player 0's standard base down to its yard: its own refinery and units instead.
        let mut buildings = ed.data().buildings.clone();
        buildings.retain(|b| b.player != 0 || b.kind == game_setup::START_BUILDING);
        let mut units = ed.data().units.clone();
        units.retain(|u| u.player != 0);
        ed.doc.apply(edit::Op::Buildings(buildings));
        ed.doc.apply(edit::Op::Units(units));
        place(&mut ed, 0, building("power_plant"), (21, 13));
        place(&mut ed, 0, building("refinery"), (16, 21));
        place(&mut ed, 0, building("gun_turret"), (11, 19));
        place(&mut ed, 0, unit("tank"), (22, 17));
        place(&mut ed, 0, unit("tank"), (23, 17));
        place(&mut ed, 1, building("gun_turret"), (43, 43));
        // Two yards, player 1's refinery and the 4 placed.
        assert_eq!(ed.data().buildings.len(), 7);

        let found = game_setup::check::check(ed.data(), ed.seed, &ed.rules);
        assert!(found.plays(), "{found:#?}");
        let path = scratch("pre_placed.ron");
        ed.file = path.display().to_string();
        run(&mut ed, Action::Save);
        assert!(!ed.status.error, "{:?}", ed.status);
        let loaded = game_data::load_map(&path).expect("loads");
        assert_eq!(&loaded, ed.data());
        assert_eq!(loaded.bases, StartBases::Placed);
        let tanks: Vec<&Placed> = loaded.units.iter().filter(|u| u.player == 0).collect();
        assert_eq!(tanks[1], &Placed::new(0, "tank", (23, 17)));

        let world = game_setup::start_on_map(&loaded, ed.seed, &ed.rules)
            .expect("plays")
            .world;
        let owned = |p: u8| world.buildings().iter().filter(|b| b.owner.0 == p).count();
        // Player 1: yard and its 3 placed; player 2: its standard base and a turret.
        assert_eq!((owned(0), owned(1)), (4, 3));
        let units = |p: u8| world.units().iter().filter(|u| u.owner.0 == p).count();
        assert_eq!((units(0), units(1)), (2, game_setup::GROUP.len()));
        // And the game runs on it.
        let mut world = world;
        for _ in 0..40 {
            world.step(&[]);
        }
    }

    #[test]
    fn an_old_map_opens_with_its_bases_as_pieces_and_plays_the_same() {
        // #64: a shipped map from before placed bases (version 2) opens with every start's
        // standard base as pieces; saved, it plays the very game the old file plays.
        let old = game_data::find_data_dir()
            .expect("data")
            .join("../maps/seed_0.ron");
        let before = game_data::load_map(&old).expect("loads");
        assert_eq!(before.bases, StartBases::Standard);
        let mut ed = editor();
        ed.file = old.display().to_string();
        run(&mut ed, Action::Open);
        assert!(!ed.status.error, "{:?}", ed.status);
        assert!(!ed.doc.is_dirty());
        let data = ed.data();
        assert_eq!(data.bases, StartBases::Placed);
        assert_eq!(data.buildings.len(), 4);
        assert_eq!(data.units.len(), 2 * game_setup::GROUP.len());

        let path = scratch("opened_old.ron");
        ed.file = path.display().to_string();
        run(&mut ed, Action::Save);
        let saved = game_data::load_map(&path).expect("loads");
        let play = |data: &MapData| {
            game_setup::start_on_map(data, ed.seed, &ed.rules)
                .expect("plays")
                .world
                .checksum()
        };
        assert_eq!(play(&saved), play(&before));
    }
}
