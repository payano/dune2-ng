//! Ramp sites: where a ramp fits, and building one without cutting a walkable region apart.

use alloc::vec;
use alloc::vec::Vec;

use super::regions::Regions;
use super::{DIRECTIONS, mix64, tile_index};
use crate::map::Map;
use crate::map::relief::{RAMP_LENGTH, RAMP_WIDTH, Ramp};

/// A place where a ramp fits, in a frame local to it: tile `(u, v)` lies `u` tiles downhill of
/// the ramp's top row and `v` lanes to the side of its first lane. In lanes `0..RAMP_WIDTH`:
///
/// - Row `u = -1` is flat walkable ground one level up: the approach.
/// - Row `u = 0` has passable terrain, on the cliff ring. Its corners follow from the rows
///   before and after it.
/// - Rows `u = 1..=RAMP_LENGTH` are flat walkable low ground: the ramp's run and its foot.
///
/// All of these lie on the map. The side walls, lanes `-1` and `RAMP_WIDTH`, may run off it.
pub(super) struct Site {
    pub(super) ramp: Ramp,
    /// Region of the approach.
    pub(super) upper: usize,
    /// Region of the low ground.
    pub(super) lower: usize,
    /// Row-major index of the top tile, for ranking.
    index: usize,
}

impl Site {
    /// The map tile at local `(u, v)` ([`Ramp::tile`]).
    pub(super) fn tile(ramp: &Ramp, u: i32, v: i32) -> (i32, i32) {
        ramp.tile(u, v)
    }

    /// This site's place in the generator's preference order: a seeded hash, distinct for
    /// distinct sites.
    #[expect(
        clippy::expect_used,
        reason = "sites are only made with a ramp direction from DIRECTIONS"
    )]
    pub(super) fn rank(&self, seed: u64) -> u64 {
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
    pub(super) fn footprint<'a>(&self, map: &'a Map) -> impl Iterator<Item = usize> + 'a {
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
    pub(super) fn try_build(&self, map: &mut Map) -> bool {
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
pub(super) fn all_sites<'a>(map: &'a Map, regions: &'a Regions) -> impl Iterator<Item = Site> + 'a {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Terrain;

    /// The tiles of the rectangle `x0..x1` × `y0..y1`.
    fn rect(x0: i32, x1: i32, y0: i32, y1: i32) -> Vec<(i32, i32)> {
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .collect()
    }

    #[test]
    fn losing_no_tile_keeps_everything_connected() {
        let map = Map::new(5, 5);
        assert!(still_connected(&map, &[], &rect(0, 5, 0, 5)));
    }

    #[test]
    fn a_lost_tile_with_a_detour_in_the_window_keeps_connected() {
        // The centre of open sand is lost: its neighbours still meet around it.
        let mut map = Map::new(5, 5);
        map.set_terrain(2, 2, Terrain::Mountain);
        assert!(still_connected(&map, &[(2, 2)], &rect(0, 5, 0, 5)));
        // A window of the lost tile's row and column alone holds no detour.
        let cross: Vec<(i32, i32)> = (0..5).flat_map(|i| [(i, 2), (2, i)]).collect();
        assert!(!still_connected(&map, &[(2, 2)], &cross));
    }

    #[test]
    fn a_lost_tile_that_cuts_a_corridor_disconnects() {
        // A one-tile corridor along row 1 between mountain rows: losing (2, 1) cuts it.
        let mut map = Map::new(5, 3);
        for x in 0..5 {
            map.set_terrain(x, 0, Terrain::Mountain);
            map.set_terrain(x, 2, Terrain::Mountain);
        }
        map.set_terrain(2, 1, Terrain::Mountain);
        assert!(!still_connected(&map, &[(2, 1)], &rect(0, 5, 0, 3)));
    }

    #[test]
    fn a_site_joins_a_plateau_edge_to_the_ground_below() {
        // A raised rock block: sites lie along its edges, joining its top to the sand.
        let mut map = Map::new(24, 24);
        let mut levels = vec![0; map.terrain_layer().len()];
        for y in 2..11 {
            for x in 2..11 {
                map.set_terrain(x, y, Terrain::Rock);
                levels[tile_index(24, x, y)] = 1;
            }
        }
        super::super::write_corners(&mut map, &levels);
        let regions = Regions::of(&map);
        let sites: Vec<Site> = all_sites(&map, &regions).collect();
        assert!(!sites.is_empty());
        for site in &sites {
            assert_ne!(site.upper, site.lower);
            assert_eq!(site.ramp.level, 1);
        }
    }
}
