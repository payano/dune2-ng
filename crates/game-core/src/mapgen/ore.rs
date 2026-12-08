//! Ore placement, after the heights: every base area gets ore within a short drive.
//!
//! Ore takes the lowland tiles highest on the ore field, as many as the ore share asks for (see
//! the [module docs](super)). That alone can leave a plateau, or a rock outcrop, far from any
//! field. Once the heights and ramps are final, the generator therefore measures, for every
//! *base area* ([`base_areas`]), the cheapest drive from it to ore with the pathfinder's costs.
//! For each area further than [`MAX_ORE_DRIVE`] it raises the ore field around a lowland tile
//! a short drive from the area ([`bump_centre`]), then selects ore again: the same number of
//! tiles, now including a field near the area, with the fields elsewhere a little smaller.
//! That repeats until every area is close enough, for at most [`MAX_ROUNDS`] rounds.

use alloc::collections::BinaryHeap;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use super::{Grid, NOISE_MAX, cutoff, ore_amount, rank_key, score_of};
use crate::map::{Map, Terrain};
use crate::path::{DIAGONAL_COST, NEIGHBOURS, STRAIGHT_COST, tile_weight};

/// The cost of one straight step on flat sand: [`path`](crate::path) prices a step by both
/// tiles' weights, 2 each on sand.
pub const SAND_STEP: u32 = 4 * STRAIGHT_COST;

/// The longest drive from a base area to its nearest ore, in straight steps on flat sand. A
/// harvester at 1.5 tiles/s covers it in about 20 s.
pub const MAX_ORE_DRIVE: u32 = 30;

/// How far from a base area a new ore field is centred, in straight steps on flat sand: well
/// inside [`MAX_ORE_DRIVE`], and far enough out that the field does not crowd the base.
const BUMP_DRIVE: u32 = MAX_ORE_DRIVE / 3;

/// Radius of a new ore field, in tiles. Its core of about 3 tiles' radius outranks every
/// unraised tile, so it holds some 30 tiles.
const BUMP_RADIUS: i32 = 5;

/// The most times ore is selected.
const MAX_ROUNDS: usize = 6;

/// Places `count` ore tiles on the `lowland` tiles best on `field` (raised where base areas
/// were far from ore; see the module docs) and writes their amounts into `map`.
pub(super) fn place(
    map: &mut Map,
    grid: Grid,
    field: &[u32],
    lowland: &[bool],
    count: usize,
    salt: u32,
) {
    let mut field = field.to_vec();
    let areas = base_areas(map);
    let mut drives = Drives::new(map);
    for round in 1..=MAX_ROUNDS {
        let cut = cutoff(&field, |i| lowland[i], count, salt);
        for (i, (x, y)) in grid.coords().enumerate() {
            let ore = match cut {
                Some(cut) if lowland[i] && rank_key(field[i], i, salt) >= cut => {
                    ore_amount(field[i] - score_of(cut))
                }
                _ => 0,
            };
            map.set_ore(x, y, ore);
        }
        if cut.is_none() || round == MAX_ROUNDS {
            return;
        }
        let ore = (0..field.len()).filter(|&i| map.ore_layer()[i] > 0);
        drives.run(map, ore, MAX_ORE_DRIVE * SAND_STEP);
        let far: Vec<&Vec<usize>> = areas
            .iter()
            .filter(|area| area.iter().all(|&i| drives.cost[i] == u32::MAX))
            .collect();
        if far.is_empty() {
            return;
        }
        for area in far {
            if let Some(centre) = bump_centre(map, &mut drives, area) {
                bump(grid, &mut field, centre);
            }
        }
    }
}

/// The base areas of `map`: the 4-connected areas of buildable, passable tiles that hold a 3×3
/// square of their own tiles, each as its row-major tile indices in ascending order. Listed in
/// the order of their first tiles.
#[must_use]
pub fn base_areas(map: &Map) -> Vec<Vec<usize>> {
    let (width, height) = (map.width(), map.height());
    let buildable = |x: i32, y: i32| map.is_buildable(x, y) && map.is_passable(x, y);
    let mut area_of: Vec<Option<usize>> = vec![None; map.terrain_layer().len()];
    let mut areas: Vec<Vec<usize>> = Vec::new();
    for (x, y) in (0..height).flat_map(|y| (0..width).map(move |x| (x, y))) {
        let start = index(map, x, y);
        if area_of[start].is_some() || !buildable(x, y) {
            continue;
        }
        let area = areas.len();
        area_of[start] = Some(area);
        let mut tiles = vec![start];
        let mut next = 0;
        while let Some(&i) = tiles.get(next) {
            next += 1;
            let (x, y) = coords(map, i);
            for (nx, ny) in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
                if buildable(nx, ny) && area_of[index(map, nx, ny)].is_none() {
                    area_of[index(map, nx, ny)] = Some(area);
                    tiles.push(index(map, nx, ny));
                }
            }
        }
        tiles.sort_unstable();
        areas.push(tiles);
    }
    let holds_square = |area: usize, tiles: &[usize]| {
        tiles.iter().any(|&i| {
            let (x, y) = coords(map, i);
            (0..3).all(|dy| {
                (0..3).all(|dx| {
                    map.in_bounds(x + dx, y + dy)
                        && area_of[index(map, x + dx, y + dy)] == Some(area)
                })
            })
        })
    };
    areas
        .into_iter()
        .enumerate()
        .filter(|(area, tiles)| holds_square(*area, tiles))
        .map(|(_, tiles)| tiles)
        .collect()
}

/// For every tile, the cost of the cheapest drive to it from the nearest tile where `source`
/// holds, with the pathfinder's step costs and its no-corner-cutting rule
/// ([`path`](crate::path)); `u32::MAX` where no drive reaches. Costs are the same in both
/// directions, so this is also the drive from each tile to the nearest source.
#[must_use]
pub fn drive_costs(map: &Map, source: impl Fn(i32, i32) -> bool) -> Vec<u32> {
    let mut drives = Drives::new(map);
    let sources = (0..map.terrain_layer().len()).filter(|&i| {
        let (x, y) = coords(map, i);
        source(x, y)
    });
    drives.run(map, sources, u32::MAX);
    drives.cost
}

/// Dijkstra over the passable tiles of one map, with buffers reused between runs so a run
/// that stays local costs only what it reaches. Holds the map's tile weights, so the map's
/// passability and slopes must not change while it is in use (ore may).
struct Drives {
    /// [`tile_weight`] per tile, row-major: 0 for impassable tiles.
    weight: Vec<u32>,
    /// Cost per tile, row-major; `u32::MAX` where the last run did not reach.
    cost: Vec<u32>,
    /// The tiles the last run gave a cost.
    reached: Vec<usize>,
}

impl Drives {
    fn new(map: &Map) -> Drives {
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

    /// Costs from the nearest of the passable `sources`, up to `limit`: dearer tiles stay
    /// unreached. See [`drive_costs`].
    fn run(&mut self, map: &Map, sources: impl IntoIterator<Item = usize>, limit: u32) {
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
}

/// Where to centre a new ore field for `area`: the first flat lowland tile, in order of drive
/// cost from the area then row-major, that lies at least [`BUMP_DRIVE`] away; or, if all the
/// lowland in reach is nearer, the furthest of it within [`MAX_ORE_DRIVE`]. `None` if no lowland
/// is in reach.
fn bump_centre(map: &Map, drives: &mut Drives, area: &[usize]) -> Option<(i32, i32)> {
    drives.run(map, area.iter().copied(), MAX_ORE_DRIVE * SAND_STEP);
    let lowland = |i: usize| {
        let (x, y) = coords(map, i);
        map.slope(x, y) == Some(0)
            && map
                .get(x, y)
                .is_some_and(|t| matches!(t.terrain, Terrain::Sand | Terrain::Dunes))
    };
    let mut candidates: Vec<(u32, usize)> = drives
        .reached
        .iter()
        .filter(|&&i| lowland(i))
        .map(|&i| (drives.cost[i], i))
        .collect();
    candidates.sort_unstable();
    let pick = candidates
        .iter()
        .find(|&&(c, _)| c >= BUMP_DRIVE * SAND_STEP)
        .or(candidates.last())?;
    Some(coords(map, pick.1))
}

/// Raises `field` around `centre`: by [`NOISE_MAX`] there, falling off with the squared distance
/// to nothing at [`BUMP_RADIUS`] tiles.
fn bump(grid: Grid, field: &mut [u32], (cx, cy): (i32, i32)) {
    let r2 = BUMP_RADIUS * BUMP_RADIUS;
    let (width, height) = (grid.width.cast_signed(), grid.height.cast_signed());
    for y in (cy - BUMP_RADIUS).max(0)..=(cy + BUMP_RADIUS).min(height - 1) {
        for x in (cx - BUMP_RADIUS).max(0)..=(cx + BUMP_RADIUS).min(width - 1) {
            let d2 = (x - cx).pow(2) + (y - cy).pow(2);
            if d2 < r2 {
                let lift = NOISE_MAX * (r2 - d2).unsigned_abs() / r2.unsigned_abs();
                #[expect(clippy::cast_sign_loss, reason = "on the map")]
                let i = (y * width + x) as usize;
                field[i] = field[i].saturating_add(lift);
            }
        }
    }
}

/// Row-major index of in-bounds tile `(x, y)`.
#[expect(clippy::cast_sign_loss, reason = "callers pass in-bounds tiles")]
fn index(map: &Map, x: i32, y: i32) -> usize {
    (y * map.width() + x) as usize
}

/// The tile at row-major index `i`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    reason = "maps have at most 2^20 tiles"
)]
fn coords(map: &Map, i: usize) -> (i32, i32) {
    let i = i as i32;
    (i % map.width(), i / map.width())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sand(width: i32, height: i32) -> Map {
        Map::new(width, height)
    }

    #[test]
    fn drive_costs_follow_the_path_costs() {
        let mut map = sand(8, 3);
        map.set_terrain(3, 1, Terrain::Mountain);
        let costs = drive_costs(&map, |x, y| (x, y) == (0, 1));
        let at = |x: i32, y: i32| costs[index(&map, x, y)];
        assert_eq!(at(0, 1), 0);
        assert_eq!(at(1, 1), SAND_STEP);
        assert_eq!(at(0, 0), SAND_STEP);
        assert_eq!(at(1, 2), 4 * DIAGONAL_COST);
        // Around the mountain, never through it or across its corners: one diagonal step up,
        // three along and one down.
        assert_eq!(at(3, 1), u32::MAX);
        assert_eq!(at(4, 1), 4 * SAND_STEP + 4 * DIAGONAL_COST);
    }

    #[test]
    fn limited_runs_stop_at_the_limit_and_reuse_buffers() {
        let map = sand(40, 1);
        let mut drives = Drives::new(&map);
        drives.run(&map, [0], 5 * SAND_STEP);
        assert_eq!(drives.reached.len(), 6);
        assert_eq!(drives.cost[5], 5 * SAND_STEP);
        assert_eq!(drives.cost[6], u32::MAX);
        drives.run(&map, [39], 2 * SAND_STEP);
        assert_eq!(drives.cost[0], u32::MAX);
        assert_eq!(drives.reached.len(), 3);
    }

    #[test]
    fn base_areas_hold_a_three_by_three_square() {
        let mut map = sand(12, 6);
        // A 3×3 block of rock with a tail, and a 2×5 strip: only the block is a base area.
        for (x, y) in [
            (0, 0),
            (1, 0),
            (2, 0),
            (0, 1),
            (1, 1),
            (2, 1),
            (0, 2),
            (1, 2),
            (2, 2),
        ] {
            map.set_terrain(x, y, Terrain::Rock);
        }
        map.set_terrain(3, 2, Terrain::Rock);
        for y in 0..5 {
            map.set_terrain(8, y, Terrain::Rock);
            map.set_terrain(9, y, Terrain::Rock);
        }
        let areas = base_areas(&map);
        assert_eq!(areas.len(), 1);
        assert_eq!(areas[0].len(), 10);
        assert!(areas[0].is_sorted());
    }

    #[test]
    fn new_fields_centre_a_short_drive_out() {
        let mut map = sand(60, 5);
        for y in 0..5 {
            for x in 0..5 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        let area = base_areas(&map).remove(0);
        let mut drives = Drives::new(&map);
        let (x, _) = bump_centre(&map, &mut drives, &area).expect("sand in reach");
        // The first sand tile at least BUMP_DRIVE straight steps from the rock.
        assert_eq!(x, 4 + i32::try_from(BUMP_DRIVE).unwrap());
    }

    #[test]
    fn far_bases_get_ore_and_the_count_holds() {
        // Rock at the west end, the only good ore spot at the east end of a long strip.
        let (width, height) = (120, 5);
        let mut map = sand(width, height);
        for y in 0..height {
            for x in 0..5 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        let grid = Grid {
            width: width.unsigned_abs(),
            height: height.unsigned_abs(),
        };
        let field: Vec<u32> = grid
            .coords()
            .map(|(x, _)| NOISE_MAX * x.unsigned_abs() / width.unsigned_abs())
            .collect();
        let lowland: Vec<bool> = grid.coords().map(|(x, _)| x >= 5).collect();
        place(&mut map, grid, &field, &lowland, 40, 0);
        let ore: Vec<(i32, i32)> = grid
            .coords()
            .filter(|&(x, y)| map.get(x, y).is_some_and(|t| t.ore > 0))
            .collect();
        assert_eq!(ore.len(), 40);
        assert!(ore.iter().all(|&(x, _)| x >= 5));
        let to_ore = drive_costs(&map, |x, y| map.get(x, y).is_some_and(|t| t.ore > 0));
        let area = base_areas(&map).remove(0);
        let drive = area.iter().map(|&i| to_ore[i]).min().unwrap();
        assert!(drive <= MAX_ORE_DRIVE * SAND_STEP, "{drive}");
        // The rest stays at the far end, where the field is highest.
        assert!(ore.iter().any(|&(x, _)| x >= width - 10));
    }
}
