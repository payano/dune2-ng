//! Command-line arguments.
//!
//! Parsed before the window opens, because they decide how the window is created.
//! Hand-rolled instead of using an argument-parsing crate: there are only a few options and
//! this keeps the dependency tree small.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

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
    Play { fullscreen: bool },
    /// Render `frames` frames in a fixed-size window, save the last one as a PNG and exit.
    Screenshot { path: PathBuf, frames: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgError {
    Unknown(String),
    MissingValue(&'static str),
    Repeated(&'static str),
    InvalidFrames(String),
    FramesWithoutScreenshot,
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
  -h, --help            Show this help

Keys:
  F11, Alt+Enter        Toggle fullscreen
  Esc                   Quit
"
    )
}

/// Parses the arguments that follow the program name.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, ArgError> {
    let mut args = args.into_iter();
    let mut windowed = false;
    let mut screenshot: Option<PathBuf> = None;
    let mut frames: Option<u32> = None;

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
            _ => return Err(ArgError::Unknown(arg.to_string_lossy().into_owned())),
        }
    }

    let mode = match (screenshot, frames) {
        (Some(path), frames) => Mode::Screenshot {
            path,
            frames: frames.unwrap_or(DEFAULT_SCREENSHOT_FRAMES),
        },
        (None, Some(_)) => return Err(ArgError::FramesWithoutScreenshot),
        (None, None) => Mode::Play {
            fullscreen: !windowed,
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
        }
    }

    #[test]
    fn no_args_plays_fullscreen() {
        assert_eq!(run(&[]), Mode::Play { fullscreen: true });
    }

    #[test]
    fn windowed_flag_disables_fullscreen() {
        assert_eq!(run(&["--windowed"]), Mode::Play { fullscreen: false });
        assert_eq!(
            run(&["--windowed", "--windowed"]),
            Mode::Play { fullscreen: false }
        );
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
            }))
        );
    }

    #[test]
    fn usage_mentions_every_option() {
        let text = usage();
        for option in ["--windowed", "--screenshot", "--frames", "--help"] {
            assert!(text.contains(option), "usage is missing {option}");
        }
    }
}
