//! The game executable: window, input, rendering and audio around the `game-core` simulation.

// Bevy system parameters (`Res<T>`, `Query<..>`, `Commands`) are written without their
// lifetimes everywhere in Bevy code; spelling out `'_` on each would only add noise.
#![allow(elided_lifetimes_in_paths)]

mod app;
mod args;
mod bench;
mod camera;
mod diag;
mod display;
mod models;
mod noise;
mod perf;
mod picking;
mod scenario;
mod screenshot;
mod selection;
mod sim;
mod speed;
mod terrain;
mod units;

use std::process::ExitCode;

use bevy::app::AppExit;

/// Exit code for invalid command-line arguments (BSD `EX_USAGE`).
const EXIT_USAGE: u8 = 64;

/// Arguments are parsed before Bevy starts: they decide which plugins and window it gets.
fn main() -> ExitCode {
    let mode = match args::parse(std::env::args_os().skip(1)) {
        Ok(args::Command::Run(mode)) => mode,
        Ok(args::Command::Help) => {
            print!("{}", args::usage());
            return ExitCode::SUCCESS;
        }
        Err(err) => {
            eprint!("error: {err}\n\n{}", args::usage());
            return ExitCode::from(EXIT_USAGE);
        }
    };
    match app::build(mode).run() {
        AppExit::Success => ExitCode::SUCCESS,
        AppExit::Error(code) => ExitCode::from(code.get()),
    }
}
