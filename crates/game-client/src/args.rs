//! Command-line arguments.
//!
//! Parsed before the window opens, because they decide how the window is created.
//! Hand-rolled instead of using an argument-parsing crate: there are only a few options and
//! this keeps the dependency tree small.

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
    /// Boxed: a [`View`] is much larger than nothing at all.
    Run(Box<Mode>),
    /// Write the map the game would start on (from `--map`, or generated from `--seed`) to
    /// `path` and exit.
    SaveMap {
        path: PathBuf,
        map: Option<PathBuf>,
        seed: Option<u64>,
    },
    Help,
}

/// How the client runs.
#[derive(Debug, Clone, PartialEq)]
pub enum Mode {
    /// Normal interactive play.
    Play { fullscreen: bool, view: View },
    /// Measure frame times under several rendering settings in turn, print them and exit.
    Bench { fullscreen: bool, view: View },
    /// Render `frames` frames offscreen at a fixed size, save the last one as a PNG and exit.
    Screenshot {
        path: PathBuf,
        frames: u32,
        view: View,
    },
}

impl Mode {
    /// The options every mode shares.
    pub fn view(&self) -> &View {
        match self {
            Mode::Play { view, .. } | Mode::Bench { view, .. } | Mode::Screenshot { view, .. } => {
                view
            }
        }
    }
}

/// What the camera starts showing. `None` means the default: [`DEFAULT_DISTANCE`] from the map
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
    /// Screenshot mode only: pick at this pixel (x, y from the top left) as if the cursor
    /// were there, mark the pick in the image and log it.
    pub pick: Option<(f32, f32)>,
    /// Screenshot mode only: select the units inside this box (pixels: x0, y0, x1, y1) as
    /// if it had been dragged, and draw the box.
    pub select: Option<[f32; 4]>,
    /// Screenshot mode only: show the building placement preview (ghost) of the building
    /// type named `.0` with its north-west tile at `.1`, green or red by the placement rules.
    pub ghost: Option<(String, (i32, i32))>,
    /// Screenshot mode only, with `ghost` of a wall: the line of wall ghosts dragged from
    /// `ghost`'s tile to this one.
    pub ghost_to: Option<(i32, i32)>,
    /// Screenshot mode only: run the simulation this many ticks (no orders) before the first
    /// frame, to show the game some time after the start.
    pub ticks: Option<u64>,
    /// Screenshot mode only: players who play by the computer opponent's rules while `ticks`
    /// run (the rest stay idle).
    pub ai: Vec<u8>,
    /// Screenshot mode only: unit and building type names to queue for player 0 at the start
    /// (each at its first producer that makes it), before `ticks` run.
    pub produce: Option<Vec<String>>,
    /// Screenshot mode only: the rally point (a tile) of player 0's first producer.
    pub rally: Option<(i32, i32)>,
    /// Screenshot mode only: a ping (one that does not fade) on this tile.
    pub ping: Option<(i32, i32)>,
    /// Screenshot mode only: buildings (type name, north-west tile) to give player 0 at the
    /// start, before `produce` and `ticks`. Placed without the distance rule.
    pub place: Vec<(String, (i32, i32))>,
    /// Screenshot mode only: units (type name, owner, tile) to add at the start, after
    /// `place` and before `produce` and `ticks`.
    pub spawn: Vec<(String, u8, (i32, i32))>,
    /// Screenshot mode only: show the `place`d buildings under construction, this percent
    /// done.
    pub construct: Option<u8>,
    /// Screenshot mode only: tiles to right-click in turn once the `select` box is selected,
    /// all but the first queued (as with Shift).
    pub orders: Vec<(i32, i32)>,
    /// Start with the fog of war off (F2 switches it).
    pub no_fog: bool,
    /// Start with the debug panel open (F1 switches it).
    pub debug_panel: bool,
    /// Play mode only: no computer opponent (player 1 stays idle).
    pub no_ai: bool,
    /// A map file to play instead of a generated map.
    pub map: Option<PathBuf>,
    /// The seed of the first map (unless `map` is given) and of the simulation.
    pub seed: Option<u64>,
    /// Open the map editor (on `map`, or on the map generated from `seed`) instead of a game.
    pub editor: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgError {
    Unknown(String),
    MissingValue(&'static str),
    Repeated(&'static str),
    InvalidFrames(String),
    FramesWithoutScreenshot,
    BenchWithScreenshot,
    InvalidZoom(String),
    InvalidCenter(String),
    InvalidYaw(String),
    InvalidTerrainLevel(String),
    InvalidPick(String),
    PickWithoutScreenshot,
    InvalidSelect(String),
    SelectWithoutScreenshot,
    InvalidGhost(String),
    GhostWithoutScreenshot,
    InvalidPlace(String),
    PlaceWithoutScreenshot,
    InvalidSpawn(String),
    SpawnWithoutScreenshot,
    InvalidConstruct(String),
    ConstructWithoutPlace,
    InvalidOrder(String),
    OrderWithoutSelect,
    InvalidTicks(String),
    TicksWithoutScreenshot,
    InvalidAi(String),
    AiWithoutTicks,
    InvalidProduce(String),
    ProduceWithoutScreenshot,
    InvalidRally(String),
    RallyWithoutScreenshot,
    InvalidPing(String),
    PingWithoutScreenshot,
    InvalidSeed(String),
    SaveMapWithMode,
    /// `--editor` with an option that sets up a game.
    EditorWith(&'static str),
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
            Self::BenchWithScreenshot => write!(f, "--bench and --screenshot cannot be combined"),
            Self::InvalidZoom(value) => {
                write!(
                    f,
                    "--zoom must be a distance from {MIN_DISTANCE} to {MAX_DISTANCE} tiles, got '{value}'"
                )
            }
            Self::InvalidCenter(value) => {
                write!(f, "--center must be two integers like 40,12, got '{value}'")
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
            Self::PickWithoutScreenshot => write!(f, "--pick only applies to --screenshot"),
            Self::InvalidSelect(value) => {
                write!(
                    f,
                    "--select must be two pixels like 600,300,1000,600 inside the {}x{} screenshot, got '{value}'",
                    crate::screenshot::WIDTH,
                    crate::screenshot::HEIGHT
                )
            }
            Self::SelectWithoutScreenshot => {
                write!(f, "--select only applies to --screenshot")
            }
            Self::InvalidGhost(value) => write!(
                f,
                "--ghost must be a building name and a tile like power_plant,40,12, got '{value}'"
            ),
            Self::GhostWithoutScreenshot => write!(f, "--ghost only applies to --screenshot"),
            Self::InvalidPlace(value) => write!(
                f,
                "--place must be a building name and a tile like factory,40,12, got '{value}'"
            ),
            Self::PlaceWithoutScreenshot => write!(f, "--place only applies to --screenshot"),
            Self::InvalidSpawn(value) => write!(
                f,
                "--spawn must be a unit name, a player and a tile like tank,1,40,12, got '{value}'"
            ),
            Self::SpawnWithoutScreenshot => write!(f, "--spawn only applies to --screenshot"),
            Self::InvalidConstruct(value) => {
                write!(
                    f,
                    "--construct must be a percent from 0 to 100, got '{value}'"
                )
            }
            Self::ConstructWithoutPlace => write!(f, "--construct needs --place"),
            Self::InvalidOrder(value) => {
                write!(f, "--order must be two integers like 40,12, got '{value}'")
            }
            Self::OrderWithoutSelect => write!(f, "--order needs --select"),
            Self::InvalidTicks(value) => {
                write!(f, "--ticks must be a non-negative integer, got '{value}'")
            }
            Self::TicksWithoutScreenshot => write!(f, "--ticks only applies to --screenshot"),
            Self::InvalidAi(value) => write!(
                f,
                "--ai must be player numbers separated by commas like 0 or 0,1, got '{value}'"
            ),
            Self::AiWithoutTicks => write!(f, "--ai needs --ticks"),
            Self::InvalidProduce(value) => write!(
                f,
                "--produce must be type names separated by commas like power_plant,tank, got '{value}'"
            ),
            Self::ProduceWithoutScreenshot => write!(f, "--produce only applies to --screenshot"),
            Self::InvalidRally(value) => {
                write!(f, "--rally must be two integers like 40,12, got '{value}'")
            }
            Self::RallyWithoutScreenshot => write!(f, "--rally only applies to --screenshot"),
            Self::InvalidPing(value) => {
                write!(f, "--ping must be two integers like 40,12, got '{value}'")
            }
            Self::PingWithoutScreenshot => write!(f, "--ping only applies to --screenshot"),
            Self::InvalidSeed(value) => write!(
                f,
                "--seed must be a whole number from 0 to 2^64 - 1, in decimal or in hex like \
                 0x1f, got '{value}'"
            ),
            Self::SaveMapWithMode => {
                write!(
                    f,
                    "--save-map cannot be combined with --screenshot, --bench or --editor"
                )
            }
            Self::EditorWith(flag) => write!(
                f,
                "{flag} sets up a game; the map editor (--editor) runs none"
            ),
        }
    }
}

impl std::error::Error for ArgError {}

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

/// Help text of the editor program (`game-editor`), whose arguments are parsed as `--editor`
/// followed by them.
pub fn editor_usage() -> String {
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
",
        width = crate::screenshot::WIDTH,
        height = crate::screenshot::HEIGHT,
    )
}

/// Parses the arguments that follow the program name.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, ArgError> {
    let mut args = args.into_iter().peekable();
    let mut windowed = false;
    let mut bench = false;
    let mut screenshot: Option<PathBuf> = None;
    let mut frames: Option<u32> = None;
    let mut save_map: Option<PathBuf> = None;
    let mut view = View::default();

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(Command::Help),
            Some("--windowed") => windowed = true,
            Some("--bench") => bench = true,
            Some("--no-fog") => view.no_fog = true,
            Some("--debug-panel") => view.debug_panel = true,
            Some("--no-ai") => view.no_ai = true,
            Some("--screenshot") => {
                const FLAG: &str = "--screenshot";
                let path = PathBuf::from(value(&mut args, FLAG)?);
                set_once(&mut screenshot, path, FLAG)?;
            }
            Some("--map") => {
                const FLAG: &str = "--map";
                let path = PathBuf::from(value(&mut args, FLAG)?);
                set_once(&mut view.map, path, FLAG)?;
            }
            Some("--editor") => {
                const FLAG: &str = "--editor";
                if view.editor {
                    return Err(ArgError::Repeated(FLAG));
                }
                view.editor = true;
                // The file is optional: a following option is not one.
                let path =
                    args.next_if(|v| !v.is_empty() && !v.as_encoded_bytes().starts_with(b"--"));
                if let Some(path) = path {
                    set_once(&mut view.map, PathBuf::from(path), FLAG)?;
                }
            }
            Some("--save-map") => {
                const FLAG: &str = "--save-map";
                let path = PathBuf::from(value(&mut args, FLAG)?);
                set_once(&mut save_map, path, FLAG)?;
            }
            Some("--seed") => {
                const FLAG: &str = "--seed";
                let seed = parse_seed(value(&mut args, FLAG)?)?;
                set_once(&mut view.seed, seed, FLAG)?;
            }
            Some("--frames") => {
                const FLAG: &str = "--frames";
                let n = parse_frames(value(&mut args, FLAG)?)?;
                set_once(&mut frames, n, FLAG)?;
            }
            Some("--zoom") => {
                const FLAG: &str = "--zoom";
                let zoom = parse_zoom(value(&mut args, FLAG)?)?;
                set_once(&mut view.distance, zoom, FLAG)?;
            }
            Some("--center") => {
                const FLAG: &str = "--center";
                let center = parse_center(value(&mut args, FLAG)?)?;
                set_once(&mut view.center, center, FLAG)?;
            }
            Some("--yaw") => {
                const FLAG: &str = "--yaw";
                let yaw = parse_yaw(value(&mut args, FLAG)?)?;
                set_once(&mut view.yaw, yaw, FLAG)?;
            }
            Some("--terrain-lod") => {
                const FLAG: &str = "--terrain-lod";
                let level = parse_terrain_level(value(&mut args, FLAG)?)?;
                set_once(&mut view.terrain_level, level, FLAG)?;
            }
            Some("--pick") => {
                const FLAG: &str = "--pick";
                let pixel = parse_pick(value(&mut args, FLAG)?)?;
                set_once(&mut view.pick, pixel, FLAG)?;
            }
            Some("--select") => {
                const FLAG: &str = "--select";
                let rect = parse_select(value(&mut args, FLAG)?)?;
                set_once(&mut view.select, rect, FLAG)?;
            }
            Some("--ghost") => {
                const FLAG: &str = "--ghost";
                let (ghost, to) = parse_ghost_line(value(&mut args, FLAG)?)?;
                set_once(&mut view.ghost, ghost, FLAG)?;
                view.ghost_to = to;
            }
            Some("--ticks") => {
                const FLAG: &str = "--ticks";
                let raw = value(&mut args, FLAG)?;
                let ticks = raw
                    .to_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or_else(|| ArgError::InvalidTicks(raw.to_string_lossy().into_owned()))?;
                set_once(&mut view.ticks, ticks, FLAG)?;
            }
            Some("--ai") => {
                const FLAG: &str = "--ai";
                if !view.ai.is_empty() {
                    return Err(ArgError::Repeated(FLAG));
                }
                let raw = value(&mut args, FLAG)?;
                view.ai = raw
                    .to_str()
                    .and_then(|s| s.split(',').map(|p| p.parse::<u8>().ok()).collect())
                    .ok_or_else(|| ArgError::InvalidAi(raw.to_string_lossy().into_owned()))?;
            }
            Some("--produce") => {
                const FLAG: &str = "--produce";
                let raw = value(&mut args, FLAG)?;
                let names = raw
                    .to_str()
                    .map(|s| s.split(',').map(str::to_owned).collect::<Vec<_>>())
                    .filter(|names| names.iter().all(|n| !n.is_empty()))
                    .ok_or_else(|| ArgError::InvalidProduce(raw.to_string_lossy().into_owned()))?;
                set_once(&mut view.produce, names, FLAG)?;
            }
            Some("--rally") => {
                const FLAG: &str = "--rally";
                let raw = value(&mut args, FLAG)?;
                let tile = parse_center(raw.clone())
                    .map_err(|_| ArgError::InvalidRally(raw.to_string_lossy().into_owned()))?;
                set_once(&mut view.rally, tile, FLAG)?;
            }
            Some("--ping") => {
                const FLAG: &str = "--ping";
                let raw = value(&mut args, FLAG)?;
                let tile = parse_center(raw.clone())
                    .map_err(|_| ArgError::InvalidPing(raw.to_string_lossy().into_owned()))?;
                set_once(&mut view.ping, tile, FLAG)?;
            }
            Some("--place") => {
                let raw = value(&mut args, "--place")?;
                let place = parse_ghost(raw.clone())
                    .map_err(|_| ArgError::InvalidPlace(raw.to_string_lossy().into_owned()))?;
                view.place.push(place);
            }
            Some("--spawn") => {
                let raw = value(&mut args, "--spawn")?;
                let spawn = parse_spawn(&raw)
                    .ok_or_else(|| ArgError::InvalidSpawn(raw.to_string_lossy().into_owned()))?;
                view.spawn.push(spawn);
            }
            Some("--order") => {
                let raw = value(&mut args, "--order")?;
                let tile = parse_center(raw.clone())
                    .map_err(|_| ArgError::InvalidOrder(raw.to_string_lossy().into_owned()))?;
                view.orders.push(tile);
            }
            Some("--construct") => {
                const FLAG: &str = "--construct";
                let raw = value(&mut args, FLAG)?;
                let percent = raw
                    .to_str()
                    .and_then(|s| s.parse::<u8>().ok())
                    .filter(|&p| p <= 100)
                    .ok_or_else(|| {
                        ArgError::InvalidConstruct(raw.to_string_lossy().into_owned())
                    })?;
                set_once(&mut view.construct, percent, FLAG)?;
            }
            _ => return Err(ArgError::Unknown(arg.to_string_lossy().into_owned())),
        }
    }

    if bench && screenshot.is_some() {
        return Err(ArgError::BenchWithScreenshot);
    }
    if let Some(path) = save_map {
        if bench || screenshot.is_some() || view.editor {
            return Err(ArgError::SaveMapWithMode);
        }
        return Ok(Command::SaveMap {
            path,
            map: view.map,
            seed: view.seed,
        });
    }
    if view.editor {
        if bench {
            return Err(ArgError::EditorWith("--bench"));
        }
        let game_options = [
            ("--no-ai", view.no_ai),
            ("--select", view.select.is_some()),
            ("--ghost", view.ghost.is_some()),
            ("--ticks", view.ticks.is_some()),
            ("--produce", view.produce.is_some()),
            ("--rally", view.rally.is_some()),
            ("--ping", view.ping.is_some()),
            ("--place", !view.place.is_empty()),
            ("--spawn", !view.spawn.is_empty()),
        ];
        if let Some((flag, _)) = game_options.iter().find(|(_, given)| *given) {
            return Err(ArgError::EditorWith(flag));
        }
    }
    if view.pick.is_some() && screenshot.is_none() {
        return Err(ArgError::PickWithoutScreenshot);
    }
    if view.select.is_some() && screenshot.is_none() {
        return Err(ArgError::SelectWithoutScreenshot);
    }
    if view.ghost.is_some() && screenshot.is_none() {
        return Err(ArgError::GhostWithoutScreenshot);
    }
    if view.ticks.is_some() && screenshot.is_none() {
        return Err(ArgError::TicksWithoutScreenshot);
    }
    if !view.ai.is_empty() && view.ticks.is_none() {
        return Err(ArgError::AiWithoutTicks);
    }
    if view.produce.is_some() && screenshot.is_none() {
        return Err(ArgError::ProduceWithoutScreenshot);
    }
    if view.rally.is_some() && screenshot.is_none() {
        return Err(ArgError::RallyWithoutScreenshot);
    }
    if view.ping.is_some() && screenshot.is_none() {
        return Err(ArgError::PingWithoutScreenshot);
    }
    if !view.place.is_empty() && screenshot.is_none() {
        return Err(ArgError::PlaceWithoutScreenshot);
    }
    if !view.spawn.is_empty() && screenshot.is_none() {
        return Err(ArgError::SpawnWithoutScreenshot);
    }
    if view.construct.is_some() && view.place.is_empty() {
        return Err(ArgError::ConstructWithoutPlace);
    }
    if !view.orders.is_empty() && view.select.is_none() {
        return Err(ArgError::OrderWithoutSelect);
    }
    let mode = match (screenshot, frames) {
        (None, None) if bench => Mode::Bench {
            fullscreen: !windowed,
            view,
        },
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
    Ok(Command::Run(Box::new(mode)))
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

/// Parses a seed in decimal, or in hex after `0x`.
fn parse_seed(value: OsString) -> Result<u64, ArgError> {
    value
        .to_str()
        .and_then(|s| match s.strip_prefix("0x") {
            Some(hex) => u64::from_str_radix(hex, 16).ok(),
            None => s.parse().ok(),
        })
        .ok_or_else(|| ArgError::InvalidSeed(value.to_string_lossy().into_owned()))
}

fn parse_zoom(value: OsString) -> Result<f32, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|d| (MIN_DISTANCE..=MAX_DISTANCE).contains(d))
        .ok_or_else(|| ArgError::InvalidZoom(value.to_string_lossy().into_owned()))
}

fn parse_yaw(value: OsString) -> Result<f32, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|a| a.is_finite())
        .ok_or_else(|| ArgError::InvalidYaw(value.to_string_lossy().into_owned()))
}

fn parse_terrain_level(value: OsString) -> Result<usize, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&level| level < LEVELS)
        .ok_or_else(|| ArgError::InvalidTerrainLevel(value.to_string_lossy().into_owned()))
}

/// Parses an `X,Y` pixel inside the screenshot.
#[expect(clippy::cast_precision_loss, reason = "screenshot sizes are small")]
fn parse_pick(value: OsString) -> Result<(f32, f32), ArgError> {
    let size = (
        crate::screenshot::WIDTH as f32,
        crate::screenshot::HEIGHT as f32,
    );
    value
        .to_str()
        .and_then(|s| s.split_once(','))
        .and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?)))
        .filter(|&(x, y)| (0.0..=size.0).contains(&x) && (0.0..=size.1).contains(&y))
        .ok_or_else(|| ArgError::InvalidPick(value.to_string_lossy().into_owned()))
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
        .ok_or_else(|| ArgError::InvalidSelect(value.to_string_lossy().into_owned()))
}

/// Parses `NAME,X,Y`: a building name (checked against the data when the game starts) and a
/// tile.
fn parse_ghost(value: OsString) -> Result<(String, (i32, i32)), ArgError> {
    value
        .to_str()
        .and_then(|s| {
            let mut parts = s.split(',');
            let name = parts.next().filter(|n| !n.is_empty())?;
            let x = parts.next()?.parse().ok()?;
            let y = parts.next()?.parse().ok()?;
            parts.next().is_none().then(|| (name.to_string(), (x, y)))
        })
        .ok_or_else(|| ArgError::InvalidGhost(value.to_string_lossy().into_owned()))
}

/// Parses `NAME,X,Y` like [`parse_ghost`], or `NAME,X,Y,X2,Y2`: a line dragged from X,Y
/// to X2,Y2.
fn parse_ghost_line(value: OsString) -> Result<GhostLine, ArgError> {
    let bad = || ArgError::InvalidGhost(value.to_string_lossy().into_owned());
    let text = value.to_str().ok_or_else(bad)?;
    let parts: Vec<&str> = text.split(',').collect();
    if parts.len() != 5 {
        return Ok((parse_ghost(value.clone())?, None));
    }
    let ghost = parse_ghost(parts[..3].join(",").into()).map_err(|_| bad())?;
    let to = (parts[3].parse().ok(), parts[4].parse().ok());
    match to {
        (Some(x), Some(y)) => Ok((ghost, Some((x, y)))),
        _ => Err(bad()),
    }
}

/// A ghost (name and tile) and the tile a line of them is dragged to, if any.
type GhostLine = ((String, (i32, i32)), Option<(i32, i32)>);

/// Parses `NAME,PLAYER,X,Y`.
fn parse_spawn(value: &OsString) -> Option<(String, u8, (i32, i32))> {
    let s = value.to_str()?;
    let mut parts = s.split(',');
    let name = parts.next().filter(|n| !n.is_empty())?;
    let player = parts.next()?.parse().ok()?;
    let x = parts.next()?.parse().ok()?;
    let y = parts.next()?.parse().ok()?;
    parts
        .next()
        .is_none()
        .then(|| (name.to_string(), player, (x, y)))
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
            Ok(Command::Run(mode)) => *mode,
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
            Ok(Command::Run(Box::new(Mode::Screenshot {
                path: PathBuf::from(path),
                frames: DEFAULT_SCREENSHOT_FRAMES,
                view: View::default(),
            })))
        );
    }

    #[test]
    fn usage_mentions_every_option() {
        let text = usage();
        for option in [
            "--windowed",
            "--bench",
            "--screenshot",
            "--frames",
            "--zoom",
            "--center",
            "--yaw",
            "--pick",
            "--no-fog",
            "--debug-panel",
            "--no-ai",
            "--help",
        ] {
            assert!(text.contains(option), "usage is missing {option}");
        }
        assert!(text.contains("5 to 150 (default 40)"), "{text}");
    }

    #[test]
    fn no_fog_switches_the_fog_off_in_any_mode() {
        let Mode::Play { view, .. } = run(&["--no-fog"]) else {
            panic!("play mode");
        };
        assert!(view.no_fog);
        let Mode::Play { view, .. } = run(&[]) else {
            panic!("play mode");
        };
        assert!(!view.no_fog);
    }

    #[test]
    fn debug_panel_starts_the_panel_open() {
        let Mode::Screenshot { view, .. } = run(&["--screenshot", "a.png", "--debug-panel"]) else {
            panic!("screenshot mode");
        };
        assert!(view.debug_panel);
        let Mode::Play { view, .. } = run(&[]) else {
            panic!("play mode");
        };
        assert!(!view.debug_panel);
    }

    #[test]
    fn no_ai_leaves_out_the_opponent() {
        let Mode::Play { view, .. } = run(&["--no-ai"]) else {
            panic!("play mode");
        };
        assert!(view.no_ai);
        let Mode::Play { view, .. } = run(&[]) else {
            panic!("play mode");
        };
        assert!(!view.no_ai);
    }

    #[test]
    fn view_options_apply_to_both_modes() {
        let view = View {
            distance: Some(12.5),
            center: Some((40, -3)),
            yaw: None,
            terrain_level: None,
            pick: None,
            select: None,
            ghost: None,
            ghost_to: None,
            ticks: None,
            ai: Vec::new(),
            produce: None,
            rally: None,
            ping: None,
            place: Vec::new(),
            spawn: Vec::new(),
            construct: None,
            orders: Vec::new(),
            no_fog: false,
            debug_panel: false,
            no_ai: false,
            map: None,
            seed: None,
            editor: false,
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
                view
            }
        );
        let Mode::Play { view, .. } = run(&["--zoom", "150"]) else {
            panic!("expected Play");
        };
        assert_eq!(view.distance, Some(150.0));
        assert_eq!(view.center, None);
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
    fn yaw_is_parsed_and_checked() {
        let Mode::Screenshot { view, .. } = run(&["--screenshot", "a.png", "--yaw", "-45.5"])
        else {
            panic!("expected Screenshot");
        };
        assert_eq!(view.yaw, Some(-45.5));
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
        let Mode::Screenshot { view, .. } = run(&["--screenshot", "a.png", "--terrain-lod", "2"])
        else {
            panic!("expected Screenshot");
        };
        assert_eq!(view.terrain_level, Some(2));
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
            Err(ArgError::FramesWithoutScreenshot)
        );
    }

    #[test]
    fn select_is_a_box_inside_the_screenshot() {
        let Mode::Screenshot { view, .. } =
            run(&["--screenshot", "a.png", "--select", "700,300.5,900,500"])
        else {
            panic!("screenshot mode");
        };
        assert_eq!(view.select, Some([700.0, 300.5, 900.0, 500.0]));
        for bad in ["1,2,3", "1,2,3,4,5", "0,0,1700,10", "a,b,c,d", "-1,0,1,1"] {
            assert_eq!(
                parse_strs(&["--screenshot", "a.png", "--select", bad]),
                Err(ArgError::InvalidSelect(bad.into())),
                "--select {bad}"
            );
        }
        assert_eq!(
            parse_strs(&["--select", "1,1,2,2"]),
            Err(ArgError::SelectWithoutScreenshot)
        );
    }

    #[test]
    fn ghost_is_a_building_name_and_a_tile() {
        let Mode::Screenshot { view, .. } =
            run(&["--screenshot", "a.png", "--ghost", "refinery,40,-2"])
        else {
            panic!("screenshot mode");
        };
        assert_eq!(view.ghost, Some(("refinery".into(), (40, -2))));
        assert_eq!(view.ghost_to, None);
        let Mode::Screenshot { view, .. } =
            run(&["--screenshot", "a.png", "--ghost", "wall,4,5,9,6"])
        else {
            panic!("screenshot mode");
        };
        assert_eq!(view.ghost, Some(("wall".into(), (4, 5))));
        assert_eq!(view.ghost_to, Some((9, 6)));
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
                parse_strs(&["--screenshot", "a.png", "--ghost", bad]),
                Err(ArgError::InvalidGhost(bad.into())),
                "--ghost {bad}"
            );
        }
        assert_eq!(
            parse_strs(&["--ghost", "a,1,2"]),
            Err(ArgError::GhostWithoutScreenshot)
        );
    }

    #[test]
    fn produce_is_a_list_of_names() {
        let Mode::Screenshot { view, .. } =
            run(&["--screenshot", "a.png", "--produce", "power_plant,tank"])
        else {
            panic!("screenshot mode");
        };
        assert_eq!(
            view.produce,
            Some(vec!["power_plant".to_owned(), "tank".to_owned()])
        );
        for bad in [",", "a,,b", "a,"] {
            assert_eq!(
                parse_strs(&["--screenshot", "a.png", "--produce", bad]),
                Err(ArgError::InvalidProduce(bad.into())),
            );
        }
        assert_eq!(
            parse_strs(&["--produce", "tank"]),
            Err(ArgError::ProduceWithoutScreenshot)
        );
    }

    #[test]
    fn rally_is_a_tile() {
        let Mode::Screenshot { view, .. } = run(&["--screenshot", "a.png", "--rally", "4,-2"])
        else {
            panic!("screenshot mode");
        };
        assert_eq!(view.rally, Some((4, -2)));
        assert_eq!(
            parse_strs(&["--screenshot", "a.png", "--rally", "4"]),
            Err(ArgError::InvalidRally("4".into()))
        );
        assert_eq!(
            parse_strs(&["--rally", "1,2"]),
            Err(ArgError::RallyWithoutScreenshot)
        );
    }

    #[test]
    fn ping_is_a_tile() {
        let Mode::Screenshot { view, .. } = run(&["--screenshot", "a.png", "--ping", "7,9"]) else {
            panic!("screenshot mode");
        };
        assert_eq!(view.ping, Some((7, 9)));
        assert_eq!(
            parse_strs(&["--screenshot", "a.png", "--ping", "x"]),
            Err(ArgError::InvalidPing("x".into()))
        );
        assert_eq!(
            parse_strs(&["--ping", "1,2"]),
            Err(ArgError::PingWithoutScreenshot)
        );
    }

    #[test]
    fn ticks_run_the_sim_before_a_screenshot() {
        let Mode::Screenshot { view, .. } = run(&["--screenshot", "a.png", "--ticks", "1200"])
        else {
            panic!("screenshot mode");
        };
        assert_eq!(view.ticks, Some(1200));
        for bad in ["-1", "1.5", "x"] {
            assert_eq!(
                parse_strs(&["--screenshot", "a.png", "--ticks", bad]),
                Err(ArgError::InvalidTicks(bad.into())),
            );
        }
        assert_eq!(
            parse_strs(&["--ticks", "5"]),
            Err(ArgError::TicksWithoutScreenshot)
        );
    }

    #[test]
    fn ai_players_play_while_the_ticks_run() {
        let Mode::Screenshot { view, .. } =
            run(&["--screenshot", "a.png", "--ticks", "9", "--ai", "1,0"])
        else {
            panic!("screenshot mode");
        };
        assert_eq!(view.ai, [1, 0]);
        for bad in ["", "1,", "x", "256", "-1"] {
            let result = parse_strs(&["--screenshot", "a.png", "--ticks", "9", "--ai", bad]);
            assert!(
                matches!(
                    result,
                    Err(ArgError::InvalidAi(_) | ArgError::MissingValue(_))
                ),
                "--ai {bad}: {result:?}"
            );
        }
        assert_eq!(
            parse_strs(&["--screenshot", "a.png", "--ai", "1"]),
            Err(ArgError::AiWithoutTicks)
        );
        assert_eq!(
            parse_strs(&[
                "--screenshot",
                "a.png",
                "--ticks",
                "9",
                "--ai",
                "1",
                "--ai",
                "0"
            ]),
            Err(ArgError::Repeated("--ai"))
        );
    }

    #[test]
    fn pick_is_a_pixel_inside_the_screenshot() {
        let Mode::Screenshot { view, .. } = run(&["--screenshot", "a.png", "--pick", "800,450.5"])
        else {
            panic!("expected Screenshot");
        };
        assert_eq!(view.pick, Some((800.0, 450.5)));
        for bad in ["800", "1601,10", "10,-1", "a,b", "NaN,3"] {
            assert_eq!(
                parse_strs(&["--screenshot", "a.png", "--pick", bad]),
                Err(ArgError::InvalidPick(bad.into())),
                "--pick {bad}"
            );
        }
        assert_eq!(
            parse_strs(&["--pick", "1,1"]),
            Err(ArgError::PickWithoutScreenshot)
        );
        assert_eq!(
            parse_strs(&["--screenshot", "a.png", "--pick", "1,1", "--pick", "2,2"]),
            Err(ArgError::Repeated("--pick"))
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
    fn spawn_repeats_and_needs_a_screenshot() {
        let Mode::Screenshot { view, .. } = run(&[
            "--screenshot",
            "a.png",
            "--spawn",
            "tank,1,4,5",
            "--spawn",
            "harvester,0,-1,2",
        ]) else {
            panic!("parses");
        };
        assert_eq!(
            view.spawn,
            [
                ("tank".to_string(), 1, (4, 5)),
                ("harvester".to_string(), 0, (-1, 2))
            ]
        );
        for bad in ["tank,1,4", "tank,256,4,5", ",1,4,5", "tank,1,4,5,6"] {
            assert_eq!(
                parse_strs(&["--screenshot", "a.png", "--spawn", bad]),
                Err(ArgError::InvalidSpawn(bad.into()))
            );
        }
        assert_eq!(
            parse_strs(&["--spawn", "tank,1,4,5"]),
            Err(ArgError::SpawnWithoutScreenshot)
        );
    }

    #[test]
    fn place_repeats_and_construct_needs_it() {
        let Mode::Screenshot { view, .. } = run(&[
            "--screenshot",
            "a.png",
            "--place",
            "factory,4,5",
            "--place",
            "refinery,10,5",
            "--construct",
            "40",
        ]) else {
            panic!("screenshot mode");
        };
        assert_eq!(
            view.place,
            vec![("factory".into(), (4, 5)), ("refinery".into(), (10, 5))]
        );
        assert_eq!(view.construct, Some(40));
        let Mode::Screenshot { view, .. } = run(&[
            "--screenshot",
            "a.png",
            "--select",
            "1,1,2,2",
            "--order",
            "4,5",
            "--order",
            "6,7",
        ]) else {
            panic!("screenshot mode");
        };
        assert_eq!(view.orders, [(4, 5), (6, 7)]);
        assert_eq!(
            parse_strs(&["--screenshot", "a.png", "--order", "4,5"]),
            Err(ArgError::OrderWithoutSelect)
        );
        assert_eq!(
            parse_strs(&["--screenshot", "a.png", "--place", "factory,4"]),
            Err(ArgError::InvalidPlace("factory,4".into()))
        );
        assert_eq!(
            parse_strs(&["--place", "factory,4,5"]),
            Err(ArgError::PlaceWithoutScreenshot)
        );
        assert_eq!(
            parse_strs(&["--screenshot", "a.png", "--construct", "40"]),
            Err(ArgError::ConstructWithoutPlace)
        );
        assert_eq!(
            parse_strs(&[
                "--screenshot",
                "a.png",
                "--place",
                "factory,4,5",
                "--construct",
                "101"
            ]),
            Err(ArgError::InvalidConstruct("101".into()))
        );
    }

    #[test]
    fn map_and_seed_apply_to_any_mode() {
        let Mode::Play { view, .. } = run(&["--map", "maps/a.ron", "--seed", "0x1F"]) else {
            panic!("play");
        };
        assert_eq!(view.map, Some(PathBuf::from("maps/a.ron")));
        assert_eq!(view.seed, Some(31));
        let Mode::Screenshot { view, .. } = run(&["--screenshot", "a.png", "--seed", "42"]) else {
            panic!("screenshot");
        };
        assert_eq!(view.seed, Some(42));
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
        assert_eq!(
            parse_strs(&["--save-map", "out.ron", "--screenshot", "a.png"]),
            Err(ArgError::SaveMapWithMode)
        );
        assert_eq!(
            parse_strs(&["--save-map", "out.ron", "--bench"]),
            Err(ArgError::SaveMapWithMode)
        );
    }

    #[test]
    fn editor_opens_a_file_or_a_generated_map() {
        let editor = |map: Option<&str>, seed: Option<u64>, fullscreen: bool| Mode::Play {
            fullscreen,
            view: View {
                editor: true,
                map: map.map(PathBuf::from),
                seed,
                ..View::default()
            },
        };
        assert_eq!(run(&["--editor"]), editor(None, None, true));
        assert_eq!(
            run(&["--editor", "a.ron", "--windowed"]),
            editor(Some("a.ron"), None, false)
        );
        // An option after --editor is not its file.
        assert_eq!(
            run(&["--editor", "--seed", "5"]),
            editor(None, Some(5), true)
        );
        assert_eq!(
            run(&["--map", "b.ron", "--editor"]),
            editor(Some("b.ron"), None, true)
        );
        assert_eq!(
            parse_strs(&["--editor", "a.ron", "--map", "b.ron"]),
            Err(ArgError::Repeated("--map"))
        );
        assert_eq!(
            parse_strs(&["--editor", "--editor"]),
            Err(ArgError::Repeated("--editor"))
        );
        match run(&["--editor", "--screenshot", "e.png", "--zoom", "60"]) {
            Mode::Screenshot { view, .. } => {
                assert!(view.editor);
                assert_eq!(view.distance, Some(60.0));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn editor_refuses_game_options() {
        for (args, flag) in [
            (&["--editor", "--bench"][..], "--bench"),
            (&["--editor", "--no-ai"], "--no-ai"),
            (
                &["--editor", "--screenshot", "e.png", "--ticks", "5"],
                "--ticks",
            ),
            (
                &[
                    "--editor",
                    "--screenshot",
                    "e.png",
                    "--place",
                    "factory,1,1",
                ],
                "--place",
            ),
        ] {
            assert_eq!(
                parse_strs(args),
                Err(ArgError::EditorWith(flag)),
                "{args:?}"
            );
        }
        assert_eq!(
            parse_strs(&["--editor", "--save-map", "out.ron"]),
            Err(ArgError::SaveMapWithMode)
        );
    }
}
