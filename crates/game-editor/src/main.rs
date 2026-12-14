//! The editor program: the map editor and the unit designer, on top of the game client's
//! library. The game itself is the `game-client` program; "Play this map"
//! starts it beside this one.

// Bevy system parameters are written without their lifetimes, as in the client.
#![allow(elided_lifetimes_in_paths)]

mod args;
mod designer;
mod editor;

use std::process::ExitCode;

use bevy::prelude::*;
use game_client::app::{add_window_and_tools, scene};
use game_client::args::Mode;
use game_client::input::selection::Selection;
use game_client::models::ModelRecipes;
use game_client::picking::ShotPick;
use game_client::program::{EXIT_DATA, EXIT_USAGE, exit_code, game_data, load_map};
use game_client::sim::Sim;
use game_client::view::buildings::BuildingsPlugin;
use game_client::view::combat::CombatViewPlugin;
use game_client::view::units::UnitsPlugin;
use game_client::view::wrecks::WrecksPlugin;

use designer::{DesignerPlugin, EditorView, FightAtStart};
use editor::{Editor, EditorPlugin, EditorStart};

/// The arguments are this program's own ([`args::usage`]): a map file, `--seed`, the window
/// and screenshot options, and the view to start in.
fn main() -> ExitCode {
    let run = match args::parse(std::env::args_os().skip(1)) {
        Ok(args::Command::Run(run)) => run,
        Ok(args::Command::Help) => {
            print!("{}", args::usage());
            return ExitCode::SUCCESS;
        }
        Err(err) => {
            eprint!("error: {err}\n\n{}", args::usage());
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let loaded = game_data(game_data::load_shipped_rules())
        .and_then(|rules| Ok((rules, game_data(ModelRecipes::load_shipped())?)));
    match loaded {
        Ok((rules, recipes)) => run_editor(run, rules, recipes),
        Err(code) => code,
    }
}

/// The map editor on the map file given, or on the map generated from `--seed`.
fn run_editor(run: args::Run, rules: game_core::Rules, recipes: ModelRecipes) -> ExitCode {
    let seed = run.seed.unwrap_or(game_setup::START_SEED);
    let data = match &run.map {
        Some(path) => match load_map(path) {
            Ok(data) => data,
            Err(code) => return code,
        },
        None => match game_setup::start_map(seed, &rules) {
            Ok(data) => data,
            Err(err) => {
                eprintln!("error: {err}");
                return ExitCode::from(EXIT_DATA);
            }
        },
    };
    let start = EditorStart {
        data,
        path: run.map,
        seed,
        fullscreen: matches!(
            run.mode,
            Mode::Play {
                fullscreen: true,
                ..
            }
        ),
    };
    let mut app = build_editor(run.mode, start, rules, recipes);
    app.insert_resource(if run.designer {
        EditorView::Designer
    } else {
        EditorView::Map
    });
    if run.fight {
        app.insert_resource(FightAtStart);
    }
    exit_code(app.run())
}

/// The map editor's app for `mode` (play: a window; screenshot: offscreen), on `start`.
fn build_editor(
    mode: Mode,
    start: EditorStart,
    rules: game_core::Rules,
    recipes: ModelRecipes,
) -> App {
    let mut app = App::new();
    if let Some((x, y)) = mode.staging().and_then(|staging| staging.pick) {
        // Where the brush outline shows in a screenshot.
        app.insert_resource(ShotPick(Vec2::new(x, y)));
    }
    let view = add_window_and_tools(&mut app, mode);
    let editor = Editor::new(start, rules);
    let sim = Sim::new(editor.world(), editor.seed());
    // The start yards and placed buildings and units, drawn as in a game.
    // The fight's shots and wrecks too (the designer's test fight).
    app.add_plugins((UnitsPlugin, BuildingsPlugin, CombatViewPlugin, WrecksPlugin))
        .init_resource::<Selection>()
        .insert_resource(editor)
        // The whole map shows: there is no player to see it.
        .insert_resource(game_client::fog::Fog { enabled: false })
        .add_plugins((EditorPlugin, DesignerPlugin));
    scene(&mut app, sim, recipes, view);
    app
}
