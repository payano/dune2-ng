//! Command-line arguments.
//!
//! Parsed before the window opens, because they decide how the window is created.
//! Hand-rolled instead of using an argument-parsing crate: there are only a few options and
//! this keeps the dependency tree small.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

use crate::camera::Zoom;

/// Frames rendered before a screenshot is captured, unless `--frames` says otherwise.
/// More than one so the window manager has mapped and sized the window before the capture.
pub const DEFAULT_SCREENSHOT_FRAMES: u32 = 10;

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Run(Mode),
    Help,
}

/// How the client runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Normal interactive play.
    Play { fullscreen: bool, view: View },
    /// Render `frames` frames in a fixed-size window, save the last one as a PNG and exit.
    Screenshot {
        path: PathBuf,
        frames: u32,
        view: View,
    },
}

/// Where the camera starts. `None` means the default: the zoom for the screen's dpi, and the
/// map centre.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct View {
    pub zoom: Option<Zoom>,
    /// Tile to centre on.
    pub center: Option<(i32, i32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgError {
    Unknown(String),
    MissingValue(&'static str),
    Repeated(&'static str),
    InvalidFrames(String),
    FramesWithoutScreenshot,
    InvalidZoom(String),
    InvalidCenter(String),
}

impl fmt::Display for ArgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(arg) => write!(f, "unknown argument '{arg}'"),
            Self::MissingValue(flag) => write!(f, "{flag} needs a value"),
            Self::Repeated(flag) => write!(f, "{flag} given more than once"),
            Self::InvalidFrames(value) => {
                write!(f, "--frames must be a positive integer, got '{value}'")
            }
            Self::FramesWithoutScreenshot => write!(f, "--frames only applies to --screenshot"),
            Self::InvalidZoom(value) => {
                write!(f, "--zoom must be one of {}, got '{value}'", zoom_choices())
            }
            Self::InvalidCenter(value) => {
                write!(f, "--center must be two integers like 40,12, got '{value}'")
            }
        }
    }
}

impl std::error::Error for ArgError {}

/// Help text, printed for `--help` and after argument errors.
pub fn usage() -> String {
    let bin = env!("CARGO_BIN_NAME");
    format!(
        "\
Usage: {bin} [OPTIONS]

Options:
  --windowed            Start in a window instead of fullscreen
  --screenshot <PATH>   Render a fixed-size window, save the frame as PNG to PATH and exit
                        (implies --windowed)
  --frames <N>          Frames to render before the screenshot (default {DEFAULT_SCREENSHOT_FRAMES})
  --zoom <SCALE>        Start at SCALE screen pixels per art pixel, one of {zooms}
                        (default: 2 on normal-dpi screens)
  --center <X,Y>        Start centred on tile X,Y (default: the map centre)
  -h, --help            Show this help

Keys:
  WASD, arrow keys      Scroll (in fullscreen also: cursor at a screen edge)
  Middle mouse drag     Move the map
  Mouse wheel           Zoom toward the cursor
  F11, Alt+Enter        Toggle fullscreen
  Esc                   Quit
",
        zooms = zoom_choices(),
    )
}

/// The `--zoom` values, comma-separated.
fn zoom_choices() -> String {
    Zoom::all()
        .map(|zoom| zoom.art_scale().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Parses the arguments that follow the program name.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, ArgError> {
    let mut args = args.into_iter();
    let mut windowed = false;
    let mut screenshot: Option<PathBuf> = None;
    let mut frames: Option<u32> = None;
    let mut view = View::default();

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(Command::Help),
            Some("--windowed") => windowed = true,
            Some("--screenshot") => {
                const FLAG: &str = "--screenshot";
                let path = PathBuf::from(value(&mut args, FLAG)?);
                set_once(&mut screenshot, path, FLAG)?;
            }
            Some("--frames") => {
                const FLAG: &str = "--frames";
                let n = parse_frames(value(&mut args, FLAG)?)?;
                set_once(&mut frames, n, FLAG)?;
            }
            Some("--zoom") => {
                const FLAG: &str = "--zoom";
                let zoom = parse_zoom(value(&mut args, FLAG)?)?;
                set_once(&mut view.zoom, zoom, FLAG)?;
            }
            Some("--center") => {
                const FLAG: &str = "--center";
                let center = parse_center(value(&mut args, FLAG)?)?;
                set_once(&mut view.center, center, FLAG)?;
            }
            _ => return Err(ArgError::Unknown(arg.to_string_lossy().into_owned())),
        }
    }

    let mode = match (screenshot, frames) {
        (Some(path), frames) => Mode::Screenshot {
            path,
            frames: frames.unwrap_or(DEFAULT_SCREENSHOT_FRAMES),
            view,
        },
        (None, Some(_)) => return Err(ArgError::FramesWithoutScreenshot),
        (None, None) => Mode::Play {
            fullscreen: !windowed,
            view,
        },
    };
    Ok(Command::Run(mode))
}

/// Takes the value that follows `flag`. An empty value or another option counts as missing,
/// so `--screenshot --windowed` is an error rather than a file named `--windowed`.
fn value(
    args: &mut impl Iterator<Item = OsString>,
    flag: &'static str,
) -> Result<OsString, ArgError> {
    match args.next() {
        Some(v) if !v.is_empty() && !v.as_encoded_bytes().starts_with(b"--") => Ok(v),
        _ => Err(ArgError::MissingValue(flag)),
    }
}

fn set_once<T>(slot: &mut Option<T>, value: T, flag: &'static str) -> Result<(), ArgError> {
    if slot.replace(value).is_some() {
        return Err(ArgError::Repeated(flag));
    }
    Ok(())
}

fn parse_frames(value: OsString) -> Result<u32, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&n| n > 0)
        .ok_or_else(|| ArgError::InvalidFrames(value.to_string_lossy().into_owned()))
}

fn parse_zoom(value: OsString) -> Result<Zoom, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<f32>().ok())
        .and_then(Zoom::from_art_scale)
        .ok_or_else(|| ArgError::InvalidZoom(value.to_string_lossy().into_owned()))
}

/// Parses `X,Y` tile coordinates. Any integers are accepted; the camera clamps to the map.
fn parse_center(value: OsString) -> Result<(i32, i32), ArgError> {
    value
        .to_str()
        .and_then(|s| s.split_once(','))
        .and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)))
        .ok_or_else(|| ArgError::InvalidCenter(value.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_strs(args: &[&str]) -> Result<Command, ArgError> {
        parse(args.iter().map(OsString::from))
    }

    fn run(args: &[&str]) -> Mode {
        match parse_strs(args) {
            Ok(Command::Run(mode)) => mode,
            other => panic!("expected Run for {args:?}, got {other:?}"),
        }
    }

    fn screenshot(path: &str, frames: u32) -> Mode {
        Mode::Screenshot {
            path: PathBuf::from(path),
            frames,
            view: View::default(),
        }
    }

    fn play(fullscreen: bool) -> Mode {
        Mode::Play {
            fullscreen,
            view: View::default(),
        }
    }

    #[test]
    fn no_args_plays_fullscreen() {
        assert_eq!(run(&[]), play(true));
    }

    #[test]
    fn windowed_flag_disables_fullscreen() {
        assert_eq!(run(&["--windowed"]), play(false));
        assert_eq!(run(&["--windowed", "--windowed"]), play(false));
    }

    #[test]
    fn screenshot_uses_default_frames() {
        assert_eq!(
            run(&["--screenshot", "out.png"]),
            screenshot("out.png", DEFAULT_SCREENSHOT_FRAMES)
        );
    }

    #[test]
    fn screenshot_accepts_frames_in_any_order_and_redundant_windowed() {
        let expected = screenshot("shots/a.png", 3);
        assert_eq!(
            run(&["--screenshot", "shots/a.png", "--frames", "3"]),
            expected
        );
        assert_eq!(
            run(&["--frames", "3", "--screenshot", "shots/a.png"]),
            expected
        );
        assert_eq!(
            run(&["--windowed", "--screenshot", "shots/a.png", "--frames", "3"]),
            expected
        );
    }

    #[test]
    fn help_wins_over_other_arguments() {
        assert_eq!(parse_strs(&["--help"]), Ok(Command::Help));
        assert_eq!(parse_strs(&["--windowed", "-h"]), Ok(Command::Help));
    }

    #[test]
    fn unknown_argument_is_rejected() {
        assert_eq!(
            parse_strs(&["--fullscreen"]),
            Err(ArgError::Unknown("--fullscreen".into()))
        );
        assert_eq!(
            parse_strs(&["--screenshot=out.png"]),
            Err(ArgError::Unknown("--screenshot=out.png".into()))
        );
    }

    #[test]
    fn missing_value_is_rejected() {
        assert_eq!(
            parse_strs(&["--screenshot"]),
            Err(ArgError::MissingValue("--screenshot"))
        );
        assert_eq!(
            parse_strs(&["--screenshot", ""]),
            Err(ArgError::MissingValue("--screenshot"))
        );
        assert_eq!(
            parse_strs(&["--screenshot", "--windowed"]),
            Err(ArgError::MissingValue("--screenshot"))
        );
        assert_eq!(
            parse_strs(&["--screenshot", "a.png", "--frames"]),
            Err(ArgError::MissingValue("--frames"))
        );
    }

    #[test]
    fn repeated_value_option_is_rejected() {
        assert_eq!(
            parse_strs(&["--screenshot", "a.png", "--screenshot", "b.png"]),
            Err(ArgError::Repeated("--screenshot"))
        );
        assert_eq!(
            parse_strs(&["--screenshot", "a.png", "--frames", "1", "--frames", "2"]),
            Err(ArgError::Repeated("--frames"))
        );
    }

    #[test]
    fn frames_must_be_a_positive_integer() {
        for bad in ["0", "-1", "abc", "1.5", "99999999999"] {
            assert_eq!(
                parse_strs(&["--screenshot", "a.png", "--frames", bad]),
                Err(ArgError::InvalidFrames(bad.into())),
                "--frames {bad}"
            );
        }
    }

    #[test]
    fn frames_without_screenshot_is_rejected() {
        assert_eq!(
            parse_strs(&["--frames", "5"]),
            Err(ArgError::FramesWithoutScreenshot)
        );
    }

    #[cfg(unix)]
    #[test]
    fn screenshot_path_need_not_be_utf8() {
        use std::os::unix::ffi::OsStringExt;
        let path = OsString::from_vec(b"shot-\xff.png".to_vec());
        let args = [OsString::from("--screenshot"), path.clone()];
        assert_eq!(
            parse(args),
            Ok(Command::Run(Mode::Screenshot {
                path: PathBuf::from(path),
                frames: DEFAULT_SCREENSHOT_FRAMES,
                view: View::default(),
            }))
        );
    }

    #[test]
    fn usage_mentions_every_option() {
        let text = usage();
        for option in [
            "--windowed",
            "--screenshot",
            "--frames",
            "--zoom",
            "--center",
            "--help",
        ] {
            assert!(text.contains(option), "usage is missing {option}");
        }
        assert!(text.contains("0.25, 0.5, 1, 2, 3, 4, 6"), "{text}");
    }

    #[test]
    fn view_options_apply_to_both_modes() {
        let view = View {
            zoom: Zoom::from_art_scale(0.25),
            center: Some((40, -3)),
        };
        assert_eq!(
            run(&["--zoom", "0.25", "--center", "40,-3"]),
            Mode::Play {
                fullscreen: true,
                view
            }
        );
        assert_eq!(
            run(&[
                "--center",
                "40,-3",
                "--screenshot",
                "a.png",
                "--zoom",
                "0.25"
            ]),
            Mode::Screenshot {
                path: PathBuf::from("a.png"),
                frames: DEFAULT_SCREENSHOT_FRAMES,
                view
            }
        );
        let Mode::Play { view, .. } = run(&["--zoom", "6"]) else {
            panic!("expected Play");
        };
        assert_eq!(view.zoom.map(Zoom::px_per_tile), Some(96));
        assert_eq!(view.center, None);
    }

    #[test]
    fn zoom_must_be_a_zoom_step() {
        for bad in ["1.5", "0", "8", "two", "NaN"] {
            assert_eq!(
                parse_strs(&["--zoom", bad]),
                Err(ArgError::InvalidZoom(bad.into())),
                "--zoom {bad}"
            );
        }
        let message = ArgError::InvalidZoom("8".into()).to_string();
        assert!(message.contains("0.25, 0.5, 1, 2, 3, 4, 6"), "{message}");
    }

    #[test]
    fn center_must_be_two_integers() {
        for bad in ["40", "40,", ",3", "4.5,3", "1,2,3", "a,b", "40;3"] {
            assert_eq!(
                parse_strs(&["--center", bad]),
                Err(ArgError::InvalidCenter(bad.into())),
                "--center {bad}"
            );
        }
    }

    #[test]
    fn repeated_view_options_are_rejected() {
        assert_eq!(
            parse_strs(&["--zoom", "1", "--zoom", "2"]),
            Err(ArgError::Repeated("--zoom"))
        );
        assert_eq!(
            parse_strs(&["--center", "1,1", "--center", "2,2"]),
            Err(ArgError::Repeated("--center"))
        );
    }
}
