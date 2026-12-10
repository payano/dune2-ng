//! "Play this map": the edited map checked, saved to a scratch file and played by the
//! `game-client` program beside this one, in a process of its own so the editor stays open
//! behind it.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Child;

use game_data::{DataError, MapError};
use game_setup::StartError;

use super::{Editor, edit};

/// Why the game was not started on the edited map.
#[derive(Debug)]
pub enum PlayError {
    /// The map would not load from its file.
    Map(MapError),
    /// A game cannot start on it (a start gets no base, a placed piece does not fit).
    Start(StartError),
    /// The scratch file could not be written.
    Save(DataError),
    /// This program's own path is not known, so neither is the game's.
    OwnPath(std::io::Error),
    /// There is no game program beside this one.
    NoGame(PathBuf),
    /// The game program did not start.
    Spawn(std::io::Error),
}

impl fmt::Display for PlayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlayError::Map(error) => error.fmt(f),
            PlayError::Start(error) => error.fmt(f),
            PlayError::Save(error) => error.fmt(f),
            PlayError::OwnPath(error) => write!(f, "where is this program? {error}"),
            PlayError::NoGame(path) => write!(
                f,
                "no game program at {} (build it: cargo build --release -p game-client)",
                path.display()
            ),
            PlayError::Spawn(error) => write!(f, "the game did not start: {error}"),
        }
    }
}

impl std::error::Error for PlayError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PlayError::Map(error) => Some(error),
            PlayError::Start(error) => Some(error),
            PlayError::Save(error) => Some(error),
            PlayError::OwnPath(error) | PlayError::Spawn(error) => Some(error),
            PlayError::NoGame(_) => None,
        }
    }
}

/// Starts a game on the editor's map: checks that it plays, saves it to a scratch file and
/// runs the game program on it.
///
/// # Errors
/// The map does not play, or the game program cannot be found or started.
pub(super) fn play(editor: &Editor) -> Result<Child, PlayError> {
    let data = editor.data();
    edit::check(data).map_err(PlayError::Map)?;
    game_setup::start_on_map(data, editor.seed, &editor.rules).map_err(PlayError::Start)?;
    let path = std::env::temp_dir().join(format!("map-editor-play-{}.ron", std::process::id()));
    game_data::save_map(&path, data).map_err(PlayError::Save)?;
    std::process::Command::new(game_exe()?)
        .args(play_args(&path, editor.seed, editor.fullscreen))
        .spawn()
        .map_err(PlayError::Spawn)
}

/// The game program: `game-client` beside this one (cargo builds both into one folder).
fn game_exe() -> Result<PathBuf, PlayError> {
    let me = std::env::current_exe().map_err(PlayError::OwnPath)?;
    let game = me.with_file_name(format!("game-client{}", std::env::consts::EXE_SUFFIX));
    if game.is_file() {
        Ok(game)
    } else {
        Err(PlayError::NoGame(game))
    }
}

/// The arguments that play the map file `path`.
fn play_args(path: &Path, seed: u64, fullscreen: bool) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "--map".into(),
        path.into(),
        "--seed".into(),
        seed.to_string().into(),
    ];
    if !fullscreen {
        args.push("--windowed".into());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn play_runs_the_game_on_the_saved_map() {
        let args = play_args(Path::new("/tmp/m.ron"), 9, false);
        let args: Vec<_> = args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args, ["--map", "/tmp/m.ron", "--seed", "9", "--windowed"]);
        // And they parse as a game on that map.
        let parsed = game_client::args::parse(args.iter().map(OsString::from));
        match parsed {
            Ok(game_client::args::Command::Run { mode, game }) => {
                assert!(matches!(mode, game_client::args::Mode::Play { .. }));
                assert_eq!(game.map.as_deref(), Some(Path::new("/tmp/m.ron")));
                assert_eq!(game.seed, Some(9));
            }
            other => panic!("{other:?}"),
        }
        assert!(!play_args(Path::new("m.ron"), 0, true).contains(&"--windowed".into()));
    }

    #[test]
    fn a_missing_game_program_says_how_to_build_it() {
        let error = PlayError::NoGame(PathBuf::from("/x/game-client"));
        assert!(error.to_string().contains("cargo build"), "{error}");
        assert!(std::error::Error::source(&error).is_none());
    }
}
