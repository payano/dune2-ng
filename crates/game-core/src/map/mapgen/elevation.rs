//! The height layer of a generated map: plateaus, cliffs and ramps.
//!
//! # Levels
//! Every tile gets a level: highland tiles (rock and mountain) form plateaus at level 1 and
//! mountains rise one level higher; lowland tiles (sand and dunes) stay at level 0. Only solid
//! highland is raised: the highland mask is *opened* (eroded, then dilated, by one tile in all
//! eight directions), so specks and strips under three tiles wide stay low as flat rock
//! outcrops instead of becoming walls of cliff.
//!
//! # Corners and ramps
//! The corners follow from the levels and the ramps by the rule all maps share
//! ([`crate::map::relief`]): a corner takes the lowest level of the tiles touching it, and each ramp
//! writes its wedge over the cliff and the low ground in front of it. The pass reports its
//! final levels and ramps ([`ElevationReport::relief`]), which write its corners exactly.
//!
//! A ramp needs (see [`Site`]) a flat walkable approach on top and flat walkable low ground
//! under its whole run and foot; the footprints of two ramps never overlap. Its side walls may
//! take walkable low tiles, so a ramp is only kept if the walkable tiles around every tile it
//! took still connect within a few tiles of the ramp ([`still_connected`]); otherwise its
//! corners are put back. Ramps therefore never cut a walkable region apart.
//!
//! Ramps join the walkable regions (4-connected passable tiles) into one, like a spanning
//! tree grown from the largest region: among all sites that join a reached region to an
//! unreached one, the generator places the one ranked first by a seeded hash, and repeats until
//! no site is left. A tree gives a large plateau a single way down, which can lie far from most
//! of it, so plateaus then get spare ramps, spread out by walking distance on top
//! ([`add_spare_ramps`]). Afterwards every walkable region but the largest is reported as closed:
//! regions no site fits, such as tiny plateaus or ground walled in by mountains and the map
//! edge.
//!
//! # Sunken plateaus
//! A plateau whose edges hold no site (they run diagonally, or the ground below is uneven) stays
//! closed. If it has room for a base (a 3×3 square of buildable tiles), it is sunk instead: its
//! tiles and its cliff ring go down to level 0, so it becomes low rock that meets the ground
//! around it on the level, and the ramps are placed again from scratch. Placing them again can
//! leave another plateau without a ramp, so this repeats until nothing more sinks; it ends,
//! because every round only lowers tiles.

use alloc::collections::BinaryHeap;
use alloc::vec;
use alloc::vec::Vec;

use super::{Grid, mix64};
use crate::map::relief::{DOWNHILL, RAMP_LENGTH, RAMP_WIDTH, Ramp, Relief};
use crate::map::{Map, Terrain};

/// What the elevation pass did, besides writing the heights.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ElevationReport {
    /// Every ramp, in the order the generator placed them.
    pub ramps: Vec<Ramp>,
    /// The level of every tile, row-major. With [`ElevationReport::ramps`] it gives the map's
    /// corner heights by the shared rule ([`ElevationReport::relief`]).
    pub levels: Vec<u8>,
    /// One tile of each walkable region except the largest (on a tie, the one whose first tile
    /// comes first in row-major order): the region's first tile in row-major order, listed in
    /// that order. No ramp joins these regions to the largest, so ground units can't travel
    /// between them and it.
    pub closed: Vec<(i32, i32)>,
}

impl ElevationReport {
    /// The relief of the generated `map`: its levels and ramps, which write its corner
    /// heights exactly ([`Relief::write_corners`]).
    #[must_use]
    pub fn relief(&self, map: &Map) -> Relief {
        Relief::new(
            map.width(),
            map.height(),
            self.levels.clone(),
            self.ramps.clone(),
        )
    }
}

/// The four downhill directions, in the order sites are enumerated.
const DIRECTIONS: [(i32, i32); 4] = DOWNHILL;

/// Writes plateau, cliff and ramp heights into `map`, whose terrain is already final.
///
/// `highland` marks the rock and mountain tiles, row-major. `seed` orders the ramp sites.
pub(super) fn elevate(map: &mut Map, grid: Grid, highland: &[bool], seed: u64) -> ElevationReport {
    let raised = grid.open(highland);
    let mut levels: Vec<u8> = map
        .terrain_layer()
        .iter()
        .zip(&raised)
        .map(|(&terrain, &raised)| u8::from(raised) + u8::from(terrain == Terrain::Mountain))
        .collect();
    loop {
        write_corners(map, &levels);
        let mut report = place_ramps(map, seed);
        // Sinking only lowers tiles, so this ends; placing the ramps again can leave another
        // plateau without one, so it repeats until none is left.
        let sunk = sunken_plateaus(map, &levels);
        if sunk.is_empty() {
            report.levels = levels;
            return report;
        }
        for i in sunk {
            levels[i] = 0;
        }
    }
}

/// The tiles to bring down to level 0 so that no closed region keeps room for a base: every
/// closed walkable region holding a 3×3 square of buildable tiles, with the cliff tiles around
/// it (impassable raised tiles other than mountains, reached from the region through each
/// other). Such a plateau has no ramp because none fits its edges; sunk, it is low rock that
/// meets the ground around it on the level. Row-major indices; empty if there is none.
fn sunken_plateaus(map: &Map, levels: &[u8]) -> Vec<usize> {
    let regions = Regions::of(map);
    let main = regions.largest();
    let width = map.width();
    let buildable = |x: i32, y: i32| map.is_buildable(x, y) && map.is_passable(x, y);
    let mut sink = vec![false; levels.len()];
    let mut stack = Vec::new();
    for (x, y) in (0..map.height()).flat_map(|y| (0..width).map(move |x| (x, y))) {
        let Some(region) = regions.at(width, x, y) else {
            continue;
        };
        let square = (0..3).all(|dy| {
            (0..3).all(|dx| {
                buildable(x + dx, y + dy) && regions.at(width, x + dx, y + dy) == Some(region)
            })
        });
        if Some(region) == main || !square || levels[tile_index(width, x, y)] == 0 {
            continue;
        }
        let start = tile_index(width, x, y);
        if sink[start] {
            continue;
        }
        sink[start] = true;
        stack.push((x, y));
        while let Some((x, y)) = stack.pop() {
            for (dx, dy) in DIRECTIONS {
                let (nx, ny) = (x + dx, y + dy);
                let Some(tile) = map.get(nx, ny) else {
                    continue;
                };
                let n = tile_index(width, nx, ny);
                let joins = if map.is_passable(nx, ny) {
                    regions.at(width, nx, ny) == Some(region)
                } else {
                    // A cliff tile of this plateau: raised, but not a mountain.
                    levels[n] > 0 && tile.terrain != Terrain::Mountain
                };
                if joins && !sink[n] {
                    sink[n] = true;
                    stack.push((nx, ny));
                }
            }
        }
    }
    (0..levels.len()).filter(|&i| sink[i]).collect()
}

/// Sets every corner from `levels` alone, by the shared rule ([`Relief::write_corners`]).
fn write_corners(map: &mut Map, levels: &[u8]) {
    Relief::new(map.width(), map.height(), levels.to_vec(), Vec::new()).write_corners(map);
}

/// Places ramps until every walkable region is joined to the largest or has no site left.
fn place_ramps(map: &mut Map, seed: u64) -> ElevationReport {
    let regions = Regions::of(map);
    let mut report = ElevationReport::default();
    let Some(main) = regions.largest() else {
        return report;
    };

    // Every site, filed under both regions it would join.
    let sites: Vec<Site> = all_sites(map, &regions).collect();
    let mut by_region: Vec<Vec<usize>> = vec![Vec::new(); regions.count()];
    for (i, site) in sites.iter().enumerate() {
        by_region[site.upper].push(i);
        by_region[site.lower].push(i);
    }

    let mut reached = vec![false; regions.count()];
    let mut reserved = vec![false; map.terrain_layer().len()];
    // Max-heap of (rank, site). Ranks are distinct (mix64 is a bijection), so the order in
    // which equal entries pop never matters.
    let mut queue = BinaryHeap::new();
    let reach = |region: usize, reached: &mut Vec<bool>, queue: &mut BinaryHeap<(u64, usize)>| {
        reached[region] = true;
        queue.extend(by_region[region].iter().map(|&i| (sites[i].rank(seed), i)));
    };
    reach(main, &mut reached, &mut queue);
    while let Some((_, i)) = queue.pop() {
        let site = &sites[i];
        if reached[site.upper] && reached[site.lower] {
            continue;
        }
        let footprint: Vec<usize> = site.footprint(map).collect();
        if footprint.iter().any(|&t| reserved[t]) || !site.try_build(map) {
            continue;
        }
        for t in footprint {
            reserved[t] = true;
        }
        report.ramps.push(site.ramp);
        let new = if reached[site.upper] {
            site.lower
        } else {
            site.upper
        };
        reach(new, &mut reached, &mut queue);
    }
    add_spare_ramps(
        map,
        &regions,
        &sites,
        &reached,
        &mut reserved,
        seed,
        &mut report,
    );

    // Count again rather than trust the bookkeeping: a ramp's foot can also make a side tile
    // walkable and so join a region nobody reached, and a side wall can take the tile that
    // named a region.
    let joined = Regions::of(map);
    let main = joined.largest();
    report.closed = (0..joined.count())
        .filter(|&r| Some(r) != main)
        .map(|r| joined.first[r])
        .collect();
    report
}

/// How far, in steps across a plateau, a spare ramp's approach must lie from every way down
/// the plateau already has (see [`add_spare_ramps`]).
const RAMP_SPACING: u32 = 32;

/// Gives large plateaus more ways down than the one that joined them: for each plateau (a
/// region above level 0, in region order), the site farthest from its ramps by walking on it
/// is built, as long as that is at least [`RAMP_SPACING`] steps, and this repeats until no such
/// site is left (ties go to the site ranked first, as in [`place_ramps`]). Only sites between
/// regions already joined to the largest count.
///
/// One ramp per plateau leaves every way off a large plateau on one side of it; bases on its far
/// side then drive around the whole plateau, past whoever sits by the ramp, to reach the ground
/// below.
fn add_spare_ramps(
    map: &mut Map,
    regions: &Regions,
    sites: &[Site],
    reached: &[bool],
    reserved: &mut [bool],
    seed: u64,
    report: &mut ElevationReport,
) {
    let width = map.width();
    for region in 0..regions.count() {
        let (fx, fy) = regions.first[region];
        let raised = map
            .tile_corners(fx, fy)
            .is_some_and(|c| c.iter().all(|&h| h > 0));
        if !raised || !reached[region] {
            continue;
        }
        let mut candidates: Vec<&Site> = sites
            .iter()
            .filter(|s| s.upper == region && reached[s.lower])
            .collect();
        loop {
            // Ways onto the plateau: the approach rows of its ramps, both new and old.
            let starts: Vec<(i32, i32)> = report
                .ramps
                .iter()
                .flat_map(|ramp| (0..RAMP_WIDTH).map(move |v| Site::tile(ramp, -1, v)))
                .filter(|&(x, y)| map.in_bounds(x, y) && regions.at(width, x, y) == Some(region))
                .collect();
            let steps = walk(map, regions, region, &starts);
            let approach = |site: &Site| {
                let (x, y) = Site::tile(&site.ramp, -1, RAMP_WIDTH / 2);
                steps[tile_index(width, x, y)]
            };
            candidates.retain(|site| {
                approach(site) >= RAMP_SPACING && !site.footprint(map).any(|t| reserved[t])
            });
            let Some(best) = candidates
                .iter()
                .enumerate()
                .max_by_key(|(_, site)| (approach(site), site.rank(seed)))
                .map(|(i, _)| i)
            else {
                break;
            };
            let site = candidates.swap_remove(best);
            let footprint: Vec<usize> = site.footprint(map).collect();
            if site.try_build(map) {
                for t in footprint {
                    reserved[t] = true;
                }
                report.ramps.push(site.ramp);
            }
        }
    }
}

/// Steps on foot (4-connected, through passable tiles of `region`) from the nearest of
/// `starts` to every tile; `u32::MAX` where none leads.
fn walk(map: &Map, regions: &Regions, region: usize, starts: &[(i32, i32)]) -> Vec<u32> {
    let width = map.width();
    let mut steps = vec![u32::MAX; map.terrain_layer().len()];
    let mut queue = alloc::collections::VecDeque::new();
    for &(x, y) in starts {
        if map.is_passable(x, y) && steps[tile_index(width, x, y)] == u32::MAX {
            steps[tile_index(width, x, y)] = 0;
            queue.push_back((x, y));
        }
    }
    while let Some((x, y)) = queue.pop_front() {
        let next = steps[tile_index(width, x, y)] + 1;
        for (dx, dy) in DIRECTIONS {
            let (nx, ny) = (x + dx, y + dy);
            if map.is_passable(nx, ny)
                && regions.at(width, nx, ny) == Some(region)
                && steps[tile_index(width, nx, ny)] == u32::MAX
            {
                steps[tile_index(width, nx, ny)] = next;
                queue.push_back((nx, ny));
            }
        }
    }
    steps
}

/// The walkable regions of a map: 4-connected components of passable tiles. Moving diagonally
/// needs both tiles beside the step to be passable, so these are exactly the areas a ground
/// unit can roam.
struct Regions {
    /// Region of each tile, row-major; `None` for impassable tiles.
    of_tile: Vec<Option<usize>>,
    /// The first tile of each region in row-major order; regions are numbered in that order.
    first: Vec<(i32, i32)>,
    /// Tiles per region.
    size: Vec<usize>,
}

impl Regions {
    fn of(map: &Map) -> Regions {
        let (width, height) = (map.width(), map.height());
        let mut regions = Regions {
            of_tile: vec![None; map.terrain_layer().len()],
            first: Vec::new(),
            size: Vec::new(),
        };
        let mut stack = Vec::new();
        for y in 0..height {
            for x in 0..width {
                if regions.of_tile[tile_index(width, x, y)].is_some() || !map.is_passable(x, y) {
                    continue;
                }
                let region = regions.first.len();
                regions.first.push((x, y));
                regions.size.push(0);
                regions.of_tile[tile_index(width, x, y)] = Some(region);
                stack.push((x, y));
                while let Some((x, y)) = stack.pop() {
                    regions.size[region] += 1;
                    for (dx, dy) in DIRECTIONS {
                        let (nx, ny) = (x + dx, y + dy);
                        if map.is_passable(nx, ny) {
                            let slot = &mut regions.of_tile[tile_index(width, nx, ny)];
                            if slot.is_none() {
                                *slot = Some(region);
                                stack.push((nx, ny));
                            }
                        }
                    }
                }
            }
        }
        regions
    }

    fn count(&self) -> usize {
        self.first.len()
    }

    /// The region with the most tiles; the lowest-numbered one on a tie.
    fn largest(&self) -> Option<usize> {
        // `max_by_key` returns the last maximum, so compare reversed indices to keep the first.
        (0..self.count()).max_by_key(|&r| (self.size[r], core::cmp::Reverse(r)))
    }

    fn at(&self, width: i32, x: i32, y: i32) -> Option<usize> {
        self.of_tile[tile_index(width, x, y)]
    }
}

/// A place where a ramp fits, in a frame local to it: tile `(u, v)` lies `u` tiles downhill of
/// the ramp's top row and `v` lanes to the side of its first lane. In lanes `0..RAMP_WIDTH`:
///
/// - Row `u = -1` is flat walkable ground one level up: the approach.
/// - Row `u = 0` has passable terrain, on the cliff ring. Its corners follow from the rows
///   before and after it.
/// - Rows `u = 1..=RAMP_LENGTH` are flat walkable low ground: the ramp's run and its foot.
///
/// All of these lie on the map. The side walls, lanes `-1` and `RAMP_WIDTH`, may run off it.
struct Site {
    ramp: Ramp,
    /// Region of the approach.
    upper: usize,
    /// Region of the low ground.
    lower: usize,
    /// Row-major index of the top tile, for ranking.
    index: usize,
}

impl Site {
    /// The map tile at local `(u, v)` ([`Ramp::tile`]).
    fn tile(ramp: &Ramp, u: i32, v: i32) -> (i32, i32) {
        ramp.tile(u, v)
    }

    /// This site's place in the generator's preference order: a seeded hash, distinct for
    /// distinct sites.
    #[expect(
        clippy::expect_used,
        reason = "sites are only made with a ramp direction from DIRECTIONS"
    )]
    fn rank(&self, seed: u64) -> u64 {
        let dir = DIRECTIONS
            .iter()
            .position(|&d| d == self.ramp.down)
            .expect("ramps run in one of the four directions");
        mix64(seed ^ (self.index as u64 * 4 + dir as u64))
    }

    /// The on-map tiles in local rows `us` and lanes `vs`.
    fn tiles<'a>(
        &self,
        map: &'a Map,
        us: core::ops::RangeInclusive<i32>,
        vs: core::ops::RangeInclusive<i32>,
    ) -> impl Iterator<Item = (i32, i32)> + 'a {
        let ramp = self.ramp;
        us.flat_map(move |u| vs.clone().map(move |v| Site::tile(&ramp, u, v)))
            .filter(|&(x, y)| map.in_bounds(x, y))
    }

    /// Row-major indices of the footprint: rows `-1..=RAMP_LENGTH` by lanes `-1..=RAMP_WIDTH`,
    /// where they lie on the map. Every tile the ramp changes is inside it.
    fn footprint<'a>(&self, map: &'a Map) -> impl Iterator<Item = usize> + 'a {
        let width = map.width();
        self.tiles(map, -1..=RAMP_LENGTH, -1..=RAMP_WIDTH)
            .map(move |(x, y)| tile_index(width, x, y))
    }

    /// The corners of the ramp and their heights ([`Ramp::wedge`]).
    fn corners(&self) -> impl Iterator<Item = ((i32, i32), u8)> {
        self.ramp.wedge()
    }

    /// Writes the ramp's corners if that keeps every walkable region in one piece; otherwise
    /// leaves the map as it was. Returns whether the ramp was built.
    #[expect(
        clippy::expect_used,
        reason = "sites are only made where the whole ramp and its lanes lie on the map"
    )]
    fn try_build(&self, map: &mut Map) -> bool {
        // Rows 0..RAMP_LENGTH, lanes -1..=RAMP_WIDTH hold every tile touching a changed corner.
        let changed: Vec<(i32, i32)> = self
            .tiles(map, 0..=RAMP_LENGTH - 1, -1..=RAMP_WIDTH)
            .collect();
        let walkable_before: Vec<bool> = changed
            .iter()
            .map(|&(x, y)| map.is_passable(x, y))
            .collect();
        let old: Vec<((i32, i32), u8)> = self
            .corners()
            .map(|((cx, cy), _)| {
                (
                    (cx, cy),
                    map.corner_height(cx, cy).expect("lanes are on the map"),
                )
            })
            .collect();
        for ((cx, cy), height) in self.corners() {
            map.set_corner_height(cx, cy, height);
        }
        let lost: Vec<(i32, i32)> = changed
            .iter()
            .zip(walkable_before)
            .filter(|&(&(x, y), before)| before && !map.is_passable(x, y))
            .map(|(&tile, _)| tile)
            .collect();
        let window: Vec<(i32, i32)> = self
            .tiles(
                map,
                -1 - CHECK_MARGIN..=RAMP_LENGTH + CHECK_MARGIN,
                -1 - CHECK_MARGIN..=RAMP_WIDTH + CHECK_MARGIN,
            )
            .collect();
        if still_connected(map, &lost, &window) {
            return true;
        }
        for ((cx, cy), height) in old {
            map.set_corner_height(cx, cy, height);
        }
        false
    }
}

/// How many tiles around a ramp's changed tiles [`still_connected`] may use for detours.
const CHECK_MARGIN: i32 = 2;

/// Whether the walkable 4-neighbours of the `lost` tiles (walkable before a change, not after)
/// are all connected through walkable tiles of `window`.
///
/// If they are, the change splits no region: any path that crossed a lost tile can detour
/// between the walkable tiles on either side of it. The check is local and conservative: it
/// may reject a change whose detour leaves the window, never accept one that splits a region.
fn still_connected(map: &Map, lost: &[(i32, i32)], window: &[(i32, i32)]) -> bool {
    let neighbours = |(x, y): (i32, i32)| [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)];
    let mut frontier: Vec<(i32, i32)> = lost
        .iter()
        .flat_map(|&tile| neighbours(tile))
        .filter(|&(x, y)| map.is_passable(x, y))
        .collect();
    frontier.sort_unstable();
    frontier.dedup();
    let Some(&start) = frontier.first() else {
        return true;
    };
    // The window holds a few dozen tiles: plain vectors beat anything cleverer.
    let mut seen = vec![start];
    let mut next = 0;
    while let Some(&tile) = seen.get(next) {
        next += 1;
        for n in neighbours(tile) {
            if map.is_passable(n.0, n.1) && window.contains(&n) && !seen.contains(&n) {
                seen.push(n);
            }
        }
    }
    frontier.iter().all(|tile| seen.contains(tile))
}

/// Every place a ramp fits on `map`, joining two different regions.
fn all_sites<'a>(map: &'a Map, regions: &'a Regions) -> impl Iterator<Item = Site> + 'a {
    let (width, height) = (map.width(), map.height());
    (0..height)
        .flat_map(move |y| (0..width).map(move |x| (x, y)))
        .flat_map(|top| DIRECTIONS.map(|down| (top, down)))
        .filter_map(move |(top, down)| site_at(map, regions, top, down))
}

/// The site with its top lane's top tile at `top` running `down`, if a ramp fits there.
fn site_at(map: &Map, regions: &Regions, top: (i32, i32), down: (i32, i32)) -> Option<Site> {
    // The approach decides the level: its first tile must be flat, one level or more up.
    let probe = Ramp {
        top,
        down,
        level: 0,
    };
    let (ax, ay) = Site::tile(&probe, -1, 0);
    let upper_height = map.corner_height(ax, ay)?;
    let level = upper_height / Map::STEPS_PER_LEVEL;
    if level == 0 || upper_height % Map::STEPS_PER_LEVEL != 0 {
        return None;
    }
    let ramp = Ramp { level, ..probe };
    let lower_height = upper_height - Map::STEPS_PER_LEVEL;

    let flat_walkable = |u, v, height| {
        let (x, y) = Site::tile(&ramp, u, v);
        map.is_passable(x, y) && map.tile_corners(x, y) == Some([height; 4])
    };
    let passable_terrain = |u, v| {
        let (x, y) = Site::tile(&ramp, u, v);
        map.get(x, y).is_some_and(|t| t.terrain.is_passable())
    };
    let fits = (0..RAMP_WIDTH).all(|v| {
        flat_walkable(-1, v, upper_height)
            && passable_terrain(0, v)
            && (1..=RAMP_LENGTH).all(|u| flat_walkable(u, v, lower_height))
    });
    if !fits {
        return None;
    }

    let region = |u, v| {
        let (x, y) = Site::tile(&ramp, u, v);
        regions.at(map.width(), x, y)
    };
    let upper = region(-1, 0)?;
    let lower = region(1, 0)?;
    (upper != lower).then(|| Site {
        ramp,
        upper,
        lower,
        index: tile_index(map.width(), top.0, top.1),
    })
}

/// Row-major index of in-bounds tile `(x, y)` on a map `width` tiles wide.
#[expect(
    clippy::cast_sign_loss,
    reason = "callers pass in-bounds tiles, so the index is non-negative"
)]
fn tile_index(width: i32, x: i32, y: i32) -> usize {
    (y * width + x) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sand map `side` tiles square with a raised rock block of `block` tiles at (2, 2).
    fn plateau(side: i32, block: i32) -> (Map, Vec<u8>) {
        plateau_of((side, side), (block, block))
    }

    /// A sand map of `size` tiles with a raised rock block of `block` tiles at (2, 2).
    fn plateau_of((width, height): (i32, i32), (bw, bh): (i32, i32)) -> (Map, Vec<u8>) {
        let mut map = Map::new(width, height);
        let mut levels = vec![0; map.terrain_layer().len()];
        for y in 2..2 + bh {
            for x in 2..2 + bw {
                map.set_terrain(x, y, Terrain::Rock);
                levels[tile_index(width, x, y)] = 1;
            }
        }
        write_corners(&mut map, &levels);
        (map, levels)
    }

    #[test]
    fn a_plateau_without_a_ramp_sinks_with_its_cliffs() {
        // A 5×5 block: a 3×3 top, closed for want of a ramp, inside a ring of cliff tiles.
        let (mut map, mut levels) = plateau(12, 5);
        assert!(!map.is_passable(2, 2) && map.is_buildable(4, 4) && map.is_passable(4, 4));
        let sunk = sunken_plateaus(&map, &levels);
        assert_eq!(sunk.len(), 25);
        for i in sunk {
            levels[i] = 0;
        }
        write_corners(&mut map, &levels);
        assert_eq!(Regions::of(&map).count(), 1);
        assert!(map.is_buildable(2, 2) && map.is_passable(2, 2));
    }

    #[test]
    fn plateaus_too_small_for_a_base_stay_up() {
        // A 4×4 block has only a 2×2 top.
        let (map, levels) = plateau(12, 4);
        assert_eq!(Regions::of(&map).count(), 2);
        assert!(sunken_plateaus(&map, &levels).is_empty());
    }

    #[test]
    fn plateaus_with_a_ramp_stay_up() {
        // Wide enough for a ramp site on every side: it gets joined, so nothing sinks.
        let (mut map, levels) = plateau(24, 9);
        let report = place_ramps(&mut map, 1);
        assert_eq!(report.ramps.len(), 1);
        assert!(report.closed.is_empty());
        assert!(sunken_plateaus(&map, &levels).is_empty());
    }

    #[test]
    fn a_long_plateau_gets_ways_down_along_it() {
        // M3-18: a plateau 90 tiles long. One ramp joins it; with only that one, its far end
        // lay up to 80 steps from the way down.
        let (mut map, _) = plateau_of((96, 20), (90, 9));
        let before = Regions::of(&map);
        let plateau = before.at(96, 10, 6).expect("the plateau's top is walkable");
        let report = place_ramps(&mut map, 3);
        assert!(report.closed.is_empty());
        assert!(report.ramps.len() >= 3, "{:?}", report.ramps);
        // Every tile of the top lies near a ramp, by walking on the plateau.
        let starts: Vec<(i32, i32)> = (report.ramps.iter())
            .flat_map(|ramp| (0..RAMP_WIDTH).map(move |v| Site::tile(ramp, -1, v)))
            .collect();
        let steps = walk(&map, &before, plateau, &starts);
        let farthest = (0..steps.len())
            .filter(|&i| before.of_tile[i] == Some(plateau) && steps[i] != u32::MAX)
            .map(|i| steps[i])
            .max();
        assert!(
            farthest.is_some_and(|f| f < RAMP_SPACING + 4),
            "{farthest:?} {:?}",
            report.ramps
        );
        // No two ramps crowd each other.
        for (i, a) in report.ramps.iter().enumerate() {
            for b in &report.ramps[i + 1..] {
                let apart = (a.top.0 - b.top.0).abs() + (a.top.1 - b.top.1).abs();
                assert!(apart >= 16, "{a:?} {b:?}");
            }
        }
    }
}
