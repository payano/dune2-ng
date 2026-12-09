//! Command-line arguments of the game (`game-client`).
//!
//! Parsed before the window opens, because they decide how the window is created.
//! Hand-rolled instead of using an argument-parsing crate: there are only a few options and
//! this keeps the dependency tree small. The value parsers ([`value`], [`parse_seed`], ...) are
//! shared with the editor program, which parses its own, smaller command line.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

use crate::camera::{DEFAULT_DISTANCE, MAX_DISTANCE, MIN_DISTANCE};
use crate::terrain::LEVELS;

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
    Bench { fullscreen: bool, view: View },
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
    pub center: Option<(i32, i32)>,
    /// Compass direction to look in, degrees clockwise from north.
    pub yaw: Option<f32>,
    /// Draw all terrain at this level of detail (0 finest), for comparing levels.
    pub terrain_level: Option<usize>,
    /// Start with the debug panel open (F1 switches it).
    pub debug_panel: bool,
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
}

/// What a screenshot sets up before its first frame: changes to the starting world, scripted
/// input and markers to show. Only [`Mode::Screenshot`] has one; the flags are refused
/// without `--screenshot` ([`ArgError::NeedsScreenshot`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Staging {
    /// Pick at this pixel (x, y from the top left) as if the cursor were there, mark the pick
    /// in the image and log it.
    pub pick: Option<(f32, f32)>,
    /// Select the units inside this box (pixels: x0, y0, x1, y1) as if it had been dragged,
    /// and draw the box.
    pub select: Option<[f32; 4]>,
    /// Show a building placement preview, green or red by the placement rules.
    pub ghost: Option<GhostSpec>,
    /// Run the simulation this many ticks (no orders) before the first frame, to show the
    /// game some time after the start.
    pub ticks: Option<u64>,
    /// Players who play by the computer opponent's rules while `ticks` run (the rest stay
    /// idle).
    pub ai: Vec<u8>,
    /// Unit and building type names to queue for player 0 at the start (each at its first
    /// producer that makes it), before `ticks` run.
    pub produce: Vec<String>,
    /// The rally point (a tile) of player 0's first producer.
    pub rally: Option<(i32, i32)>,
    /// A ping (one that does not fade) on this tile.
    pub ping: Option<(i32, i32)>,
    /// Buildings (type name, north-west tile) to give player 0 at the start, before `produce`
    /// and `ticks`. Placed without the distance rule.
    pub place: Vec<(String, (i32, i32))>,
    /// Units (type name, owner, tile) to add at the start, after `place` and before `produce`
    /// and `ticks`.
    pub spawn: Vec<(String, u8, (i32, i32))>,
    /// Show the `place`d buildings under construction, this percent done.
    pub construct: Option<u8>,
    /// Tiles to right-click in turn once the `select` box is selected, all but the first
    /// queued (as with Shift).
    pub orders: Vec<(i32, i32)>,
}

/// `--ghost`: a placement preview of the building type `name` with its north-west tile at
/// `origin`; for a wall, the line dragged from there `to` this tile, if given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhostSpec {
    pub name: String,
    pub origin: (i32, i32),
    pub to: Option<(i32, i32)>,
}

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
    InvalidPick(String),
    InvalidSelect(String),
    InvalidGhost(String),
    InvalidPlace(String),
    InvalidSpawn(String),
    InvalidConstruct(String),
    InvalidTicks(String),
    InvalidAi(String),
    InvalidProduce(String),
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
const FLAGS: [&str; 28] = [
    "-h",
    "--help",
    "--windowed",
    "--bench",
    "--no-fog",
    "--debug-panel",
    "--no-ai",
    "--screenshot",
    "--frames",
    "--map",
    "--save-map",
    "--seed",
    "--zoom",
    "--center",
    "--yaw",
    "--terrain-lod",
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

/// The options that fill in [`Staging`], so only apply to `--screenshot`.
const STAGING_FLAGS: [&str; 12] = [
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
  --screenshot <PATH>   Render {width}x{height} offscreen (no window), save it as PNG to PATH
                        and exit
  --frames <N>          Frames to render before the screenshot (default {DEFAULT_SCREENSHOT_FRAMES})
  --zoom <DIST>         Start with the camera DIST tiles from the point it looks at,
                        {MIN_DISTANCE} to {MAX_DISTANCE} (default {DEFAULT_DISTANCE})
  --center <X,Y>        Start looking at tile X,Y (default: the map centre)
  --yaw <DEG>           Start looking DEG degrees clockwise from north (default 0, north)
  --terrain-lod <N>     Draw all terrain at detail level N, 0 (finest) to {max_level}, instead
                        of choosing by distance
  --no-fog              Start with the fog of war off: the whole map shows (F2 switches it)
  --debug-panel         Start with the debug panel open (F1 switches it)
  --no-ai               No computer opponent: the other player's base stands idle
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
    )
}

/// Parses the arguments that follow the program name.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, ArgError> {
    let mut args = args.into_iter();
    let mut windowed = false;
    let mut bench = false;
    let mut screenshot: Option<PathBuf> = None;
    let mut frames: Option<u32> = None;
    let mut save_map: Option<PathBuf> = None;
    let mut view = View::default();
    let mut game = Game::default();
    let mut staging = Staging::default();
    // The first option given that only applies to --screenshot.
    let mut screenshot_only: Option<&'static str> = None;

    while let Some(arg) = args.next() {
        let Some(flag) = known_flag(&arg, &FLAGS) else {
            return Err(ArgError::Unknown(arg.to_string_lossy().into_owned()));
        };
        if screenshot_only.is_none() && (flag == "--frames" || STAGING_FLAGS.contains(&flag)) {
            screenshot_only = Some(flag);
        }
        match flag {
            "-h" | "--help" => return Ok(Command::Help),
            "--windowed" => windowed = true,
            "--bench" => bench = true,
            "--no-fog" => game.no_fog = true,
            "--debug-panel" => view.debug_panel = true,
            "--no-ai" => game.no_ai = true,
            "--screenshot" => set_once(&mut screenshot, path(&mut args, flag)?, flag)?,
            "--frames" => set_once(&mut frames, parse_frames(value(&mut args, flag)?)?, flag)?,
            "--map" => set_once(&mut game.map, path(&mut args, flag)?, flag)?,
            "--save-map" => set_once(&mut save_map, path(&mut args, flag)?, flag)?,
            "--seed" => set_once(&mut game.seed, parse_seed(value(&mut args, flag)?)?, flag)?,
            "--zoom" => set_once(
                &mut view.distance,
                parse_zoom(value(&mut args, flag)?)?,
                flag,
            )?,
            "--center" => set_once(&mut view.center, tile(&mut args, flag)?, flag)?,
            "--yaw" => set_once(&mut view.yaw, parse_yaw(value(&mut args, flag)?)?, flag)?,
            "--terrain-lod" => {
                let level = parse_terrain_level(value(&mut args, flag)?)?;
                set_once(&mut view.terrain_level, level, flag)?;
            }
            "--pick" => set_once(
                &mut staging.pick,
                parse_pick(value(&mut args, flag)?)?,
                flag,
            )?,
            "--select" => {
                let rect = parse_select(value(&mut args, flag)?)?;
                set_once(&mut staging.select, rect, flag)?;
            }
            "--ghost" => {
                let ghost = parse_ghost(value(&mut args, flag)?)?;
                set_once(&mut staging.ghost, ghost, flag)?;
            }
            "--ticks" => {
                let raw = value(&mut args, flag)?;
                let ticks = raw
                    .to_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or_else(|| ArgError::InvalidTicks(lossy(&raw)))?;
                set_once(&mut staging.ticks, ticks, flag)?;
            }
            "--ai" => {
                if !staging.ai.is_empty() {
                    return Err(ArgError::Repeated(flag));
                }
                let raw = value(&mut args, flag)?;
                staging.ai = raw
                    .to_str()
                    .and_then(|s| s.split(',').map(|p| p.parse::<u8>().ok()).collect())
                    .ok_or_else(|| ArgError::InvalidAi(lossy(&raw)))?;
            }
            "--produce" => {
                if !staging.produce.is_empty() {
                    return Err(ArgError::Repeated(flag));
                }
                let raw = value(&mut args, flag)?;
                staging.produce = raw
                    .to_str()
                    .map(|s| s.split(',').map(str::to_owned).collect::<Vec<_>>())
                    .filter(|names| names.iter().all(|n| !n.is_empty()))
                    .ok_or_else(|| ArgError::InvalidProduce(lossy(&raw)))?;
            }
            "--rally" => set_once(&mut staging.rally, tile(&mut args, flag)?, flag)?,
            "--ping" => set_once(&mut staging.ping, tile(&mut args, flag)?, flag)?,
            "--place" => {
                let raw = value(&mut args, flag)?;
                let place =
                    parse_named_tile(&raw).ok_or_else(|| ArgError::InvalidPlace(lossy(&raw)))?;
                staging.place.push(place);
            }
            "--spawn" => {
                let raw = value(&mut args, flag)?;
                let spawn = parse_spawn(&raw).ok_or_else(|| ArgError::InvalidSpawn(lossy(&raw)))?;
                staging.spawn.push(spawn);
            }
            "--order" => staging.orders.push(tile(&mut args, flag)?),
            "--construct" => {
                let raw = value(&mut args, flag)?;
                let percent = raw
                    .to_str()
                    .and_then(|s| s.parse::<u8>().ok())
                    .filter(|&p| p <= 100)
                    .ok_or_else(|| ArgError::InvalidConstruct(lossy(&raw)))?;
                set_once(&mut staging.construct, percent, flag)?;
            }
            _ => unreachable!("{flag} is in FLAGS but not handled"),
        }
    }

    if bench && screenshot.is_some() {
        return Err(ArgError::BenchWithScreenshot);
    }
    if let Some(path) = save_map {
        if bench || screenshot.is_some() {
            return Err(ArgError::SaveMapWithMode);
        }
        return Ok(Command::SaveMap {
            path,
            map: game.map,
            seed: game.seed,
        });
    }
    let Some(path) = screenshot else {
        if let Some(flag) = screenshot_only {
            return Err(ArgError::NeedsScreenshot(flag));
        }
        let fullscreen = !windowed;
        let mode = if bench {
            Mode::Bench { fullscreen, view }
        } else {
            Mode::Play { fullscreen, view }
        };
        return Ok(Command::Run { mode, game });
    };
    let needs = [
        (
            "--ai",
            !staging.ai.is_empty(),
            "--ticks",
            staging.ticks.is_some(),
        ),
        (
            "--construct",
            staging.construct.is_some(),
            "--place",
            !staging.place.is_empty(),
        ),
        (
            "--order",
            !staging.orders.is_empty(),
            "--select",
            staging.select.is_some(),
        ),
    ];
    if let Some(&(flag, _, other, _)) = needs.iter().find(|(_, given, _, met)| *given && !*met) {
        return Err(ArgError::Needs(flag, other));
    }
    let mode = Mode::Screenshot {
        path,
        frames: frames.unwrap_or(DEFAULT_SCREENSHOT_FRAMES),
        view,
        staging: Box::new(staging),
    };
    Ok(Command::Run { mode, game })
}

/// Takes the value that follows `flag`. An empty value or another option counts as missing,
/// so `--screenshot --windowed` is an error rather than a file named `--windowed`.
pub fn value(
    args: &mut impl Iterator<Item = OsString>,
    flag: &'static str,
) -> Result<OsString, ArgError> {
    match args.next() {
        Some(v) if !v.is_empty() && !v.as_encoded_bytes().starts_with(b"--") => Ok(v),
        _ => Err(ArgError::MissingValue(flag)),
    }
}

/// Takes the file path that follows `flag`.
pub fn path(
    args: &mut impl Iterator<Item = OsString>,
    flag: &'static str,
) -> Result<PathBuf, ArgError> {
    value(args, flag).map(PathBuf::from)
}

/// Takes the `X,Y` tile that follows `flag`.
pub fn tile(
    args: &mut impl Iterator<Item = OsString>,
    flag: &'static str,
) -> Result<(i32, i32), ArgError> {
    let raw = value(args, flag)?;
    parse_tile(&raw).ok_or_else(|| ArgError::InvalidTile(flag, lossy(&raw)))
}

/// Fills `slot` with `value`, or refuses an option given twice.
pub fn set_once<T>(slot: &mut Option<T>, value: T, flag: &'static str) -> Result<(), ArgError> {
    if slot.replace(value).is_some() {
        return Err(ArgError::Repeated(flag));
    }
    Ok(())
}

fn lossy(value: &OsString) -> String {
    value.to_string_lossy().into_owned()
}

pub fn parse_frames(value: OsString) -> Result<u32, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&n| n > 0)
        .ok_or_else(|| ArgError::InvalidFrames(lossy(&value)))
}

/// Parses a seed in decimal, or in hex after `0x`.
pub fn parse_seed(value: OsString) -> Result<u64, ArgError> {
    value
        .to_str()
        .and_then(|s| match s.strip_prefix("0x") {
            Some(hex) => u64::from_str_radix(hex, 16).ok(),
            None => s.parse().ok(),
        })
        .ok_or_else(|| ArgError::InvalidSeed(lossy(&value)))
}

pub fn parse_zoom(value: OsString) -> Result<f32, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|d| (MIN_DISTANCE..=MAX_DISTANCE).contains(d))
        .ok_or_else(|| ArgError::InvalidZoom(lossy(&value)))
}

fn parse_yaw(value: OsString) -> Result<f32, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|a| a.is_finite())
        .ok_or_else(|| ArgError::InvalidYaw(lossy(&value)))
}

fn parse_terrain_level(value: OsString) -> Result<usize, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&level| level < LEVELS)
        .ok_or_else(|| ArgError::InvalidTerrainLevel(lossy(&value)))
}

/// Parses an `X,Y` pixel inside the screenshot.
#[expect(clippy::cast_precision_loss, reason = "screenshot sizes are small")]
pub fn parse_pick(value: OsString) -> Result<(f32, f32), ArgError> {
    let size = (
        crate::screenshot::WIDTH as f32,
        crate::screenshot::HEIGHT as f32,
    );
    value
        .to_str()
        .and_then(|s| s.split_once(','))
        .and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?)))
        .filter(|&(x, y)| (0.0..=size.0).contains(&x) && (0.0..=size.1).contains(&y))
        .ok_or_else(|| ArgError::InvalidPick(lossy(&value)))
}

/// Parses an `X0,Y0,X1,Y1` box of pixels inside the screenshot.
#[expect(clippy::cast_precision_loss, reason = "screenshot sizes are small")]
fn parse_select(value: OsString) -> Result<[f32; 4], ArgError> {
    let size = [
        crate::screenshot::WIDTH as f32,
        crate::screenshot::HEIGHT as f32,
    ];
    value
        .to_str()
        .and_then(|s| {
            let v: Vec<f32> = s
                .split(',')
                .map(|p| p.parse().ok())
                .collect::<Option<_>>()?;
            <[f32; 4]>::try_from(v).ok()
        })
        .filter(|r| {
            r.iter()
                .enumerate()
                .all(|(i, &v)| (0.0..=size[i % 2]).contains(&v))
        })
        .ok_or_else(|| ArgError::InvalidSelect(lossy(&value)))
}

/// Parses `NAME,X,Y`: a type name (checked against the data when the game starts) and a
/// tile.
fn parse_named_tile(value: &OsString) -> Option<(String, (i32, i32))> {
    let (name, tile) = value.to_str()?.split_once(',')?;
    (!name.is_empty()).then_some(())?;
    Some((name.to_string(), parse_tile(&tile.into())?))
}

/// Parses `NAME,X,Y`, or `NAME,X,Y,X2,Y2`: a line dragged from X,Y to X2,Y2.
fn parse_ghost(value: OsString) -> Result<GhostSpec, ArgError> {
    let ghost = || {
        let text = value.to_str()?;
        let parts: Vec<&str> = text.split(',').collect();
        let (start, to) = match parts.len() {
            5 => (
                parts[..3].join(","),
                Some(parse_tile(&parts[3..].join(",").into())?),
            ),
            _ => (text.to_string(), None),
        };
        let (name, origin) = parse_named_tile(&start.into())?;
        Some(GhostSpec { name, origin, to })
    };
    ghost().ok_or_else(|| ArgError::InvalidGhost(lossy(&value)))
}

/// Parses `NAME,PLAYER,X,Y`.
fn parse_spawn(value: &OsString) -> Option<(String, u8, (i32, i32))> {
    let (name, rest) = value.to_str()?.split_once(',')?;
    let (player, tile) = rest.split_once(',')?;
    (!name.is_empty()).then_some(())?;
    Some((
        name.to_string(),
        player.parse().ok()?,
        parse_tile(&tile.into())?,
    ))
}

/// Parses `X,Y` tile coordinates. Any integers are accepted; the camera clamps to the map.
pub fn parse_tile(value: &OsString) -> Option<(i32, i32)> {
    let (x, y) = value.to_str()?.split_once(',')?;
    Some((x.parse().ok()?, y.parse().ok()?))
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
    fn staged(args: &[&str]) -> Staging {
        let args: Vec<&str> = ["--screenshot", "a.png"]
            .iter()
            .chain(args)
            .copied()
            .collect();
        run(&args).staging().cloned().expect("screenshot mode")
    }

    /// The error for a screenshot of `a.png` with `args` added.
    fn staged_err(args: &[&str]) -> ArgError {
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
        let off = game(&["--no-fog", "--no-ai"]);
        assert!(off.no_fog && off.no_ai);
        let shot = game(&["--screenshot", "a.png", "--no-fog"]);
        assert!(shot.no_fog && !shot.no_ai);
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
            center: Some((40, -3)),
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
        assert_eq!(far.view().center, None);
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
                }
            }
        );
        assert_eq!(
            run(&["--bench"]),
            Mode::Bench {
                fullscreen: true,
                view: View::default()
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
    fn select_is_a_box_inside_the_screenshot() {
        assert_eq!(
            staged(&["--select", "700,300.5,900,500"]).select,
            Some([700.0, 300.5, 900.0, 500.0])
        );
        for bad in ["1,2,3", "1,2,3,4,5", "0,0,1700,10", "a,b,c,d", "-1,0,1,1"] {
            assert_eq!(
                staged_err(&["--select", bad]),
                ArgError::InvalidSelect(bad.into()),
                "--select {bad}"
            );
        }
    }

    #[test]
    fn ghost_is_a_building_name_and_a_tile() {
        assert_eq!(
            staged(&["--ghost", "refinery,40,-2"]).ghost,
            Some(GhostSpec {
                name: "refinery".into(),
                origin: (40, -2),
                to: None
            })
        );
        assert_eq!(
            staged(&["--ghost", "wall,4,5,9,6"]).ghost,
            Some(GhostSpec {
                name: "wall".into(),
                origin: (4, 5),
                to: Some((9, 6))
            })
        );
        for bad in [
            "refinery",
            "refinery,1",
            ",1,2",
            "a,1,2,3",
            "a,1,2,3,x",
            ",1,2,3,4",
            "a,1,2,3,4,5",
            "a,b,c",
            "a,1.5,2",
        ] {
            assert_eq!(
                staged_err(&["--ghost", bad]),
                ArgError::InvalidGhost(bad.into()),
                "--ghost {bad}"
            );
        }
    }

    #[test]
    fn produce_is_a_list_of_names() {
        assert_eq!(
            staged(&["--produce", "power_plant,tank"]).produce,
            ["power_plant", "tank"]
        );
        for bad in [",", "a,,b", "a,"] {
            assert_eq!(
                staged_err(&["--produce", bad]),
                ArgError::InvalidProduce(bad.into())
            );
        }
        assert_eq!(
            staged_err(&["--produce", "a", "--produce", "b"]),
            ArgError::Repeated("--produce")
        );
    }

    #[test]
    fn rally_and_ping_are_tiles() {
        assert_eq!(staged(&["--rally", "4,-2"]).rally, Some((4, -2)));
        assert_eq!(staged(&["--ping", "7,9"]).ping, Some((7, 9)));
    }

    #[test]
    fn ticks_run_the_sim_before_a_screenshot() {
        assert_eq!(staged(&["--ticks", "1200"]).ticks, Some(1200));
        for bad in ["-1", "1.5", "x"] {
            assert_eq!(
                staged_err(&["--ticks", bad]),
                ArgError::InvalidTicks(bad.into())
            );
        }
    }

    #[test]
    fn ai_players_play_while_the_ticks_run() {
        assert_eq!(staged(&["--ticks", "9", "--ai", "1,0"]).ai, [1, 0]);
        for bad in ["", "1,", "x", "256", "-1"] {
            let error = staged_err(&["--ticks", "9", "--ai", bad]);
            assert!(
                matches!(error, ArgError::InvalidAi(_) | ArgError::MissingValue(_)),
                "--ai {bad}: {error:?}"
            );
        }
        assert_eq!(
            staged_err(&["--ai", "1"]),
            ArgError::Needs("--ai", "--ticks")
        );
        assert_eq!(
            staged_err(&["--ticks", "9", "--ai", "1", "--ai", "0"]),
            ArgError::Repeated("--ai")
        );
    }

    #[test]
    fn pick_is_a_pixel_inside_the_screenshot() {
        assert_eq!(staged(&["--pick", "800,450.5"]).pick, Some((800.0, 450.5)));
        for bad in ["800", "1601,10", "10,-1", "a,b", "NaN,3"] {
            assert_eq!(
                staged_err(&["--pick", bad]),
                ArgError::InvalidPick(bad.into()),
                "--pick {bad}"
            );
        }
        assert_eq!(
            staged_err(&["--pick", "1,1", "--pick", "2,2"]),
            ArgError::Repeated("--pick")
        );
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
    fn spawn_repeats() {
        assert_eq!(
            staged(&["--spawn", "tank,1,4,5", "--spawn", "harvester,0,-1,2"]).spawn,
            [
                ("tank".to_string(), 1, (4, 5)),
                ("harvester".to_string(), 0, (-1, 2))
            ]
        );
        for bad in ["tank,1,4", "tank,256,4,5", ",1,4,5", "tank,1,4,5,6"] {
            assert_eq!(
                staged_err(&["--spawn", bad]),
                ArgError::InvalidSpawn(bad.into())
            );
        }
    }

    #[test]
    fn place_repeats_and_construct_needs_it() {
        let staging = staged(&[
            "--place",
            "factory,4,5",
            "--place",
            "refinery,10,5",
            "--construct",
            "40",
        ]);
        assert_eq!(
            staging.place,
            vec![("factory".into(), (4, 5)), ("refinery".into(), (10, 5))]
        );
        assert_eq!(staging.construct, Some(40));
        assert_eq!(
            staged_err(&["--place", "factory,4"]),
            ArgError::InvalidPlace("factory,4".into())
        );
        assert_eq!(
            staged_err(&["--construct", "40"]),
            ArgError::Needs("--construct", "--place")
        );
        assert_eq!(
            staged_err(&["--place", "factory,4,5", "--construct", "101"]),
            ArgError::InvalidConstruct("101".into())
        );
    }

    #[test]
    fn orders_repeat_and_need_a_selection() {
        assert_eq!(
            staged(&["--select", "1,1,2,2", "--order", "4,5", "--order", "6,7"]).orders,
            [(4, 5), (6, 7)]
        );
        assert_eq!(
            staged_err(&["--order", "4,5"]),
            ArgError::Needs("--order", "--select")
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
