//! Path smoothing: turning a tile path into the waypoints a unit moves along.

use alloc::vec::Vec;

use crate::fx::FxVec;
use crate::map::Map;
use crate::world::blocked_stop;

/// How many path corners ahead smoothing tries to see from each waypoint. Bounds its work.
const SMOOTH_WINDOW: usize = 24;

/// Turns a tile path into waypoints for a unit standing at `from`: string pulling over the
/// path's corners, keeping only the corners it cannot see past.
///
/// `tiles` runs from the tile the search started on to the last tile; `end` is the exact
/// destination inside the last tile. The result ends with `end`, and every leg between
/// consecutive waypoints (and from `from` to the first) is a straight move that movement
/// does not block, provided `from` is still on the start tile. Candidates are the start
/// tile's centre, the centres of the tiles where the path turns, and `end`; from each waypoint
/// the next is the farthest of the following 24 candidates such that all candidates up to it
/// are visible. Consecutive candidates are always visible from each other, since a straight
/// run of neighbouring tiles with no cut corners is a clear line.
///
/// # Panics
/// If `tiles` is empty.
#[must_use]
pub fn smooth(map: &Map, from: FxVec, tiles: &[(i32, i32)], end: FxVec) -> Vec<FxVec> {
    pull(map, from, tiles, end, SMOOTH_WINDOW)
}

/// Turns a tile path into waypoints that keep to its tiles: like [`smooth`], but every
/// candidate is a waypoint, so the unit cuts no corner of the path and each leg is a
/// straight run of the path's own tiles. For routes chosen for more than terrain (see
/// [`economy::ore_route`](crate::base::economy::ore_route)).
///
/// # Panics
/// If `tiles` is empty.
#[must_use]
pub fn corners(map: &Map, from: FxVec, tiles: &[(i32, i32)], end: FxVec) -> Vec<FxVec> {
    pull(map, from, tiles, end, 1)
}

/// String pulling as [`smooth`] describes, looking up to `window` candidates ahead.
fn pull(map: &Map, from: FxVec, tiles: &[(i32, i32)], end: FxVec, window: usize) -> Vec<FxVec> {
    assert!(!tiles.is_empty(), "smooth: empty path");
    let mut candidates = Vec::with_capacity(tiles.len().min(16) + 1);
    candidates.push(FxVec::tile_center(tiles[0].0, tiles[0].1));
    for k in 1..tiles.len().saturating_sub(1) {
        let (a, b, c) = (tiles[k - 1], tiles[k], tiles[k + 1]);
        if (b.0 - a.0, b.1 - a.1) != (c.0 - b.0, c.1 - b.1) {
            candidates.push(FxVec::tile_center(b.0, b.1));
        }
    }
    candidates.push(end);

    let clear = |a: FxVec, b: FxVec| blocked_stop(map, a, b).is_none();
    let mut waypoints = Vec::new();
    let mut anchor = from;
    let mut k = 0;
    while k < candidates.len() {
        let mut j = k;
        while j + 1 < candidates.len() && j + 1 - k < window && clear(anchor, candidates[j + 1]) {
            j += 1;
        }
        // The start tile's centre is only a waypoint if the unit cannot head past it.
        if !(j == 0 && candidates[0] == from) {
            waypoints.push(candidates[j]);
        }
        anchor = candidates[j];
        k = j + 1;
    }
    if waypoints.is_empty() {
        waypoints.push(end);
    }
    waypoints
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::Fx;
    use crate::units::path::Pathfinder;
    use crate::units::path::test_support::parse;

    #[test]
    fn corners_keep_every_turn_of_the_path() {
        // In the open, an L of tiles: east along y = 1, then south along x = 4.
        let map = Map::new(10, 10);
        let tiles = [(1, 1), (2, 1), (3, 1), (4, 1), (4, 2), (4, 3)];
        let end = FxVec::tile_center(4, 3);
        let c = FxVec::tile_center;
        // Smoothing cuts straight across; corners keep the turn.
        assert_eq!(smooth(&map, c(1, 1), &tiles, end), [end]);
        assert_eq!(corners(&map, c(1, 1), &tiles, end), [c(4, 1), end]);
        // From off the start tile's centre, the centre comes first.
        let from = FxVec::new(Fx::from_ratio(13, 10), Fx::from_ratio(17, 10));
        assert_eq!(corners(&map, from, &tiles, end), [c(1, 1), c(4, 1), end]);
    }

    #[test]
    fn smoothing_keeps_only_corners_that_block_the_view() {
        let map = parse(&[
            "..........",
            "....#.....",
            "....#.....",
            "....#.....",
            "..........",
        ]);
        let mut finder = Pathfinder::new(&map);
        let start = FxVec::tile_center(1, 3);
        let end = FxVec::new(Fx::from_ratio(81, 10), Fx::from_ratio(35, 10));
        let tiles = finder.find((1, 3), (8, 3)).unwrap();
        let waypoints = smooth(&map, start, &tiles, end);
        assert_eq!(waypoints.last(), Some(&end));
        assert!(waypoints.len() <= 3, "{waypoints:?}");
        let mut at = start;
        for &w in &waypoints {
            assert_eq!(blocked_stop(&map, at, w), None, "{at:?} -> {w:?}");
            at = w;
        }

        // In the open it is a straight line, even from off the tile centre.
        let map = Map::new(10, 10);
        let from = FxVec::new(Fx::from_ratio(13, 10), Fx::from_ratio(17, 10));
        let tiles = Pathfinder::new(&map).find((1, 1), (8, 4)).unwrap();
        assert_eq!(
            smooth(&map, from, &tiles, FxVec::tile_center(8, 4)),
            [FxVec::tile_center(8, 4)]
        );
    }
}
