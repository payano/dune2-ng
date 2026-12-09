//! The game executable: window, input, rendering and audio around the `game-core` simulation.

// Bevy system parameters (`Res<T>`, `Query<..>`, `Commands`) are written without their
// lifetimes everywhere in Bevy code; spelling out `'_` on each would only add noise.
#![allow(elided_lifetimes_in_paths)]

mod ai;
mod app;
mod args;
mod bench;
mod build_panel;
mod buildings;
mod camera;
mod combat_view;
mod debug_panel;
mod diag;
mod display;
mod editor;
mod fog;
mod groups;
mod hud;
mod models;
mod noise;
mod orders;
mod perf;
mod picking;
mod placement;
mod reload;
mod scenario;
mod screenshot;
mod selection;
mod sim;
mod speed;
mod terrain;
mod units;
mod wrecks;

use std::process::ExitCode;

use bevy::app::AppExit;

/// Exit code for invalid command-line arguments (BSD `EX_USAGE`).
const EXIT_USAGE: u8 = 64;
/// Exit code for data files that cannot be loaded (BSD `EX_DATAERR`).
const EXIT_DATA: u8 = 65;

/// Arguments are parsed and the data files loaded before Bevy starts: they decide which
/// plugins and window it gets, and what the world is made of.
fn main() -> ExitCode {
    let mode = match args::parse(std::env::args_os().skip(1)) {
        Ok(args::Command::Run(mode)) => *mode,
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
    let rules = match game_data::load_shipped_rules() {
        Ok(rules) => rules,
        Err(err) => {
            eprintln!("error: cannot load the game data: {err}");
            return ExitCode::from(EXIT_DATA);
        }
    };
    if let args::Mode::Screenshot { view, .. } = &mode {
        let named = view
            .ghost
            .iter()
            .map(|(name, _)| ("--ghost", name))
            .chain(view.place.iter().map(|(name, _)| ("--place", name)));
        for (flag, name) in named {
            if rules.building_kind(name).is_none() {
                let names: Vec<&str> = rules.buildings.iter().map(|b| b.name.as_str()).collect();
                eprintln!(
                    "error: {flag}: no building type '{name}' (known: {})",
                    names.join(", ")
                );
                return ExitCode::from(EXIT_USAGE);
            }
        }
        for (name, _, _) in &view.spawn {
            if rules.unit_kind(name).is_none() {
                let names: Vec<&str> = rules.units.iter().map(|u| u.name.as_str()).collect();
                eprintln!(
                    "error: --spawn: no unit type '{name}' (known: {})",
                    names.join(", ")
                );
                return ExitCode::from(EXIT_USAGE);
            }
        }
    }
    if mode.view().editor {
        return run_editor(mode, rules);
    }
    let ai = match game_data::load_shipped_ai(&rules) {
        Ok(ai) => ai,
        Err(err) => {
            eprintln!("error: cannot load the game data: {err}");
            return ExitCode::from(EXIT_DATA);
        }
    };
    let recipes = match models::ModelRecipes::load_shipped() {
        Ok(recipes) => recipes,
        Err(err) => {
            eprintln!("error: cannot load the game data: {err}");
            return ExitCode::from(EXIT_DATA);
        }
    };
    let view = mode.view();
    let seed = view.seed.unwrap_or(scenario::START_SEED);
    let world = match &view.map {
        Some(path) => match load_map(path) {
            Ok(data) => match scenario::start_on_map(&data, seed, rules) {
                Ok(world) => world,
                Err(err) => {
                    eprintln!("error: {}: {err}", path.display());
                    return ExitCode::from(EXIT_DATA);
                }
            },
            Err(code) => return code,
        },
        None => scenario::start(seed, rules),
    };
    let mut app = match app::build(mode, world, seed, &ai, recipes) {
        Ok(app) => app,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    exit_code(app.run())
}

/// `--editor`: the map editor on the map file given, or on the map generated from `--seed`.
fn run_editor(mode: args::Mode, rules: game_core::Rules) -> ExitCode {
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
    let recipes = match models::ModelRecipes::load_shipped() {
        Ok(recipes) => recipes,
        Err(err) => {
            eprintln!("error: cannot load the game data: {err}");
            return ExitCode::from(EXIT_DATA);
        }
    };
    let start = editor::EditorStart {
        data,
        path: view.map.clone(),
        seed,
        fullscreen: matches!(
            mode,
            args::Mode::Play {
                fullscreen: true,
                ..
            }
        ),
    };
    exit_code(app::build_editor(mode, start, rules, recipes).run())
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
/// loads, or the map generated from `seed` with its starts ([`scenario::start_map`]).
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
            let rules = match game_data::load_shipped_rules() {
                Ok(rules) => rules,
                Err(err) => {
                    eprintln!("error: cannot load the game data: {err}");
                    return ExitCode::from(EXIT_DATA);
                }
            };
            match scenario::start_map(seed.unwrap_or(scenario::START_SEED), rules) {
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
