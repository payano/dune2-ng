//! Version 1 map files, which stored corner heights instead of levels and ramps: upgraded to
//! the current format on reading ([`MapFileV1::upgrade`]).

use game_core::{Map, Relief};
use serde::Deserialize;

use super::read::{check_size, for_each_char};
use super::write::{level_rows, ramp_entries};
use super::{MAP_FORMAT_VERSION, MapError, MapFile, OreRun, StartBases};

/// A version 1 map file: corner heights instead of levels and ramps.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MapFileV1 {
    version: u32,
    width: i32,
    height: i32,
    starts: Vec<(i32, i32)>,
    terrain: Vec<String>,
    /// `height + 1` rows of `width + 1` base-36 height digits.
    heights: Vec<String>,
    ore: Vec<OreRun>,
}

impl MapFileV1 {
    /// This file in the current format: its relief recovered from the corner heights.
    ///
    /// # Errors
    /// A wrong size, heights rows or characters, or [`MapError::NotLevels`] if the corners are
    /// not plateaus and ramps.
    pub(super) fn upgrade(self) -> Result<MapFile, MapError> {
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
            bases: StartBases::Standard,
            terrain: self.terrain,
            levels: level_rows(&relief),
            ramps: ramp_entries(&relief),
            ore: self.ore,
            buildings: Vec::new(),
            units: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::map_from_str;
    use super::super::test_maps::{SMALL_V1, SMALL_V2, generated};
    use super::*;

    #[test]
    fn a_version_1_file_loads_as_levels_and_ramps() {
        let v1 = map_from_str(SMALL_V1).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(v1, map_from_str(SMALL_V2).unwrap());
        assert!(v1.to_text().unwrap().contains("version: 4,"));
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
}
