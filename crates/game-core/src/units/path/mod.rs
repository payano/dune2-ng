//! Pathfinding: A* over the tile grid, resumable under a node budget, plus path smoothing.
//!
//! # Graph
//! Nodes are the passable tiles ([`Map::is_passable`]). A tile connects to its eight
//! neighbours, but a diagonal step also needs both tiles beside it passable, so paths never cut
//! a corner: the rule unit movement follows ([`World::step`](crate::World::step)). Passable
//! neighbours always share their edge's corner heights, so cliffs block simply by being
//! impassable tiles and plateaus are climbed only by ramps; nothing here looks at heights
//! except the slope cost.
//!
//! # Costs
//! All integer. Every passable tile has a *weight*: 2 on sand and rock, 3 on dunes, plus its
//! slope in steps (1 on a ramp). A step between neighbours costs `base × (w_from + w_to)`
//! with `base` = [`STRAIGHT_COST`] or [`DIAGONAL_COST`] (99/70 is √2 to 0.01 %), so a step on
//! flat sand costs 280 and the cost of a path is the same in both directions. Costs are a
//! route preference only: units move at the same speed on every passable tile (for now).
//!
//! The heuristic is the octile distance priced at the lowest weight sum (4), which never
//! overestimates and is consistent, so every path found is a cheapest one.
//!
//! # Determinism
//! The open list is a binary heap ordered by `f`, then larger `g` (deeper nodes first, which
//! also saves work), then lower tile index. Keys are unique per tile and cost, so the order of
//! expansion, and with it the result, depends only on the map, the start, the goal and nothing
//! else. A search can be paused after any number of node pops ([`Pathfinder::advance`]): its
//! state is a pure function of the map, start, goal and the number of pops so far
//! ([`SearchProgress`]), which is what [`World::checksum`](crate::World::checksum) hashes.
//!
//! # Buffers
//! Per-tile arrays are allocated once per map and reused: a generation stamp marks which
//! entries belong to the current search, so starting a search costs nothing per tile.
//!
//! # Unreachable goals
//! Connected regions are labelled once per map (4-connectivity, which is the same as the
//! no-corner-cutting 8-connectivity). If the goal lies in another region than the start, the
//! search is redirected to the tile of the start's region nearest to the goal (Euclidean, ties
//! to the lower index), looked for within [`REDIRECT_RADIUS`] tiles of the goal. If there is
//! none that close, the search explores the whole start region and ends on the explored tile
//! with the smallest heuristic distance to the goal. Either way the path ends on the reachable
//! tile closest to the goal.
//!
//! A goal on an impassable tile (one a building was placed on after the order) is treated the
//! same way: it lies in no region, so the path ends on the nearest reachable tile.
//!
//! # Map changes
//! A [`Pathfinder`] caches tile weights and regions of the map it was built from. When
//! passability changes (a building is placed), [`Pathfinder::refresh`] recomputes them and
//! abandons the search in progress; the world then starts that search over, so the result
//! is again a pure function of the map, start, goal and pops.

mod flood;
mod regions;
mod search;
mod smooth;
#[cfg(test)]
mod test_support;

pub(crate) use flood::{Distances, flood};
pub use search::{Pathfinder, REDIRECT_MAX_COST, REDIRECT_RADIUS, SearchError, SearchProgress};
pub use smooth::{corners, smooth};

use crate::map::{Map, Terrain};

/// Cost factor of a straight step.
pub const STRAIGHT_COST: u32 = 70;
/// Cost factor of a diagonal step: `STRAIGHT_COST × √2`, rounded.
pub const DIAGONAL_COST: u32 = 99;
/// The lowest weight of a passable tile.
const MIN_WEIGHT: u32 = 2;

/// The eight neighbour offsets: straight ones first.
pub(crate) const NEIGHBOURS: [(i32, i32); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (-1, 1),
    (1, -1),
    (-1, -1),
];

/// The weight of `(x, y)` for path costs, or `0` if it is impassable (see the module docs).
#[must_use]
pub fn tile_weight(map: &Map, x: i32, y: i32) -> u32 {
    if !map.is_passable(x, y) {
        return 0;
    }
    let terrain = map.get(x, y).map_or(Terrain::Mountain, |tile| tile.terrain);
    let base = if terrain == Terrain::Dunes { 3 } else { 2 };
    base + u32::from(map.slope(x, y).unwrap_or(0))
}

/// The cost of a path given as consecutive neighbouring tiles (see the module docs), or
/// `None` if two consecutive tiles are not neighbours.
#[must_use]
pub fn path_cost(map: &Map, tiles: &[(i32, i32)]) -> Option<u32> {
    tiles
        .windows(2)
        .map(|pair| {
            let ((ax, ay), (bx, by)) = (pair[0], pair[1]);
            let base = match ((bx - ax).abs(), (by - ay).abs()) {
                (1, 0) | (0, 1) => STRAIGHT_COST,
                (1, 1) => DIAGONAL_COST,
                _ => return None,
            };
            Some(base * (tile_weight(map, ax, ay) + tile_weight(map, bx, by)))
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_cost_is_none_for_a_gap() {
        let map = Map::new(4, 1);
        assert_eq!(path_cost(&map, &[(0, 0), (2, 0)]), None);
        assert_eq!(path_cost(&map, &[(0, 0)]), Some(0));
    }
}
