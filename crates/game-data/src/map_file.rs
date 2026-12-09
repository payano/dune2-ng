//! Map files: a map's terrain, relief (a level per tile and the ramps), ore and start
//! positions as RON text, kept in `assets/maps/`.
//!
//! The layers are written as rows of text, north to south, so a file stays readable and a
//! change to the map shows as a change to a few rows in a diff:
//!
//! ```ron
//! (
//!     version: 3,
//!     width: 4,
//!     height: 2,
//!     starts: [(1, 0), (0, 1)],
//!     terrain: ["rrsd", "rrsm"],     // one letter per tile, west to east
//!     levels: ["0000", "0001"],      // one plateau level per tile, 0 to 8
//!     ramps: [],                     // (x, y, East): a ramp's top tile and its way down
//!     ore: [(2, 0, [300, 450])],     // (x, y, amounts): ore tiles from (x, y) eastward
//!     buildings: [(0, "wall", 3, 0)],  // (player, type, x, y): x, y the north-west tile
//!     units: [(1, "tank", 2, 1)],      // (player, type, x, y)
//! )
//! ```
//!
//! Terrain letters: `s` sand, `d` dunes, `r` rock, `m` mountain. Levels are digits `0` to
//! [`MAX_LEVEL`]. The corner heights the game uses are not stored: they follow from the levels
//! and ramps by the rule all maps share ([`game_core::relief`]). Terrain and levels are
//! independent: a mountain stands high because its level is. A ramp `(x, y, East)` has its top
//! tile (first lane, on the cliff ring) at `(x, y)` and runs east, down one level; its three
//! lanes lie to the right looking downhill, and it is four tiles long. Ore amounts are in ore
//! units.
//!
//! A start position is the tile a player's construction yard is centred on, player 0 first.
//! The game places the rest of a base around it; this module only checks that the tile can
//! carry a building (flat rock).
//!
//! Buildings and units may be placed for a player before the game starts ([`Placed`]): a
//! building by its north-west tile, a unit by its tile, each by its type's name in the data
//! files. This module checks only that the player has a start and the tile is on the map; the
//! game checks the names against its rules and that each fits where it stands. Version 2 files
//! (before these lists) still load, with none.
//!
//! Loading checks everything a [`Map`] would panic on or the game could not use: the format
//! version, the size, every row's length, the characters, ramps (on the map, climbing exactly
//! one level, not overlapping), ore only on sand and dunes, and [`MIN_STARTS`] to
//! [`MAX_STARTS`] distinct starts on flat rock. A bad file is refused with a [`MapError`]
//! naming the problem and where it is.
//!
//! Version 1 files stored corner heights (`heights`, one base-36 digit per corner) instead of
//! levels and ramps. They still load: the relief is recovered from the corners
//! ([`Relief::recover`]), and the file is refused if that relief does not give the same
//! corners back. Saving always writes the current version.

use std::fmt;
use std::path::Path;

use game_core::relief::{DOWNHILL, MAX_LEVEL, RampProblem};
use game_core::{Map, Relief, Terrain};
use serde::{Deserialize, Serialize};

use crate::DataError;

/// The format version this game reads and writes. Raised whenever the format changes in a way
/// older games could misread; a file of any other version is refused.
pub const MAP_FORMAT_VERSION: u32 = 3;

/// The oldest format version this game still reads (upgrading it on loading).
pub const OLDEST_MAP_FORMAT_VERSION: u32 = 1;

/// The fewest start positions a map may have.
pub const MIN_STARTS: usize = 2;

/// The most start positions a map may have.
pub const MAX_STARTS: usize = 4;

/// A map with its relief and start positions: what a map file holds, checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapData {
    /// Terrain, corner heights and ore. Nothing is blocked: buildings come with the game. Its
    /// corner heights are always those `relief` writes ([`MapData::derive_corners`]).
    pub map: Map,
    /// The levels and ramps the corner heights come from; what a file stores.
    pub relief: Relief,
    /// Per player, player 0 first: the tile its construction yard is centred on.
    pub starts: Vec<(i32, i32)>,
    /// Buildings placed before the game starts, `at` their north-west tile.
    pub buildings: Vec<Placed>,
    /// Units placed before the game starts.
    pub units: Vec<Placed>,
}

/// A building or unit a map places for a player before the game starts.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Placed {
    /// The player (an index into the starts) it belongs to.
    pub player: u8,
    /// Its type's name in the data files.
    pub kind: String,
    /// A building's north-west tile, a unit's tile.
    pub at: (i32, i32),
}

impl Placed {
    pub fn new(player: u8, kind: impl Into<String>, at: (i32, i32)) -> Placed {
        Placed {
            player,
            kind: kind.into(),
            at,
        }
    }
}

impl MapData {
    /// `map` (whose corner heights are replaced) with `relief` and `starts`, and nothing
    /// placed.
    ///
    /// # Panics
    /// If `map` and `relief` differ in size, or a ramp leaves the map.
    #[must_use]
    pub fn new(mut map: Map, relief: Relief, starts: Vec<(i32, i32)>) -> MapData {
        relief.write_corners(&mut map);
        MapData {
            map,
            relief,
            starts,
            buildings: Vec::new(),
            units: Vec::new(),
        }
    }

    /// Writes the map's corner heights from its relief again, after a change to the relief.
    pub fn derive_corners(&mut self) {
        self.relief.write_corners(&mut self.map);
    }
}

/// The RON form of a map file. [`MapFile::to_data`] checks it; see the module docs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapFile {
    /// [`MAP_FORMAT_VERSION`].
    pub version: u32,
    pub width: i32,
    pub height: i32,
    /// Tiles `(x, y)`, player 0 first.
    pub starts: Vec<(i32, i32)>,
    /// `height` rows of `width` terrain letters.
    pub terrain: Vec<String>,
    /// `height` rows of `width` level digits.
    pub levels: Vec<String>,
    /// The ramps.
    pub ramps: Vec<RampEntry>,
    /// Runs of ore tiles.
    pub ore: Vec<OreRun>,
    /// Buildings placed before the game starts (none in version 2).
    #[serde(default)]
    pub buildings: Vec<PlacedEntry>,
    /// Units placed before the game starts (none in version 2).
    #[serde(default)]
    pub units: Vec<PlacedEntry>,
}

/// A placed building or unit: `(player, "type", x, y)`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacedEntry(pub u8, pub String, pub i32, pub i32);

/// A version 1 map file: corner heights instead of levels and ramps.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MapFileV1 {
    version: u32,
    width: i32,
    height: i32,
    starts: Vec<(i32, i32)>,
    terrain: Vec<String>,
    /// `height + 1` rows of `width + 1` base-36 height digits.
    heights: Vec<String>,
    ore: Vec<OreRun>,
}

/// A ramp: its top tile `(x, y)` and the way down, `(x, y, East)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RampEntry(pub i32, pub i32, pub Downhill);

/// The way down a ramp runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Downhill {
    East,
    South,
    West,
    North,
}

impl Downhill {
    /// In [`DOWNHILL`]'s order.
    const ALL: [Downhill; 4] = [Self::East, Self::South, Self::West, Self::North];

    /// The step it points along.
    #[must_use]
    pub fn step(self) -> (i32, i32) {
        DOWNHILL[self as usize]
    }

    /// The direction of `step`, if it is one of [`DOWNHILL`].
    #[must_use]
    pub fn of(step: (i32, i32)) -> Option<Downhill> {
        DOWNHILL
            .iter()
            .position(|&d| d == step)
            .map(|i| Self::ALL[i])
    }
}

/// Ore on the tiles from `(x, y)` eastward, one amount per tile: `(x, y, [amounts])`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OreRun(pub i32, pub i32, pub Vec<u16>);

/// Only the version, read before the rest so a file from another version is refused for that
/// reason, not for fields this game does not know.
#[derive(Deserialize)]
struct VersionOnly {
    version: u32,
}

/// Why a map file was refused, or a map cannot be written to one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MapError {
    /// Not RON, or not the fields of a map file.
    Syntax(String),
    Version(u32),
    Size {
        width: i32,
        height: i32,
    },
    /// A layer has the wrong number of rows.
    Rows {
        layer: &'static str,
        rows: usize,
        expected: usize,
    },
    /// A row of a layer has the wrong length.
    RowLength {
        layer: &'static str,
        row: usize,
        len: usize,
        expected: usize,
    },
    /// A character that is no terrain letter, level digit or height digit.
    BadChar {
        layer: &'static str,
        row: usize,
        column: usize,
        found: char,
    },
    /// A tile of a map being written is above [`MAX_LEVEL`].
    TooHigh {
        tile: (i32, i32),
        level: u8,
    },
    /// A tile ramp number `ramp` (from 0) needs lies off the map.
    RampOffMap {
        ramp: usize,
        at: (i32, i32),
    },
    /// Ramp number `ramp` does not climb exactly one level: tile `at` is at the wrong level.
    RampClimb {
        ramp: usize,
        at: (i32, i32),
    },
    /// The footprints (lanes and side walls) of two ramps overlap.
    RampOverlap {
        ramp: usize,
        other: usize,
    },
    /// A version 1 file's corner heights are not plateaus and ramps: recovered as levels and
    /// ramps, this corner comes out different.
    NotLevels {
        corner: (i32, i32),
    },
    /// An ore run reaches off the map.
    OreOffMap {
        at: (i32, i32),
    },
    /// An ore run has an amount of zero.
    OreZero {
        at: (i32, i32),
    },
    /// Two ore runs cover the same tile.
    OreTwice {
        at: (i32, i32),
    },
    /// Ore on rock or mountain.
    OreOn {
        at: (i32, i32),
        terrain: Terrain,
    },
    StartCount(usize),
    StartOffMap {
        player: usize,
        at: (i32, i32),
    },
    StartShared {
        player: usize,
        other: usize,
    },
    /// A start's tile cannot carry a building.
    StartNotRock {
        player: usize,
        at: (i32, i32),
    },
    /// A placed building or unit (`what`: "building" or "unit", number `index` from 0) belongs
    /// to a player without a start.
    PlacedPlayer {
        what: &'static str,
        index: usize,
        player: u8,
    },
    /// A placed building or unit lies off the map.
    PlacedOffMap {
        what: &'static str,
        index: usize,
        at: (i32, i32),
    },
    /// A placed building or unit has no type name.
    PlacedNoKind {
        what: &'static str,
        index: usize,
    },
}

impl fmt::Display for MapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(error) => write!(f, "not a map file: {error}"),
            Self::Version(version) => write!(
                f,
                "map format version {version}, but this game reads versions \
                 {OLDEST_MAP_FORMAT_VERSION} to {MAP_FORMAT_VERSION}"
            ),
            Self::Size { width, height } => write!(
                f,
                "size {width}x{height}: each side must be 1 to {}",
                Map::MAX_SIDE
            ),
            Self::Rows {
                layer,
                rows,
                expected,
            } => write!(f, "{layer} has {rows} rows, the size needs {expected}"),
            Self::RowLength {
                layer,
                row,
                len,
                expected,
            } => write!(
                f,
                "{layer} row {row} is {len} characters long, the size needs {expected}"
            ),
            Self::BadChar {
                layer,
                row,
                column,
                found,
            } => {
                let allowed = match *layer {
                    "terrain" => "s, d, r or m",
                    "levels" => "a level from 0 to 8",
                    _ => "0-9 or a-z",
                };
                write!(
                    f,
                    "{layer} row {row}, column {column}: '{found}' is not {allowed}"
                )
            }
            Self::TooHigh { tile, level } => write!(
                f,
                "tile {tile:?} is at level {level}; map files hold levels up to {MAX_LEVEL}"
            ),
            Self::RampOffMap { ramp, at } => {
                write!(f, "ramp {ramp} reaches off the map at {at:?}")
            }
            Self::RampClimb { ramp, at } => write!(
                f,
                "ramp {ramp} does not climb exactly one level: tile {at:?} is at the wrong level \
                 (its approach and top must be one level above its run and foot)"
            ),
            Self::RampOverlap { ramp, other } => {
                write!(f, "ramps {other} and {ramp} overlap")
            }
            Self::NotLevels { corner } => write!(
                f,
                "the corner heights are not plateaus and ramps (corner {corner:?} does not fit)"
            ),
            Self::OreOffMap { at } => write!(f, "ore at {at:?} lies off the map"),
            Self::OreZero { at } => write!(f, "ore at {at:?} has an amount of 0"),
            Self::OreTwice { at } => write!(f, "ore at {at:?} is given twice"),
            Self::OreOn { at, terrain } => write!(
                f,
                "ore at {at:?} lies on {}; ore lies only on sand and dunes",
                terrain_name(*terrain)
            ),
            Self::StartCount(count) => write!(
                f,
                "{count} start positions; a map needs {MIN_STARTS} to {MAX_STARTS}"
            ),
            Self::StartOffMap { player, at } => {
                write!(f, "player {player}'s start {at:?} lies off the map")
            }
            Self::StartShared { player, other } => {
                write!(f, "players {other} and {player} have the same start")
            }
            Self::StartNotRock { player, at } => write!(
                f,
                "player {player}'s start {at:?} is not on flat rock, where a construction yard can stand"
            ),
            Self::PlacedPlayer {
                what,
                index,
                player,
            } => write!(
                f,
                "{what} {index} belongs to player {player}, who has no start position"
            ),
            Self::PlacedOffMap { what, index, at } => {
                write!(f, "{what} {index} at {at:?} lies off the map")
            }
            Self::PlacedNoKind { what, index } => write!(f, "{what} {index} has no type"),
        }
    }
}

impl std::error::Error for MapError {}

fn terrain_name(terrain: Terrain) -> &'static str {
    match terrain {
        Terrain::Sand => "sand",
        Terrain::Dunes => "dunes",
        Terrain::Rock => "rock",
        Terrain::Mountain => "mountain",
    }
}

const fn terrain_letter(terrain: Terrain) -> char {
    match terrain {
        Terrain::Sand => 's',
        Terrain::Dunes => 'd',
        Terrain::Rock => 'r',
        Terrain::Mountain => 'm',
    }
}

const fn letter_terrain(letter: char) -> Option<Terrain> {
    match letter {
        's' => Some(Terrain::Sand),
        'd' => Some(Terrain::Dunes),
        'r' => Some(Terrain::Rock),
        'm' => Some(Terrain::Mountain),
        _ => None,
    }
}

/// Parses map file text into its RON form, unchecked ([`MapFile::to_data`] checks it). A
/// version 1 file is upgraded to the current version on the way ([`MapFileV1::upgrade`]).
///
/// # Errors
/// [`MapError::Version`] for a file of a version this game does not read, else
/// [`MapError::Syntax`] with the RON error and its position; for a version 1 file also what
/// its upgrade finds wrong.
pub fn parse_map(text: &str) -> Result<MapFile, MapError> {
    let syntax = |error: ron::error::SpannedError| MapError::Syntax(error.to_string());
    match ron::from_str::<VersionOnly>(text).map_err(syntax)?.version {
        MAP_FORMAT_VERSION => ron::from_str(text).map_err(syntax),
        // The same fields, without buildings and units (which default to none).
        2 => {
            let mut file: MapFile = ron::from_str(text).map_err(syntax)?;
            file.version = MAP_FORMAT_VERSION;
            Ok(file)
        }
        1 => ron::from_str::<MapFileV1>(text).map_err(syntax)?.upgrade(),
        version => Err(MapError::Version(version)),
    }
}

/// Checks the size of a map file.
fn check_size(width: i32, height: i32) -> Result<(), MapError> {
    let side = 1..=Map::MAX_SIDE;
    if side.contains(&width) && side.contains(&height) {
        Ok(())
    } else {
        Err(MapError::Size { width, height })
    }
}

impl MapFileV1 {
    /// This file in the current format: its relief recovered from the corner heights.
    ///
    /// # Errors
    /// A wrong size, heights rows or characters, or [`MapError::NotLevels`] if the corners are
    /// not plateaus and ramps.
    fn upgrade(self) -> Result<MapFile, MapError> {
        debug_assert_eq!(self.version, 1);
        let (width, height) = (self.width, self.height);
        check_size(width, height)?;
        let mut map = Map::new(width, height);
        for_each_char(
            &self.heights,
            "heights",
            (width + 1, height + 1),
            |x, y, c| {
                let h = c.to_digit(36).filter(|_| !c.is_ascii_uppercase())?;
                map.set_corner_height(x, y, u8::try_from(h).ok()?);
                Some(())
            },
        )?;
        let relief = Relief::recover(&map);
        let mut derived = map.clone();
        relief.write_corners(&mut derived);
        if let Some(i) = (0..map.height_layer().len())
            .find(|&i| map.height_layer()[i] != derived.height_layer()[i])
        {
            let row = width + 1;
            let i = i32::try_from(i).expect("a corner index of a map of at most 1024 sides");
            return Err(MapError::NotLevels {
                corner: (i % row, i / row),
            });
        }
        Ok(MapFile {
            version: MAP_FORMAT_VERSION,
            width,
            height,
            starts: self.starts,
            terrain: self.terrain,
            levels: level_rows(&relief),
            ramps: ramp_entries(&relief),
            ore: self.ore,
            buildings: Vec::new(),
            units: Vec::new(),
        })
    }
}

/// The level rows of `relief` (levels above 9 would not be digits: callers check).
fn level_rows(relief: &Relief) -> Vec<String> {
    (0..relief.height())
        .map(|y| {
            (0..relief.width())
                .map(|x| {
                    let level = relief.level(x, y).expect("on the map");
                    char::from_digit(u32::from(level), 36).unwrap_or('?')
                })
                .collect()
        })
        .collect()
}

/// The ramps of `relief` as file entries.
///
/// # Panics
/// If a ramp runs in no direction of [`DOWNHILL`].
fn ramp_entries(relief: &Relief) -> Vec<RampEntry> {
    relief
        .ramps()
        .iter()
        .map(|ramp| {
            let down = Downhill::of(ramp.down).expect("ramps run east, south, west or north");
            RampEntry(ramp.top.0, ramp.top.1, down)
        })
        .collect()
}

/// Parses and checks map file text.
///
/// # Errors
/// See [`parse_map`] and [`MapFile::to_data`].
pub fn map_from_str(text: &str) -> Result<MapData, MapError> {
    parse_map(text)?.to_data()
}

impl MapFile {
    /// The map and starts this file describes.
    ///
    /// # Errors
    /// The first problem found, in the order of the module docs.
    pub fn to_data(&self) -> Result<MapData, MapError> {
        if self.version != MAP_FORMAT_VERSION {
            return Err(MapError::Version(self.version));
        }
        let (width, height) = (self.width, self.height);
        check_size(width, height)?;
        let mut map = Map::new(width, height);
        for_each_char(&self.terrain, "terrain", (width, height), |x, y, c| {
            map.set_terrain(x, y, letter_terrain(c)?);
            Some(())
        })?;
        let mut relief = Relief::flat(width, height);
        for_each_char(&self.levels, "levels", (width, height), |x, y, c| {
            let level = u8::try_from(c.to_digit(10)?).ok()?;
            relief.set_level(x, y, Some(level).filter(|&l| l <= MAX_LEVEL)?);
            Some(())
        })?;
        let ramps = (self.ramps.iter())
            .map(|&RampEntry(x, y, down)| relief.ramp((x, y), down.step()))
            .collect();
        relief.set_ramps(ramps);
        relief.check().map_err(|(ramp, problem)| match problem {
            RampProblem::OffMap(at) => MapError::RampOffMap { ramp, at },
            RampProblem::Climb(at) => MapError::RampClimb { ramp, at },
            RampProblem::Overlap(other) => MapError::RampOverlap { ramp, other },
        })?;
        relief.write_corners(&mut map);
        for OreRun(x0, y, amounts) in &self.ore {
            for (x, &amount) in (*x0..).zip(amounts) {
                let at = (x, *y);
                let tile = map.get(x, *y).ok_or(MapError::OreOffMap { at })?;
                if amount == 0 {
                    return Err(MapError::OreZero { at });
                }
                if tile.ore > 0 {
                    return Err(MapError::OreTwice { at });
                }
                if !matches!(tile.terrain, Terrain::Sand | Terrain::Dunes) {
                    return Err(MapError::OreOn {
                        at,
                        terrain: tile.terrain,
                    });
                }
                map.set_ore(x, *y, amount);
            }
        }
        if !(MIN_STARTS..=MAX_STARTS).contains(&self.starts.len()) {
            return Err(MapError::StartCount(self.starts.len()));
        }
        for (player, &at) in self.starts.iter().enumerate() {
            if !map.in_bounds(at.0, at.1) {
                return Err(MapError::StartOffMap { player, at });
            }
            if let Some(other) = self.starts[..player].iter().position(|&s| s == at) {
                return Err(MapError::StartShared { player, other });
            }
            if !map.is_buildable(at.0, at.1) {
                return Err(MapError::StartNotRock { player, at });
            }
        }
        let placed = |what: &'static str, entries: &[PlacedEntry]| {
            (entries.iter().enumerate())
                .map(|(index, PlacedEntry(player, kind, x, y))| {
                    if usize::from(*player) >= self.starts.len() {
                        return Err(MapError::PlacedPlayer {
                            what,
                            index,
                            player: *player,
                        });
                    }
                    if !map.in_bounds(*x, *y) {
                        return Err(MapError::PlacedOffMap {
                            what,
                            index,
                            at: (*x, *y),
                        });
                    }
                    if kind.trim().is_empty() {
                        return Err(MapError::PlacedNoKind { what, index });
                    }
                    Ok(Placed::new(*player, kind.clone(), (*x, *y)))
                })
                .collect::<Result<Vec<_>, _>>()
        };
        let buildings = placed("building", &self.buildings)?;
        let units = placed("unit", &self.units)?;
        Ok(MapData {
            map,
            relief,
            buildings,
            units,
            starts: self.starts.clone(),
        })
    }
}

/// Calls `set(x, y, c)` for every character of `rows`, which must be `size.1` rows of `size.0`
/// characters; `set` returns `None` for a character it does not take.
fn for_each_char(
    rows: &[String],
    layer: &'static str,
    (width, height): (i32, i32),
    mut set: impl FnMut(i32, i32, char) -> Option<()>,
) -> Result<(), MapError> {
    let expected = height.unsigned_abs() as usize;
    if rows.len() != expected {
        return Err(MapError::Rows {
            layer,
            rows: rows.len(),
            expected,
        });
    }
    for (row, (y, text)) in (0..).zip(rows).enumerate() {
        let len = text.chars().count();
        let expected = width.unsigned_abs() as usize;
        if len != expected {
            return Err(MapError::RowLength {
                layer,
                row,
                len,
                expected,
            });
        }
        for (column, (x, c)) in (0..).zip(text.chars()).enumerate() {
            set(x, y, c).ok_or(MapError::BadChar {
                layer,
                row,
                column,
                found: c,
            })?;
        }
    }
    Ok(())
}

impl MapData {
    /// The RON form of this map.
    ///
    /// # Errors
    /// [`MapError::TooHigh`] if a tile is above [`MAX_LEVEL`].
    pub fn to_file(&self) -> Result<MapFile, MapError> {
        let map = &self.map;
        let (width, height) = (map.width(), map.height());
        let terrain = (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| terrain_letter(map.get(x, y).expect("on the map").terrain))
                    .collect()
            })
            .collect();
        let relief = &self.relief;
        if let Some(i) = relief.levels().iter().position(|&l| l > MAX_LEVEL) {
            let i = i32::try_from(i).expect("a tile index of a map of at most 1024 sides");
            return Err(MapError::TooHigh {
                tile: (i % width, i / width),
                level: relief.levels()[i.unsigned_abs() as usize],
            });
        }
        let mut ore = Vec::new();
        for y in 0..height {
            let mut run: Option<OreRun> = None;
            for x in 0..width {
                let amount = map.get(x, y).expect("on the map").ore;
                if amount == 0 {
                    ore.extend(run.take());
                } else if let Some(OreRun(_, _, amounts)) = &mut run {
                    amounts.push(amount);
                } else {
                    run = Some(OreRun(x, y, vec![amount]));
                }
            }
            ore.extend(run);
        }
        Ok(MapFile {
            version: MAP_FORMAT_VERSION,
            width,
            height,
            starts: self.starts.clone(),
            terrain,
            levels: level_rows(relief),
            ramps: ramp_entries(relief),
            ore,
            buildings: entries(&self.buildings),
            units: entries(&self.units),
        })
    }

    /// This map as map file text, with a comment explaining each field.
    ///
    /// # Errors
    /// See [`MapData::to_file`].
    pub fn to_text(&self) -> Result<String, MapError> {
        Ok(file_text(&self.to_file()?))
    }
}

/// `placed` as file entries.
fn entries(placed: &[Placed]) -> Vec<PlacedEntry> {
    (placed.iter())
        .map(|p| PlacedEntry(p.player, p.kind.clone(), p.at.0, p.at.1))
        .collect()
}

/// `file` as map file text: one row per line, so a diff shows the rows that changed.
#[must_use]
pub fn file_text(file: &MapFile) -> String {
    use std::fmt::Write as _;

    let mut out = String::new();
    let quoted = |rows: &[String]| -> String {
        rows.iter()
            .map(|row| format!("        \"{row}\",\n"))
            .collect()
    };
    let starts: Vec<String> = file
        .starts
        .iter()
        .map(|(x, y)| format!("({x}, {y})"))
        .collect();
    let ramps: String = file
        .ramps
        .iter()
        .map(|RampEntry(x, y, down)| format!("        ({x}, {y}, {down:?}),\n"))
        .collect();
    let ore: String = file
        .ore
        .iter()
        .map(|OreRun(x, y, amounts)| {
            let amounts: Vec<String> = amounts.iter().map(u16::to_string).collect();
            format!("        ({x}, {y}, [{}]),\n", amounts.join(", "))
        })
        .collect();
    let placed = |entries: &[PlacedEntry]| -> String {
        (entries.iter())
            .map(|PlacedEntry(player, kind, x, y)| {
                format!("        ({player}, {kind:?}, {x}, {y}),\n")
            })
            .collect()
    };
    let _ = write!(
        out,
        "\
// A map (see the game-data crate's map_file module). Rows run north to south, west to east.
(
    version: {version},
    width: {width},
    height: {height},
    // Per player, player 0 first: the tile its construction yard is centred on.
    starts: [{starts}],
    // One row of tiles per line: s sand, d dunes, r rock, m mountain.
    terrain: [
{terrain}    ],
    // One row of plateau levels per line, 0-8. Cliffs run where levels meet.
    levels: [
{levels}    ],
    // Ramps: (x, y, way down). (x, y) is the top of the first lane, on the upper level's
    // cliff edge; the ramp runs 4 tiles down one level, 3 lanes wide to the right looking down.
    ramps: [
{ramps}    ],
    // Ore: (x, y, [amounts]) gives the tiles from (x, y) eastward their ore, in ore units.
    ore: [
{ore}    ],
    // Buildings placed before the game starts: (player, type, x, y), (x, y) the north-west tile.
    buildings: [
{buildings}    ],
    // Units placed before the game starts: (player, type, x, y).
    units: [
{units}    ],
)
",
        version = file.version,
        width = file.width,
        height = file.height,
        starts = starts.join(", "),
        terrain = quoted(&file.terrain),
        levels = quoted(&file.levels),
        buildings = placed(&file.buildings),
        units = placed(&file.units),
    );
    out
}

/// Loads and checks the map file at `path`.
///
/// # Errors
/// [`DataError::Io`] if it cannot be read, [`DataError::Map`] if it is refused.
pub fn load_map(path: &Path) -> Result<MapData, DataError> {
    let text = std::fs::read_to_string(path).map_err(|error| DataError::Io {
        path: path.to_owned(),
        error,
    })?;
    map_from_str(&text).map_err(|error| DataError::Map {
        file: path.display().to_string(),
        error,
    })
}

/// Writes `data` as a map file to `path`.
///
/// # Errors
/// [`DataError::Map`] if the map cannot be written as a file, [`DataError::Io`] if the file
/// cannot be written.
pub fn save_map(path: &Path, data: &MapData) -> Result<(), DataError> {
    let text = data.to_text().map_err(|error| DataError::Map {
        file: path.display().to_string(),
        error,
    })?;
    std::fs::write(path, text).map_err(|error| DataError::Io {
        path: path.to_owned(),
        error,
    })
}

#[cfg(test)]
mod tests {
    use game_core::mapgen::{self, MapGenParams};

    use super::*;

    /// The example from the module docs.
    const SMALL: &str = r#"(
        version: 3,
        width: 4,
        height: 2,
        starts: [(1, 0), (0, 1)],
        terrain: ["rrsd", "rrsm"],
        levels: ["0000", "0001"],
        ramps: [],
        ore: [(2, 0, [300, 450])],
        buildings: [(0, "wall", 3, 0)],
        units: [(1, "tank", 2, 1)],
    )"#;

    /// [`SMALL`] as a version 2 file: no buildings or units.
    const SMALL_V2: &str = r#"(
        version: 2,
        width: 4,
        height: 2,
        starts: [(1, 0), (0, 1)],
        terrain: ["rrsd", "rrsm"],
        levels: ["0000", "0001"],
        ramps: [],
        ore: [(2, 0, [300, 450])],
    )"#;

    /// [`SMALL`] as a version 1 file.
    const SMALL_V1: &str = r#"(
        version: 1,
        width: 4,
        height: 2,
        starts: [(1, 0), (0, 1)],
        terrain: ["rrsd", "rrsm"],
        heights: ["00000", "00000", "00004"],
        ore: [(2, 0, [300, 450])],
    )"#;

    /// A 24×16 sand map with a rock plateau (level 1) over x 2..12, y 2..12, a ramp down its
    /// east side and starts on the plateau and below it.
    fn ramped() -> MapData {
        let mut map = Map::new(24, 16);
        let mut relief = Relief::flat(24, 16);
        for y in 2..12 {
            for x in 2..12 {
                map.set_terrain(x, y, Terrain::Rock);
                relief.set_level(x, y, 1);
            }
        }
        for y in 2..12 {
            for x in 18..22 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        relief.set_ramps(vec![relief.ramp((11, 4), (1, 0))]);
        MapData::new(map, relief, vec![(6, 6), (20, 6)])
    }

    /// A map of `seed` from the generator, with two starts on flat rock.
    fn generated(seed: u64) -> MapData {
        let (map, report) = mapgen::generate_with_report(&MapGenParams {
            seed,
            ..MapGenParams::default()
        });
        let rock: Vec<(i32, i32)> = (0..map.height())
            .flat_map(|y| (0..map.width()).map(move |x| (x, y)))
            .filter(|&(x, y)| map.is_buildable(x, y))
            .collect();
        let starts = vec![rock[0], rock[rock.len() - 1]];
        let relief = report.relief(&map);
        MapData::new(map, relief, starts)
    }

    #[test]
    fn a_small_file_loads() {
        let data = map_from_str(SMALL).unwrap_or_else(|e| panic!("{e}"));
        let map = &data.map;
        assert_eq!((map.width(), map.height()), (4, 2));
        assert_eq!(data.starts, [(1, 0), (0, 1)]);
        assert_eq!(map.get(3, 0).unwrap().terrain, Terrain::Dunes);
        assert_eq!(map.get(3, 1).unwrap().terrain, Terrain::Mountain);
        assert_eq!(data.relief.level(3, 1), Some(1));
        assert_eq!(map.corner_height(4, 2), Some(4));
        assert_eq!(map.corner_height(3, 2), Some(0));
        assert_eq!(map.get(2, 0).unwrap().ore, 300);
        assert_eq!(map.get(3, 0).unwrap().ore, 450);
        assert_eq!(map.get(2, 1).unwrap().ore, 0);
        assert!(!map.blocked_layer().contains(&true));
    }

    #[test]
    fn placed_buildings_and_units_load_and_round_trip() {
        let data = map_from_str(SMALL).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(data.buildings, [Placed::new(0, "wall", (3, 0))]);
        assert_eq!(data.units, [Placed::new(1, "tank", (2, 1))]);
        let text = data.to_text().unwrap();
        assert!(text.contains("(0, \"wall\", 3, 0),"), "{text}");
        assert_eq!(map_from_str(&text).unwrap(), data);
        // A version 2 file has none, and is otherwise the same map.
        let v2 = map_from_str(SMALL_V2).unwrap_or_else(|e| panic!("{e}"));
        assert!(v2.buildings.is_empty() && v2.units.is_empty());
        assert_eq!(v2.map, data.map);
        assert_eq!(v2.starts, data.starts);
        assert!(v2.to_text().unwrap().contains("version: 3,"));
    }

    #[test]
    fn a_version_1_file_loads_as_levels_and_ramps() {
        let v1 = map_from_str(SMALL_V1).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(v1, map_from_str(SMALL_V2).unwrap());
        assert!(v1.to_text().unwrap().contains("version: 3,"));
    }

    #[test]
    fn generated_maps_recover_exactly_from_version_1_files() {
        for seed in [0, 1, 7, 12, 31] {
            let data = generated(seed);
            // Written as version 1 did: one base-36 digit per corner.
            let map = &data.map;
            let heights: Vec<String> = (0..=map.height())
                .map(|cy| {
                    (0..=map.width())
                        .map(|cx| {
                            let h = map.corner_height(cx, cy).unwrap();
                            char::from_digit(u32::from(h), 36).unwrap()
                        })
                        .collect()
                })
                .collect();
            let file = data.to_file().unwrap();
            let quote = |rows: &[String]| {
                let rows: Vec<String> = rows.iter().map(|r| format!("\"{r}\"")).collect();
                rows.join(", ")
            };
            let ore: Vec<String> = (file.ore.iter())
                .map(|OreRun(x, y, a)| format!("({x}, {y}, {a:?})"))
                .collect();
            let starts: Vec<String> = (data.starts.iter())
                .map(|(x, y)| format!("({x}, {y})"))
                .collect();
            let v1 = format!(
                "(version: 1, width: {}, height: {}, starts: [{}], terrain: [{}], heights: [{}], ore: [{}])",
                map.width(),
                map.height(),
                starts.join(", "),
                quote(&file.terrain),
                quote(&heights),
                ore.join(", "),
            );
            let back = map_from_str(&v1).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
            assert!(back.map == data.map, "seed {seed}: the map changed");
            let mut ramps = data.relief.ramps().to_vec();
            ramps.sort_unstable_by_key(|r| (r.top.1, r.top.0));
            assert_eq!(back.relief.ramps(), ramps, "seed {seed}");
        }
    }

    #[test]
    fn version_1_heights_that_are_not_levels_are_refused() {
        // A lone raised corner: no levels give it.
        let text = SMALL_V1.replace("\"00000\", \"00004\"", "\"00400\", \"00004\"");
        assert_eq!(
            map_from_str(&text),
            Err(MapError::NotLevels { corner: (2, 0) })
        );
    }

    #[test]
    fn generated_maps_round_trip() {
        for seed in [0, 1, 7] {
            let data = generated(seed);
            let text = data.to_text().unwrap();
            let back = map_from_str(&text).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
            assert!(back == data, "seed {seed}: the map changed on the way");
            // And the text is stable: written again, it reads the same.
            assert_eq!(back.to_text().unwrap(), text);
        }
    }

    #[test]
    fn ramps_round_trip_and_join_their_levels() {
        let data = ramped();
        let text = data.to_text().unwrap();
        assert!(text.contains("\n        (11, 4, East),\n"), "{text}");
        let back = map_from_str(&text).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(back, data);
        // Up the ramp from the low ground onto the plateau.
        assert!((3..=16).all(|x| back.map.is_passable(x, 5)));
        assert_eq!(back.map.corner_height(13, 5), Some(2));
    }

    #[test]
    fn bad_ramps_are_refused() {
        let text = ramped().to_text().unwrap();
        let with =
            |ramps: &str| map_from_str(&text.replace("(11, 4, East),", ramps)).expect_err(ramps);
        assert_eq!(
            with("(11, 4, West),"),
            MapError::RampClimb {
                ramp: 0,
                at: (12, 4)
            }
        );
        assert_eq!(
            with("(4, 4, East),"),
            MapError::RampClimb {
                ramp: 0,
                at: (5, 4)
            }
        );
        assert_eq!(
            with("(11, 14, East),"),
            MapError::RampOffMap {
                ramp: 0,
                at: (10, 16)
            }
        );
        assert_eq!(
            with("(11, 4, East), (11, 7, East),"),
            MapError::RampOverlap { ramp: 1, other: 0 }
        );
        let message = with("(11, 4, West),").to_string();
        assert!(
            message.contains("ramp 0 does not climb exactly one level"),
            "{message}"
        );
    }

    #[test]
    fn the_text_has_a_row_per_line() {
        let text = map_from_str(SMALL).unwrap().to_text().unwrap();
        assert!(
            text.contains("\n        \"rrsd\",\n        \"rrsm\",\n"),
            "{text}"
        );
        assert!(
            text.contains("\n        \"0000\",\n        \"0001\",\n"),
            "{text}"
        );
        assert!(text.contains("\n        (2, 0, [300, 450]),\n"), "{text}");
        assert!(text.contains("starts: [(1, 0), (0, 1)],"), "{text}");
    }

    /// The error for `SMALL` with `from` replaced by `to`.
    fn error_with(from: &str, to: &str) -> MapError {
        assert!(SMALL.contains(from), "{from}");
        let text = SMALL.replacen(from, to, 1);
        map_from_str(&text).expect_err(&text)
    }

    #[test]
    fn bad_files_are_refused_with_the_reason() {
        use MapError as E;
        let cases = [
            (("version: 3", "version: 4"), E::Version(4)),
            (("version: 3", "version: 0"), E::Version(0)),
            (
                ("(0, \"wall\", 3, 0)", "(2, \"wall\", 3, 0)"),
                E::PlacedPlayer {
                    what: "building",
                    index: 0,
                    player: 2,
                },
            ),
            (
                ("(1, \"tank\", 2, 1)", "(1, \"tank\", 2, 2)"),
                E::PlacedOffMap {
                    what: "unit",
                    index: 0,
                    at: (2, 2),
                },
            ),
            (
                ("(1, \"tank\", 2, 1)", "(1, \" \", 2, 1)"),
                E::PlacedNoKind {
                    what: "unit",
                    index: 0,
                },
            ),
            (
                ("ore:", "orez: [], ore:"),
                E::Syntax(String::new()), // any syntax error
            ),
            (
                ("ramps: [],", ""),
                E::Syntax(String::new()), // a field missing
            ),
            (
                ("width: 4", "width: 0"),
                E::Size {
                    width: 0,
                    height: 2,
                },
            ),
            (
                ("\"rrsd\", \"rrsm\"", "\"rrsd\""),
                E::Rows {
                    layer: "terrain",
                    rows: 1,
                    expected: 2,
                },
            ),
            (
                ("\"rrsm\"", "\"rrs\""),
                E::RowLength {
                    layer: "terrain",
                    row: 1,
                    len: 3,
                    expected: 4,
                },
            ),
            (
                ("\"rrsm\"", "\"rrsx\""),
                E::BadChar {
                    layer: "terrain",
                    row: 1,
                    column: 3,
                    found: 'x',
                },
            ),
            (
                ("\"0001\"", "\"0009\""),
                E::BadChar {
                    layer: "levels",
                    row: 1,
                    column: 3,
                    found: '9',
                },
            ),
            (
                ("\"0000\", \"0001\"", "\"0000\""),
                E::Rows {
                    layer: "levels",
                    rows: 1,
                    expected: 2,
                },
            ),
            (("[300, 450]", "[300, 450, 1]"), E::OreOffMap { at: (4, 0) }),
            (("[300, 450]", "[300, 0]"), E::OreZero { at: (3, 0) }),
            (
                ("(2, 0, [300, 450])", "(2, 0, [300, 450]), (3, 0, [9])"),
                E::OreTwice { at: (3, 0) },
            ),
            (
                ("(2, 0, [300, 450])", "(1, 1, [300])"),
                E::OreOn {
                    at: (1, 1),
                    terrain: Terrain::Rock,
                },
            ),
            (("[(1, 0), (0, 1)]", "[(1, 0)]"), E::StartCount(1)),
            (
                ("[(1, 0), (0, 1)]", "[(1, 0), (0, 2)]"),
                E::StartOffMap {
                    player: 1,
                    at: (0, 2),
                },
            ),
            (
                ("[(1, 0), (0, 1)]", "[(1, 0), (1, 0)]"),
                E::StartShared {
                    player: 1,
                    other: 0,
                },
            ),
            (
                ("[(1, 0), (0, 1)]", "[(1, 0), (2, 1)]"),
                E::StartNotRock {
                    player: 1,
                    at: (2, 1),
                },
            ),
        ];
        for ((from, to), expected) in cases {
            let error = error_with(from, to);
            let message = error.to_string();
            if let E::Syntax(_) = expected {
                assert!(matches!(error, E::Syntax(_)), "{from} -> {to}: {error:?}");
            } else {
                assert_eq!(error, expected, "{from} -> {to}: {message}");
            }
            assert!(!message.is_empty());
        }
        // Version 1 files are checked as before.
        let text = SMALL_V1.replace("\"00004\"", "\"0000?\"");
        assert_eq!(
            map_from_str(&text),
            Err(E::BadChar {
                layer: "heights",
                row: 2,
                column: 4,
                found: '?',
            })
        );
    }

    #[test]
    fn messages_say_what_is_wrong() {
        let message = error_with("version: 3", "version: 4").to_string();
        assert!(
            message.contains("version 4") && message.contains("versions 1 to 3"),
            "{message}"
        );
        let message = error_with("\"0001\"", "\"000x\"").to_string();
        assert!(
            message.contains("levels row 1, column 3: 'x' is not a level from 0 to 8"),
            "{message}"
        );
        // A cliff on the start tile: not flat.
        let message = error_with("\"0000\", \"0001\"", "\"1100\", \"0001\"").to_string();
        assert!(
            message.contains("player 0's start (1, 0) is not on flat rock"),
            "{message}"
        );
    }

    #[test]
    fn maps_too_high_for_a_file_are_not_written() {
        let mut data = map_from_str(SMALL).unwrap();
        data.relief.set_level(1, 1, MAX_LEVEL);
        assert!(data.to_text().is_ok());
        data.relief.set_level(1, 1, MAX_LEVEL + 1);
        assert_eq!(
            data.to_text(),
            Err(MapError::TooHigh {
                tile: (1, 1),
                level: MAX_LEVEL + 1
            })
        );
    }

    #[test]
    fn load_and_save_go_through_files() {
        let dir = std::env::temp_dir().join(format!("game-data-map-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("small.ron");
        let data = map_from_str(SMALL).unwrap();
        save_map(&path, &data).unwrap();
        assert_eq!(load_map(&path).unwrap(), data);
        std::fs::write(&path, SMALL.replace("version: 3", "version: 9")).unwrap();
        let error = load_map(&path).unwrap_err().to_string();
        assert!(
            error.contains("small.ron") && error.contains("version 9"),
            "{error}"
        );
        let missing = load_map(&dir.join("missing.ron")).unwrap_err();
        assert!(matches!(missing, DataError::Io { .. }));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
