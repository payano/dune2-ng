//! Command-line arguments of the editor program (`game-editor`), built from the game's value
//! parsers: the window and screenshot options are the game's, the map and the start view
//! are this program's.

use std::ffi::OsString;
use std::path::PathBuf;

use game_client::args::{
    ArgError, DEFAULT_SCREENSHOT_FRAMES, Mode, Staging, View, known_flag, parse_frames, parse_pick,
    parse_seed, parse_zoom, path, set_once, tile, value,
};

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Run(Run),
    Help,
}

/// The editor to open.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    /// In a window, or a screenshot (whose only staging is `--pick`: where the brush shows).
    pub mode: Mode,
    /// The map file to open; `None`: the map generated from `seed`.
    pub map: Option<PathBuf>,
    pub seed: Option<u64>,
    /// Start in the unit designer instead of the map editor.
    pub designer: bool,
    /// Start with a test fight of the first unit type against itself.
    pub fight: bool,
}

const FLAGS: [&str; 11] = [
    "-h",
    "--help",
    "--seed",
    "--windowed",
    "--screenshot",
    "--frames",
    "--zoom",
    "--center",
    "--pick",
    "--designer",
    "--fight",
];

/// Parses the arguments that follow the program name: an optional map file, then options
/// (or the file among them).
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, ArgError> {
    let mut args = args.into_iter();
    let (mut windowed, mut designer, mut fight) = (false, false, false);
    let mut map: Option<PathBuf> = None;
    let mut seed = None;
    let mut screenshot: Option<PathBuf> = None;
    let mut frames = None;
    let mut pick = None;
    let mut view = View::default();
    while let Some(arg) = args.next() {
        let Some(flag) = known_flag(&arg, &FLAGS) else {
            if map.is_none() && !arg.is_empty() && !arg.as_encoded_bytes().starts_with(b"-") {
                map = Some(PathBuf::from(arg));
                continue;
            }
            return Err(ArgError::Unknown(arg.to_string_lossy().into_owned()));
        };
        match flag {
            "-h" | "--help" => return Ok(Command::Help),
            "--windowed" => windowed = true,
            "--designer" => designer = true,
            "--fight" => fight = true,
            "--seed" => set_once(&mut seed, parse_seed(value(&mut args, flag)?)?, flag)?,
            "--screenshot" => set_once(&mut screenshot, path(&mut args, flag)?, flag)?,
            "--frames" => set_once(&mut frames, parse_frames(value(&mut args, flag)?)?, flag)?,
            "--zoom" => set_once(
                &mut view.distance,
                parse_zoom(value(&mut args, flag)?)?,
                flag,
            )?,
            "--center" => set_once(&mut view.center, tile(&mut args, flag)?, flag)?,
            "--pick" => set_once(&mut pick, parse_pick(value(&mut args, flag)?)?, flag)?,
            _ => unreachable!("{flag} is in FLAGS but not handled"),
        }
    }
    let mode = match screenshot {
        Some(path) => Mode::Screenshot {
            path,
            frames: frames.unwrap_or(DEFAULT_SCREENSHOT_FRAMES),
            view,
            staging: Box::new(Staging {
                pick,
                ..Staging::default()
            }),
        },
        None => {
            if frames.is_some() {
                return Err(ArgError::NeedsScreenshot("--frames"));
            }
            if pick.is_some() {
                return Err(ArgError::NeedsScreenshot("--pick"));
            }
            Mode::Play {
                fullscreen: !windowed,
                view,
            }
        }
    };
    Ok(Command::Run(Run {
        mode,
        map,
        seed,
        designer,
        fight,
    }))
}

/// Help text, printed for `--help` and after argument errors.
pub fn usage() -> String {
    format!(
        "\
Usage: game-editor [PATH] [OPTIONS]

Opens the map editor on the map file PATH, or on the map generated from --seed.

Options:
  --seed <N>            Seed of the generated map (default 0); decimal or hex like 0x1f
  --windowed            Start in a window instead of fullscreen
  --screenshot <PATH>   Render {width}x{height} offscreen (no window), save a picture of the
                        editor as PNG to PATH and exit
  --frames <N>          Frames to render before the screenshot (default {DEFAULT_SCREENSHOT_FRAMES})
  --zoom <DIST>         Start with the camera DIST tiles from the point it looks at
  --center <X,Y>        Start looking at tile X,Y (default: the map centre)
  --pick <X,Y>          With --screenshot: the cursor is at pixel X,Y (shows the brush)
  --designer            Start in the unit designer (the bar at the top switches views)
  --fight               Start with a test fight of the first unit type against itself
  -h, --help            Show this help

Keys:
  Left drag             Paint with the tool in hand (one undo step per stroke)
  1 to 9, 0             Tools (see the toolbox)
  [ / ]                 Smaller / larger brush
  Ctrl+Z                Undo
  Ctrl+Y, Ctrl+Shift+Z  Redo
  Ctrl+S                Save to the file named in the panel
  WASD, arrow keys      Scroll; middle drag: grab the map; wheel: zoom; Q / E: turn
  F11, Alt+Enter        Toggle fullscreen

The game itself is the game-client program (game-client --help).
",
        width = game_client::screenshot::WIDTH,
        height = game_client::screenshot::HEIGHT,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_strs(args: &[&str]) -> Result<Command, ArgError> {
        parse(args.iter().map(OsString::from))
    }

    fn run(args: &[&str]) -> Run {
        match parse_strs(args) {
            Ok(Command::Run(run)) => run,
            other => panic!("expected Run for {args:?}, got {other:?}"),
        }
    }

    #[test]
    fn opens_a_file_or_a_generated_map() {
        let plain = run(&[]);
        assert_eq!(plain.map, None);
        assert_eq!(plain.seed, None);
        assert!(matches!(
            plain.mode,
            Mode::Play {
                fullscreen: true,
                ..
            }
        ));
        let file = run(&["a.ron", "--windowed"]);
        assert_eq!(file.map, Some(PathBuf::from("a.ron")));
        assert!(matches!(
            file.mode,
            Mode::Play {
                fullscreen: false,
                ..
            }
        ));
        // The file may come after the options; an option's value is not it.
        let late = run(&["--seed", "5", "b.ron"]);
        assert_eq!(
            (late.map, late.seed),
            (Some(PathBuf::from("b.ron")), Some(5))
        );
        assert_eq!(run(&["--seed", "5"]).map, None);
    }

    #[test]
    fn designer_and_fight_are_switches() {
        let both = run(&["--designer", "--fight"]);
        assert!(both.designer && both.fight);
        let neither = run(&[]);
        assert!(!neither.designer && !neither.fight);
    }

    #[test]
    fn screenshot_takes_the_view_and_the_cursor() {
        let shot = run(&["--screenshot", "e.png", "--zoom", "60", "--pick", "10,20"]);
        assert_eq!(shot.mode.view().distance, Some(60.0));
        assert_eq!(shot.mode.staging().and_then(|s| s.pick), Some((10.0, 20.0)));
        assert_eq!(
            parse_strs(&["--pick", "10,20"]),
            Err(ArgError::NeedsScreenshot("--pick"))
        );
        assert_eq!(
            parse_strs(&["--frames", "3"]),
            Err(ArgError::NeedsScreenshot("--frames"))
        );
    }

    #[test]
    fn game_options_are_refused() {
        for arg in [
            "--bench",
            "--no-ai",
            "--ticks",
            "--map",
            "--save-map",
            "a.ron",
        ] {
            let args = ["x.ron", arg];
            assert_eq!(
                parse_strs(&args),
                Err(ArgError::Unknown(arg.into())),
                "{args:?}"
            );
        }
    }

    #[test]
    fn help_lists_every_option_and_points_to_the_game() {
        let text = usage();
        for flag in FLAGS {
            assert!(text.contains(flag), "usage is missing {flag}");
        }
        assert!(text.contains("game-client"));
        assert!(game_client::args::usage().contains("game-editor"));
    }
}
