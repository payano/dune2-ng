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
mod diag;
mod display;
mod fog;
mod groups;
mod hud;
mod models;
mod noise;
mod orders;
mod perf;
mod picking;
mod placement;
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
    let mut app = match app::build(mode, rules, &ai, recipes) {
        Ok(app) => app,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    match app.run() {
        AppExit::Success => ExitCode::SUCCESS,
        AppExit::Error(code) => ExitCode::from(code.get()),
    }
}
