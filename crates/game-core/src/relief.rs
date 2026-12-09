//! A map's relief: a plateau level per tile and the ramps between levels, and the one rule
//! that turns them into the [`Map`]'s corner heights (M4-08).
//!
//! The generator, the map file loader and the map editor all describe relief this way and
//! derive the corners with [`Relief::write_corners`], so a map can never hold heights that
//! disagree with its levels. The world only sees the corners.
//!
//! # Corners
//! A corner takes the lowest level among the tiles that touch it, times
//! [`Map::STEPS_PER_LEVEL`]. A raised region therefore keeps its full extent, and its outermost
//! ring of tiles slopes steeply down to its lower neighbours: that ring is the cliff. Lowland
//! next to a plateau stays flat, and so does rock around a mountain.
//!
//! # Ramps
//! A ramp is a straight wedge [`RAMP_WIDTH`] lanes wide that starts on a plateau's cliff ring
//! and runs [`RAMP_LENGTH`] tiles downhill, falling one step per tile, so every ramp tile is
//! walkable. Its corners are written over the cliff and the low ground in front of it; the
//! tiles beside it become its steep side walls. A ramp climbs exactly one level: its approach
//! (the row above its top, see [`Ramp::tile`]) lies at its level `L ≥ 1`, its run and foot at
//! `L − 1` ([`Relief::check_ramp`]), and no two ramps' footprints overlap ([`Relief::check`]).
//! Footprints apart, ramps never write the same corner, so their order does not matter.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec;
use alloc::vec::Vec;

use crate::map::Map;

/// Lanes side by side on a ramp, in tiles.
pub const RAMP_WIDTH: i32 = 3;

/// Tiles from a ramp's top (on the cliff) to its foot, each one step lower than the last.
pub const RAMP_LENGTH: i32 = Map::STEPS_PER_LEVEL as i32;

/// The highest plateau level a tile can have: 8 levels of 4 steps fit a map file's corner
/// digits (at most 35).
pub const MAX_LEVEL: u8 = 8;

/// The four downhill directions, east, south, west and north, in the order the generator
/// enumerates ramp sites.
pub const DOWNHILL: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

/// A ramp from one plateau level down to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Ramp {
    /// The top tile of the ramp's first lane: on the plateau's cliff ring.
    pub top: (i32, i32),
    /// The downhill direction, one of [`DOWNHILL`]. The other lanes lie to its left in map
    /// coordinates, at `top + k * (-down.1, down.0)` for `k` in `1..RAMP_WIDTH`.
    pub down: (i32, i32),
    /// The level of the plateau the ramp climbs to. Its foot is one level lower.
    pub level: u8,
}

impl Ramp {
    /// The map tile at local `(u, v)`: `u` tiles downhill of the top row and `v` lanes to the
    /// side of the first lane. Row `u = -1` is the approach on the plateau, rows `0` to
    /// `RAMP_LENGTH - 1` slope, row `RAMP_LENGTH` is the flat foot; lanes `0..RAMP_WIDTH` carry
    /// the ramp, lanes `-1` and `RAMP_WIDTH` are its side walls.
    #[must_use]
    pub const fn tile(&self, u: i32, v: i32) -> (i32, i32) {
        let ((x, y), (dx, dy)) = (self.top, self.down);
        (x + u * dx - v * dy, y + u * dy + v * dx)
    }

    /// The tiles of local rows `-1..=RAMP_LENGTH` in lanes `vs`, row by row (some may lie
    /// off the map).
    fn rows(&self, vs: core::ops::RangeInclusive<i32>) -> impl Iterator<Item = (i32, i32)> {
        let ramp = *self;
        (-1..=RAMP_LENGTH).flat_map(move |u| vs.clone().map(move |v| ramp.tile(u, v)))
    }

    /// The tiles the ramp needs: its approach, run and foot in lanes `0..RAMP_WIDTH`.
    pub fn lanes(&self) -> impl Iterator<Item = (i32, i32)> {
        self.rows(0..=RAMP_WIDTH - 1)
    }

    /// The footprint: [`Ramp::lanes`] and the side walls. Every tile the ramp changes is
    /// inside it; two ramps' footprints may not overlap.
    pub fn footprint(&self) -> impl Iterator<Item = (i32, i32)> {
        self.rows(-1..=RAMP_WIDTH)
    }

    /// The corners of the ramp and their heights: those on the uphill edge of row `u` sit `u`
    /// steps below the plateau, for `u` in `0..=RAMP_LENGTH`, across lanes `0..RAMP_WIDTH`.
    /// Every one is touched only by tiles of the footprint.
    pub fn wedge(&self) -> impl Iterator<Item = ((i32, i32), u8)> {
        let ramp = *self;
        let (dx, dy) = ramp.down;
        let top = ramp.level * Map::STEPS_PER_LEVEL;
        // Row u drops u steps; a ramp is RAMP_LENGTH = STEPS_PER_LEVEL rows long.
        (0..=Map::STEPS_PER_LEVEL).flat_map(move |drop| {
            (0..=RAMP_WIDTH).map(move |v| {
                // The uphill-left corner of local tile (u, v), in doubled map coordinates: its
                // centre minus half a step downhill and half a lane to the side.
                let (x, y) = ramp.tile(i32::from(drop), v);
                let corner = ((2 * x + 1 - dx + dy) / 2, (2 * y + 1 - dy - dx) / 2);
                (corner, top.saturating_sub(drop))
            })
        })
    }
}

/// Why a ramp does not fit the relief.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RampProblem {
    /// A tile it needs ([`Ramp::lanes`]) lies off the map: this one.
    OffMap((i32, i32)),
    /// It does not climb exactly one level: this tile it needs is at the wrong level (the
    /// approach and top row must be at the ramp's level, at least 1, the run and foot one
    /// lower).
    Climb((i32, i32)),
    /// Its footprint overlaps that of the ramp with this index.
    Overlap(usize),
}

/// A map's relief: a level per tile, row-major, and the ramps. See the module docs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relief {
    width: i32,
    height: i32,
    levels: Vec<u8>,
    ramps: Vec<Ramp>,
}

impl Relief {
    /// Level 0 everywhere, no ramps.
    ///
    /// # Panics
    /// If a side is outside `1..=Map::MAX_SIDE`.
    #[must_use]
    pub fn flat(width: i32, height: i32) -> Relief {
        assert!(
            (1..=Map::MAX_SIDE).contains(&width) && (1..=Map::MAX_SIDE).contains(&height),
            "Relief::flat: size {width}x{height}"
        );
        Relief {
            width,
            height,
            levels: vec![0; width.unsigned_abs() as usize * height.unsigned_abs() as usize],
            ramps: Vec::new(),
        }
    }

    /// These levels (row-major, one per tile) and ramps, unchecked: see [`Relief::check`].
    ///
    /// # Panics
    /// If a side is outside `1..=Map::MAX_SIDE` or `levels` does not hold one level per tile.
    #[must_use]
    pub fn new(width: i32, height: i32, levels: Vec<u8>, ramps: Vec<Ramp>) -> Relief {
        let mut relief = Relief::flat(width, height);
        assert_eq!(levels.len(), relief.levels.len(), "one level per tile");
        relief.levels = levels;
        relief.ramps = ramps;
        relief
    }

    /// Width in tiles.
    #[must_use]
    pub const fn width(&self) -> i32 {
        self.width
    }

    /// Height in tiles.
    #[must_use]
    pub const fn height(&self) -> i32 {
        self.height
    }

    /// The level of tile `(x, y)`, or `None` off the map.
    #[must_use]
    pub fn level(&self, x: i32, y: i32) -> Option<u8> {
        self.index(x, y).map(|i| self.levels[i])
    }

    /// Sets the level of tile `(x, y)`. Ramps it breaks stay: see [`Relief::check`].
    ///
    /// # Panics
    /// If `(x, y)` is off the map.
    pub fn set_level(&mut self, x: i32, y: i32, level: u8) {
        let i = self
            .index(x, y)
            .unwrap_or_else(|| panic!("tile ({x}, {y}) off the relief"));
        self.levels[i] = level;
    }

    /// The levels, row-major: tile `(x, y)` is at `y * width + x`.
    #[must_use]
    pub fn levels(&self) -> &[u8] {
        &self.levels
    }

    /// The ramps, in the order they were placed.
    #[must_use]
    pub fn ramps(&self) -> &[Ramp] {
        &self.ramps
    }

    /// Replaces the ramps, unchecked: see [`Relief::check`].
    pub fn set_ramps(&mut self, ramps: Vec<Ramp>) {
        self.ramps = ramps;
    }

    /// The ramp with its top at `top` running `down`, at the level of its approach (0 if that
    /// is off the map, which [`Relief::check_ramp`] refuses).
    #[must_use]
    pub fn ramp(&self, top: (i32, i32), down: (i32, i32)) -> Ramp {
        let probe = Ramp {
            top,
            down,
            level: 0,
        };
        let (ax, ay) = probe.tile(-1, 0);
        Ramp {
            level: self.level(ax, ay).unwrap_or(0),
            ..probe
        }
    }

    /// Whether `ramp` fits these levels on its own: all its lanes on the map, its approach and
    /// top row at its level (at least 1), its run and foot one lower. Other ramps are not looked at.
    ///
    /// # Errors
    /// The first tile, row by row from the approach, that is off the map or at the wrong level.
    pub fn check_ramp(&self, ramp: &Ramp) -> Result<(), RampProblem> {
        if let Some(at) = ramp.lanes().find(|&(x, y)| self.index(x, y).is_none()) {
            return Err(RampProblem::OffMap(at));
        }
        let level = ramp.level;
        for (i, (x, y)) in ramp.lanes().enumerate() {
            // Rows -1 (the approach) and 0 (the top, on the cliff ring) are up top.
            let approach = i < 2 * RAMP_WIDTH.unsigned_abs() as usize;
            let want = if approach {
                Some(level).filter(|&l| l >= 1)
            } else {
                level.checked_sub(1)
            };
            if self.level(x, y) != want || want.is_none() {
                return Err(RampProblem::Climb((x, y)));
            }
        }
        Ok(())
    }

    /// Whether `ramp` could join the ramps already here: it fits ([`Relief::check_ramp`]) and
    /// its footprint overlaps none of theirs.
    ///
    /// # Errors
    /// What is wrong, as in [`Relief::check_ramp`], or the first ramp it overlaps.
    pub fn check_new_ramp(&self, ramp: &Ramp) -> Result<(), RampProblem> {
        self.check_ramp(ramp)?;
        let tiles: BTreeSet<(i32, i32)> = ramp.footprint().collect();
        match self
            .ramps
            .iter()
            .position(|other| other.footprint().any(|t| tiles.contains(&t)))
        {
            Some(other) => Err(RampProblem::Overlap(other)),
            None => Ok(()),
        }
    }

    /// Whether every ramp fits and no two footprints overlap.
    ///
    /// # Errors
    /// The index of the first ramp that does not, and why (an overlap names the earlier ramp).
    pub fn check(&self) -> Result<(), (usize, RampProblem)> {
        let mut taken = BTreeMap::new();
        for (i, ramp) in self.ramps.iter().enumerate() {
            self.check_ramp(ramp).map_err(|problem| (i, problem))?;
            for tile in ramp.footprint() {
                if let Some(&other) = taken.get(&tile) {
                    return Err((i, RampProblem::Overlap(other)));
                }
                taken.insert(tile, i);
            }
        }
        Ok(())
    }

    /// The height of corner `(cx, cy)` without ramps: the lowest level of the tiles touching
    /// it, in steps.
    fn base_corner(&self, cx: i32, cy: i32) -> u8 {
        [(cx - 1, cy - 1), (cx, cy - 1), (cx - 1, cy), (cx, cy)]
            .into_iter()
            .filter_map(|(x, y)| self.level(x, y))
            .min()
            .unwrap_or(0)
            * Map::STEPS_PER_LEVEL
    }

    /// Writes every corner height of `map` (of the same size) from the relief.
    ///
    /// # Panics
    /// If `map` is of another size, or a ramp's wedge leaves the map (see [`Relief::check`]).
    pub fn write_corners(&self, map: &mut Map) {
        self.assert_size(map);
        for cy in 0..=self.height {
            for cx in 0..=self.width {
                map.set_corner_height(cx, cy, self.base_corner(cx, cy));
            }
        }
        for ramp in &self.ramps {
            for ((cx, cy), height) in ramp.wedge() {
                map.set_corner_height(cx, cy, height);
            }
        }
    }

    /// Writes only these corners of `map` from the relief (those off the map are skipped):
    /// after an edit, the corners it can have changed.
    ///
    /// # Panics
    /// If `map` is of another size.
    pub fn write_corners_at(&self, map: &mut Map, corners: &BTreeSet<(i32, i32)>) {
        self.assert_size(map);
        let on_map = |&(cx, cy): &(i32, i32)| {
            (0..=self.width).contains(&cx) && (0..=self.height).contains(&cy)
        };
        for &(cx, cy) in corners.iter().filter(|c| on_map(c)) {
            map.set_corner_height(cx, cy, self.base_corner(cx, cy));
        }
        for ramp in &self.ramps {
            for (corner, height) in ramp.wedge() {
                if corners.contains(&corner) && on_map(&corner) {
                    map.set_corner_height(corner.0, corner.1, height);
                }
            }
        }
    }

    /// Recovers the relief of `map` from its corner heights alone: each tile's level is its
    /// highest corner divided by [`Map::STEPS_PER_LEVEL`], and a ramp is found wherever the
    /// corners hold its exact wedge (scanning tiles row by row, directions in [`DOWNHILL`]
    /// order). For corners made by the rule above this gives a relief that writes them back
    /// exactly; for others the caller compares ([`Relief::write_corners`]) to find out.
    /// Levels above [`MAX_LEVEL`] are kept as they are.
    #[must_use]
    pub fn recover(map: &Map) -> Relief {
        let (width, height) = (map.width(), map.height());
        let levels = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|(x, y)| {
                let highest = map.tile_corners(x, y).and_then(|c| c.into_iter().max());
                highest.unwrap_or(0) / Map::STEPS_PER_LEVEL
            })
            .collect();
        let mut relief = Relief::new(width, height, levels, Vec::new());
        for y in 0..height {
            for x in 0..width {
                for down in DOWNHILL {
                    let ramp = relief.ramp((x, y), down);
                    let wedge_matches = || {
                        ramp.wedge()
                            .all(|((cx, cy), h)| map.corner_height(cx, cy) == Some(h))
                    };
                    let raised = || {
                        ramp.wedge()
                            .any(|((cx, cy), h)| relief.base_corner(cx, cy) != h)
                    };
                    if relief.check_new_ramp(&ramp).is_ok() && wedge_matches() && raised() {
                        relief.ramps.push(ramp);
                    }
                }
            }
        }
        relief
    }

    fn assert_size(&self, map: &Map) {
        assert_eq!(
            (map.width(), map.height()),
            (self.width, self.height),
            "relief and map differ in size"
        );
    }

    #[expect(
        clippy::cast_sign_loss,
        reason = "only in-bounds tiles, so the index is non-negative"
    )]
    fn index(&self, x: i32, y: i32) -> Option<usize> {
        (x >= 0 && y >= 0 && x < self.width && y < self.height)
            .then(|| (y * self.width + x) as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Terrain;

    /// A `w`×`h` relief with a level-1 block over `x0..x1` by `y0..y1`.
    fn block(w: i32, h: i32, (x0, x1): (i32, i32), (y0, y1): (i32, i32)) -> Relief {
        let mut relief = Relief::flat(w, h);
        for y in y0..y1 {
            for x in x0..x1 {
                relief.set_level(x, y, 1);
            }
        }
        relief
    }

    fn map_of(relief: &Relief) -> Map {
        let mut map = Map::new(relief.width(), relief.height());
        relief.write_corners(&mut map);
        map
    }

    #[test]
    fn corners_take_the_lowest_tile_around_them() {
        let relief = block(10, 10, (2, 7), (2, 7));
        let map = map_of(&relief);
        // The block's outer ring is the cliff, its inside is flat at level 1.
        assert_eq!(map.tile_corners(4, 4), Some([4; 4]));
        assert_eq!(map.tile_corners(2, 2), Some([0, 0, 0, 4]));
        assert_eq!(map.tile_corners(1, 1), Some([0; 4]));
        assert!(!map.is_passable(2, 4) && map.is_passable(3, 4) && map.is_passable(1, 4));
    }

    #[test]
    fn a_ramp_joins_its_levels_into_one_walkable_region() {
        // A plateau over x 2..12 and a ramp down its east side: top at (11, 4), lanes south.
        let mut relief = block(24, 16, (2, 12), (2, 12));
        let ramp = relief.ramp((11, 4), (1, 0));
        assert_eq!(ramp.level, 1);
        assert_eq!(relief.check_new_ramp(&ramp), Ok(()));
        relief.set_ramps(vec![ramp]);
        let map = map_of(&relief);
        // From the plateau's top across the ramp to its foot, every tile is walkable.
        for x in 3..=16 {
            for lane in 0..RAMP_WIDTH {
                assert!(map.is_passable(x, 4 + lane), "({x}, {})", 4 + lane);
            }
        }
        assert_eq!(map.corner_height(11, 4), Some(4));
        assert_eq!(map.corner_height(12, 4), Some(3));
        assert_eq!(map.corner_height(15, 7), Some(0));
        // The side walls stay steep.
        assert!(!map.is_passable(11, 3) && !map.is_passable(11, 7));
    }

    #[test]
    fn ramps_that_do_not_climb_one_level_are_refused() {
        let relief = block(24, 16, (2, 12), (2, 12));
        // Running uphill (west, into the plateau from beside it).
        let uphill = relief.ramp((13, 4), (-1, 0));
        assert!(matches!(
            relief.check_ramp(&uphill),
            Err(RampProblem::Climb(_))
        ));
        // On flat ground.
        let flat = relief.ramp((16, 4), (1, 0));
        assert_eq!(flat.level, 0);
        assert!(matches!(
            relief.check_ramp(&flat),
            Err(RampProblem::Climb(_))
        ));
        // Off the map: the foot leaves it.
        let off = relief.ramp((11, 4), (1, 0));
        let short = block(14, 16, (2, 12), (2, 12));
        assert!(matches!(
            short.check_ramp(&off),
            Err(RampProblem::OffMap((14, 4)))
        ));
        // Two levels down.
        let mut tall = block(24, 16, (2, 12), (2, 12));
        for y in 3..11 {
            for x in 3..12 {
                tall.set_level(x, y, 2);
            }
        }
        let two = tall.ramp((11, 4), (1, 0));
        assert_eq!(two.level, 2);
        assert_eq!(tall.check_ramp(&two), Err(RampProblem::Climb((12, 4))));
    }

    #[test]
    fn overlapping_ramps_are_refused() {
        let mut relief = block(24, 24, (2, 12), (2, 20));
        let a = relief.ramp((11, 4), (1, 0));
        let b = relief.ramp((11, 9), (1, 0));
        let c = relief.ramp((11, 11), (1, 0));
        relief.set_ramps(vec![a]);
        assert_eq!(relief.check_new_ramp(&b), Ok(()));
        assert_eq!(relief.check_new_ramp(&c), Ok(()));
        relief.set_ramps(vec![a, b]);
        assert_eq!(relief.check(), Ok(()));
        assert_eq!(relief.check_new_ramp(&c), Err(RampProblem::Overlap(1)));
        relief.set_ramps(vec![a, b, c]);
        assert_eq!(relief.check(), Err((2, RampProblem::Overlap(1))));
    }

    #[test]
    fn local_writes_match_a_full_write() {
        let mut relief = block(24, 16, (2, 12), (2, 12));
        relief.set_ramps(vec![relief.ramp((11, 4), (1, 0))]);
        let mut map = map_of(&relief);
        relief.set_level(5, 5, 2);
        relief.set_level(13, 5, 1);
        let corners = [(5, 5), (13, 5)]
            .into_iter()
            .flat_map(|(x, y)| [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)])
            .collect();
        relief.write_corners_at(&mut map, &corners);
        assert!(map == map_of(&relief));
    }

    #[test]
    fn generated_maps_are_their_levels_and_ramps() {
        use crate::mapgen::{self, MapGenParams};
        for seed in 0..24 {
            let params = MapGenParams {
                seed,
                ..MapGenParams::default()
            };
            let (map, report) = mapgen::generate_with_report(&params);
            let relief = report.relief(&map);
            assert_eq!(relief.check(), Ok(()), "seed {seed}");
            assert!(relief.levels().iter().all(|&l| l <= MAX_LEVEL));
            let mut derived = map.clone();
            relief.write_corners(&mut derived);
            assert!(derived == map, "seed {seed}: derived corners differ");
            // And the corners alone give them back.
            let mut recovered = map.clone();
            Relief::recover(&map).write_corners(&mut recovered);
            assert!(recovered == map, "seed {seed}: recovery differs");
            let mut ramps = relief.ramps().to_vec();
            ramps.sort_unstable_by_key(|r| (r.top.1, r.top.0));
            assert_eq!(Relief::recover(&map).ramps(), ramps, "seed {seed}");
        }
    }

    #[test]
    fn relief_is_recovered_from_its_corners() {
        let mut relief = block(30, 30, (2, 14), (2, 14));
        relief.set_level(6, 6, 2);
        relief.set_level(7, 6, 2);
        relief.set_level(6, 7, 2);
        relief.set_level(7, 7, 2);
        let ramps = vec![relief.ramp((13, 4), (1, 0)), relief.ramp((5, 13), (0, 1))];
        relief.set_ramps(ramps);
        assert_eq!(relief.check(), Ok(()));
        let mut map = map_of(&relief);
        map.set_terrain(0, 0, Terrain::Rock);
        let back = Relief::recover(&map);
        assert_eq!(back.ramps(), relief.ramps());
        assert!(map_of(&back) == map_of(&relief));
    }
}
