//! Checking a map file's RON form and building the map it describes ([`MapFile::to_data`]).

use game_core::map::relief::{MAX_LEVEL, RampProblem};
use game_core::{Map, Relief, Terrain};

use super::{
    MAP_FORMAT_VERSION, MAX_STARTS, MIN_STARTS, MapData, MapError, MapFile, OreRun, Placed,
    PlacedEntry, RampEntry,
};

/// Checks the size of a map file.
pub(super) fn check_size(width: i32, height: i32) -> Result<(), MapError> {
    let side = 1..=Map::MAX_SIDE;
    if side.contains(&width) && side.contains(&height) {
        Ok(())
    } else {
        Err(MapError::Size { width, height })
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

impl MapFile {
    /// The map and starts this file describes.
    ///
    /// # Errors
    /// The first problem found, in the order of the module docs.
    pub fn to_data(&self) -> Result<MapData, MapError> {
        if self.version != MAP_FORMAT_VERSION {
            return Err(MapError::Version(self.version));
        }
        check_size(self.width, self.height)?;
        let mut map = self.terrain_map()?;
        let relief = self.relief()?;
        relief.write_corners(&mut map);
        self.add_ore(&mut map)?;
        self.check_starts(&map)?;
        Ok(MapData {
            buildings: self.placed("building", &self.buildings, &map)?,
            units: self.placed("unit", &self.units, &map)?,
            map,
            relief,
            starts: self.starts.clone(),
            bases: self.bases,
        })
    }

    /// A map of this file's size and terrain, flat and without ore.
    fn terrain_map(&self) -> Result<Map, MapError> {
        let size = (self.width, self.height);
        let mut map = Map::new(self.width, self.height);
        for_each_char(&self.terrain, "terrain", size, |x, y, c| {
            map.set_terrain(x, y, letter_terrain(c)?);
            Some(())
        })?;
        Ok(map)
    }

    /// This file's levels and ramps, checked.
    fn relief(&self) -> Result<Relief, MapError> {
        let size = (self.width, self.height);
        let mut relief = Relief::flat(self.width, self.height);
        for_each_char(&self.levels, "levels", size, |x, y, c| {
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
        Ok(relief)
    }

    /// Puts this file's ore on `map`: on the map, more than zero, once a tile, on sand or dunes.
    fn add_ore(&self, map: &mut Map) -> Result<(), MapError> {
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
        Ok(())
    }

    /// Checks the starts: as many as a map may have, distinct, on flat rock of `map`.
    fn check_starts(&self, map: &Map) -> Result<(), MapError> {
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
        Ok(())
    }

    /// The placed `what` ("building" or "unit") of `entries`: each a player's with a start, on
    /// `map`, and with a type name.
    fn placed(
        &self,
        what: &'static str,
        entries: &[PlacedEntry],
        map: &Map,
    ) -> Result<Vec<Placed>, MapError> {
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
            .collect()
    }
}

/// Calls `set(x, y, c)` for every character of `rows`, which must be `size.1` rows of `size.0`
/// characters; `set` returns `None` for a character it does not take.
pub(super) fn for_each_char(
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

#[cfg(test)]
mod tests {
    use super::super::map_from_str;
    use super::super::test_maps::{SMALL_V1, error_with, ramped};
    use super::*;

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
    fn bad_files_are_refused_with_the_reason() {
        use MapError as E;
        let cases = [
            (("version: 4", "version: 5"), E::Version(5)),
            (("version: 4", "version: 0"), E::Version(0)),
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
}
