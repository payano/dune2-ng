//! Dijkstra floods over the tile grid, with the pathfinder's step costs and corner rule: what
//! lies nearest by path cost, and how far every tile is from one ([`Distances`]).

use alloc::collections::BinaryHeap;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;
use core::ops::ControlFlow;

use super::{DIAGONAL_COST, MIN_WEIGHT, NEIGHBOURS, STRAIGHT_COST, tile_weight};
use crate::map::{Map, grid};

/// The path cost of one straight step on flat sand or rock: what [`Distances`] counts as a tile.
const TILE_COST: u32 = STRAIGHT_COST * 2 * MIN_WEIGHT;

/// Settles the passable tiles from `from` (included) in order of path cost, ties to the lower
/// tile index (row-major), calling `visit(tile, cost)` on each until it breaks. Takes no step
/// from a tile to a neighbour for which `step_ok(tile, neighbour)` is false; such tiles still
/// count as passable for the rule against cutting corners. Returns the tile each was reached
/// from, by index ([`usize::MAX`] for `from` and tiles not reached), final for every tile
/// visited; `None` if `from` is impassable.
pub(crate) fn flood(
    map: &Map,
    from: (i32, i32),
    step_ok: impl Fn((i32, i32), (i32, i32)) -> bool,
    mut visit: impl FnMut((i32, i32), u32) -> ControlFlow<()>,
) -> Option<Vec<usize>> {
    let (width, height) = (map.width(), map.height());
    if !map.is_passable(from.0, from.1) {
        return None;
    }
    let start = grid::index(width, height, from.0, from.1)?;
    let mut cost = vec![u32::MAX; map.terrain_layer().len()];
    let mut came_from = vec![usize::MAX; cost.len()];
    let mut open = BinaryHeap::new();
    cost[start] = 0;
    open.push(Reverse((0_u32, start)));
    while let Some(Reverse((c, i))) = open.pop() {
        if c > cost[i] {
            continue;
        }
        let (x, y) = grid::tile_at(width, i);
        if visit((x, y), c).is_break() {
            break;
        }
        let weight = tile_weight(map, x, y);
        for (dx, dy) in NEIGHBOURS {
            let (nx, ny) = (x + dx, y + dy);
            // Passable tiles are on the map, so they have an index.
            let Some(n) = grid::index(width, height, nx, ny) else {
                continue;
            };
            if !map.is_passable(nx, ny) || !step_ok((x, y), (nx, ny)) {
                continue;
            }
            let base = if dx != 0 && dy != 0 {
                if !map.is_passable(nx, y) || !map.is_passable(x, ny) {
                    continue;
                }
                DIAGONAL_COST
            } else {
                STRAIGHT_COST
            };
            let next = c + base * (weight + tile_weight(map, nx, ny));
            if next < cost[n] {
                cost[n] = next;
                came_from[n] = i;
                open.push(Reverse((next, n)));
            }
        }
    }
    Some(came_from)
}

/// How far every tile is from one tile, by the cheapest path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Distances {
    width: i32,
    height: i32,
    /// Path cost per tile, row-major; [`u32::MAX`] out of reach.
    cost: Vec<u32>,
}

impl Distances {
    /// The distances from `from` (every tile is out of reach of an impassable one).
    pub(crate) fn from(map: &Map, from: (i32, i32)) -> Distances {
        Self::within(map, from, i32::MAX)
    }

    /// The distances from `from` of the tiles at most `limit` tiles away; farther ones count as
    /// out of reach. Cheap for a small `limit`: the flood stops there.
    pub(crate) fn within(map: &Map, from: (i32, i32), limit: i32) -> Distances {
        let limit = u32::try_from(limit).unwrap_or(0).saturating_mul(TILE_COST);
        let (width, height) = (map.width(), map.height());
        let mut cost = vec![u32::MAX; map.terrain_layer().len()];
        flood(
            map,
            from,
            |_, _| true,
            |(x, y), c| {
                if c > limit {
                    return ControlFlow::Break(());
                }
                if let Some(i) = grid::index(width, height, x, y) {
                    cost[i] = c;
                }
                ControlFlow::Continue(())
            },
        );
        Distances {
            width,
            height,
            cost,
        }
    }

    /// How far `tile` is, in tiles of flat ground (rounded down; dunes and slopes count for
    /// more than one); `None` if it is out of reach or off the map.
    pub(crate) fn tiles(&self, tile: (i32, i32)) -> Option<i32> {
        let i = grid::index(self.width, self.height, tile.0, tile.1)?;
        let cost = self.cost[i];
        (cost != u32::MAX).then(|| i32::try_from(cost / TILE_COST).unwrap_or(i32::MAX))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Terrain;

    #[test]
    fn distances_follow_the_way_round_a_wall() {
        // A wall at x = 5 with a gap at the bottom row.
        let mut map = Map::new(11, 10);
        for y in 0..9 {
            map.set_terrain(5, y, Terrain::Mountain);
        }
        let far = Distances::from(&map, (4, 0));
        assert_eq!(far.tiles((4, 0)), Some(0));
        assert_eq!(far.tiles((0, 0)), Some(4));
        // Nine rows down, two across and nine up again, the corners cut where allowed.
        assert!(far.tiles((6, 0)).is_some_and(|d| d >= 18), "{far:?}");
        assert_eq!(far.tiles((5, 0)), None, "a mountain");
        assert_eq!(far.tiles((11, 0)), None, "off the map");
    }

    #[test]
    fn a_limit_leaves_out_what_lies_farther() {
        let map = Map::new(20, 3);
        let near = Distances::within(&map, (0, 1), 5);
        assert_eq!(near.tiles((5, 1)), Some(5));
        assert_eq!(near.tiles((6, 1)), None);
    }

    #[test]
    fn nothing_is_in_reach_of_an_impassable_tile() {
        let mut map = Map::new(4, 4);
        map.set_terrain(1, 1, Terrain::Mountain);
        assert_eq!(Distances::from(&map, (1, 1)).tiles((1, 1)), None);
        assert_eq!(Distances::from(&map, (1, 1)).tiles((2, 2)), None);
    }
}
