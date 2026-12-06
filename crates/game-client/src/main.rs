//! The game executable: window, input, rendering and audio around the `game-core` simulation.

mod app;
mod args;
mod camera;
mod camera_control;
mod display;
mod map_view;
mod noise;
mod screenshot;
mod terrain_art;
mod test_map;

use std::process::ExitCode;

/// Exit code for invalid command-line arguments (BSD `EX_USAGE`).
const EXIT_USAGE: u8 = 64;

/// What `#[macroquad::main]` would generate, plus argument handling: the arguments decide
/// how the window is created, so they are parsed before it exists.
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
    macroquad::Window::from_config(display::conf(&mode), app::run(mode));
    ExitCode::SUCCESS
}
