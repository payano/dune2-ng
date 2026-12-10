//! Tests of whole maps through their text: loading them, and writing them to read back the same.

use game_core::Terrain;

use super::test_maps::{SMALL, SMALL_V2, generated, ramped};
use super::*;

#[test]
fn a_small_file_loads() {
    let data = map_from_str(SMALL).unwrap_or_else(|e| panic!("{e}"));
    let map = &data.map;
    assert_eq!((map.width(), map.height()), (4, 2));
    assert_eq!(data.starts, [(1, 0), (0, 1)]);
    assert_eq!(map.get(3, 0).unwrap().terrain, Terrain::Dunes);
    assert_eq!(map.get(3, 1).unwrap().terrain, Terrain::Mountain);
    assert_eq!(data.relief.level(3, 1), Some(1));
    assert_eq!(map.corner_height(4, 2), Some(4));
    assert_eq!(map.corner_height(3, 2), Some(0));
    assert_eq!(map.get(2, 0).unwrap().ore, 300);
    assert_eq!(map.get(3, 0).unwrap().ore, 450);
    assert_eq!(map.get(2, 1).unwrap().ore, 0);
    assert!(!map.blocked_layer().contains(&true));
}

#[test]
fn placed_buildings_and_units_load_and_round_trip() {
    let data = map_from_str(SMALL).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(data.buildings, [Placed::new(0, "wall", (3, 0))]);
    assert_eq!(data.units, [Placed::new(1, "tank", (2, 1))]);
    let text = data.to_text().unwrap();
    assert!(text.contains("(0, \"wall\", 3, 0),"), "{text}");
    assert_eq!(map_from_str(&text).unwrap(), data);
    // A version 2 file has none, and is otherwise the same map.
    let v2 = map_from_str(SMALL_V2).unwrap_or_else(|e| panic!("{e}"));
    assert!(v2.buildings.is_empty() && v2.units.is_empty());
    assert_eq!(v2.map, data.map);
    assert_eq!(v2.starts, data.starts);
    assert!(v2.to_text().unwrap().contains("version: 4,"));
    // Its bases are written as they play: standard.
    assert_eq!(v2.bases, StartBases::Standard);
    assert!(v2.to_text().unwrap().contains("bases: Standard,"));
    assert!(text.contains("bases: Placed,"), "{text}");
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
fn ramps_round_trip_and_join_their_levels() {
    let data = ramped();
    let text = data.to_text().unwrap();
    assert!(text.contains("\n        (11, 4, East),\n"), "{text}");
    let back = map_from_str(&text).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(back, data);
    // Up the ramp from the low ground onto the plateau.
    assert!((3..=16).all(|x| back.map.is_passable(x, 5)));
    assert_eq!(back.map.corner_height(13, 5), Some(2));
}
