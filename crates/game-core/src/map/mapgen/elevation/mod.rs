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
//! A ramp needs (see [`Site`](site::Site)) a flat walkable approach on top and flat walkable low
//! ground under its whole run and foot; the footprints of two ramps never overlap. Its side walls
//! may take walkable low tiles, so a ramp is only kept if the walkable tiles around every tile it
//! took still connect within a few tiles of the ramp (`site::still_connected`); otherwise its
//! corners are put back. Ramps therefore never cut a walkable region apart.
//!
//! Ramps join the walkable regions (4-connected passable tiles) into one, like a spanning
//! tree grown from the largest region: among all sites that join a reached region to an
//! unreached one, the generator places the one ranked first by a seeded hash, and repeats until
//! no site is left. A tree gives a large plateau a single way down, which can lie far from most
//! of it, so plateaus then get spare ramps, spread out by walking distance on top
//! (`ramps::add_spare_ramps`). Afterwards every walkable region but the largest is reported as
//! closed: regions no site fits, such as tiny plateaus or ground walled in by mountains and the
//! map edge.
//!
//! # Sunken plateaus
//! A plateau whose edges hold no site (they run diagonally, or the ground below is uneven) stays
//! closed. If it has room for a base (a 3×3 square of buildable tiles), it is sunk instead: its
//! tiles and its cliff ring go down to level 0, so it becomes low rock that meets the ground
//! around it on the level, and the ramps are placed again from scratch. Placing them again can
//! leave another plateau without a ramp, so this repeats until nothing more sinks; it ends,
//! because every round only lowers tiles.

mod ramps;
mod regions;
mod site;

use alloc::vec;
use alloc::vec::Vec;

use super::{Grid, mix64};
use crate::map::relief::{DOWNHILL, Ramp, Relief};
use crate::map::{Map, Terrain};
use ramps::place_ramps;
use regions::Regions;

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
    use super::ramps::{RAMP_SPACING, walk};
    use super::site::Site;
    use super::*;
    use crate::map::relief::RAMP_WIDTH;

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
