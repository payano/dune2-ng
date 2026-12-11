//! Writing a map as a file: its RON form ([`MapData::to_file`]) and the commented text
//! ([`file_text`]).

use game_core::map::relief::MAX_LEVEL;
use game_core::{Relief, Terrain};

use super::{
    Downhill, MAP_FORMAT_VERSION, MapData, MapError, MapFile, OreRun, Placed, PlacedEntry,
    RampEntry,
};

const fn terrain_letter(terrain: Terrain) -> char {
    match terrain {
        Terrain::Sand => 's',
        Terrain::Dunes => 'd',
        Terrain::Rock => 'r',
        Terrain::Mountain => 'm',
    }
}

/// The level rows of `relief` (levels above 9 would not be digits: callers check).
pub(super) fn level_rows(relief: &Relief) -> Vec<String> {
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
pub(super) fn ramp_entries(relief: &Relief) -> Vec<RampEntry> {
    relief
        .ramps()
        .iter()
        .map(|ramp| {
            let down = Downhill::of(ramp.down).expect("ramps run east, south, west or north");
            RampEntry(ramp.top.0, ramp.top.1, down)
        })
        .collect()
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
            bases: self.bases,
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
    // Per player, player 0 first: the tile its base is around.
    starts: [{starts}],
    // Placed: the buildings and units below are each player's whole base. Standard: the game
    // adds a yard centred on each start, a refinery unless one is placed, and the starting
    // group unless units are placed.
    bases: {bases:?},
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
        bases = file.bases,
        terrain = quoted(&file.terrain),
        levels = quoted(&file.levels),
        buildings = placed(&file.buildings),
        units = placed(&file.units),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::super::map_from_str;
    use super::super::test_maps::SMALL;
    use super::*;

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
}
