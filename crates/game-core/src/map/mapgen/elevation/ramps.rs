//! Placing ramps: a spanning tree of ramps that joins the walkable regions, then spare ramps
//! spread over large plateaus.

use alloc::collections::BinaryHeap;
use alloc::vec;
use alloc::vec::Vec;

use super::regions::Regions;
use super::site::{Site, all_sites};
use super::{DIRECTIONS, ElevationReport, tile_index};
use crate::map::Map;
use crate::map::relief::RAMP_WIDTH;

/// Places ramps until every walkable region is joined to the largest or has no site left.
pub(super) fn place_ramps(map: &mut Map, seed: u64) -> ElevationReport {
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
pub(super) const RAMP_SPACING: u32 = 32;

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
pub(super) fn walk(map: &Map, regions: &Regions, region: usize, starts: &[(i32, i32)]) -> Vec<u32> {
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

#[cfg(test)]
mod tests {
    use super::super::tests::{plateau, plateau_of};
    use super::*;
    use crate::map::Terrain;

    #[test]
    fn a_long_plateau_gets_ways_down_along_it() {
        // A plateau 90 tiles long. One ramp joins it; with only that one, its far end
        // lay up to 80 steps from the way down.
        let (mut map, _) = plateau_of((96, 20), (90, 9));
        let before = Regions::of(&map);
        let plateau = before.at(96, 10, 6).expect("the plateau's top is walkable");
        let report = place_ramps(&mut map, 3);
        assert_eq!(report.closed, []);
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

    #[test]
    fn a_flat_map_needs_no_ramp() {
        let mut map = Map::new(16, 16);
        let report = place_ramps(&mut map, 1);
        assert_eq!((report.ramps, report.closed), (vec![], vec![]));
    }

    #[test]
    fn a_plateau_too_narrow_for_a_ramp_is_reported_closed() {
        // A 4×4 block: its 2×2 top, from (3, 3), has no room for a ramp.
        let (mut map, _) = plateau(12, 4);
        let report = place_ramps(&mut map, 1);
        assert_eq!(report.ramps, []);
        assert_eq!(report.closed, [(3, 3)]);
    }

    #[test]
    fn ground_cut_off_by_mountains_is_reported_closed() {
        // A mountain wall at x 10 leaves a 10-wide west and a 5-wide east, both at level 0:
        // no ramp can join them.
        let mut map = Map::new(16, 8);
        for y in 0..8 {
            map.set_terrain(10, y, Terrain::Mountain);
        }
        let report = place_ramps(&mut map, 1);
        assert_eq!(report.ramps, []);
        assert_eq!(report.closed, [(11, 0)]);
    }

    #[test]
    fn walking_counts_steps_from_the_nearest_start_within_the_region() {
        // A 10×10 block of rock at (2, 2): the top (3..11, 3..11) is one region, the cliffs round
        // it impassable.
        let (map, _) = plateau(14, 10);
        let regions = Regions::of(&map);
        let top = regions.at(14, 5, 5).expect("the top is walkable");
        // The second start lies on the ground below, outside the region: it leads nowhere.
        let steps = walk(&map, &regions, top, &[(3, 3), (0, 0)]);
        let at = |x, y| steps[tile_index(14, x, y)];
        assert_eq!((at(3, 3), at(4, 3), at(4, 4), at(10, 10)), (0, 1, 2, 14));
        assert_eq!(at(0, 0), 0, "a passable start counts as reached");
        assert_eq!(at(1, 0), u32::MAX, "nothing spreads outside the region");
        assert_eq!(at(2, 2), u32::MAX, "nor onto the cliff");
    }
}
