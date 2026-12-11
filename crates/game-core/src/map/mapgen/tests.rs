//! Tests of the whole generator: the guarantees [`generate`] documents, on many sizes, mixes
//! and seeds.

use super::*;
use crate::Rng;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// Terrain mixes `(rock, mountain, dunes, ore)` covering the defaults, every extreme and
/// awkward roundings.
const MIXES: [(u8, u8, u8, u8); 15] = [
    (20, 5, 15, 8),
    (0, 0, 0, 0),
    (100, 0, 0, 0),
    (0, 100, 0, 0),
    (0, 0, 100, 0),
    (0, 0, 0, 100),
    (0, 0, 100, 100),
    (50, 50, 0, 0),
    (1, 99, 0, 0),
    (99, 1, 0, 0),
    (33, 33, 34, 34),
    (10, 40, 50, 50),
    (1, 1, 1, 1),
    (0, 7, 0, 93),
    (45, 5, 50, 50),
];

fn params(width: i32, height: i32, seed: u64) -> MapGenParams {
    MapGenParams {
        width,
        height,
        seed,
        ..MapGenParams::default()
    }
}

fn with_mix(base: MapGenParams, (rock, mountain, dunes, ore): (u8, u8, u8, u8)) -> MapGenParams {
    MapGenParams {
        rock_pct: rock,
        mountain_pct: mountain,
        dunes_pct: dunes,
        ore_pct: ore,
        ..base
    }
}

/// Tiles per terrain, indexed by discriminant, and the number of tiles with ore.
fn census(map: &Map) -> ([usize; 4], usize) {
    let mut terrain = [0; 4];
    for &t in map.terrain_layer() {
        terrain[usize::from(t as u8)] += 1;
    }
    let ore = map.ore_layer().iter().filter(|&&ore| ore > 0).count();
    (terrain, ore)
}

/// Generates a map and checks every guarantee [`generate`] documents.
fn generate_checked(params: &MapGenParams) -> Map {
    let (map, report) = generate_with_report(params);
    check_elevation(&map, &report, params);
    assert_eq!((map.width(), map.height()), (params.width, params.height));

    let tiles = map.terrain_layer().len();
    let ([sand, dunes, rock, mountain], ore) = census(&map);
    let sand_pct = 100 - params.rock_pct - params.mountain_pct - params.dunes_pct;
    for (what, count, pct) in [
        ("sand", sand, sand_pct),
        ("dunes", dunes, params.dunes_pct),
        ("rock", rock, params.rock_pct),
        ("mountain", mountain, params.mountain_pct),
        ("ore", ore, params.ore_pct),
    ] {
        // Rank selection does better than the documented "one percentage point, or one tile
        // on tiny maps": every share is within one tile, whatever the map size.
        let error = (100 * count).abs_diff(usize::from(pct) * tiles);
        assert!(
            error <= 100,
            "{what}: {count} of {tiles} tiles for {pct}% with {params:?}"
        );
    }

    for (&terrain, &ore) in map.terrain_layer().iter().zip(map.ore_layer()) {
        if ore > 0 {
            assert!(
                matches!(terrain, Terrain::Sand | Terrain::Dunes),
                "ore on {terrain:?} with {params:?}"
            );
            assert!((ORE_RIM_AMOUNT..=ORE_CORE_AMOUNT).contains(&ore), "{ore}");
        }
    }
    map
}

/// Checks the height guarantees [`generate`] documents.
fn check_elevation(map: &Map, report: &ElevationReport, params: &MapGenParams) {
    let step = Map::STEPS_PER_LEVEL;
    // Levels: each flat tile sits at a level its terrain allows.
    for (x, y) in tiles_of(map) {
        let corners = map.tile_corners(x, y).expect("on the map");
        assert!(
            corners.iter().all(|&h| h <= 2 * step),
            "({x}, {y}) {params:?}"
        );
        if map.slope(x, y) == Some(0) {
            let levels: &[u8] = match terrain_at(map, x, y).expect("on the map") {
                Terrain::Sand | Terrain::Dunes => &[0],
                Terrain::Rock => &[0, 1],
                // Specks too thin to raise stay low.
                Terrain::Mountain => &[0, 1, 2],
            };
            assert!(
                levels.contains(&(corners[0] / step)) && corners[0].is_multiple_of(step),
                "({x}, {y}) at {} {params:?}",
                corners[0]
            );
        }
    }

    // Ramps: straight wedges falling one step per tile between flat ground.
    for ramp in &report.ramps {
        let (dx, dy) = ramp.down;
        let tile = |u: i32, v: i32| (ramp.top.0 + u * dx - v * dy, ramp.top.1 + u * dy + v * dx);
        let top = ramp.level * step;
        let flat_at = |(x, y): (i32, i32), h: u8| {
            map.is_passable(x, y) && map.tile_corners(x, y) == Some([h; 4])
        };
        for v in 0..RAMP_WIDTH {
            assert!(flat_at(tile(-1, v), top), "{ramp:?} {params:?}");
            assert!(flat_at(tile(i32::from(step), v), top - step), "{ramp:?}");
            for u in 0..i32::from(step) {
                let (x, y) = tile(u, v);
                assert!(map.is_passable(x, y), "{ramp:?} lane {v} row {u}");
                assert_eq!(map.slope(x, y), Some(1), "{ramp:?} lane {v} row {u}");
                let uphill = top - u8::try_from(u).expect("short");
                let corners = map.tile_corners(x, y).expect("on the map");
                assert_eq!(corners.iter().filter(|&&h| h == uphill).count(), 2);
                assert_eq!(corners.iter().filter(|&&h| h == uphill - 1).count(), 2);
            }
        }
    }

    // Regions: every walkable tile lies in one region, apart from the closed ones.
    let regions = walkable_regions(map);
    let main = regions.iter().map(Vec::len).max().unwrap_or(0);
    let mut open = 0;
    for region in &regions {
        let first = region
            .iter()
            .min_by_key(|&&(x, y)| (y, x))
            .expect("non-empty");
        if !report.closed.contains(first) {
            open += 1;
            assert_eq!(region.len(), main, "only the largest region is open");
        }
    }
    assert_eq!(open, usize::from(!regions.is_empty()), "{params:?}");
    assert_eq!(regions.len(), report.closed.len() + open, "{params:?}");
    assert!(report.closed.is_sorted_by_key(|&(x, y)| (y, x)));
}

/// The 4-connected regions of passable tiles, found by flood fill.
fn walkable_regions(map: &Map) -> Vec<Vec<(i32, i32)>> {
    let width = map.width();
    let index = |x: i32, y: i32| usize::try_from(y * width + x).expect("on the map");
    let mut seen = vec![false; map.terrain_layer().len()];
    let mut regions = Vec::new();
    for (x, y) in tiles_of(map) {
        if seen[index(x, y)] || !map.is_passable(x, y) {
            continue;
        }
        seen[index(x, y)] = true;
        let mut region = vec![(x, y)];
        let mut next = 0;
        while let Some(&(x, y)) = region.get(next) {
            next += 1;
            for (nx, ny) in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
                if map.is_passable(nx, ny) && !seen[index(nx, ny)] {
                    seen[index(nx, ny)] = true;
                    region.push((nx, ny));
                }
            }
        }
        regions.push(region);
    }
    regions
}

/// 64-bit FNV-1a over the map's size and all three layers.
fn fingerprint(map: &Map) -> u64 {
    let size = [map.width(), map.height()].map(i32::to_le_bytes);
    let terrain = map.terrain_layer().iter().map(|&t| t as u8);
    let ore = map.ore_layer().iter().flat_map(|ore| ore.to_le_bytes());
    size.into_iter()
        .flatten()
        .chain(terrain)
        .chain(ore)
        .chain(map.height_layer().iter().copied())
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
}

/// The terrain at `(x, y)`, or `None` off the map.
fn terrain_at(map: &Map, x: i32, y: i32) -> Option<Terrain> {
    map.get(x, y).map(|tile| tile.terrain)
}

/// Every tile's coordinates, row-major.
fn tiles_of(map: &Map) -> impl Iterator<Item = (i32, i32)> {
    let width = map.width();
    (0..map.height()).flat_map(move |y| (0..width).map(move |x| (x, y)))
}

/// The map as text: `.` sand, `~` dunes, `#` rock, `^` mountain, `o` ore on sand, `O` ore on
/// dunes. One line per row.
fn ascii(map: &Map) -> String {
    let mut text = String::new();
    for (x, y) in tiles_of(map) {
        let tile = map.get(x, y).expect("tiles_of yields tiles of the map");
        text.push(match (tile.terrain, tile.ore > 0) {
            (Terrain::Sand, false) => '.',
            (Terrain::Sand, true) => 'o',
            (Terrain::Dunes, false) => '~',
            (Terrain::Dunes, true) => 'O',
            (Terrain::Rock, _) => '#',
            (Terrain::Mountain, _) => '^',
        });
        if x + 1 == map.width() {
            text.push('\n');
        }
    }
    text
}

#[test]
fn mixes_are_valid() {
    for mix in MIXES {
        assert!(with_mix(params(8, 8, 0), mix).is_valid(), "{mix:?}");
    }
}

#[test]
fn same_params_give_equal_maps() {
    for (width, height) in [(1, 1), (5, 3), (64, 64), (96, 48), (31, 200)] {
        for seed in [0, 1, u64::MAX] {
            let params = params(width, height, seed);
            assert_eq!(generate(&params), generate(&params), "{params:?}");
        }
    }
}

#[test]
fn different_seeds_give_different_maps() {
    // Both layers must change with the seed, not just one of them.
    let maps: Vec<Map> = (0..32)
        .chain([u64::MAX, 1 << 63])
        .map(|seed| generate(&params(64, 64, seed)))
        .collect();
    for (i, a) in maps.iter().enumerate() {
        for b in &maps[i + 1..] {
            assert_ne!(a.terrain_layer(), b.terrain_layer());
            assert_ne!(a.ore_layer(), b.ore_layer());
        }
    }
}

#[test]
fn shares_hold_across_sizes_and_mixes() {
    let sizes = [
        (1, 1),
        (1, 7),
        (7, 1),
        (2, 3),
        (10, 10),
        (37, 113),
        (64, 64),
        (96, 48),
        (128, 128),
        (Map::MAX_SIDE, 1),
        (1, Map::MAX_SIDE),
        (3, Map::MAX_SIDE),
    ];
    for (width, height) in sizes {
        for mix in MIXES {
            for seed in [0, 7, u64::MAX] {
                generate_checked(&with_mix(params(width, height, seed), mix));
            }
        }
    }
}

#[test]
fn shares_hold_on_every_tiny_map() {
    for width in 1..=6 {
        for height in 1..=6 {
            for mix in MIXES {
                for seed in 0..4 {
                    generate_checked(&with_mix(params(width, height, seed), mix));
                }
            }
        }
    }
}

#[test]
fn shares_hold_for_random_valid_params() {
    let mut rng = Rng::new(0x6d61_7067_656e);
    for _ in 0..300 {
        let mut pct = |most: u8| u8::try_from(rng.range(0, i32::from(most) + 1)).unwrap();
        let rock = pct(100);
        let mountain = pct(100 - rock);
        let dunes = pct(100 - rock - mountain);
        let ore = pct(100 - rock - mountain);
        let params = MapGenParams {
            width: rng.range(1, 160),
            height: rng.range(1, 160),
            seed: u64::from(rng.next_u32()) << 32 | u64::from(rng.next_u32()),
            rock_pct: rock,
            mountain_pct: mountain,
            dunes_pct: dunes,
            ore_pct: ore,
        };
        generate_checked(&params);
    }
}

#[test]
fn largest_map_meets_the_contract() {
    generate_checked(&params(Map::MAX_SIDE, Map::MAX_SIDE, 3));
}

#[test]
fn mountains_keep_a_rock_rim() {
    // With the default mix the plateaus have room for every mountain away from their edges,
    // so no mountain may come within MOUNTAIN_RIM - 1 tiles of sand or dunes.
    let reach = i32::from(MOUNTAIN_RIM) - 1;
    for (width, height) in [(64, 64), (96, 48), (128, 128), (256, 256)] {
        for seed in 0..8 {
            let map = generate(&params(width, height, seed));
            let mountains =
                tiles_of(&map).filter(|&(x, y)| terrain_at(&map, x, y) == Some(Terrain::Mountain));
            for (x, y) in mountains {
                for dy in -reach..=reach {
                    for dx in -reach..=reach {
                        assert!(
                            !matches!(
                                terrain_at(&map, x + dx, y + dy),
                                Some(Terrain::Sand | Terrain::Dunes)
                            ),
                            "lowland near mountain ({x}, {y}), {width}x{height} seed {seed}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn terrain_forms_coherent_regions() {
    // Salt-and-pepper terrain would put a boundary between most neighbouring tiles (about
    // two thirds for this mix); coherent regions put one between few of them.
    for (width, height) in [(96, 48), (128, 128), (256, 256)] {
        for seed in 0..8 {
            let map = generate(&params(width, height, seed));
            let (mut pairs, mut boundaries) = (0, 0);
            for (x, y) in tiles_of(&map) {
                for (nx, ny) in [(x + 1, y), (x, y + 1)] {
                    if let Some(next) = terrain_at(&map, nx, ny) {
                        pairs += 1;
                        boundaries += usize::from(terrain_at(&map, x, y) != Some(next));
                    }
                }
            }
            assert!(
                boundaries * 100 < pairs * 15,
                "{boundaries} of {pairs} neighbour pairs differ, {width}x{height} seed {seed}"
            );
        }
    }
}

/// The sizes of the 4-connected ore fields of `map`.
fn ore_field_sizes(map: &Map) -> Vec<usize> {
    let index = |x: i32, y: i32| usize::try_from(y * map.width() + x).unwrap();
    let has_ore = |x: i32, y: i32| map.get(x, y).is_some_and(|tile| tile.ore > 0);
    let mut seen = vec![false; map.ore_layer().len()];
    let mut sizes = Vec::new();
    for (x, y) in tiles_of(map) {
        if !has_ore(x, y) || seen[index(x, y)] {
            continue;
        }
        seen[index(x, y)] = true;
        let mut stack = vec![(x, y)];
        let mut size = 0;
        while let Some((x, y)) = stack.pop() {
            size += 1;
            for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                if has_ore(nx, ny) && !seen[index(nx, ny)] {
                    seen[index(nx, ny)] = true;
                    stack.push((nx, ny));
                }
            }
        }
        sizes.push(size);
    }
    sizes
}

#[test]
fn ore_lies_in_fields() {
    for (width, height) in [(96, 48), (128, 128), (256, 256)] {
        for seed in 0..8 {
            let sizes = ore_field_sizes(&generate(&params(width, height, seed)));
            let total: usize = sizes.iter().sum();
            let in_specks: usize = sizes.iter().filter(|&&size| size < 4).sum();
            assert!(
                in_specks * 100 <= total * 5,
                "{in_specks} of {total} ore tiles in specks, {width}x{height} seed {seed}"
            );
        }
    }
}

#[test]
fn ore_is_richer_inside_fields() {
    let map = generate(&params(128, 128, 5));
    let ore_at = |x: i32, y: i32| map.get(x, y).map_or(0, |tile| u32::from(tile.ore));
    // (sum, count) of amounts on tiles enclosed by ore and on tiles at a field's edge.
    let (mut inner, mut edge) = ((0, 0), (0, 0));
    for (x, y) in tiles_of(&map).filter(|&(x, y)| ore_at(x, y) > 0) {
        let enclosed = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
            .into_iter()
            .all(|(nx, ny)| ore_at(nx, ny) > 0);
        let bucket = if enclosed { &mut inner } else { &mut edge };
        *bucket = (bucket.0 + ore_at(x, y), bucket.1 + 1);
    }
    assert!(inner.1 > 0 && edge.1 > 0);
    // Mean inner amount above mean edge amount, compared without division.
    assert!(inner.0 * edge.1 > edge.0 * inner.1, "{inner:?} vs {edge:?}");
    assert!(map.ore_layer().contains(&ORE_CORE_AMOUNT));
}

#[test]
fn ore_amount_ramps_from_rim_to_core() {
    assert_eq!(ore_amount(0), ORE_RIM_AMOUNT);
    assert_eq!(
        ore_amount(ORE_RAMP / 2),
        ORE_RIM_AMOUNT.midpoint(ORE_CORE_AMOUNT)
    );
    assert_eq!(ore_amount(ORE_RAMP), ORE_CORE_AMOUNT);
    assert_eq!(ore_amount(u32::MAX), ORE_CORE_AMOUNT);
    for above in 0..ORE_RAMP {
        assert!(ore_amount(above) <= ore_amount(above + 1));
    }
}

#[test]
fn share_rounds_half_up() {
    assert_eq!(share(0, 1000), 0);
    assert_eq!(share(100, 1000), 1000);
    assert_eq!(share(100, 1), 1);
    assert_eq!(share(50, 3), 2);
    assert_eq!(share(1, 49), 0);
    assert_eq!(share(1, 50), 1);
    let largest = Grid {
        width: Map::MAX_SIDE.unsigned_abs(),
        height: Map::MAX_SIDE.unsigned_abs(),
    }
    .len();
    assert_eq!(share(100, largest), largest);
}

#[test]
#[should_panic(expected = "invalid map generation parameters")]
fn panics_on_zero_width() {
    let _ = generate(&params(0, 10, 0));
}

#[test]
#[should_panic(expected = "invalid map generation parameters")]
fn panics_on_oversized_height() {
    let _ = generate(&params(10, Map::MAX_SIDE + 1, 0));
}

#[test]
#[should_panic(expected = "invalid map generation parameters")]
fn panics_on_terrain_over_100_percent() {
    let _ = generate(&with_mix(params(10, 10, 0), (50, 30, 21, 0)));
}

#[test]
#[should_panic(expected = "invalid map generation parameters")]
fn panics_on_ore_without_room() {
    let _ = generate(&with_mix(params(10, 10, 0), (50, 30, 0, 21)));
}

// Frozen fingerprints of generated maps. Peers share maps as parameters, so a change here
// means every seed now produces a different map: shared seeds, saved games and replays from
// before the change no longer reproduce. Only update the values for a deliberate algorithm
// change.
#[test]
fn generated_maps_match_frozen_fingerprints() {
    let mixed = with_mix(params(77, 31, 0xdead_beef), (12, 6, 30, 20));
    for (params, expected) in [
        (MapGenParams::default(), 7_767_313_569_867_585_795),
        (mixed, 6_726_694_778_382_111_589),
    ] {
        assert_eq!(fingerprint(&generate(&params)), expected, "{params:?}");
    }
}

/// Checks that every base area of `map` reaches ore within [`ore::MAX_ORE_DRIVE`] and that
/// no region `report` lists as closed holds one.
fn check_ore_reach(map: &Map, report: &ElevationReport, params: &MapGenParams) {
    let to_ore = ore::drive_costs(map, |x, y| map.get(x, y).is_some_and(|t| t.ore > 0));
    let closed: Vec<(i32, i32)> = walkable_regions(map)
        .into_iter()
        .filter(|region| region.iter().any(|tile| report.closed.contains(tile)))
        .flatten()
        .collect();
    for area in ore::base_areas(map) {
        let at = i32::try_from(area[0]).expect("maps have at most 2^20 tiles");
        let first = (at % map.width(), at / map.width());
        let drive = area.iter().map(|&i| to_ore[i]).min().expect("non-empty");
        assert!(
            drive <= ore::MAX_ORE_DRIVE * ore::SAND_STEP,
            "area at {first:?}: {drive} {params:?}"
        );
        assert!(
            !closed.contains(&first),
            "area at {first:?} closed {params:?}"
        );
    }
}

#[test]
fn every_base_area_has_ore_within_a_short_drive() {
    for seed in 0..32 {
        let params = params(128, 128, seed);
        let (map, report) = generate_with_report(&params);
        check_ore_reach(&map, &report, &params);
    }
    // Other sizes, and mixes from sparse ore to rough country.
    let mixes = [
        (20, 5, 15, 1),
        (30, 15, 10, 5),
        (45, 5, 50, 50),
        (33, 33, 34, 34),
    ];
    for (width, height) in [(128, 128), (96, 48), (256, 256)] {
        for mix in mixes {
            for seed in 0..2 {
                let params = with_mix(params(width, height, seed), mix);
                let (map, report) = generate_with_report(&params);
                check_ore_reach(&map, &report, &params);
            }
        }
    }
}

#[test]
fn plateaus_have_cliffs_and_ramps() {
    for seed in 0..8 {
        let params = params(128, 128, seed);
        let (map, report) = generate_with_report(&params);
        let regions = walkable_regions(&map);
        let walkable: usize = regions.iter().map(Vec::len).sum();
        let mut cliffs = 0;
        let mut plateau = 0;
        for (x, y) in tiles_of(&map) {
            let corners = map.tile_corners(x, y).expect("on the map");
            if map.slope(x, y) > Some(Map::MAX_WALK_SLOPE) {
                cliffs += 1;
            }
            if map.is_buildable(x, y) && corners[0] == Map::STEPS_PER_LEVEL {
                plateau += 1;
            }
        }
        // Raised rock: most of it is flat plateau top, with a cliff ring around.
        assert!(plateau > 1500, "{plateau} {params:?}");
        assert!((500..2000).contains(&cliffs), "{cliffs} {params:?}");
        assert!(report.ramps.len() >= 3, "{report:?}");
        // Closed regions are scraps, or ground walled in by mountains and the map edge:
        // together a few percent of the walkable ground at most.
        let closed: usize = regions
            .iter()
            .filter(|region| region.iter().any(|tile| report.closed.contains(tile)))
            .map(Vec::len)
            .sum();
        assert!(
            closed * 100 < 3 * walkable,
            "{closed} of {walkable} {params:?}"
        );
    }
}

#[test]
fn heights_follow_the_seed() {
    let a = generate(&params(64, 64, 7));
    let b = generate(&params(64, 64, 8));
    assert_ne!(a.height_layer(), b.height_layer());
    assert_eq!(
        a.height_layer(),
        generate(&params(64, 64, 7)).height_layer()
    );
}

/// Prints a few maps for eyeballing:
/// `cargo test -p game-core --release print_sample_maps -- --ignored --nocapture`.
#[test]
#[ignore = "prints maps for visual inspection"]
fn print_sample_maps() {
    extern crate std;
    for seed in 0..4 {
        let params = params(96, 48, seed);
        std::println!("{params:?}\n{}", ascii(&generate(&params)));
    }
}

/// Prints generation times:
/// `cargo test -p game-core --release print_generation_times -- --ignored --nocapture`.
#[test]
#[ignore = "prints timings; only meaningful in release builds"]
fn print_generation_times() {
    extern crate std;
    const RUNS: u32 = 10;
    for side in [64, 128, 256, Map::MAX_SIDE] {
        let start = std::time::Instant::now();
        for seed in 0..RUNS {
            let _ = generate(&params(side, side, u64::from(seed)));
        }
        std::println!("{side}x{side}: {:?} per map", start.elapsed() / RUNS);
    }
}
