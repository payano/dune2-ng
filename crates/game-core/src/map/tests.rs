use super::*;
use alloc::format;

/// Coordinates just outside a `w`×`h` map on every side, plus extreme values.
fn outside(w: i32, h: i32) -> [(i32, i32); 12] {
    [
        (-1, 0),
        (0, -1),
        (-1, -1),
        (w, 0),
        (0, h),
        (w, h),
        (w - 1, h),
        (w, h - 1),
        (-1, h - 1),
        (i32::MIN, 0),
        (0, i32::MAX),
        (i32::MAX, i32::MIN),
    ]
}

#[test]
fn terrain_discriminants_are_frozen() {
    // Part of the checksum and save formats: these values must never change.
    assert_eq!(Terrain::Sand as u8, 0);
    assert_eq!(Terrain::Dunes as u8, 1);
    assert_eq!(Terrain::Rock as u8, 2);
    assert_eq!(Terrain::Mountain as u8, 3);
    assert_eq!(size_of::<Terrain>(), 1);
}

#[test]
fn terrain_all_lists_every_terrain_in_discriminant_order() {
    for (i, terrain) in Terrain::ALL.into_iter().enumerate() {
        assert_eq!(usize::from(terrain as u8), i);
    }
    assert_eq!(Terrain::default(), Terrain::Sand);
}

#[test]
fn terrain_rules() {
    let rules = |t: Terrain| (t.is_passable(), t.is_buildable());
    assert_eq!(rules(Terrain::Sand), (true, false));
    assert_eq!(rules(Terrain::Dunes), (true, false));
    assert_eq!(rules(Terrain::Rock), (true, true));
    assert_eq!(rules(Terrain::Mountain), (false, false));
}

#[test]
fn new_map_is_empty_sand() {
    let map = Map::new(5, 3);
    assert_eq!((map.width(), map.height()), (5, 3));
    assert_eq!(map.terrain_layer().len(), 15);
    assert_eq!(map.ore_layer().len(), 15);
    assert!(map.terrain_layer().iter().all(|&t| t == Terrain::Sand));
    assert!(map.ore_layer().iter().all(|&ore| ore == 0));
    assert_eq!(map.get(4, 2), Some(Tile::default()));
}

#[test]
fn new_accepts_size_limits() {
    let tiny = Map::new(1, 1);
    assert_eq!(tiny.terrain_layer().len(), 1);
    assert!(tiny.in_bounds(0, 0));
    for (x, y) in outside(1, 1) {
        assert!(!tiny.in_bounds(x, y), "({x}, {y})");
    }

    let side = Map::MAX_SIDE;
    let side_len = usize::try_from(side).unwrap();
    let huge = Map::new(side, side);
    assert_eq!(huge.terrain_layer().len(), side_len * side_len);
    assert_eq!(huge.ore_layer().len(), side_len * side_len);
    assert!(huge.in_bounds(side - 1, side - 1));
    assert!(!huge.in_bounds(side, side - 1));
    // The last tile is addressable: the index arithmetic does not overflow at the limit.
    let mut huge = huge;
    huge.set_ore(side - 1, side - 1, 7);
    assert_eq!(huge.ore_layer().last(), Some(&7));

    // Long thin maps are fine too.
    assert_eq!(Map::new(side, 1).terrain_layer().len(), side_len);
    assert_eq!(Map::new(1, side).ore_layer().len(), side_len);
}

#[test]
#[should_panic(expected = "Map::new: size 0x4 outside 1..=1024")]
fn new_panics_on_zero_width() {
    let _ = Map::new(0, 4);
}

#[test]
#[should_panic(expected = "Map::new: size 4x0 outside")]
fn new_panics_on_zero_height() {
    let _ = Map::new(4, 0);
}

#[test]
#[should_panic(expected = "Map::new: size -3x4 outside")]
fn new_panics_on_negative_width() {
    let _ = Map::new(-3, 4);
}

#[test]
#[should_panic(expected = "Map::new: size 4x-2147483648 outside")]
fn new_panics_on_minimum_height() {
    let _ = Map::new(4, i32::MIN);
}

#[test]
#[should_panic(expected = "Map::new: size 1025x4 outside")]
fn new_panics_on_oversized_width() {
    let _ = Map::new(Map::MAX_SIDE + 1, 4);
}

#[test]
#[should_panic(expected = "Map::new: size 4x1025 outside")]
fn new_panics_on_oversized_height() {
    let _ = Map::new(4, Map::MAX_SIDE + 1);
}

#[test]
fn in_bounds_edges() {
    let map = Map::new(7, 4);
    for (x, y) in [(0, 0), (6, 0), (0, 3), (6, 3), (3, 2)] {
        assert!(map.in_bounds(x, y), "({x}, {y})");
    }
    for (x, y) in outside(7, 4) {
        assert!(!map.in_bounds(x, y), "({x}, {y})");
    }
}

#[test]
fn out_of_bounds_queries_are_none_and_blocked() {
    let mut map = Map::new(7, 4);
    // Make every tile passable and buildable so only the bounds can say no.
    for y in 0..4 {
        for x in 0..7 {
            map.set_terrain(x, y, Terrain::Rock);
        }
    }
    for (x, y) in outside(7, 4) {
        assert_eq!(map.get(x, y), None, "({x}, {y})");
        assert!(!map.is_passable(x, y), "({x}, {y})");
        assert!(!map.is_buildable(x, y), "({x}, {y})");
    }
}

#[test]
fn set_and_get_round_trip() {
    let mut map = Map::new(4, 3);
    map.set_terrain(3, 2, Terrain::Mountain);
    map.set_ore(3, 2, u16::MAX);
    map.set_ore(0, 1, 250);
    map.set_terrain(0, 1, Terrain::Dunes);
    assert_eq!(
        map.get(3, 2),
        Some(Tile {
            terrain: Terrain::Mountain,
            ore: u16::MAX
        })
    );
    assert_eq!(
        map.get(0, 1),
        Some(Tile {
            terrain: Terrain::Dunes,
            ore: 250
        })
    );
    // Each setter leaves the other layer alone.
    map.set_terrain(0, 1, Terrain::Rock);
    assert_eq!(map.get(0, 1).map(|t| t.ore), Some(250));
    map.set_ore(3, 2, 0);
    assert_eq!(map.get(3, 2).map(|t| t.terrain), Some(Terrain::Mountain));
    // Untouched tiles stay default.
    assert_eq!(map.get(1, 1), Some(Tile::default()));
}

#[test]
fn passable_and_buildable_follow_terrain() {
    let mut map = Map::new(4, 1);
    for (x, terrain) in (0..).zip(Terrain::ALL) {
        map.set_terrain(x, 0, terrain);
    }
    for (x, terrain) in (0..).zip(Terrain::ALL) {
        assert_eq!(map.is_passable(x, 0), terrain.is_passable(), "{terrain:?}");
        assert_eq!(
            map.is_buildable(x, 0),
            terrain.is_buildable(),
            "{terrain:?}"
        );
    }
    // Ore does not change either rule.
    map.set_ore(2, 0, 100);
    assert!(map.is_passable(2, 0) && map.is_buildable(2, 0));
}

#[test]
fn layers_are_row_major() {
    let (w, h) = (5, 3);
    let mut map = Map::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let id = u16::try_from(y * w + x).unwrap();
            map.set_ore(x, y, id + 1);
            map.set_terrain(x, y, Terrain::ALL[usize::from(id) % Terrain::ALL.len()]);
        }
    }
    for (i, (&ore, &terrain)) in map.ore_layer().iter().zip(map.terrain_layer()).enumerate() {
        assert_eq!(usize::from(ore), i + 1);
        assert_eq!(terrain, Terrain::ALL[i % Terrain::ALL.len()]);
    }
    // Spot-check the documented formula: (x, y) at y * width + x.
    map.set_ore(1, 2, 999);
    assert_eq!(map.ore_layer()[2 * 5 + 1], 999);
}

#[test]
#[should_panic(expected = "tile (5, 0) outside the 5x3 grid")]
fn set_terrain_panics_out_of_bounds() {
    Map::new(5, 3).set_terrain(5, 0, Terrain::Rock);
}

#[test]
#[should_panic(expected = "tile (0, -1) outside the 5x3 grid")]
fn set_ore_panics_out_of_bounds() {
    Map::new(5, 3).set_ore(0, -1, 1);
}

#[test]
fn equality_compares_size_and_both_layers() {
    let base = Map::new(3, 2);
    assert_eq!(base, Map::new(3, 2));
    assert_eq!(base, base.clone());

    // Same tile count, different shape.
    assert_ne!(base, Map::new(2, 3));

    let mut terrain = base.clone();
    terrain.set_terrain(2, 1, Terrain::Rock);
    assert_ne!(base, terrain);

    let mut ore = base.clone();
    ore.set_ore(2, 1, 1);
    assert_ne!(base, ore);

    // Undoing a change restores equality.
    ore.set_ore(2, 1, 0);
    assert_eq!(base, ore);
}

#[test]
fn new_map_is_flat_at_zero() {
    let map = Map::new(5, 3);
    assert_eq!(map.height_layer().len(), 6 * 4);
    assert!(map.height_layer().iter().all(|&h| h == 0));
    for (cx, cy) in [(0, 0), (5, 0), (0, 3), (5, 3)] {
        assert_eq!(map.corner_height(cx, cy), Some(0), "({cx}, {cy})");
    }
    for (cx, cy) in [(-1, 0), (6, 0), (0, 4), (0, -1), (i32::MIN, i32::MAX)] {
        assert_eq!(map.corner_height(cx, cy), None, "({cx}, {cy})");
    }
    assert_eq!(map.slope(4, 2), Some(0));
    assert_eq!(map.tile_corners(4, 2), Some([0; 4]));
    for (x, y) in outside(5, 3) {
        assert_eq!(map.slope(x, y), None, "({x}, {y})");
        assert_eq!(map.tile_corners(x, y), None, "({x}, {y})");
    }
}

#[test]
fn height_layer_is_row_major_over_corners() {
    let mut map = Map::new(3, 2);
    map.set_corner_height(3, 2, 9);
    map.set_corner_height(1, 0, 5);
    map.set_corner_height(0, 1, 7);
    // 4 corners per row.
    assert_eq!(map.height_layer(), [0, 5, 0, 0, 7, 0, 0, 0, 0, 0, 0, 9]);
    assert_eq!(map.corner_height(3, 2), Some(9));
}

#[test]
fn blocked_tiles_are_impassable_but_keep_their_terrain() {
    let mut map = Map::new(3, 2);
    map.set_terrain(1, 0, Terrain::Rock);
    assert!(map.is_passable(1, 0) && !map.is_blocked(1, 0));
    map.set_blocked(1, 0, true);
    assert!(map.is_blocked(1, 0));
    assert!(!map.is_passable(1, 0));
    assert!(map.is_buildable(1, 0), "terrain rule only");
    assert_eq!(map.get(1, 0).unwrap().terrain, Terrain::Rock);
    assert_eq!(
        map.blocked_layer(),
        [false, true, false, false, false, false]
    );
    assert!(!map.is_blocked(-1, 0) && !map.is_blocked(3, 0));
    map.set_blocked(1, 0, false);
    assert!(map.is_passable(1, 0));
}

#[test]
fn tile_corners_are_nw_ne_sw_se() {
    let mut map = Map::new(3, 3);
    map.set_corner_height(1, 1, 1);
    map.set_corner_height(2, 1, 2);
    map.set_corner_height(1, 2, 3);
    map.set_corner_height(2, 2, 4);
    assert_eq!(map.tile_corners(1, 1), Some([1, 2, 3, 4]));
    assert_eq!(map.slope(1, 1), Some(3));
    // Neighbours share the corners on their common edge.
    assert_eq!(map.tile_corners(0, 1), Some([0, 1, 0, 3]));
    assert_eq!(map.tile_corners(2, 2), Some([4, 0, 0, 0]));
}

#[test]
fn steep_tiles_are_cliffs() {
    let mut map = Map::new(3, 1);
    for x in 0..3 {
        map.set_terrain(x, 0, Terrain::Rock);
    }
    // Tile 0 rises one step (a ramp), tile 1 is level, tile 2 drops two (a cliff).
    for cy in 0..=1 {
        map.set_corner_height(0, cy, 4);
        map.set_corner_height(1, cy, 5);
        map.set_corner_height(2, cy, 5);
        map.set_corner_height(3, cy, 3);
    }
    assert_eq!(map.slope(0, 0), Some(Map::MAX_WALK_SLOPE));
    assert!(map.is_passable(0, 0));
    assert!(!map.is_buildable(0, 0), "buildings need flat ground");
    assert!(map.is_passable(1, 0) && map.is_buildable(1, 0));
    assert_eq!(map.slope(2, 0), Some(2));
    assert!(!map.is_passable(2, 0) && !map.is_buildable(2, 0));

    // One raised corner is enough to make a tile steep.
    let mut map = Map::new(1, 1);
    map.set_corner_height(1, 1, Map::MAX_WALK_SLOPE + 1);
    assert!(!map.is_passable(0, 0));
    // Gentle slopes are walkable whatever terrain says about building.
    map.set_corner_height(1, 1, Map::MAX_WALK_SLOPE);
    assert!(map.is_passable(0, 0));
    // Flat but impassable terrain stays impassable.
    map.set_corner_height(1, 1, 0);
    map.set_terrain(0, 0, Terrain::Mountain);
    assert!(!map.is_passable(0, 0));
}

#[test]
fn a_ramp_climbs_one_level_over_its_length() {
    // Corner columns 0..=4 at 0, 1, 2, 3, 4 steps: every tile has the walkable slope.
    let len = i32::from(Map::STEPS_PER_LEVEL);
    let mut map = Map::new(len, 1);
    for cx in 0..=len {
        for cy in 0..=1 {
            map.set_corner_height(cx, cy, u8::try_from(cx).unwrap());
        }
    }
    assert!((0..len).all(|x| map.is_passable(x, 0)));
    assert_eq!(map.corner_height(len, 0), Some(Map::STEPS_PER_LEVEL));
}

#[test]
fn height_at_interpolates_the_tile_corners() {
    let mut map = Map::new(2, 2);
    // Tile (1, 1): nw 0, ne 4, sw 8, se 12.
    map.set_corner_height(2, 1, 4);
    map.set_corner_height(1, 2, 8);
    map.set_corner_height(2, 2, 12);
    let at = |map: &Map, x: Fx, y: Fx| map.height_at(FxVec::new(x, y));
    let n = Fx::from_int;
    assert_eq!(at(&map, n(1), n(1)), n(0));
    assert_eq!(at(&map, n(2), n(1)), n(4));
    assert_eq!(at(&map, n(1), n(2)), n(8));
    assert_eq!(at(&map, n(2), n(2)), n(12));
    assert_eq!(at(&map, Fx::from_ratio(3, 2), Fx::from_ratio(3, 2)), n(6));
    assert_eq!(at(&map, Fx::from_ratio(7, 4), n(1)), n(3));
    // Tile (0, 0) has no raised corner, so it is flat.
    assert_eq!(at(&map, Fx::HALF, Fx::HALF), n(0));
    // Off the map: the nearest map point.
    assert_eq!(at(&map, n(5), n(9)), n(12));
    assert_eq!(at(&map, n(-3), n(-3)), n(0));
    assert_eq!(at(&map, Fx::MAX, Fx::MIN), n(0));
    assert_eq!(at(&map, Fx::MAX, n(1)), n(4));
    // Rounds down to a raw unit: a third of the way along a one-step rise.
    map.set_corner_height(1, 0, 1);
    map.set_corner_height(1, 1, 1);
    assert_eq!(
        at(&map, Fx::from_ratio(1, 3), Fx::HALF),
        Fx::from_raw(21845)
    );
    // The highest corner value stays exact.
    map.set_corner_height(0, 0, u8::MAX);
    assert_eq!(at(&map, n(0), n(0)), n(255));
}

#[test]
#[should_panic(expected = "corner (4, 0) outside the 4x3 grid")]
fn set_corner_height_panics_out_of_bounds() {
    Map::new(3, 2).set_corner_height(4, 0, 1);
}

#[test]
fn equality_compares_heights() {
    let base = Map::new(3, 2);
    let mut raised = base.clone();
    raised.set_corner_height(3, 2, 1);
    assert_ne!(base, raised);
    raised.set_corner_height(3, 2, 0);
    assert_eq!(base, raised);
}

#[test]
fn debug_shows_only_dimensions() {
    assert_eq!(
        format!("{:?}", Map::new(3, 2)),
        "Map { width: 3, height: 2, .. }"
    );
}

#[test]
fn a_tile_stands_at_its_lowest_corner_level() {
    let mut map = Map::new(4, 4);
    let step = Map::STEPS_PER_LEVEL;
    // Tile (1, 1) on level 2; tile (2, 1) shares its east corners, so it slopes from 2 down to 0.
    for (cx, cy) in [(1, 1), (2, 1), (1, 2), (2, 2)] {
        map.set_corner_height(cx, cy, 2 * step);
    }
    assert_eq!(map.level_at(1, 1), 2);
    assert_eq!(map.level_at(2, 1), 0);
    assert_eq!(map.level_at(0, 0), 0);
    // One step short of a level counts as the level below.
    for (cx, cy) in [(1, 1), (2, 1), (1, 2), (2, 2)] {
        map.set_corner_height(cx, cy, 2 * step - 1);
    }
    assert_eq!(map.level_at(1, 1), 1);
    assert_eq!(map.level_at(-1, 0), 0, "off the map");
    assert_eq!(map.level_at(4, 0), 0, "off the map");
}
