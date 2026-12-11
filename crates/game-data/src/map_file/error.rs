//! Why a map file was refused ([`MapError`]).

use std::fmt;

use game_core::map::relief::MAX_LEVEL;
use game_core::{Map, Terrain};

use super::{MAP_FORMAT_VERSION, MAX_STARTS, MIN_STARTS, OLDEST_MAP_FORMAT_VERSION};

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

#[cfg(test)]
mod tests {
    use super::super::test_maps::error_with;

    #[test]
    fn messages_say_what_is_wrong() {
        let message = error_with("version: 4", "version: 5").to_string();
        assert!(
            message.contains("version 5") && message.contains("versions 1 to 4"),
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
}
