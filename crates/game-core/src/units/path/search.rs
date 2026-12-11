//! The resumable A* search over the tile grid (see the module docs of [`path`](super)).

use alloc::collections::BinaryHeap;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::fmt;

use super::regions::label_regions;
use super::{DIAGONAL_COST, MIN_WEIGHT, NEIGHBOURS, STRAIGHT_COST, tile_weight};
use crate::map::Map;

/// How far from an unreachable goal (Chebyshev, in tiles) the search looks for the nearest
/// reachable tile before falling back to exploring the start's whole region.
pub const REDIRECT_RADIUS: i32 = 20;

/// The most tiles the redirect scan can look at: a search needs this much budget to start
/// when its goal is unreachable.
pub const REDIRECT_MAX_COST: u32 = (2 * REDIRECT_RADIUS.unsigned_abs() + 1).pow(2);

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Terrain;
    use crate::units::path::path_cost;
    use crate::units::path::test_support::{
        assert_valid, parse, plateau_with_ramp, reference_costs,
    };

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
}
