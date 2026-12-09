//! The editor program: the map editor (and, from X-17, the unit designer), on top of the
//! game client's library. The game itself is the `game-client` program; "Play this map"
//! starts it beside this one.

// Bevy system parameters are written without their lifetimes, as in the client.
#![allow(elided_lifetimes_in_paths)]

mod designer;
mod editor;

use std::ffi::OsString;
use std::process::ExitCode;

use bevy::app::AppExit;
use bevy::prelude::*;
use game_client::app::{base, scene};
use game_client::args::{self, Mode};
use game_client::input::selection::Selection;
use game_client::models::ModelRecipes;
use game_client::picking::ScreenPick;
use game_client::scenario::{self, Roster};
use game_client::sim::Sim;
use game_client::view::buildings::BuildingsPlugin;
use game_client::view::combat::CombatViewPlugin;
use game_client::view::units::UnitsPlugin;
use game_client::view::wrecks::WrecksPlugin;

use designer::{DesignerPlugin, EditorView, FightAtStart};
use editor::{Editor, EditorPlugin, EditorStart};

/// Exit code for invalid command-line arguments (BSD `EX_USAGE`).
const EXIT_USAGE: u8 = 64;
/// Exit code for data files that cannot be loaded (BSD `EX_DATAERR`).
const EXIT_DATA: u8 = 65;

/// The arguments are the game's `--editor` ones: a map file, `--seed`, `--windowed` and the
/// screenshot options.
fn main() -> ExitCode {
    // `--designer` and `--fight` are this program's own: start in the unit designer, or in a
    // test fight.
    let (mut designer, mut fight) = (false, false);
    let rest: Vec<OsString> = std::env::args_os()
        .skip(1)
        .filter(|a| {
            let (d, f) = (a == "--designer", a == "--fight");
            designer |= d;
            fight |= f;
            !d && !f
        })
        .collect();
    let given = std::iter::once(OsString::from("--editor")).chain(rest);
    let mode = match args::parse(given) {
        Ok(args::Command::Run(mode)) => *mode,
        Ok(args::Command::Help) => {
            print!("{}", args::editor_usage());
            return ExitCode::SUCCESS;
        }
        Ok(args::Command::SaveMap { .. }) => {
            eprintln!("error: --save-map is the game's (game-client --save-map)");
            return ExitCode::from(EXIT_USAGE);
        }
        Err(err) => {
            eprint!("error: {err}\n\n{}", args::editor_usage());
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let rules = match game_data::load_shipped_rules() {
        Ok(rules) => rules,
        Err(err) => {
            eprintln!("error: cannot load the game data: {err}");
            return ExitCode::from(EXIT_DATA);
        }
    };
    let view = if designer {
        EditorView::Designer
    } else {
        EditorView::Map
    };
    run_editor(mode, rules, view, fight)
}

/// The map editor on the map file given, or on the map generated from `--seed`.
/// `fight`: start with a test fight ([`FightAtStart`]).
fn run_editor(
    mode: Mode,
    rules: game_core::Rules,
    start_view: EditorView,
    fight: bool,
) -> ExitCode {
    let view = mode.view();
    let seed = view.seed.unwrap_or(scenario::START_SEED);
    let data = match &view.map {
        Some(path) => match load_map(path) {
            Ok(data) => data,
            Err(code) => return code,
        },
        None => match scenario::start_map(seed, rules.clone()) {
            Ok(data) => data,
            Err(err) => {
                eprintln!("error: {err}");
                return ExitCode::from(EXIT_DATA);
            }
        },
    };
    let recipes = match ModelRecipes::load_shipped() {
        Ok(recipes) => recipes,
        Err(err) => {
            eprintln!("error: cannot load the game data: {err}");
            return ExitCode::from(EXIT_DATA);
        }
    };
    let start = EditorStart {
        data,
        path: view.map.clone(),
        seed,
        fullscreen: matches!(
            mode,
            Mode::Play {
                fullscreen: true,
                ..
            }
        ),
    };
    let mut app = build_editor(mode, start, rules, recipes);
    app.insert_resource(start_view);
    if fight {
        app.insert_resource(FightAtStart);
    }
    exit_code(app.run())
}

fn exit_code(exit: AppExit) -> ExitCode {
    match exit {
        AppExit::Success => ExitCode::SUCCESS,
        AppExit::Error(code) => ExitCode::from(code.get()),
    }
}

/// Loads the map file at `path`, or prints why not and gives the exit code.
fn load_map(path: &std::path::Path) -> Result<game_data::MapData, ExitCode> {
    game_data::load_map(path).map_err(|err| {
        eprintln!("error: cannot load the map: {err}");
        ExitCode::from(EXIT_DATA)
    })
}

/// The map editor's app for `mode` (play: a window; screenshot: offscreen), on `start`.
fn build_editor(
    mode: Mode,
    start: EditorStart,
    rules: game_core::Rules,
    recipes: ModelRecipes,
) -> App {
    let mut app = App::new();
    let view = base(&mut app, mode);
    if let Some((x, y)) = view.pick {
        // Where the brush outline shows in a screenshot.
        app.insert_resource(ScreenPick(Vec2::new(x, y)));
    }
    let roster = Roster::new(&rules, &recipes);
    let editor = Editor::new(start, rules);
    let sim = Sim::new(editor.world(), editor.seed());
    // The start yards and placed buildings and units, drawn as in a game.
    // The fight's shots and wrecks too (the designer's test fight).
    app.add_plugins((UnitsPlugin, BuildingsPlugin, CombatViewPlugin, WrecksPlugin))
        .init_resource::<Selection>()
        .insert_resource(recipes)
        .insert_resource(roster)
        .insert_resource(editor)
        // The whole map shows: there is no player to see it.
        .insert_resource(game_client::fog::Fog { enabled: false })
        .add_plugins((EditorPlugin, DesignerPlugin));
    scene(&mut app, sim, view);
    app
}
