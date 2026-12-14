//! New blank maps: the map editor's New, and a quick playable map for tests.

use game_core::map::mapgen::{ORE_CORE_AMOUNT, ORE_RIM_AMOUNT};
use game_core::{Map, Relief, Terrain};
use game_data::MapData;

/// Whether ore may lie on `terrain` (as map files require).
pub fn carries_ore(terrain: Terrain) -> bool {
    matches!(terrain, Terrain::Sand | Terrain::Dunes)
}

/// The smallest side the editor makes a new map with.
pub const NEW_MIN_SIDE: i32 = 48;

/// The largest side the editor makes a new map with.
pub const NEW_MAX_SIDE: i32 = 512;

/// Radius in tiles of the rock pad around each start of a new map: room for a full base
/// (the editor's checks, [`crate::check`](mod@crate::check)).
const PAD_RADIUS: i32 = 10;

/// Radius in tiles of the ore field beside each start of a new map.
const ORE_RADIUS: i32 = 4;

/// How far from a start toward the middle row its ore field lies, in tiles: just off its pad.
const ORE_DISTANCE: i32 = 15;

/// A new flat `width` × `height` map (each side [`NEW_MIN_SIDE`] to [`NEW_MAX_SIDE`]) that
/// can be played at once and passes the editor's checks: sand, two starts in opposite
/// corners, each on a round rock pad with an ore field below or above it, toward the middle
/// row (toward the centre, the two fields would meet on the smallest maps).
///
/// # Panics
/// If a side is outside [`NEW_MIN_SIDE`]..=[`NEW_MAX_SIDE`].
pub fn new_map(width: i32, height: i32) -> MapData {
    let sides = NEW_MIN_SIDE..=NEW_MAX_SIDE;
    assert!(
        sides.contains(&width) && sides.contains(&height),
        "new map {width}x{height}"
    );
    let mut map = Map::new(width, height);
    let starts = vec![
        (width / 4, height / 4),
        (width - 1 - width / 4, height - 1 - height / 4),
    ];
    for &(sx, sy) in &starts {
        fill_disc(&mut map, (sx, sy), PAD_RADIUS, |map, x, y, _| {
            map.set_terrain(x, y, Terrain::Rock);
        });
    }
    for &(sx, sy) in &starts {
        let down = if 2 * sy < height { 1 } else { -1 };
        fill_disc(
            &mut map,
            (sx, sy + down * ORE_DISTANCE),
            ORE_RADIUS,
            |map, x, y, d2| {
                if map.get(x, y).is_some_and(|t| carries_ore(t.terrain)) {
                    let core = d2 * 4 <= ORE_RADIUS * ORE_RADIUS;
                    map.set_ore(
                        x,
                        y,
                        if core {
                            ORE_CORE_AMOUNT
                        } else {
                            ORE_RIM_AMOUNT
                        },
                    );
                }
            },
        );
    }
    MapData::new(map, Relief::flat(width, height), starts)
}

/// Calls `f(map, x, y, distance²)` for the tiles of `map` within `radius` of `centre`.
fn fill_disc(
    map: &mut Map,
    centre: (i32, i32),
    radius: i32,
    mut f: impl FnMut(&mut Map, i32, i32, i32),
) {
    for y in centre.1 - radius..=centre.1 + radius {
        for x in centre.0 - radius..=centre.0 + radius {
            let d2 = (x - centre.0).pow(2) + (y - centre.1).pow(2);
            if d2 <= radius * radius && map.in_bounds(x, y) {
                f(map, x, y, d2);
            }
        }
    }
}
