//! What the executables (the game and the editor) share around Bevy's run: loading the data
//! files with a message for the person running the program, and the exit codes.

use std::fmt::Display;
use std::path::Path;
use std::process::ExitCode;

use bevy::app::AppExit;
use game_data::MapData;

/// Exit code for invalid command-line arguments (BSD `EX_USAGE`).
pub const EXIT_USAGE: u8 = 64;
/// Exit code for data files that cannot be loaded (BSD `EX_DATAERR`).
pub const EXIT_DATA: u8 = 65;

/// A data file's contents.
///
/// # Errors
/// [`EXIT_DATA`] if it cannot be loaded, after printing why.
pub fn game_data<T, E: Display>(loaded: Result<T, E>) -> Result<T, ExitCode> {
    loaded.map_err(|err| {
        eprintln!("error: cannot load the game data: {err}");
        ExitCode::from(EXIT_DATA)
    })
}

/// Loads the map file at `path`.
///
/// # Errors
/// [`EXIT_DATA`] if it cannot be loaded, after printing why.
pub fn load_map(path: &Path) -> Result<MapData, ExitCode> {
    game_data::load_map(path).map_err(|err| {
        eprintln!("error: cannot load the map: {err}");
        ExitCode::from(EXIT_DATA)
    })
}

/// The program's exit code for how its Bevy app ended.
pub fn exit_code(exit: AppExit) -> ExitCode {
    match exit {
        AppExit::Success => ExitCode::SUCCESS,
        AppExit::Error(code) => ExitCode::from(code.get()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_that_does_not_load_ends_with_the_data_exit_code() {
        assert_eq!(game_data(Ok::<_, String>(7)), Ok(7));
        assert_eq!(
            game_data(Err::<(), _>("no such unit")),
            Err(ExitCode::from(EXIT_DATA))
        );
        let missing = load_map(Path::new("no/such/map.ron"));
        assert_eq!(missing.err(), Some(ExitCode::from(EXIT_DATA)));
    }

    #[test]
    fn the_exit_code_follows_how_the_app_ended() {
        assert_eq!(exit_code(AppExit::Success), ExitCode::SUCCESS);
        assert_eq!(exit_code(AppExit::from_code(3)), ExitCode::from(3));
    }
}
