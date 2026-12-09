//! The game executable: window, input and rendering around the `game-core` simulation.

// Bevy system parameters (`Res<T>`, `Query<..>`, `Commands`) are written without their
// lifetimes everywhere in Bevy code; spelling out `'_` on each would only add noise.
#![allow(elided_lifetimes_in_paths)]

use std::process::ExitCode;

use bevy::app::AppExit;
use game_client::{app, args, models};

/// Exit code for invalid command-line arguments (BSD `EX_USAGE`).
const EXIT_USAGE: u8 = 64;
/// Exit code for data files that cannot be loaded (BSD `EX_DATAERR`).
const EXIT_DATA: u8 = 65;

/// Arguments are parsed and the data files loaded before Bevy starts: they decide which
/// plugins and window it gets, and what the world is made of.
fn main() -> ExitCode {
    let (mode, game) = match args::parse(std::env::args_os().skip(1)) {
        Ok(args::Command::Run { mode, game }) => (mode, game),
        Ok(args::Command::SaveMap { path, map, seed }) => return save_map(&path, map, seed),
        Ok(args::Command::Help) => {
            print!("{}", args::usage());
            return ExitCode::SUCCESS;
        }
        Err(err) => {
            eprint!("error: {err}\n\n{}", args::usage());
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let loaded = game_data(game_data::load_shipped_rules()).and_then(|rules| {
        let ai = game_data(game_data::load_shipped_ai(&rules))?;
        let recipes = game_data(models::ModelRecipes::load_shipped())?;
        Ok((rules, ai, recipes))
    });
    let (rules, ai, recipes) = match loaded {
        Ok(loaded) => loaded,
        Err(code) => return code,
    };
    let seed = game.seed.unwrap_or(game_setup::START_SEED);
    let started = match &game.map {
        Some(path) => match load_map(path) {
            Ok(data) => match game_setup::start_on_map(&data, seed, &rules) {
                Ok(started) => started,
                Err(err) => {
                    eprintln!("error: {}: {err}", path.display());
                    return ExitCode::from(EXIT_DATA);
                }
            },
            Err(code) => return code,
        },
        None => game_setup::start(seed, &rules),
    };
    let mut app = match app::build(mode, &game, started, seed, &ai, recipes) {
        Ok(app) => app,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    exit_code(app.run())
}

/// A data file's contents, or prints why it cannot be loaded and gives the exit code.
fn game_data<T, E: std::fmt::Display>(loaded: Result<T, E>) -> Result<T, ExitCode> {
    loaded.map_err(|err| {
        eprintln!("error: cannot load the game data: {err}");
        ExitCode::from(EXIT_DATA)
    })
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

/// `--save-map`: writes the map the game would start on to `path`: the map file `map` as it
/// loads, or the map generated from `seed` with its starts ([`game_setup::start_map`]).
fn save_map(
    path: &std::path::Path,
    map: Option<std::path::PathBuf>,
    seed: Option<u64>,
) -> ExitCode {
    let data = match &map {
        Some(from) => match load_map(from) {
            Ok(data) => data,
            Err(code) => return code,
        },
        None => {
            let rules = match game_data(game_data::load_shipped_rules()) {
                Ok(rules) => rules,
                Err(code) => return code,
            };
            match game_setup::start_map(seed.unwrap_or(game_setup::START_SEED), &rules) {
                Ok(data) => data,
                Err(err) => {
                    eprintln!("error: {err}");
                    return ExitCode::from(EXIT_DATA);
                }
            }
        }
    };
    match game_data::save_map(path, &data) {
        Ok(()) => {
            let (w, h) = (data.map.width(), data.map.height());
            println!(
                "saved a {w}x{h} map with {} starts to {}",
                data.starts.len(),
                path.display()
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: cannot save the map: {err}");
            ExitCode::from(EXIT_DATA)
        }
    }
}
