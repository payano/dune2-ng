use super::*;
use crate::map::Terrain;

/// A `w`×`h` relief with a level-1 block over `x0..x1` by `y0..y1`.
fn block(w: i32, h: i32, (x0, x1): (i32, i32), (y0, y1): (i32, i32)) -> Relief {
    let mut relief = Relief::flat(w, h);
    for y in y0..y1 {
        for x in x0..x1 {
            relief.set_level(x, y, 1);
        }
    }
    relief
}

fn map_of(relief: &Relief) -> Map {
    let mut map = Map::new(relief.width(), relief.height());
    relief.write_corners(&mut map);
    map
}

#[test]
fn corners_take_the_lowest_tile_around_them() {
    let relief = block(10, 10, (2, 7), (2, 7));
    let map = map_of(&relief);
    // The block's outer ring is the cliff, its inside is flat at level 1.
    assert_eq!(map.tile_corners(4, 4), Some([4; 4]));
    assert_eq!(map.tile_corners(2, 2), Some([0, 0, 0, 4]));
    assert_eq!(map.tile_corners(1, 1), Some([0; 4]));
    assert!(!map.is_passable(2, 4) && map.is_passable(3, 4) && map.is_passable(1, 4));
}

#[test]
fn a_ramp_joins_its_levels_into_one_walkable_region() {
    // A plateau over x 2..12 and a ramp down its east side: top at (11, 4), lanes south.
    let mut relief = block(24, 16, (2, 12), (2, 12));
    let ramp = relief.ramp((11, 4), (1, 0));
    assert_eq!(ramp.level, 1);
    assert_eq!(relief.check_new_ramp(&ramp), Ok(()));
    relief.set_ramps(vec![ramp]);
    let map = map_of(&relief);
    // From the plateau's top across the ramp to its foot, every tile is walkable.
    for x in 3..=16 {
        for lane in 0..RAMP_WIDTH {
            assert!(map.is_passable(x, 4 + lane), "({x}, {})", 4 + lane);
        }
    }
    assert_eq!(map.corner_height(11, 4), Some(4));
    assert_eq!(map.corner_height(12, 4), Some(3));
    assert_eq!(map.corner_height(15, 7), Some(0));
    // The side walls stay steep.
    assert!(!map.is_passable(11, 3) && !map.is_passable(11, 7));
}

#[test]
fn ramps_that_do_not_climb_one_level_are_refused() {
    let relief = block(24, 16, (2, 12), (2, 12));
    // Running uphill (west, into the plateau from beside it).
    let uphill = relief.ramp((13, 4), (-1, 0));
    assert!(matches!(
        relief.check_ramp(&uphill),
        Err(RampProblem::Climb(_))
    ));
    // On flat ground.
    let flat = relief.ramp((16, 4), (1, 0));
    assert_eq!(flat.level, 0);
    assert!(matches!(
        relief.check_ramp(&flat),
        Err(RampProblem::Climb(_))
    ));
    // Off the map: the foot leaves it.
    let off = relief.ramp((11, 4), (1, 0));
    let short = block(14, 16, (2, 12), (2, 12));
    assert!(matches!(
        short.check_ramp(&off),
        Err(RampProblem::OffMap((14, 4)))
    ));
    // Two levels down.
    let mut tall = block(24, 16, (2, 12), (2, 12));
    for y in 3..11 {
        for x in 3..12 {
            tall.set_level(x, y, 2);
        }
    }
    let two = tall.ramp((11, 4), (1, 0));
    assert_eq!(two.level, 2);
    assert_eq!(tall.check_ramp(&two), Err(RampProblem::Climb((12, 4))));
}

#[test]
fn overlapping_ramps_are_refused() {
    let mut relief = block(24, 24, (2, 12), (2, 20));
    let a = relief.ramp((11, 4), (1, 0));
    let b = relief.ramp((11, 9), (1, 0));
    let c = relief.ramp((11, 11), (1, 0));
    relief.set_ramps(vec![a]);
    assert_eq!(relief.check_new_ramp(&b), Ok(()));
    assert_eq!(relief.check_new_ramp(&c), Ok(()));
    relief.set_ramps(vec![a, b]);
    assert_eq!(relief.check(), Ok(()));
    assert_eq!(relief.check_new_ramp(&c), Err(RampProblem::Overlap(1)));
    relief.set_ramps(vec![a, b, c]);
    assert_eq!(relief.check(), Err((2, RampProblem::Overlap(1))));
}

#[test]
fn local_writes_match_a_full_write() {
    let mut relief = block(24, 16, (2, 12), (2, 12));
    relief.set_ramps(vec![relief.ramp((11, 4), (1, 0))]);
    let mut map = map_of(&relief);
    relief.set_level(5, 5, 2);
    relief.set_level(13, 5, 1);
    let corners = [(5, 5), (13, 5)]
        .into_iter()
        .flat_map(|(x, y)| [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)])
        .collect();
    relief.write_corners_at(&mut map, &corners);
    assert_eq!(map, map_of(&relief));
}

#[test]
fn generated_maps_are_their_levels_and_ramps() {
    use crate::map::mapgen::{self, MapGenParams};
    for seed in 0..24 {
        let params = MapGenParams {
            seed,
            ..MapGenParams::default()
        };
        let (map, report) = mapgen::generate_with_report(&params);
        let relief = report.relief(&map);
        assert_eq!(relief.check(), Ok(()), "seed {seed}");
        assert!(relief.levels().iter().all(|&l| l <= MAX_LEVEL));
        let mut derived = map.clone();
        relief.write_corners(&mut derived);
        assert!(derived == map, "seed {seed}: derived corners differ");
        // And the corners alone give them back.
        let mut recovered = map.clone();
        Relief::recover(&map).write_corners(&mut recovered);
        assert!(recovered == map, "seed {seed}: recovery differs");
        let mut ramps = relief.ramps().to_vec();
        ramps.sort_unstable_by_key(|r| (r.top.1, r.top.0));
        assert_eq!(Relief::recover(&map).ramps(), ramps, "seed {seed}");
    }
}

#[test]
fn relief_is_recovered_from_its_corners() {
    let mut relief = block(30, 30, (2, 14), (2, 14));
    relief.set_level(6, 6, 2);
    relief.set_level(7, 6, 2);
    relief.set_level(6, 7, 2);
    relief.set_level(7, 7, 2);
    let ramps = vec![relief.ramp((13, 4), (1, 0)), relief.ramp((5, 13), (0, 1))];
    relief.set_ramps(ramps);
    assert_eq!(relief.check(), Ok(()));
    let mut map = map_of(&relief);
    map.set_terrain(0, 0, Terrain::Rock);
    let back = Relief::recover(&map);
    assert_eq!(back.ramps(), relief.ramps());
    assert_eq!(map_of(&back), map_of(&relief));
}
