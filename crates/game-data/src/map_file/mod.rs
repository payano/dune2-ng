//! Map files: a map's terrain, relief (a level per tile and the ramps), ore and start
//! positions as RON text, kept in `assets/maps/`.
//!
//! The layers are written as rows of text, north to south, so a file stays readable and a
//! change to the map shows as a change to a few rows in a diff:
//!
//! ```ron
//! (
//!     version: 4,
//!     width: 4,
//!     height: 2,
//!     starts: [(1, 0), (0, 1)],
//!     bases: Placed,                 // or Standard: see below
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
//! [`MAX_LEVEL`](game_core::map::relief::MAX_LEVEL). The corner heights the game uses are not
//! stored: they follow from the levels and ramps by the rule all maps share
//! ([`game_core::map::relief`]). Terrain and levels are
//! independent: a mountain stands high because its level is. A ramp `(x, y, East)` has its top
//! tile (first lane, on the cliff ring) at `(x, y)` and runs east, down one level; its three
//! lanes lie to the right looking downhill, and it is four tiles long. Ore amounts are in ore
//! units.
//!
//! A start position is the tile a player's base is around, player 0 first; this module only
//! checks that the tile can carry a building (flat rock).
//!
//! Buildings and units may be placed for a player before the game starts ([`Placed`]): a
//! building by its north-west tile, a unit by its tile, each by its type's name in the data
//! files. This module checks only that the player has a start and the tile is on the map; the
//! game checks the names against its rules and that each fits where it stands. What else a
//! player starts with is the map's [`StartBases`]: with `Placed` nothing else, the placed
//! pieces are each player's whole base; with `Standard` the game adds a standard base around
//! every start. Version 2 files (before the placed lists) still load, with none; version 2 and
//! 3 files (before `bases`) load as `Standard`, which is how they always played.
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

mod error;
mod format;
mod read;
#[cfg(test)]
mod round_trips;
#[cfg(test)]
mod test_maps;
mod v1;
mod write;

use std::path::Path;

use game_core::{Map, Relief};
use serde::{Deserialize, Serialize};

use crate::DataError;

pub use error::MapError;
pub use format::{Downhill, MapFile, OreRun, PlacedEntry, RampEntry, parse_map};
pub use write::file_text;

/// The format version this game writes. Raised whenever the format changes in a way older games
/// could misread. Files of older versions, down to [`OLDEST_MAP_FORMAT_VERSION`], are upgraded
/// on loading; newer ones are refused.
pub const MAP_FORMAT_VERSION: u32 = 4;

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
    /// Per player, player 0 first: the tile its base is around.
    pub starts: Vec<(i32, i32)>,
    /// Whether the placed pieces are each player's whole base, or the game adds a standard one.
    pub bases: StartBases,
    /// Buildings placed before the game starts, `at` their north-west tile.
    pub buildings: Vec<Placed>,
    /// Units placed before the game starts.
    pub units: Vec<Placed>,
}

/// What a player starts with besides the buildings and units a map places for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StartBases {
    /// The game adds every start's standard base: a construction yard centred on the start, a
    /// refinery beside it unless one is placed for the player, and the starting group of units
    /// unless units are placed for it. Files from before the `bases` field, and generated maps.
    #[default]
    Standard,
    /// The placed buildings and units are all each player starts with (besides its credits):
    /// what the map editor saves.
    Placed,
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
    /// `kind` placed for `player` at `at`.
    pub fn new(player: u8, kind: impl Into<String>, at: (i32, i32)) -> Placed {
        Placed {
            player,
            kind: kind.into(),
            at,
        }
    }
}

impl MapData {
    /// `map` (whose corner heights are replaced) with `relief` and `starts`, nothing placed and
    /// [`StartBases::Standard`].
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
            bases: StartBases::Standard,
            buildings: Vec::new(),
            units: Vec::new(),
        }
    }

    /// Writes the map's corner heights from its relief again, after a change to the relief.
    pub fn derive_corners(&mut self) {
        self.relief.write_corners(&mut self.map);
    }
}

/// Parses and checks map file text.
///
/// # Errors
/// See [`parse_map`] and [`MapFile::to_data`].
pub fn map_from_str(text: &str) -> Result<MapData, MapError> {
    parse_map(text)?.to_data()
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
    use super::test_maps::SMALL;
    use super::*;

    #[test]
    fn load_and_save_go_through_files() {
        let dir = std::env::temp_dir().join(format!("game-data-map-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("small.ron");
        let data = map_from_str(SMALL).unwrap();
        save_map(&path, &data).unwrap();
        assert_eq!(load_map(&path).unwrap(), data);
        std::fs::write(&path, SMALL.replace("version: 4", "version: 9")).unwrap();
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
