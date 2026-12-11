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
