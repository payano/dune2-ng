//! The RON form of a map file ([`MapFile`]) and reading it from text ([`parse_map`]).

use game_core::map::relief::DOWNHILL;
use serde::{Deserialize, Serialize};

use super::v1::MapFileV1;
use super::{MAP_FORMAT_VERSION, MapError, StartBases};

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
    /// What players start with besides the placed pieces (`Standard` before version 4).
    #[serde(default)]
    pub bases: StartBases,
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

/// Parses map file text into its RON form, unchecked ([`MapFile::to_data`] checks it). A
/// version 1 file is upgraded to the current version on the way (`MapFileV1::upgrade`).
///
/// # Errors
/// [`MapError::Version`] for a file of a version this game does not read, else
/// [`MapError::Syntax`] with the RON error and its position; for a version 1 file also what
/// its upgrade finds wrong.
pub fn parse_map(text: &str) -> Result<MapFile, MapError> {
    let syntax = |error: ron::error::SpannedError| MapError::Syntax(error.to_string());
    match ron::from_str::<VersionOnly>(text).map_err(syntax)?.version {
        MAP_FORMAT_VERSION => ron::from_str(text).map_err(syntax),
        // The same fields, without bases (which default to Standard, as they played), and in
        // version 2 without buildings and units (which default to none).
        2 | 3 => {
            let mut file: MapFile = ron::from_str(text).map_err(syntax)?;
            file.version = MAP_FORMAT_VERSION;
            Ok(file)
        }
        1 => ron::from_str::<MapFileV1>(text).map_err(syntax)?.upgrade(),
        version => Err(MapError::Version(version)),
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_maps::{SMALL, SMALL_V2, SMALL_V3};
    use super::*;

    #[test]
    fn version_2_files_are_read_as_the_current_version() {
        let file = parse_map(SMALL_V2).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(file.version, MAP_FORMAT_VERSION);
        assert!(file.buildings.is_empty() && file.units.is_empty());
        assert_eq!(file.bases, StartBases::Standard);
        assert_eq!(parse_map(SMALL).unwrap().units.len(), 1);
    }

    #[test]
    fn version_3_files_keep_their_standard_bases() {
        let file = parse_map(SMALL_V3).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(file.version, MAP_FORMAT_VERSION);
        assert_eq!(file.bases, StartBases::Standard);
        let current = parse_map(SMALL).unwrap();
        assert_eq!(current.bases, StartBases::Placed);
        // Otherwise the same file.
        assert_eq!(
            MapFile {
                bases: StartBases::Placed,
                ..file
            },
            current
        );
    }

    #[test]
    fn the_version_is_checked_before_the_fields() {
        let text = SMALL
            .replace("version: 4", "version: 9")
            .replace("ramps", "slopes");
        assert_eq!(parse_map(&text), Err(MapError::Version(9)));
        let error = parse_map(&SMALL.replace("ramps", "slopes")).unwrap_err();
        assert!(matches!(error, MapError::Syntax(_)), "{error}");
    }

    #[test]
    fn downhill_is_the_direction_of_its_step() {
        for down in Downhill::ALL {
            assert_eq!(Downhill::of(down.step()), Some(down));
        }
        assert_eq!(Downhill::of((1, 1)), None);
    }
}
