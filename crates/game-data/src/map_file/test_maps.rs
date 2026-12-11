//! Map files and maps the tests of this module share.

use game_core::map::mapgen::{self, MapGenParams};
use game_core::{Map, Relief, Terrain};

use super::{MapData, MapError, map_from_str};

/// The example from the module docs.
pub(super) const SMALL: &str = r#"(
    version: 4,
    width: 4,
    height: 2,
    starts: [(1, 0), (0, 1)],
    bases: Placed,
    terrain: ["rrsd", "rrsm"],
    levels: ["0000", "0001"],
    ramps: [],
    ore: [(2, 0, [300, 450])],
    buildings: [(0, "wall", 3, 0)],
    units: [(1, "tank", 2, 1)],
)"#;

/// [`SMALL`] as a version 3 file: no `bases`.
pub(super) const SMALL_V3: &str = r#"(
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
pub(super) const SMALL_V2: &str = r#"(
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
pub(super) const SMALL_V1: &str = r#"(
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
pub(super) fn ramped() -> MapData {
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
pub(super) fn generated(seed: u64) -> MapData {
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

/// The error for `SMALL` with `from` replaced by `to`.
pub(super) fn error_with(from: &str, to: &str) -> MapError {
    assert!(SMALL.contains(from), "{from}");
    let text = SMALL.replacen(from, to, 1);
    map_from_str(&text).expect_err(&text)
}
