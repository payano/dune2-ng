//! Drive costs over a map with the pathfinder's step costs ([`Drives`]): how far ore lies from
//! a base, for the generator and for siting bases.

use alloc::collections::BinaryHeap;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use crate::map::Map;
use crate::map::grid;
use crate::units::path::{DIAGONAL_COST, NEIGHBOURS, STRAIGHT_COST, tile_weight};

/// Dijkstra over the passable tiles of one map, with the pathfinder's step costs and its
/// no-corner-cutting rule ([`path`](crate::units::path)), and with buffers reused between runs
/// so a run that stays local costs only what it reaches. Costs are the same in both
/// directions, so a run from a base gives the drive from ore to it as well as from it to ore.
///
/// Holds the map's tile weights: where the map's passability or slopes change, the changed
/// tiles must be [refreshed](Drives::refresh) before the next run (ore may change freely).
/// Tiles are named by their row-major index (`y * width + x`).
#[derive(Clone, Debug)]
pub struct Drives {
    /// [`tile_weight`] per tile, row-major: 0 for impassable tiles.
    weight: Vec<u32>,
    /// Cost per tile, row-major; `u32::MAX` where the last run did not reach.
    cost: Vec<u32>,
    /// The tiles the last run gave a cost.
    reached: Vec<usize>,
}

impl Drives {
    /// Drives over `map` as it is now.
    #[must_use]
    pub fn new(map: &Map) -> Drives {
        let tiles = map.terrain_layer().len();
        Drives {
            weight: (0..tiles)
                .map(|i| {
                    let (x, y) = coords(map, i);
                    tile_weight(map, x, y)
                })
                .collect(),
            cost: vec![u32::MAX; tiles],
            reached: Vec::new(),
        }
    }

    /// Takes the weights of the `tiles` (row-major indices) from `map`, a map of the same size
    /// that differs from the last one there only: a building put up or taken down.
    ///
    /// # Panics
    /// If a tile is off the map.
    pub fn refresh(&mut self, map: &Map, tiles: impl IntoIterator<Item = usize>) {
        for i in tiles {
            let (x, y) = coords(map, i);
            self.weight[i] = tile_weight(map, x, y);
        }
    }

    /// Costs from the nearest of the passable `sources`, up to `limit`: dearer tiles stay
    /// unreached.
    pub fn run(&mut self, map: &Map, sources: impl IntoIterator<Item = usize>, limit: u32) {
        self.run_until(map, sources, limit, |_, _| false);
    }

    /// [`Drives::run`] that hands every tile to `settled` as its cost becomes final, cheapest
    /// first (ties in no set order), and stops as soon as `settled` returns `true`. Tiles not yet
    /// settled then may hold costs that are too high: only those handed over are final.
    pub fn run_until(
        &mut self,
        map: &Map,
        sources: impl IntoIterator<Item = usize>,
        limit: u32,
        mut settled: impl FnMut(u32, usize) -> bool,
    ) {
        for &i in &self.reached {
            self.cost[i] = u32::MAX;
        }
        self.reached.clear();
        let mut open = BinaryHeap::new();
        for i in sources {
            if self.weight[i] > 0 && self.cost[i] != 0 {
                self.cost[i] = 0;
                self.reached.push(i);
                open.push(Reverse((0, i)));
            }
        }
        let (width, height) = (map.width(), map.height());
        let passable = |x: i32, y: i32| {
            x >= 0 && y >= 0 && x < width && y < height && self.weight[index(map, x, y)] > 0
        };
        while let Some(Reverse((c, i))) = open.pop() {
            if c > self.cost[i] {
                continue;
            }
            if settled(c, i) {
                return;
            }
            let (x, y) = coords(map, i);
            for (dx, dy) in NEIGHBOURS {
                let (nx, ny) = (x + dx, y + dy);
                let diagonal = dx != 0 && dy != 0;
                if !passable(nx, ny) || (diagonal && !(passable(x + dx, y) && passable(x, y + dy)))
                {
                    continue;
                }
                let n = index(map, nx, ny);
                let base = if diagonal {
                    DIAGONAL_COST
                } else {
                    STRAIGHT_COST
                };
                let next = c + base * (self.weight[i] + self.weight[n]);
                if next < self.cost[n] && next <= limit {
                    if self.cost[n] == u32::MAX {
                        self.reached.push(n);
                    }
                    self.cost[n] = next;
                    open.push(Reverse((next, n)));
                }
            }
        }
    }

    /// The cheapest drive from the passable `sources` to a tile where `target` holds, and every
    /// such tile at that cost (in no set order); `None` if no target is in reach. Stops once
    /// the cost is known, so it reaches only as far as the nearest target.
    pub fn nearest(
        &mut self,
        map: &Map,
        sources: impl IntoIterator<Item = usize>,
        target: impl Fn(usize) -> bool,
    ) -> Option<(u32, Vec<usize>)> {
        let mut found: Option<(u32, Vec<usize>)> = None;
        self.run_until(map, sources, u32::MAX, |cost, i| {
            if found.as_ref().is_some_and(|(best, _)| cost > *best) {
                return true;
            }
            if target(i) {
                found.get_or_insert_with(|| (cost, Vec::new())).1.push(i);
            }
            false
        });
        found
    }

    /// Cost per tile after the last run, row-major; `u32::MAX` where it did not reach (and see
    /// [`Drives::run_until`] for a run stopped early).
    #[must_use]
    pub fn costs(&self) -> &[u32] {
        &self.cost
    }

    /// The tiles the last run gave a cost, in the order it reached them.
    #[must_use]
    pub fn reached(&self) -> &[usize] {
        &self.reached
    }
}

/// Row-major index of in-bounds tile `(x, y)` (the generator's passes share it).
#[expect(clippy::cast_sign_loss, reason = "callers pass in-bounds tiles")]
pub(super) fn index(map: &Map, x: i32, y: i32) -> usize {
    (y * map.width() + x) as usize
}

/// The tile at row-major index `i`.
pub(super) fn coords(map: &Map, i: usize) -> (i32, i32) {
    grid::tile_at(map.width(), i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Terrain;
    use crate::map::mapgen::ore::SAND_STEP;

    #[test]
    fn limited_runs_stop_at_the_limit_and_reuse_buffers() {
        let map = Map::new(40, 1);
        let mut drives = Drives::new(&map);
        drives.run(&map, [0], 5 * SAND_STEP);
        assert_eq!(drives.reached().len(), 6);
        assert_eq!(drives.costs()[5], 5 * SAND_STEP);
        assert_eq!(drives.costs()[6], u32::MAX);
        drives.run(&map, [39], 2 * SAND_STEP);
        assert_eq!(drives.costs()[0], u32::MAX);
        assert_eq!(drives.reached().len(), 3);
    }

    #[test]
    fn the_nearest_targets_are_found_with_their_cost() {
        let map = Map::new(20, 1);
        let mut drives = Drives::new(&map);
        let found = drives.nearest(&map, [4], |i| i == 1 || i == 7 || i == 8);
        let (cost, mut tiles) = found.expect("in reach");
        tiles.sort_unstable();
        assert_eq!((cost, tiles), (3 * SAND_STEP, vec![1, 7]));
        assert_eq!(
            drives.costs()[19],
            u32::MAX,
            "stops well before the far end"
        );
        assert_eq!(drives.nearest(&map, [4], |_| false), None);
    }

    #[test]
    fn a_refreshed_tile_takes_the_maps_new_weight() {
        let mut map = Map::new(3, 1);
        let mut drives = Drives::new(&map);
        map.set_terrain(1, 0, Terrain::Mountain);
        drives.refresh(&map, [1]);
        drives.run(&map, [0], u32::MAX);
        assert_eq!(drives.costs()[2], u32::MAX, "the mountain cuts the row");
        let mut settled = Vec::new();
        drives.run_until(&map, [2], u32::MAX, |_, i| {
            settled.push(i);
            true
        });
        assert_eq!(settled, [2], "stopped at the first tile");
    }
}
