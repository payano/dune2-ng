//! Command-line arguments of the game (`game-client`).
//!
//! Parsed before the window opens, because they decide how the window is created.
//! Hand-rolled instead of using an argument-parsing crate: there are only a few options and
//! this keeps the dependency tree small. The value parsers ([`value`], [`parse_seed`], ...) are
//! shared with the editor program, which parses its own, smaller command line.

mod staging;
mod values;

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

use crate::camera::{DEFAULT_DISTANCE, MAX_DISTANCE, MIN_DISTANCE};
use crate::terrain::LEVELS;
use game_data::Difficulty;
use staging::STAGING_FLAGS;
pub use staging::{GhostSpec, Staging};
use values::{parse_difficulty, parse_render_scale, parse_size, parse_terrain_level, parse_yaw};
pub use values::{
    parse_frames, parse_pick, parse_seed, parse_tile, parse_zoom, path, set_once, tile, value,
};

/// Frames rendered before a screenshot is captured, unless `--frames` says otherwise.
/// More than one so shadows and other effects that build up over frames have settled.
pub const DEFAULT_SCREENSHOT_FRAMES: u32 = 10;

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Run the game in `mode` on the `game` set up.
    Run {
        mode: Mode,
        game: Game,
    },
    /// Write the map the game would start on (from `--map`, or generated from `--seed`) to
    /// `path` and exit.
    SaveMap {
        path: PathBuf,
        map: Option<PathBuf>,
        seed: Option<u64>,
    },
    Help,
}

/// How a program runs: in a window, or rendering one screenshot offscreen. Shared by the game
/// and the editor program.
#[derive(Debug, Clone, PartialEq)]
pub enum Mode {
    /// Normal interactive play.
    Play { fullscreen: bool, view: View },
    /// Measure frame times under several rendering settings in turn, print them and exit.
    /// With `size`, the game is drawn offscreen at that many pixels instead of into the window
    /// (to measure a screen size the machine has no screen for).
    Bench {
        fullscreen: bool,
        view: View,
        size: Option<(u32, u32)>,
    },
    /// Render `frames` frames offscreen at a fixed size, save the last one as a PNG and exit;
    /// with what to set up for it first.
    Screenshot {
        path: PathBuf,
        frames: u32,
        view: View,
        /// Boxed: much larger than the other modes.
        staging: Box<Staging>,
    },
}

impl Mode {
    /// What the window starts showing, in any mode.
    pub fn view(&self) -> &View {
        match self {
            Mode::Play { view, .. } | Mode::Bench { view, .. } | Mode::Screenshot { view, .. } => {
                view
            }
        }
    }

    /// What a screenshot sets up before its first frame; `None` outside screenshot mode.
    pub fn staging(&self) -> Option<&Staging> {
        match self {
            Mode::Screenshot { staging, .. } => Some(staging),
            Mode::Play { .. } | Mode::Bench { .. } => None,
        }
    }
}

/// What the window starts showing. `None` means the default: [`DEFAULT_DISTANCE`] from the map
/// centre, terrain detail chosen by distance.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct View {
    /// Camera distance from its focus, in tiles.
    pub distance: Option<f32>,
    /// Tile to centre on.
    pub centre: Option<(i32, i32)>,
    /// Compass direction to look in, degrees clockwise from north.
    pub yaw: Option<f32>,
    /// Draw all terrain at this level of detail (0 finest), for comparing levels.
    pub terrain_level: Option<usize>,
    /// Start with the debug panel open (F1 switches it).
    pub debug_panel: bool,
    /// Draw the 3D scene at this render scale instead of the default, auto (F12 switches it).
    pub render_scale: Option<crate::camera::scale::RenderScale>,
}

/// The game to set up: the game program's own options, in any mode.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Game {
    /// A map file to play instead of a generated map.
    pub map: Option<PathBuf>,
    /// The seed of the first map (unless `map` is given) and of the simulation.
    pub seed: Option<u64>,
    /// Start with the fog of war off (F2 switches it).
    pub no_fog: bool,
    /// Play mode: no computer opponent (player 1 stays idle).
    pub no_ai: bool,
    /// How strong the computer players are; `None` for the default level.
    pub difficulty: Option<Difficulty>,
    /// A game without storms ([`World::set_storms`](game_core::World::set_storms)).
    pub no_storms: bool,
}

/// Why a command line was refused. The `Invalid…` variants hold the text given, the others the
/// argument's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgError {
    Unknown(String),
    MissingValue(&'static str),
    Repeated(&'static str),
    /// A flag that only applies to `--screenshot`, without it.
    NeedsScreenshot(&'static str),
    /// A flag (`.0`) that only applies together with another (`.1`), without it.
    Needs(&'static str, &'static str),
    BenchWithScreenshot,
    SaveMapWithMode,
    InvalidFrames(String),
    InvalidZoom(String),
    /// A flag (`.0`) whose value must be a tile, `X,Y`.
    InvalidTile(&'static str, String),
    InvalidYaw(String),
    InvalidTerrainLevel(String),
    InvalidSize(String),
    InvalidRenderScale(String),
    InvalidPick(String),
    InvalidSelect(String),
    InvalidGhost(String),
    InvalidPlace(String),
    InvalidSpawn(String),
    InvalidConstruct(String),
    InvalidTicks(String),
    InvalidAi(String),
    InvalidProduce(String),
    InvalidDifficulty(String),
    InvalidSeed(String),
}

impl fmt::Display for ArgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(arg) => write!(f, "unknown argument '{arg}'"),
            Self::MissingValue(flag) => write!(f, "{flag} needs a value"),
            Self::Repeated(flag) => write!(f, "{flag} given more than once"),
            Self::NeedsScreenshot(flag) => write!(f, "{flag} only applies to --screenshot"),
            Self::Needs(flag, other) => write!(f, "{flag} needs {other}"),
            Self::BenchWithScreenshot => write!(f, "--bench and --screenshot cannot be combined"),
            Self::SaveMapWithMode => {
                write!(
                    f,
                    "--save-map cannot be combined with --screenshot or --bench"
                )
            }
            Self::InvalidFrames(value) => {
                write!(f, "--frames must be a positive integer, got '{value}'")
            }
            Self::InvalidZoom(value) => {
                write!(
                    f,
                    "--zoom must be a distance from {MIN_DISTANCE} to {MAX_DISTANCE} tiles, got '{value}'"
                )
            }
            Self::InvalidTile(flag, value) => {
                write!(f, "{flag} must be two integers like 40,12, got '{value}'")
            }
            Self::InvalidYaw(value) => {
                write!(f, "--yaw must be an angle in degrees, got '{value}'")
            }
            Self::InvalidTerrainLevel(value) => {
                write!(
                    f,
                    "--terrain-lod must be a level from 0 to {}, got '{value}'",
                    LEVELS - 1
                )
            }
            Self::InvalidSize(value) => {
                write!(
                    f,
                    "--size must be a width and height like 3440x1440, each from {} to {}, got '{value}'",
                    values::MIN_SIZE,
                    values::MAX_SIZE
                )
            }
            Self::InvalidRenderScale(value) => {
                write!(
                    f,
                    "--render-scale must be auto or a percentage from {} to 100, got '{value}'",
                    values::MIN_SCALE
                )
            }
            Self::InvalidPick(value) => {
                write!(
                    f,
                    "--pick must be a pixel like 800,450 inside the {}x{} screenshot, got '{value}'",
                    crate::screenshot::WIDTH,
                    crate::screenshot::HEIGHT
                )
            }
            Self::InvalidSelect(value) => {
                write!(
                    f,
                    "--select must be two pixels like 600,300,1000,600 inside the {}x{} screenshot, got '{value}'",
                    crate::screenshot::WIDTH,
                    crate::screenshot::HEIGHT
                )
            }
            Self::InvalidGhost(value) => write!(
                f,
                "--ghost must be a building name and a tile like power_plant,40,12, got '{value}'"
            ),
            Self::InvalidPlace(value) => write!(
                f,
                "--place must be a building name and a tile like factory,40,12, got '{value}'"
            ),
            Self::InvalidSpawn(value) => write!(
                f,
                "--spawn must be a unit name, a player and a tile like tank,1,40,12, got '{value}'"
            ),
            Self::InvalidConstruct(value) => {
                write!(
                    f,
                    "--construct must be a percent from 0 to 100, got '{value}'"
                )
            }
            Self::InvalidTicks(value) => {
                write!(f, "--ticks must be a non-negative integer, got '{value}'")
            }
            Self::InvalidAi(value) => write!(
                f,
                "--ai must be player numbers separated by commas like 0 or 0,1, got '{value}'"
            ),
            Self::InvalidProduce(value) => write!(
                f,
                "--produce must be type names separated by commas like power_plant,tank, got '{value}'"
            ),
            Self::InvalidDifficulty(value) => write!(
                f,
                "--difficulty must be {}, got '{value}'",
                Difficulty::ALL.map(Difficulty::name).join(" or ")
            ),
            Self::InvalidSeed(value) => write!(
                f,
                "--seed must be a whole number from 0 to 2^64 - 1, in decimal or in hex like \
                 0x1f, got '{value}'"
            ),
        }
    }
}

impl std::error::Error for ArgError {}

/// The game's options that take no value or one value, as matched in [`parse`].
const FLAGS: [&str; 32] = [
    "-h",
    "--help",
    "--windowed",
    "--bench",
    "--size",
    "--no-fog",
    "--debug-panel",
    "--no-ai",
    "--difficulty",
    "--no-storms",
    "--screenshot",
    "--frames",
    "--map",
    "--save-map",
    "--seed",
    "--zoom",
    "--center",
    "--yaw",
    "--terrain-lod",
    "--render-scale",
    "--pick",
    "--select",
    "--ghost",
    "--ticks",
    "--ai",
    "--produce",
    "--rally",
    "--ping",
    "--place",
    "--spawn",
    "--order",
    "--construct",
];

/// `arg` as one of `flags`, with the `'static` name errors carry.
pub fn known_flag(arg: &OsString, flags: &[&'static str]) -> Option<&'static str> {
    let arg = arg.to_str()?;
    flags.iter().copied().find(|&flag| flag == arg)
}

/// Help text, printed for `--help` and after argument errors.
pub fn usage() -> String {
    format!(
        "\
Usage: game-client [OPTIONS]

Options:
  --windowed            Start in a window instead of fullscreen
  --bench               Measure frame and GPU times with the F5-F10 debug settings switched
                        in turn (vsync off if the driver allows, about a minute), print a
                        table and exit. Zoomed fully out unless --zoom is given
  --size <W>x<H>        With --bench: draw the game offscreen at W x H pixels (like
                        3440x1440) instead of into the window, to measure a screen size this
                        machine has no screen for
  --screenshot <PATH>   Render {width}x{height} offscreen (no window), save it as PNG to PATH
                        and exit
  --frames <N>          Frames to render before the screenshot (default {DEFAULT_SCREENSHOT_FRAMES})
  --zoom <DIST>         Start with the camera DIST tiles from the point it looks at,
                        {MIN_DISTANCE} to {MAX_DISTANCE} (default {DEFAULT_DISTANCE})
  --center <X,Y>        Start looking at tile X,Y (default: the map centre)
  --yaw <DEG>           Start looking DEG degrees clockwise from north (default 0, north)
  --terrain-lod <N>     Draw all terrain at detail level N, 0 (finest) to {max_level}, instead
                        of choosing by distance
  --render-scale <S>    Draw the 3D scene at render scale S: auto (full resolution up to
                        1920x1200 pixels, fewer on larger screens; the default) or a
                        percentage of the screen's size, {min_scale} to 100 (F12 switches it)
  --no-fog              Start with the fog of war off: the whole map shows (F2 switches it)
  --debug-panel         Start with the debug panel open (F1 switches it)
  --no-ai               No computer opponent: the other player's base stands idle
  --difficulty <LEVEL>  How strong computer players are: easy, medium (the default) or hard.
                        They differ in how well they play; none gets extra credits or sees
                        through the fog
  --no-storms           A game without storms (they otherwise cross the map now and then,
                        hurting everything under them)
  --map <PATH>          Play the map file PATH (see assets/maps) instead of a generated map
  --seed <N>            Seed of the generated map and the simulation (default 0; the F3
                        overlay shows the current one); decimal or hex like 0x1f
  --save-map <PATH>     Write the map the game would start on (generated from --seed, or
                        --map) to the map file PATH and exit, to keep or edit it
  --pick <X,Y>          With --screenshot: pick at pixel X,Y as if the cursor were there,
                        mark the terrain point (yellow) or unit (magenta) hit and log it
  --select <X0,Y0,X1,Y1>
                        With --screenshot: select the units inside this pixel box as if it
                        had been dragged, and draw the box
  --ghost <NAME,X,Y[,X2,Y2]>
                        With --screenshot: show the placement preview of building NAME (from
                        assets/data/buildings.ron) with its north-west tile at X,Y: green if
                        player 0 may build there, red if not. For a wall, X2,Y2 shows the
                        line dragged from X,Y to there
  --ticks <N>           With --screenshot: run the simulation N ticks (20 per second of
                        game time, no orders) before rendering
  --ai <P,...>          With --ticks: these players play as computer opponents while the
                        ticks run (for example --ai 1 --ticks 12000 plays a game against
                        an idle player 0 to its end)
  --produce <NAME,...>  With --screenshot: queue these units and buildings for player 0 at
                        the start, before --ticks run
  --rally <X,Y>         With --screenshot: set the rally point of player 0's first producer
                        to tile X,Y at the start
  --ping <X,Y>          With --screenshot: show a ping on tile X,Y (it does not fade)
  --place <NAME,X,Y>    With --screenshot: give player 0 a building NAME with its north-west
                        tile at X,Y at the start (repeatable; no distance rule)
  --spawn <NAME,P,X,Y>  With --screenshot: add a unit NAME of player P on tile X,Y at the
                        start (repeatable)
  --construct <PCT>     With --place: show the placed buildings under construction, PCT
                        percent done (0 to 100)
  --order <X,Y>         With --select: right-click tile X,Y with the selected units, as in
                        play (repeatable: later ones are queued, as with Shift)
  -h, --help            Show this help

Keys:
  Left click            Select a unit (Shift: add or remove it); on the ground: select none
  Left drag             Select the units in the box (Shift: add them)
  Right click           Order the selected units: on ground, move there in formation; on
                        ore, harvesters harvest; on your refinery, harvesters unload; on an
                        enemy unit or building, armed units attack it (others move there).
                        Shift+right click: queue it after their orders (the planned route
                        shows while Shift is held)
  F, then left click    Attack-move there: armed units fight what they meet on the way
                        (right click or Esc: cancel)
  H                     Armed units guard where they stand: they chase enemies that come
                        near and return (Shift: guard where their orders end)
  Ctrl+1..0             Save the selection as a control group
  Shift+1..0            Add the selection to a control group
  1..0                  Select a control group; twice quickly: also look at it
  Ctrl+left click, G    Ping the ground there (also Ctrl+click on the minimap)
  Space                 Move the camera to the latest ping
  Minimap               Bottom left. Left click or drag: look there. Right click: move the
                        selected units there
  Selection panel       Bottom centre, with units selected. Left click on a type: keep only
                        that type; Shift+click: drop it
  Production panel      Bottom right. Left click: queue one more, or place a READY building
                        (the preview follows the cursor, green: allowed, red: not; left
                        click builds, right click or Esc stops placing). Right click: cancel
                        the last one queued (refunded). Wall: drag a line on the ground,
                        one segment paid per tile (stays on until right click or Esc).
                        Rally, then a left click on the ground: where new units go; right
                        click on Rally clears it
  P                     Pause and resume
  - / +                 Game speed slower / faster, 0.5x to 8x (also on the keypad)
  R                     Start over on a new random map
  WASD, arrow keys      Scroll (also: cursor at the screen edge)
  Middle drag           Grab and drag the map
  Mouse wheel           Zoom toward the cursor
  Q / E                 Turn the view left / right
  Alt+drag              Turn the view (left or middle button)
  Home                  Face north again
  F1                    Show or hide the debug panel: rendering settings, fog, tick, checksum
  F2                    Debug: fog of war off and on (off shows the whole map)
  F3                    Show or hide the debug overlay: frame times, tick, speed, seed,
                        checksum, selection, credits, terrain triangles
  F4                    Debug: mark the terrain point or unit under the cursor
  F5 / F6 / F7          Debug: shadows / ore crystals / anti-aliasing on and off
  F8                    Debug: terrain detail auto, then forced to each level
  F9 / F10              Debug: soft shadow edges / terrain shader detail on and off
  F11, Alt+Enter        Toggle fullscreen
  Esc                   Stop placing a building or choosing a rally point; otherwise quit

The map editor and unit designer are a program of their own: game-editor --help.
",
        width = crate::screenshot::WIDTH,
        height = crate::screenshot::HEIGHT,
        max_level = LEVELS - 1,
        min_scale = values::MIN_SCALE,
    )
}

/// Parses the arguments that follow the program name.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, ArgError> {
    let mut args = args.into_iter();
    let mut options = Options::default();
    while let Some(arg) = args.next() {
        let Some(flag) = known_flag(&arg, &FLAGS) else {
            return Err(ArgError::Unknown(arg.to_string_lossy().into_owned()));
        };
        if matches!(flag, "-h" | "--help") {
            return Ok(Command::Help);
        }
        options.take(flag, &mut args)?;
    }
    options.command()
}

/// The options given, before they are checked against each other.
#[derive(Default)]
struct Options {
    windowed: bool,
    bench: bool,
    size: Option<(u32, u32)>,
    screenshot: Option<PathBuf>,
    frames: Option<u32>,
    save_map: Option<PathBuf>,
    view: View,
    game: Game,
    staging: Staging,
    /// The first option given that only applies to `--screenshot`.
    screenshot_only: Option<&'static str>,
}

impl Options {
    /// Takes the option `flag`, with its value from `args` if it has one.
    fn take(
        &mut self,
        flag: &'static str,
        args: &mut impl Iterator<Item = OsString>,
    ) -> Result<(), ArgError> {
        if flag == "--frames" || STAGING_FLAGS.contains(&flag) {
            self.screenshot_only.get_or_insert(flag);
        }
        let (view, game) = (&mut self.view, &mut self.game);
        match flag {
            "--windowed" => self.windowed = true,
            "--bench" => self.bench = true,
            "--no-fog" => game.no_fog = true,
            "--no-ai" => game.no_ai = true,
            "--no-storms" => game.no_storms = true,
            "--debug-panel" => view.debug_panel = true,
            "--size" => set_once(&mut self.size, parse_size(value(args, flag)?)?, flag)?,
            "--screenshot" => set_once(&mut self.screenshot, path(args, flag)?, flag)?,
            "--frames" => set_once(&mut self.frames, parse_frames(value(args, flag)?)?, flag)?,
            "--save-map" => set_once(&mut self.save_map, path(args, flag)?, flag)?,
            "--map" => set_once(&mut game.map, path(args, flag)?, flag)?,
            "--seed" => set_once(&mut game.seed, parse_seed(value(args, flag)?)?, flag)?,
            "--difficulty" => {
                let difficulty = parse_difficulty(value(args, flag)?)?;
                set_once(&mut game.difficulty, difficulty, flag)?;
            }
            "--zoom" => set_once(&mut view.distance, parse_zoom(value(args, flag)?)?, flag)?,
            "--center" => set_once(&mut view.centre, tile(args, flag)?, flag)?,
            "--yaw" => set_once(&mut view.yaw, parse_yaw(value(args, flag)?)?, flag)?,
            "--render-scale" => {
                let scale = parse_render_scale(value(args, flag)?)?;
                set_once(&mut view.render_scale, scale, flag)?;
            }
            "--terrain-lod" => {
                let level = parse_terrain_level(value(args, flag)?)?;
                set_once(&mut view.terrain_level, level, flag)?;
            }
            _ if STAGING_FLAGS.contains(&flag) => self.staging.take(flag, args)?,
            _ => unreachable!("{flag} is in FLAGS but not handled"),
        }
        Ok(())
    }

    /// What the options ask for together, or why they do not go together.
    fn command(self) -> Result<Command, ArgError> {
        if self.bench && self.screenshot.is_some() {
            return Err(ArgError::BenchWithScreenshot);
        }
        if self.size.is_some() && !self.bench {
            return Err(ArgError::Needs("--size", "--bench"));
        }
        if let Some(path) = self.save_map {
            if self.bench || self.screenshot.is_some() {
                return Err(ArgError::SaveMapWithMode);
            }
            return Ok(Command::SaveMap {
                path,
                map: self.game.map,
                seed: self.game.seed,
            });
        }
        let (view, fullscreen) = (self.view, !self.windowed);
        let mode = if let Some(path) = self.screenshot {
            self.staging.check()?;
            Mode::Screenshot {
                path,
                frames: self.frames.unwrap_or(DEFAULT_SCREENSHOT_FRAMES),
                view,
                staging: Box::new(self.staging),
            }
        } else if let Some(flag) = self.screenshot_only {
            return Err(ArgError::NeedsScreenshot(flag));
        } else if self.bench {
            Mode::Bench {
                fullscreen,
                view,
                size: self.size,
            }
        } else {
            Mode::Play { fullscreen, view }
        };
        Ok(Command::Run {
            mode,
            game: self.game,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_strs(args: &[&str]) -> Result<Command, ArgError> {
        parse(args.iter().map(OsString::from))
    }

    fn run_game(args: &[&str]) -> (Mode, Game) {
        match parse_strs(args) {
            Ok(Command::Run { mode, game }) => (mode, game),
            other => panic!("expected Run for {args:?}, got {other:?}"),
        }
    }

    fn run(args: &[&str]) -> Mode {
        run_game(args).0
    }

    fn game(args: &[&str]) -> Game {
        run_game(args).1
    }

    /// The staging of a screenshot of `a.png` with `args` added.
    pub(super) fn staged(args: &[&str]) -> Staging {
        let args: Vec<&str> = ["--screenshot", "a.png"]
            .iter()
            .chain(args)
            .copied()
            .collect();
        run(&args).staging().cloned().expect("screenshot mode")
    }

    /// The error for a screenshot of `a.png` with `args` added.
    pub(super) fn staged_err(args: &[&str]) -> ArgError {
        let args: Vec<&str> = ["--screenshot", "a.png"]
            .iter()
            .chain(args)
            .copied()
            .collect();
        parse_strs(&args).expect_err("an error")
    }

    fn screenshot(path: &str, frames: u32) -> Mode {
        Mode::Screenshot {
            path: PathBuf::from(path),
            frames,
            view: View::default(),
            staging: Box::default(),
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
        assert_eq!(run_game(&[]), (play(true), Game::default()));
    }

    #[test]
    fn difficulty_is_one_of_the_levels() {
        assert_eq!(game(&[]).difficulty, None);
        for level in Difficulty::ALL {
            let game = game(&["--difficulty", level.name()]);
            assert_eq!(game.difficulty, Some(level));
        }
        let error = parse_strs(&["--difficulty", "brutal"]).expect_err("no such level");
        assert_eq!(error, ArgError::InvalidDifficulty("brutal".into()));
        for level in Difficulty::ALL {
            assert!(error.to_string().contains(level.name()), "{error}");
        }
        assert_eq!(
            parse_strs(&["--difficulty", "easy", "--difficulty", "hard"]),
            Err(ArgError::Repeated("--difficulty"))
        );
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
        for arg in [
            "--fullscreen",
            "--screenshot=out.png",
            "--editor",
            "--designer",
        ] {
            assert_eq!(parse_strs(&[arg]), Err(ArgError::Unknown(arg.into())));
        }
    }

    #[test]
    fn every_flag_is_handled_and_every_staging_flag_is_a_flag() {
        // An unhandled flag would hit `unreachable!`; one without a value is missing it.
        for flag in FLAGS {
            let _ = parse_strs(&[flag]);
        }
        for flag in STAGING_FLAGS {
            assert!(FLAGS.contains(&flag), "{flag}");
        }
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
            staged_err(&["--frames"]),
            ArgError::MissingValue("--frames")
        );
    }

    #[test]
    fn repeated_value_option_is_rejected() {
        assert_eq!(
            staged_err(&["--screenshot", "b.png"]),
            ArgError::Repeated("--screenshot")
        );
        assert_eq!(
            staged_err(&["--frames", "1", "--frames", "2"]),
            ArgError::Repeated("--frames")
        );
    }

    #[test]
    fn frames_must_be_a_positive_integer() {
        for bad in ["0", "-1", "abc", "1.5", "99999999999"] {
            assert_eq!(
                staged_err(&["--frames", bad]),
                ArgError::InvalidFrames(bad.into()),
                "--frames {bad}"
            );
        }
    }

    #[test]
    fn screenshot_only_options_need_a_screenshot() {
        for args in [
            &["--frames", "5"][..],
            &["--pick", "1,1"],
            &["--select", "1,1,2,2"],
            &["--ghost", "a,1,2"],
            &["--ticks", "5"],
            &["--ai", "1"],
            &["--produce", "tank"],
            &["--rally", "1,2"],
            &["--ping", "1,2"],
            &["--place", "factory,4,5"],
            &["--spawn", "tank,1,4,5"],
            &["--order", "4,5"],
            &["--construct", "40"],
        ] {
            assert_eq!(
                parse_strs(args),
                Err(ArgError::NeedsScreenshot(args[0])),
                "{args:?}"
            );
        }
        // The first one given is named.
        assert_eq!(
            parse_strs(&["--windowed", "--ping", "1,2", "--pick", "1,1"]),
            Err(ArgError::NeedsScreenshot("--ping"))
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
            Ok(Command::Run {
                mode: Mode::Screenshot {
                    path: PathBuf::from(path),
                    frames: DEFAULT_SCREENSHOT_FRAMES,
                    view: View::default(),
                    staging: Box::default(),
                },
                game: Game::default(),
            })
        );
    }

    #[test]
    fn usage_mentions_every_option() {
        let text = usage();
        for flag in FLAGS {
            assert!(text.contains(flag), "usage is missing {flag}");
        }
        assert!(text.contains("5 to 150 (default 40)"), "{text}");
    }

    #[test]
    fn game_switches_apply_in_any_mode() {
        let off = game(&["--no-fog", "--no-ai", "--no-storms"]);
        assert!(off.no_fog && off.no_ai && off.no_storms);
        let shot = game(&["--screenshot", "a.png", "--no-fog"]);
        assert!(shot.no_fog && !shot.no_ai && !shot.no_storms);
        assert_eq!(game(&[]), Game::default());
    }

    #[test]
    fn debug_panel_starts_the_panel_open() {
        assert!(
            run(&["--screenshot", "a.png", "--debug-panel"])
                .view()
                .debug_panel
        );
        assert!(!run(&[]).view().debug_panel);
    }

    #[test]
    fn view_options_apply_to_every_mode() {
        let view = View {
            distance: Some(12.5),
            centre: Some((40, -3)),
            ..View::default()
        };
        assert_eq!(
            run(&["--zoom", "12.5", "--center", "40,-3"]),
            Mode::Play {
                fullscreen: true,
                view: view.clone()
            }
        );
        assert_eq!(
            run(&[
                "--center",
                "40,-3",
                "--screenshot",
                "a.png",
                "--zoom",
                "12.5"
            ]),
            Mode::Screenshot {
                path: PathBuf::from("a.png"),
                frames: DEFAULT_SCREENSHOT_FRAMES,
                view,
                staging: Box::default(),
            }
        );
        let far = run(&["--zoom", "150"]);
        assert_eq!(far.view().distance, Some(150.0));
        assert_eq!(far.view().centre, None);
    }

    #[test]
    fn zoom_must_be_a_distance_in_range() {
        for bad in ["4.9", "0", "-10", "150.5", "two", "NaN", "inf"] {
            assert_eq!(
                parse_strs(&["--zoom", bad]),
                Err(ArgError::InvalidZoom(bad.into())),
                "--zoom {bad}"
            );
        }
        let message = ArgError::InvalidZoom("8".into()).to_string();
        assert!(message.contains("from 5 to 150 tiles"), "{message}");
    }

    #[test]
    fn tiles_must_be_two_integers() {
        for bad in ["40", "40,", ",3", "4.5,3", "1,2,3", "a,b", "40;3"] {
            assert_eq!(
                parse_strs(&["--center", bad]),
                Err(ArgError::InvalidTile("--center", bad.into())),
                "--center {bad}"
            );
        }
        assert_eq!(
            staged_err(&["--rally", "4"]),
            ArgError::InvalidTile("--rally", "4".into())
        );
        assert_eq!(
            staged_err(&["--ping", "x"]),
            ArgError::InvalidTile("--ping", "x".into())
        );
        assert_eq!(
            staged_err(&["--select", "1,1,2,2", "--order", "4"]),
            ArgError::InvalidTile("--order", "4".into())
        );
        let message = ArgError::InvalidTile("--ping", "x".into()).to_string();
        assert!(
            message.starts_with("--ping must be two integers"),
            "{message}"
        );
    }

    #[test]
    fn yaw_is_parsed_and_checked() {
        assert_eq!(run(&["--yaw", "-45.5"]).view().yaw, Some(-45.5));
        for bad in ["east", "NaN", "inf", "1,2"] {
            assert_eq!(
                parse_strs(&["--yaw", bad]),
                Err(ArgError::InvalidYaw(bad.into())),
                "--yaw {bad}"
            );
        }
        assert_eq!(
            parse_strs(&["--yaw", "1", "--yaw", "2"]),
            Err(ArgError::Repeated("--yaw"))
        );
    }

    #[test]
    fn terrain_level_is_parsed_and_checked() {
        assert_eq!(
            run(&["--screenshot", "a.png", "--terrain-lod", "2"])
                .view()
                .terrain_level,
            Some(2)
        );
        for bad in ["3", "-1", "x"] {
            assert_eq!(
                parse_strs(&["--terrain-lod", bad]),
                Err(ArgError::InvalidTerrainLevel(bad.into())),
                "--terrain-lod {bad}"
            );
        }
    }

    #[test]
    fn bench_takes_window_and_view_options() {
        assert_eq!(
            run(&["--bench", "--windowed", "--zoom", "60"]),
            Mode::Bench {
                fullscreen: false,
                view: View {
                    distance: Some(60.0),
                    ..View::default()
                },
                size: None,
            }
        );
        assert_eq!(
            run(&["--bench"]),
            Mode::Bench {
                fullscreen: true,
                view: View::default(),
                size: None,
            }
        );
        assert_eq!(
            parse_strs(&["--bench", "--screenshot", "a.png"]),
            Err(ArgError::BenchWithScreenshot)
        );
        assert_eq!(
            parse_strs(&["--bench", "--frames", "3"]),
            Err(ArgError::NeedsScreenshot("--frames"))
        );
    }

    #[test]
    fn bench_size_draws_offscreen_at_that_size() {
        assert_eq!(
            run(&["--size", "3440x1440", "--bench"]),
            Mode::Bench {
                fullscreen: true,
                view: View::default(),
                size: Some((3440, 1440)),
            }
        );
        assert_eq!(
            parse_strs(&["--size", "3440x1440"]),
            Err(ArgError::Needs("--size", "--bench"))
        );
        assert_eq!(
            parse_strs(&["--bench", "--size", "3440x1440", "--size", "1920x1080"]),
            Err(ArgError::Repeated("--size"))
        );
        for bad in [
            "3440",
            "3440x",
            "x1440",
            "3440,1440",
            "100x100",
            "9000x1440",
            "-1x5",
        ] {
            assert_eq!(
                parse_strs(&["--bench", "--size", bad]),
                Err(ArgError::InvalidSize(bad.into())),
                "--size {bad}"
            );
        }
    }

    #[test]
    fn render_scale_is_auto_or_a_percentage() {
        use crate::camera::scale::RenderScale;
        let scale = |s: &str| run(&["--render-scale", s]).view().render_scale;
        assert_eq!(scale("auto"), Some(RenderScale::Auto));
        assert_eq!(scale("70"), Some(RenderScale::Percent(70)));
        assert_eq!(scale("85%"), Some(RenderScale::Percent(85)));
        assert_eq!(scale("100"), Some(RenderScale::Percent(100)));
        assert_eq!(run(&[]).view().render_scale, None);
        for bad in ["0", "24", "101", "half", "0.7", ""] {
            let expected = if bad.is_empty() {
                ArgError::MissingValue("--render-scale")
            } else {
                ArgError::InvalidRenderScale(bad.into())
            };
            assert_eq!(parse_strs(&["--render-scale", bad]), Err(expected), "{bad}");
        }
    }

    #[test]
    fn repeated_view_options_are_rejected() {
        assert_eq!(
            parse_strs(&["--zoom", "10", "--zoom", "20"]),
            Err(ArgError::Repeated("--zoom"))
        );
        assert_eq!(
            parse_strs(&["--center", "1,1", "--center", "2,2"]),
            Err(ArgError::Repeated("--center"))
        );
    }

    #[test]
    fn map_and_seed_apply_to_any_mode() {
        let played = game(&["--map", "maps/a.ron", "--seed", "0x1F"]);
        assert_eq!(played.map, Some(PathBuf::from("maps/a.ron")));
        assert_eq!(played.seed, Some(31));
        assert_eq!(
            game(&["--screenshot", "a.png", "--seed", "42"]).seed,
            Some(42)
        );
        for bad in ["-1", "0x", "x1", "18446744073709551616"] {
            assert_eq!(
                parse_strs(&["--seed", bad]),
                Err(ArgError::InvalidSeed(bad.into()))
            );
        }
        assert_eq!(
            parse_strs(&["--map", "a", "--map", "b"]),
            Err(ArgError::Repeated("--map"))
        );
    }

    #[test]
    fn save_map_writes_instead_of_playing() {
        assert_eq!(
            parse_strs(&["--seed", "7", "--save-map", "out.ron"]),
            Ok(Command::SaveMap {
                path: PathBuf::from("out.ron"),
                map: None,
                seed: Some(7),
            })
        );
        assert_eq!(
            parse_strs(&["--save-map", "out.ron", "--map", "in.ron"]),
            Ok(Command::SaveMap {
                path: PathBuf::from("out.ron"),
                map: Some(PathBuf::from("in.ron")),
                seed: None,
            })
        );
        for mode in [&["--screenshot", "a.png"][..], &["--bench"]] {
            let args: Vec<&str> = ["--save-map", "out.ron"]
                .iter()
                .chain(mode)
                .copied()
                .collect();
            assert_eq!(parse_strs(&args), Err(ArgError::SaveMapWithMode));
        }
    }
}
