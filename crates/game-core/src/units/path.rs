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

use alloc::collections::BinaryHeap;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::fmt;

use crate::fx::FxVec;
use crate::map::{Map, Terrain};
use crate::world::blocked_stop;

/// Cost factor of a straight step.
pub const STRAIGHT_COST: u32 = 70;
/// Cost factor of a diagonal step: `STRAIGHT_COST × √2`, rounded.
pub const DIAGONAL_COST: u32 = 99;
/// The lowest weight of a passable tile.
const MIN_WEIGHT: u32 = 2;

/// How far from an unreachable goal (Chebyshev, in tiles) the search looks for the nearest
/// reachable tile before falling back to exploring the start's whole region.
pub const REDIRECT_RADIUS: i32 = 20;

/// The most tiles the redirect scan can look at: a search needs this much budget to start
/// when its goal is unreachable.
pub const REDIRECT_MAX_COST: u32 = (2 * REDIRECT_RADIUS.unsigned_abs() + 1).pow(2);

/// How many path corners ahead smoothing tries to see from each waypoint. Bounds its work.
const SMOOTH_WINDOW: usize = 24;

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

/// Why a search cannot start: its ends must be tiles the search can stand on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchError {
    /// The start tile is impassable or off the map.
    StartImpassable((i32, i32)),
    /// The goal tile is off the map.
    GoalOffMap((i32, i32)),
}

impl fmt::Display for SearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SearchError::StartImpassable((x, y)) => {
                write!(f, "path start ({x}, {y}) is not a passable tile")
            }
            SearchError::GoalOffMap((x, y)) => write!(f, "path goal ({x}, {y}) is off the map"),
        }
    }
}

impl core::error::Error for SearchError {}

/// What defines a paused search's state, for checksums and tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchProgress {
    /// Start tile index (`y * width + x`).
    pub start: u32,
    /// Goal tile index after any redirect.
    pub goal: u32,
    /// Node pops so far.
    pub nodes: u32,
}

/// An open-list entry. The heap pops the greatest, so the order is reversed where needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Open {
    f: u32,
    g: u32,
    tile: u32,
}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        // Lowest f first, then highest g, then lowest tile index.
        other
            .f
            .cmp(&self.f)
            .then(self.g.cmp(&other.g))
            .then(other.tile.cmp(&self.tile))
    }
}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Copy, Debug)]
struct Search {
    progress: SearchProgress,
    /// The expanded tile with the smallest heuristic, for unreachable goals.
    best: u32,
    best_h: u32,
}

/// A reusable, resumable A* searcher for one map (see the module docs).
#[derive(Clone, Debug)]
pub struct Pathfinder {
    width: i32,
    height: i32,
    /// [`tile_weight`] per tile, `0` for impassable.
    weights: Vec<u8>,
    /// Connected region per tile, `0` for impassable.
    regions: Vec<u32>,
    generation: u32,
    /// `== generation` when `g` and `parent` hold this search's values.
    seen: Vec<u32>,
    /// `== generation` once expanded.
    closed: Vec<u32>,
    g: Vec<u32>,
    parent: Vec<u32>,
    open: BinaryHeap<Open>,
    search: Option<Search>,
}

impl Pathfinder {
    /// A pathfinder for `map`: computes tile weights and regions.
    #[must_use]
    pub fn new(map: &Map) -> Pathfinder {
        let (width, height) = (map.width(), map.height());
        let len = map.terrain_layer().len();
        let mut weights = Vec::with_capacity(len);
        for y in 0..height {
            for x in 0..width {
                weights.push(u8::try_from(tile_weight(map, x, y)).unwrap_or(u8::MAX));
            }
        }
        let regions = label_regions(width, height, &weights);
        Pathfinder {
            width,
            height,
            weights,
            regions,
            generation: 0,
            seen: vec![0; len],
            closed: vec![0; len],
            g: vec![0; len],
            parent: vec![0; len],
            open: BinaryHeap::new(),
            search: None,
        }
    }

    /// Recomputes tile weights and regions from `map` (same size as the one this was built
    /// from), reusing the buffers, and abandons the search in progress: call it whenever
    /// passability changes.
    ///
    /// # Panics
    /// If `map` has another size.
    pub fn refresh(&mut self, map: &Map) {
        assert!(
            map.width() == self.width && map.height() == self.height,
            "Pathfinder::refresh with a map of another size"
        );
        let mut i = 0;
        for y in 0..self.height {
            for x in 0..self.width {
                self.weights[i] = u8::try_from(tile_weight(map, x, y)).unwrap_or(u8::MAX);
                i += 1;
            }
        }
        self.regions = label_regions(self.width, self.height, &self.weights);
        self.search = None;
    }

    /// The connected region of tile `(x, y)` (see the module docs), or `None` if it is
    /// impassable or off the map. Two tiles with the same region reach each other.
    #[must_use]
    pub fn region(&self, x: i32, y: i32) -> Option<u32> {
        self.index(x, y)
            .map(|i| self.regions[i as usize])
            .filter(|&r| r != 0)
    }

    /// The paused search, if one is in progress.
    #[must_use]
    pub fn progress(&self) -> Option<SearchProgress> {
        self.search.map(|search| search.progress)
    }

    /// Abandons the search in progress, if any.
    pub fn cancel(&mut self) {
        self.search = None;
    }

    /// Starts a search from `start`, a passable tile, to `goal`, a tile of the map (an
    /// impassable one counts as unreachable), replacing any search in progress. Charges
    /// `budget` for the redirect scan if the goal is unreachable; returns `Ok(false)` without
    /// starting if `budget` is below [`REDIRECT_MAX_COST`] then.
    ///
    /// # Errors
    /// [`SearchError`] if `start` is not a passable tile or `goal` is off the map; any search
    /// in progress is kept then.
    pub fn begin(
        &mut self,
        start: (i32, i32),
        goal: (i32, i32),
        budget: &mut u32,
    ) -> Result<bool, SearchError> {
        let s = self
            .passable(start.0, start.1)
            .ok_or(SearchError::StartImpassable(start))?;
        let mut goal_index = self
            .index(goal.0, goal.1)
            .ok_or(SearchError::GoalOffMap(goal))?;
        let region = self.regions[s as usize];
        if self.regions[goal_index as usize] != region {
            if *budget < REDIRECT_MAX_COST {
                return Ok(false);
            }
            let (nearest, cost) = self.nearest_in_region(goal, region);
            *budget -= cost;
            goal_index = nearest.unwrap_or(goal_index);
        }

        if self.generation == u32::MAX {
            self.seen.fill(0);
            self.closed.fill(0);
            self.generation = 0;
        }
        self.generation += 1;
        self.open.clear();
        let i = s as usize;
        self.seen[i] = self.generation;
        self.g[i] = 0;
        self.parent[i] = s;
        let h = self.heuristic(s, goal_index);
        self.open.push(Open {
            f: h,
            g: 0,
            tile: s,
        });
        self.search = Some(Search {
            progress: SearchProgress {
                start: s,
                goal: goal_index,
                nodes: 0,
            },
            best: s,
            best_h: h,
        });
        Ok(true)
    }

    /// Continues the search in progress, popping at most `budget` nodes (each pop takes one
    /// from `budget`). Returns the path as tiles from start to goal (both included) when the
    /// search finishes, or `None` if the budget ran out first or no search is in progress.
    pub fn advance(&mut self, budget: &mut u32) -> Option<Vec<(i32, i32)>> {
        let mut search = self.search?;
        let goal = search.progress.goal;
        let generation = self.generation;
        while *budget > 0 {
            let Some(node) = self.open.pop() else {
                // Goal unreachable: settle for the closest explored tile.
                return Some(self.finish(search.best));
            };
            *budget -= 1;
            search.progress.nodes += 1;
            let i = node.tile as usize;
            // With a consistent heuristic a tile's cheapest entry pops first; later ones are
            // stale.
            if self.closed[i] == generation {
                continue;
            }
            self.closed[i] = generation;
            if node.tile == goal {
                return Some(self.finish(goal));
            }
            let h = node.f - node.g;
            if h < search.best_h {
                search.best = node.tile;
                search.best_h = h;
            }
            self.expand(node.tile, node.g, goal);
        }
        self.search = Some(search);
        None
    }

    /// Runs a whole search without a budget: for tests and tools.
    ///
    /// # Errors
    /// [`SearchError`] if `start` is not a passable tile or `goal` is off the map.
    ///
    /// # Panics
    /// Never in practice: a budget of `u32::MAX` covers the redirect scan and a pop for every
    /// tile of a map (at most `Map::MAX_SIDE`² = 2^20), so the search always finishes.
    #[expect(
        clippy::expect_used,
        reason = "u32::MAX node pops outnumber any map's tiles, so the search finishes"
    )]
    pub fn find(
        &mut self,
        start: (i32, i32),
        goal: (i32, i32),
    ) -> Result<Vec<(i32, i32)>, SearchError> {
        let mut budget = u32::MAX;
        let started = self.begin(start, goal, &mut budget)?;
        debug_assert!(started, "u32::MAX covers the redirect scan");
        Ok(self
            .advance(&mut budget)
            .expect("an unlimited search finishes"))
    }

    fn expand(&mut self, tile: u32, g: u32, goal: u32) {
        let (x, y) = self.coords(tile);
        let weight = u32::from(self.weights[tile as usize]);
        for (dx, dy) in NEIGHBOURS {
            let Some(n) = self.passable(x + dx, y + dy) else {
                continue;
            };
            let base = if dx != 0 && dy != 0 {
                if self.passable(x + dx, y).is_none() || self.passable(x, y + dy).is_none() {
                    continue;
                }
                DIAGONAL_COST
            } else {
                STRAIGHT_COST
            };
            let ni = n as usize;
            if self.closed[ni] == self.generation {
                continue;
            }
            let ng = g + base * (weight + u32::from(self.weights[ni]));
            if self.seen[ni] == self.generation && self.g[ni] <= ng {
                continue;
            }
            self.seen[ni] = self.generation;
            self.g[ni] = ng;
            self.parent[ni] = tile;
            self.open.push(Open {
                f: ng + self.heuristic(n, goal),
                g: ng,
                tile: n,
            });
        }
    }

    /// Ends the search and walks the parents back from `end`.
    fn finish(&mut self, end: u32) -> Vec<(i32, i32)> {
        self.search = None;
        let mut tiles = vec![self.coords(end)];
        let mut tile = end;
        while self.parent[tile as usize] != tile {
            tile = self.parent[tile as usize];
            tiles.push(self.coords(tile));
        }
        tiles.reverse();
        tiles
    }

    /// The tile of `region` nearest to `goal` within [`REDIRECT_RADIUS`], and the number of
    /// tiles looked at.
    fn nearest_in_region(&self, (gx, gy): (i32, i32), region: u32) -> (Option<u32>, u32) {
        let mut best: Option<(i32, u32)> = None;
        let mut cost = 0;
        for r in 1..=REDIRECT_RADIUS {
            for y in (gy - r)..=(gy + r) {
                let edge = y == gy - r || y == gy + r;
                let step = if edge { 1 } else { 2 * r };
                let mut x = gx - r;
                while x <= gx + r {
                    cost += 1;
                    if let Some(i) = self.index(x, y)
                        && self.regions[i as usize] == region
                    {
                        let d = (x - gx).pow(2) + (y - gy).pow(2);
                        if best.is_none_or(|b| (d, i) < b) {
                            best = Some((d, i));
                        }
                    }
                    x += step;
                }
            }
            // Every tile of the next ring is at least r + 1 away.
            if best.is_some_and(|(d, _)| d < (r + 1).pow(2)) {
                break;
            }
        }
        (best.map(|(_, i)| i), cost)
    }

    /// Octile distance priced at the lowest weights.
    fn heuristic(&self, from: u32, to: u32) -> u32 {
        let (ax, ay) = self.coords(from);
        let (bx, by) = self.coords(to);
        let (dx, dy) = ((ax - bx).unsigned_abs(), (ay - by).unsigned_abs());
        let (lo, hi) = (dx.min(dy), dx.max(dy));
        (STRAIGHT_COST * (hi - lo) + DIAGONAL_COST * lo) * 2 * MIN_WEIGHT
    }

    fn index(&self, x: i32, y: i32) -> Option<u32> {
        (x >= 0 && y >= 0 && x < self.width && y < self.height)
            .then(|| (y * self.width + x).cast_unsigned())
    }

    fn passable(&self, x: i32, y: i32) -> Option<u32> {
        self.index(x, y).filter(|&i| self.weights[i as usize] != 0)
    }

    fn coords(&self, tile: u32) -> (i32, i32) {
        let tile = tile.cast_signed();
        (tile % self.width, tile / self.width)
    }
}

/// Labels the 4-connected regions of tiles with non-zero weight, from 1 in row-major order of
/// their first tile; impassable tiles get 0.
fn label_regions(width: i32, height: i32, weights: &[u8]) -> Vec<u32> {
    let mut regions = vec![0u32; weights.len()];
    let mut next = 0;
    let mut stack = Vec::new();
    let w = width.unsigned_abs() as usize;
    for start in 0..weights.len() {
        if weights[start] == 0 || regions[start] != 0 {
            continue;
        }
        next += 1;
        regions[start] = next;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            let mut visit = |n: usize| {
                if weights[n] != 0 && regions[n] == 0 {
                    regions[n] = next;
                    stack.push(n);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < w {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - w);
            }
            if y + 1 < height.unsigned_abs() as usize {
                visit(i + w);
            }
        }
    }
    regions
}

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

    /// Builds a map from rows of characters: `.` sand, `~` dunes, `r` rock, `#` mountain.
    fn parse(rows: &[&str]) -> Map {
        let height = i32::try_from(rows.len()).expect("small");
        let width = i32::try_from(rows[0].len()).expect("small");
        let mut map = Map::new(width, height);
        for (y, row) in (0..).zip(rows) {
            for (x, c) in (0..).zip(row.chars()) {
                let terrain = match c {
                    '.' => Terrain::Sand,
                    '~' => Terrain::Dunes,
                    'r' => Terrain::Rock,
                    '#' => Terrain::Mountain,
                    _ => panic!("bad map char {c:?}"),
                };
                map.set_terrain(x, y, terrain);
            }
        }
        map
    }

    /// Every step is to a passable neighbour without cutting a corner.
    fn assert_valid(map: &Map, tiles: &[(i32, i32)]) {
        for &(x, y) in tiles {
            assert!(map.is_passable(x, y), "({x}, {y}) in {tiles:?}");
        }
        for pair in tiles.windows(2) {
            let ((ax, ay), (bx, by)) = (pair[0], pair[1]);
            let (dx, dy) = (bx - ax, by - ay);
            assert!(
                dx.abs() <= 1 && dy.abs() <= 1 && (dx, dy) != (0, 0),
                "{tiles:?}"
            );
            if dx != 0 && dy != 0 {
                assert!(map.is_passable(ax + dx, ay) && map.is_passable(ax, ay + dy));
            }
        }
    }

    /// Reference cheapest costs from `start` to every tile, by Bellman-Ford relaxation.
    fn reference_costs(map: &Map, start: (i32, i32)) -> Vec<Option<u32>> {
        let (w, h) = (map.width(), map.height());
        let idx = |x: i32, y: i32| usize::try_from(y * w + x).expect("in bounds");
        let mut cost: Vec<Option<u32>> = vec![None; idx(w - 1, h - 1) + 1];
        cost[idx(start.0, start.1)] = Some(0);
        let mut changed = true;
        while changed {
            changed = false;
            for y in 0..h {
                for x in 0..w {
                    let Some(c) = cost[idx(x, y)] else { continue };
                    for (dx, dy) in NEIGHBOURS {
                        let (nx, ny) = (x + dx, y + dy);
                        if !map.is_passable(nx, ny)
                            || (dx != 0
                                && dy != 0
                                && !(map.is_passable(nx, y) && map.is_passable(x, ny)))
                        {
                            continue;
                        }
                        let nc = c + path_cost(map, &[(x, y), (nx, ny)]).unwrap();
                        if cost[idx(nx, ny)].is_none_or(|old| nc < old) {
                            cost[idx(nx, ny)] = Some(nc);
                            changed = true;
                        }
                    }
                }
            }
        }
        cost
    }

    #[test]
    fn open_ground_takes_the_octile_path() {
        let map = Map::new(10, 10);
        let mut finder = Pathfinder::new(&map);
        let path = finder.find((1, 1), (8, 4)).unwrap();
        assert_valid(&map, &path);
        assert_eq!(path.first(), Some(&(1, 1)));
        assert_eq!(path.last(), Some(&(8, 4)));
        // 3 diagonal and 4 straight steps on flat sand.
        assert_eq!(path.len(), 8);
        assert_eq!(path_cost(&map, &path), Some((3 * 99 + 4 * 70) * 4));
        assert_eq!(finder.find((5, 5), (5, 5)).unwrap(), [(5, 5)]);
    }

    #[test]
    fn paths_go_around_walls_without_cutting_corners() {
        let map = parse(&[
            "..........",
            "....#.....",
            "....#.....",
            "....#.....",
            "....#.....",
            "..........",
        ]);
        let mut finder = Pathfinder::new(&map);
        let path = finder.find((2, 2), (6, 2)).unwrap();
        assert_valid(&map, &path);
        let reference = reference_costs(&map, (2, 2));
        assert_eq!(path_cost(&map, &path), reference[2 * 10 + 6]);
        // Up and over the top of the wall at row 0.
        assert!(path.contains(&(4, 0)), "{path:?}");
    }

    #[test]
    fn diagonal_gaps_between_mountains_are_closed() {
        let map = parse(&["....", ".#..", "..#.", "...."]);
        let mut finder = Pathfinder::new(&map);
        let path = finder.find((2, 1), (1, 2)).unwrap();
        assert_valid(&map, &path);
        assert!(path.len() > 3, "{path:?}");
        assert_eq!(
            path_cost(&map, &path),
            reference_costs(&map, (2, 1))[2 * 4 + 1]
        );
    }

    #[test]
    fn dunes_are_avoided_when_a_detour_is_cheaper() {
        let map = parse(&[
            "..........",
            "...~~~~...",
            "...~~~~...",
            "...~~~~...",
            "..........",
        ]);
        let mut finder = Pathfinder::new(&map);
        let path = finder.find((0, 2), (9, 2)).unwrap();
        assert_valid(&map, &path);
        assert!(
            path.iter()
                .all(|&(x, y)| map.get(x, y).expect("on map").terrain != Terrain::Dunes),
            "{path:?}"
        );
        assert_eq!(
            path_cost(&map, &path),
            reference_costs(&map, (0, 2))[2 * 10 + 9]
        );
        // A wide belt is cheaper to cross than to walk around.
        let map = parse(&["..~~..", "..~~..", "..~~..", "..~~..", "..~~..", "..~~.."]);
        let path = Pathfinder::new(&map).find((0, 3), (5, 3)).unwrap();
        assert_eq!(path.len(), 6, "{path:?}");
    }

    #[test]
    fn paths_are_optimal_on_random_maps() {
        let mut rng = crate::Rng::new(77);
        for case in 0..40 {
            let mut map = Map::new(14, 11);
            for y in 0..11 {
                for x in 0..14 {
                    let terrain = match rng.range(0, 10) {
                        0..=2 => Terrain::Mountain,
                        3..=4 => Terrain::Dunes,
                        _ => Terrain::Sand,
                    };
                    map.set_terrain(x, y, terrain);
                }
            }
            map.set_terrain(0, 0, Terrain::Sand);
            let mut finder = Pathfinder::new(&map);
            let reference = reference_costs(&map, (0, 0));
            for y in 0..11 {
                for x in 0..14 {
                    if !map.is_passable(x, y) {
                        continue;
                    }
                    let path = finder.find((0, 0), (x, y)).unwrap();
                    assert_valid(&map, &path);
                    let i = usize::try_from(y * 14 + x).expect("small");
                    match reference[i] {
                        Some(cost) => {
                            assert_eq!(path.last(), Some(&(x, y)), "case {case}");
                            assert_eq!(
                                path_cost(&map, &path),
                                Some(cost),
                                "case {case} ({x}, {y})"
                            );
                        }
                        None => assert_ne!(path.last(), Some(&(x, y)), "case {case}"),
                    }
                }
            }
        }
    }

    /// A 12×7 map with a plateau (level 1) east of a cliff in column 5 and a ramp in rows
    /// 2..=4 climbing it eastward over columns 2..=5 (the world tests use the same map).
    fn plateau_with_ramp() -> Map {
        let mut map = Map::new(12, 7);
        let top = Map::STEPS_PER_LEVEL;
        for cy in 0..=7 {
            for cx in 6..=12 {
                map.set_corner_height(cx, cy, top);
            }
        }
        for cy in 2..=5 {
            for (cx, height) in (2..=5).zip(0..) {
                map.set_corner_height(cx, cy, height);
            }
        }
        map
    }

    #[test]
    fn path_cost_is_none_for_a_gap() {
        let map = Map::new(4, 1);
        assert_eq!(path_cost(&map, &[(0, 0), (2, 0)]), None);
        assert_eq!(path_cost(&map, &[(0, 0)]), Some(0));
    }

    #[test]
    fn a_search_needs_a_passable_start_and_a_goal_on_the_map() {
        let mut map = Map::new(4, 1);
        map.set_terrain(0, 0, Terrain::Mountain);
        let mut finder = Pathfinder::new(&map);
        let mut budget = u32::MAX;
        assert_eq!(
            finder.begin((0, 0), (3, 0), &mut budget),
            Err(SearchError::StartImpassable((0, 0)))
        );
        assert_eq!(
            finder.begin((1, 0), (4, 0), &mut budget),
            Err(SearchError::GoalOffMap((4, 0)))
        );
        assert_eq!(finder.progress(), None);
    }

    #[test]
    fn plateaus_are_climbed_by_their_ramps() {
        let map = plateau_with_ramp();
        let mut finder = Pathfinder::new(&map);
        for (from, to) in [((1, 0), (9, 0)), ((9, 6), (1, 6)), ((0, 6), (11, 0))] {
            let path = finder.find(from, to).unwrap();
            assert_valid(&map, &path);
            assert_eq!(path.last(), Some(&to));
            // Column 5 is a cliff except on the ramp.
            let crossing = path
                .iter()
                .find(|&&(x, _)| x == 5)
                .expect("crosses column 5");
            assert!((2..=4).contains(&crossing.1), "{path:?}");
            let reference = reference_costs(&map, from);
            let i = usize::try_from(to.1 * 12 + to.0).expect("small");
            assert_eq!(path_cost(&map, &path), reference[i]);
        }
        // Ramp tiles cost more than flat ones.
        assert_eq!(tile_weight(&map, 3, 3), 3);
        assert_eq!(tile_weight(&map, 8, 3), 2);
    }

    #[test]
    fn cliffs_without_ramps_cannot_be_crossed() {
        let mut map = plateau_with_ramp();
        // Remove the ramp: raise its corners to a cliff again.
        for cy in 2..=5 {
            for cx in 2..=5 {
                map.set_corner_height(cx, cy, 0);
            }
        }
        assert!((0..7).all(|y| !map.is_passable(5, y)));
        let mut finder = Pathfinder::new(&map);
        // Unreachable: ends at the reachable tile nearest the goal, at the foot of the cliff.
        let path = finder.find((1, 3), (8, 3)).unwrap();
        assert_valid(&map, &path);
        assert_eq!(path.last(), Some(&(4, 3)));
    }

    #[test]
    fn unreachable_goals_end_at_the_nearest_reachable_tile() {
        // A walled pocket on the right; the goal is inside.
        let map = parse(&[
            "..........",
            "......####",
            "......#...",
            "......#...",
            "......####",
            "..........",
        ]);
        let mut finder = Pathfinder::new(&map);
        let path = finder.find((0, 3), (8, 3)).unwrap();
        assert_valid(&map, &path);
        // Below the pocket (distance 2) rather than beside it (distance 3).
        assert_eq!(path.last(), Some(&(8, 5)));
        // Equally near (5, 3) and (7, 5): the lower tile index wins.
        let path = finder.find((0, 3), (7, 3)).unwrap();
        assert_eq!(path.last(), Some(&(5, 3)));

        // Too far from the start's region for the redirect scan: explores the region and ends
        // on the explored tile with the best heuristic.
        let mut map = Map::new(60, 3);
        for y in 0..3 {
            map.set_terrain(3, y, Terrain::Mountain);
        }
        let mut finder = Pathfinder::new(&map);
        let path = finder.find((1, 1), (59, 1)).unwrap();
        assert_eq!(path.last(), Some(&(2, 1)));
        let mut budget = u32::MAX;
        assert!(finder.begin((1, 1), (59, 1), &mut budget).unwrap());
        // Every ring tile up to the radius, all but the goal itself.
        assert_eq!(u32::MAX - budget, REDIRECT_MAX_COST - 1);
    }

    #[test]
    fn an_impassable_goal_ends_next_to_it() {
        let map = parse(&["......", "...#..", "......"]);
        let mut finder = Pathfinder::new(&map);
        let path = finder.find((0, 1), (3, 1)).unwrap();
        assert_valid(&map, &path);
        // Four tiles touch it; ties go to the lowest tile index.
        assert_eq!(path.last(), Some(&(3, 0)));
    }

    #[test]
    fn refresh_follows_blocked_tiles_and_drops_the_search() {
        let mut map = Map::new(10, 5);
        let mut finder = Pathfinder::new(&map);
        assert_eq!(finder.find((0, 2), (9, 2)).unwrap().len(), 10);
        let mut budget = 3;
        assert!(finder.begin((0, 2), (9, 2), &mut budget).unwrap());
        assert!(finder.advance(&mut budget).is_none());
        // A wall of blocked tiles with one gap at the top.
        for y in 1..5 {
            map.set_blocked(5, y, true);
        }
        finder.refresh(&map);
        assert_eq!(finder.progress(), None);
        let path = finder.find((0, 2), (9, 2)).unwrap();
        assert_valid(&map, &path);
        assert!(path.contains(&(5, 0)), "{path:?}");
        assert_eq!(
            path_cost(&map, &path),
            reference_costs(&map, (0, 2))[2 * 10 + 9]
        );
        // Closing the gap splits the map: the goal is unreachable.
        map.set_blocked(5, 0, true);
        finder.refresh(&map);
        assert_eq!(finder.find((0, 2), (9, 2)).unwrap().last(), Some(&(4, 2)));
        // A refreshed finder searches like a new one.
        assert_eq!(
            finder.find((0, 0), (4, 4)).unwrap(),
            Pathfinder::new(&map).find((0, 0), (4, 4)).unwrap()
        );
    }

    #[test]
    fn a_paused_search_resumes_to_the_same_path() {
        let map = parse(&[
            "....~~~...",
            ".##.~#~.#.",
            ".#..~#....",
            ".#.###.##.",
            "...#......",
        ]);
        let whole = Pathfinder::new(&map).find((0, 4), (9, 0)).unwrap();
        for slice in [1, 2, 3, 7] {
            let mut finder = Pathfinder::new(&map);
            let mut budget = slice;
            assert!(finder.begin((0, 4), (9, 0), &mut budget).unwrap());
            let mut rounds = 0;
            let path = loop {
                if let Some(path) = finder.advance(&mut budget) {
                    break path;
                }
                assert_eq!(budget, 0);
                assert!(finder.progress().is_some());
                budget = slice;
                rounds += 1;
            };
            assert_eq!(path, whole, "slice {slice}");
            assert!(rounds > 0);
            assert_eq!(finder.progress(), None);
        }
    }

    #[test]
    fn redirect_needs_its_budget_up_front() {
        let map = parse(&["..#..", "..#..", "..#.."]);
        let mut finder = Pathfinder::new(&map);
        let mut budget = REDIRECT_MAX_COST - 1;
        assert!(!finder.begin((0, 0), (4, 0), &mut budget).unwrap());
        assert_eq!(budget, REDIRECT_MAX_COST - 1);
        assert!(finder.begin((0, 0), (1, 0), &mut budget).unwrap());
    }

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

    #[test]
    fn regions_split_at_cliffs_and_mountains() {
        let map = parse(&["..#..", "..#..", "....."]);
        let finder = Pathfinder::new(&map);
        assert_eq!(finder.regions[0], finder.regions[4]);
        let map = parse(&["..#..", "..#..", "..#.."]);
        let finder = Pathfinder::new(&map);
        assert_ne!(finder.regions[0], finder.regions[4]);
        assert_eq!(finder.regions[2], 0);
    }
}
