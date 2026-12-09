//! Map files: a map's terrain, corner heights, ore and start positions as RON text, kept in
//! `assets/maps/`.
//!
//! The layers are written as rows of text, north to south, so a file stays readable and a
//! change to the map shows as a change to a few rows in a diff:
//!
//! ```ron
//! (
//!     version: 1,
//!     width: 4,
//!     height: 2,
//!     starts: [(1, 0), (3, 1)],
//!     terrain: ["rrsd", "rrsm"],            // one letter per tile, west to east
//!     heights: ["00000", "00000", "00004"], // one digit per corner: (width + 1) by (height + 1)
//!     ore: [(2, 0, [300, 450])],            // (x, y, amounts): ore tiles from (x, y) eastward
//! )
//! ```
//!
//! Terrain letters: `s` sand, `d` dunes, `r` rock, `m` mountain. Heights are in steps
//! ([`Map::STEPS_PER_LEVEL`] to a plateau level), one character per corner: `0` to `9`, then
//! `a` to `z` for 10 to 35, so at most [`MAX_HEIGHT`]. Ore amounts are in ore units.
//!
//! A start position is the tile a player's construction yard is centred on, player 0 first.
//! The game places the rest of a base around it; this module only checks that the tile can
//! carry a building (flat rock).
//!
//! Loading checks everything a [`Map`] would panic on or the game could not use: the format
//! version, the size, every row's length, the characters, ore only on sand and dunes, and
//! [`MIN_STARTS`] to [`MAX_STARTS`] distinct starts on flat rock. A bad file is refused with
//! a [`MapError`] naming the problem and where it is.

use std::fmt;
use std::path::Path;

use game_core::{Map, Terrain};
use serde::{Deserialize, Serialize};

use crate::DataError;

/// The format version this game reads and writes. Raised whenever the format changes in a way
/// older games could misread; a file of any other version is refused.
pub const MAP_FORMAT_VERSION: u32 = 1;

/// The highest corner height a map file can hold, in steps (`z`).
pub const MAX_HEIGHT: u8 = 35;

/// The fewest start positions a map may have.
pub const MIN_STARTS: usize = 2;

/// The most start positions a map may have.
pub const MAX_STARTS: usize = 4;

/// A map with its start positions: what a map file holds, checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapData {
    /// Terrain, heights and ore. Nothing is blocked: buildings come with the game.
    pub map: Map,
    /// Per player, player 0 first: the tile its construction yard is centred on.
    pub starts: Vec<(i32, i32)>,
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
    /// `height + 1` rows of `width + 1` height digits.
    pub heights: Vec<String>,
    /// Runs of ore tiles.
    pub ore: Vec<OreRun>,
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
    /// A character that is no terrain letter or height digit.
    BadChar {
        layer: &'static str,
        row: usize,
        column: usize,
        found: char,
    },
    /// A corner of a map being written is higher than [`MAX_HEIGHT`].
    TooHigh {
        corner: (i32, i32),
        height: u8,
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
}

impl fmt::Display for MapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(error) => write!(f, "not a map file: {error}"),
            Self::Version(version) => write!(
                f,
                "map format version {version}, but this game reads version {MAP_FORMAT_VERSION}"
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
                let allowed = if *layer == "terrain" {
                    "s, d, r or m"
                } else {
                    "0-9 or a-z"
                };
                write!(
                    f,
                    "{layer} row {row}, column {column}: '{found}' is not {allowed}"
                )
            }
            Self::TooHigh { corner, height } => write!(
                f,
                "corner {corner:?} is {height} steps high; map files hold at most {MAX_HEIGHT}"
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

/// The digit for a height of at most [`MAX_HEIGHT`] steps.
fn height_digit(height: u8) -> char {
    char::from_digit(u32::from(height), 36).expect("checked against MAX_HEIGHT")
}

/// Parses map file text into its RON form, unchecked ([`MapFile::to_data`] checks it).
///
/// # Errors
/// [`MapError::Version`] for a file of another format version, else [`MapError::Syntax`] with
/// the RON error and its position.
pub fn parse_map(text: &str) -> Result<MapFile, MapError> {
    let syntax = |error: ron::error::SpannedError| MapError::Syntax(error.to_string());
    let version = ron::from_str::<VersionOnly>(text).map_err(syntax)?.version;
    if version != MAP_FORMAT_VERSION {
        return Err(MapError::Version(version));
    }
    ron::from_str(text).map_err(syntax)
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
        let side = 1..=Map::MAX_SIDE;
        if !side.contains(&width) || !side.contains(&height) {
            return Err(MapError::Size { width, height });
        }
        let mut map = Map::new(width, height);
        for_each_char(&self.terrain, "terrain", (width, height), |x, y, c| {
            map.set_terrain(x, y, letter_terrain(c)?);
            Some(())
        })?;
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
        Ok(MapData {
            map,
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
    /// [`MapError::TooHigh`] if a corner is higher than [`MAX_HEIGHT`].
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
        let heights = (0..=height)
            .map(|cy| {
                (0..=width)
                    .map(|cx| {
                        let h = map.corner_height(cx, cy).expect("on the map");
                        if h > MAX_HEIGHT {
                            return Err(MapError::TooHigh {
                                corner: (cx, cy),
                                height: h,
                            });
                        }
                        Ok(height_digit(h))
                    })
                    .collect()
            })
            .collect::<Result<_, _>>()?;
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
            heights,
            ore,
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
    let ore: String = file
        .ore
        .iter()
        .map(|OreRun(x, y, amounts)| {
            let amounts: Vec<String> = amounts.iter().map(u16::to_string).collect();
            format!("        ({x}, {y}, [{}]),\n", amounts.join(", "))
        })
        .collect();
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
    // Corner heights in steps, (width + 1) by (height + 1): 0-9, then a-z for 10-35.
    // Four steps make a plateau level.
    heights: [
{heights}    ],
    // Ore: (x, y, [amounts]) gives the tiles from (x, y) eastward their ore, in ore units.
    ore: [
{ore}    ],
)
",
        version = file.version,
        width = file.width,
        height = file.height,
        starts = starts.join(", "),
        terrain = quoted(&file.terrain),
        heights = quoted(&file.heights),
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
        version: 1,
        width: 4,
        height: 2,
        starts: [(1, 0), (0, 1)],
        terrain: ["rrsd", "rrsm"],
        heights: ["00000", "00000", "00004"],
        ore: [(2, 0, [300, 450])],
    )"#;

    /// A map of `seed` from the generator, with two starts on flat rock.
    fn generated(seed: u64) -> MapData {
        let map = mapgen::generate(&MapGenParams {
            seed,
            ..MapGenParams::default()
        });
        let rock: Vec<(i32, i32)> = (0..map.height())
            .flat_map(|y| (0..map.width()).map(move |x| (x, y)))
            .filter(|&(x, y)| map.is_buildable(x, y))
            .collect();
        let starts = vec![rock[0], rock[rock.len() - 1]];
        MapData { map, starts }
    }

    #[test]
    fn a_small_file_loads() {
        let data = map_from_str(SMALL).unwrap_or_else(|e| panic!("{e}"));
        let map = &data.map;
        assert_eq!((map.width(), map.height()), (4, 2));
        assert_eq!(data.starts, [(1, 0), (0, 1)]);
        assert_eq!(map.get(3, 0).unwrap().terrain, Terrain::Dunes);
        assert_eq!(map.get(3, 1).unwrap().terrain, Terrain::Mountain);
        assert_eq!(map.corner_height(4, 2), Some(4));
        assert_eq!(map.get(2, 0).unwrap().ore, 300);
        assert_eq!(map.get(3, 0).unwrap().ore, 450);
        assert_eq!(map.get(2, 1).unwrap().ore, 0);
        assert!(!map.blocked_layer().contains(&true));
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
    fn the_text_has_a_row_per_line() {
        let text = map_from_str(SMALL).unwrap().to_text().unwrap();
        assert!(
            text.contains("\n        \"rrsd\",\n        \"rrsm\",\n"),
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
            (("version: 1", "version: 2"), E::Version(2)),
            (
                ("ore:", "orez: [], ore:"),
                E::Syntax(String::new()), // any syntax error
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
                ("\"00004\"", "\"0000?\""),
                E::BadChar {
                    layer: "heights",
                    row: 2,
                    column: 4,
                    found: '?',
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
    }

    #[test]
    fn messages_say_what_is_wrong() {
        let message = error_with("version: 1", "version: 2").to_string();
        assert!(
            message.contains("version 2") && message.contains("version 1"),
            "{message}"
        );
        let message = error_with("\"00004\"", "\"0000?\"").to_string();
        assert!(message.contains("heights row 2, column 4"), "{message}");
        // A slope on the start tile: not flat.
        let message = error_with(
            "\"00000\", \"00000\", \"00004\"",
            "\"01000\", \"00000\", \"00004\"",
        )
        .to_string();
        assert!(
            message.contains("player 0's start (1, 0) is not on flat rock"),
            "{message}"
        );
    }

    #[test]
    fn maps_too_high_for_a_file_are_not_written() {
        let mut data = map_from_str(SMALL).unwrap();
        data.map.set_corner_height(1, 1, MAX_HEIGHT);
        assert!(data.to_text().is_ok());
        data.map.set_corner_height(1, 1, MAX_HEIGHT + 1);
        assert_eq!(
            data.to_text(),
            Err(MapError::TooHigh {
                corner: (1, 1),
                height: MAX_HEIGHT + 1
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
        std::fs::write(&path, SMALL.replace("version: 1", "version: 9")).unwrap();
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
