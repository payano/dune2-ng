//! The tile map: a terrain layer, an ore layer and a blocked layer per tile, and a height layer
//! per tile corner, all stored row-major.
//!
//! Coordinates are `i32` tile coordinates with `(0, 0)` at the top-left (north-west) corner;
//! `x` grows east, `y` grows south. Queries take any coordinate and treat out-of-bounds tiles
//! as impassable and unbuildable, so callers don't need to bounds-check first.
//!
//! # Heights
//! Heights are integer *steps* stored at tile corners: corner `(cx, cy)` is the north-west
//! corner of tile `(cx, cy)`, for `0..=width` by `0..=height`. A tile's surface spans its four
//! corners, so neighbouring tiles always meet without a gap and every slope is exact. One
//! plateau *level* is [`Map::STEPS_PER_LEVEL`] steps.
//!
//! A tile's *slope* is the difference between its highest and lowest corner. Ground units can
//! cross tiles up to [`Map::MAX_WALK_SLOPE`]: flat ground and ramps. Steeper tiles are cliffs and
//! block like mountains. A ramp climbs one level over [`Map::STEPS_PER_LEVEL`] tiles; a cliff
//! does it within one tile. Buildings need flat tiles.
//!
//! # Blocked tiles
//! The blocked layer marks tiles covered by buildings. The [`World`](crate::World) sets it when
//! a building is placed; it makes a tile impassable ([`Map::is_passable`]) for movement and
//! pathfinding alike, without changing its terrain (which is what the client draws).

use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use crate::fx::{Fx, FxVec};

/// The kind of ground on a tile.
///
/// The discriminants are part of the checksum and save formats: never reorder or reuse them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Terrain {
    /// Open ground. Passable; ore fields lie on it.
    #[default]
    Sand = 0,
    /// Rolling sand. Passable but slow (costs arrive with pathfinding); may carry ore.
    Dunes = 1,
    /// Solid ground. Passable; the only terrain buildings can be placed on.
    Rock = 2,
    /// Cliffs and peaks. Impassable to ground units.
    Mountain = 3,
}

impl Terrain {
    /// Every terrain, in discriminant order.
    pub const ALL: [Terrain; 4] = [
        Terrain::Sand,
        Terrain::Dunes,
        Terrain::Rock,
        Terrain::Mountain,
    ];

    /// Whether ground units may enter this terrain.
    #[must_use]
    pub const fn is_passable(self) -> bool {
        !matches!(self, Terrain::Mountain)
    }

    /// Whether buildings may be placed on this terrain.
    #[must_use]
    pub const fn is_buildable(self) -> bool {
        matches!(self, Terrain::Rock)
    }
}

/// A snapshot of one tile's layers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Tile {
    /// Ground type.
    pub terrain: Terrain,
    /// Harvestable ore left on the tile, in ore units; `0` means none.
    pub ore: u16,
}

/// A rectangular tile map.
///
/// Debug output shows only the dimensions; compare maps with `==`.
#[derive(Clone, PartialEq, Eq)]
pub struct Map {
    width: i32,
    height: i32,
    terrain: Vec<Terrain>,
    ore: Vec<u16>,
    /// Tiles covered by a building.
    blocked: Vec<bool>,
    /// Corner heights in steps, `(width + 1) * (height + 1)`, row-major.
    heights: Vec<u8>,
}

impl Map {
    /// The largest accepted width and height. Well above the planned 256×256 maximum, and small
    /// enough that any position or offset on the map fits comfortably in an [`Fx`](crate::Fx).
    pub const MAX_SIDE: i32 = 1024;

    /// Height steps per plateau level: the height of one cliff, and the length in tiles of a
    /// ramp that climbs it.
    pub const STEPS_PER_LEVEL: u8 = 4;

    /// The steepest tile slope ground units can cross, in steps between a tile's highest and
    /// lowest corner. Steeper tiles are cliffs.
    pub const MAX_WALK_SLOPE: u8 = 1;

    /// Creates a flat map at height 0, all [`Terrain::Sand`], without ore.
    ///
    /// # Panics
    /// If `width` or `height` is outside `1..=Map::MAX_SIDE`.
    #[must_use]
    pub fn new(width: i32, height: i32) -> Map {
        assert!(
            (1..=Self::MAX_SIDE).contains(&width) && (1..=Self::MAX_SIDE).contains(&height),
            "Map::new: size {width}x{height} outside 1..={}",
            Self::MAX_SIDE,
        );
        let len = width.unsigned_abs() as usize * height.unsigned_abs() as usize;
        Map {
            width,
            height,
            terrain: vec![Terrain::Sand; len],
            ore: vec![0; len],
            blocked: vec![false; len],
            heights: vec![
                0;
                (width.unsigned_abs() as usize + 1) * (height.unsigned_abs() as usize + 1)
            ],
        }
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

    /// Whether `(x, y)` is a tile of this map.
    #[must_use]
    pub const fn in_bounds(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.width && y < self.height
    }

    /// The tile at `(x, y)`, or `None` if out of bounds.
    #[must_use]
    pub fn get(&self, x: i32, y: i32) -> Option<Tile> {
        self.index(x, y).map(|i| Tile {
            terrain: self.terrain[i],
            ore: self.ore[i],
        })
    }

    /// Whether ground units may enter `(x, y)`: its terrain is passable, it is no steeper
    /// than [`Map::MAX_WALK_SLOPE`] and not blocked by a building. `false` out of bounds.
    ///
    /// Two passable tiles that share an edge also share that edge's corner heights, so units
    /// may always cross between them: cliffs block because their tiles are impassable.
    #[must_use]
    pub fn is_passable(&self, x: i32, y: i32) -> bool {
        self.index(x, y).is_some_and(|i| {
            self.terrain[i].is_passable()
                && !self.blocked[i]
                && self.slope_unchecked(x, y) <= Self::MAX_WALK_SLOPE
        })
    }

    /// Whether `(x, y)` is covered by a building. `false` out of bounds.
    #[must_use]
    pub fn is_blocked(&self, x: i32, y: i32) -> bool {
        self.index(x, y).is_some_and(|i| self.blocked[i])
    }

    /// Whether `(x, y)` allows building: buildable terrain and flat (slope 0). `false` out of
    /// bounds. Ignores the blocked layer: occupancy is checked by the world's placement rules.
    #[must_use]
    pub fn is_buildable(&self, x: i32, y: i32) -> bool {
        self.index(x, y)
            .is_some_and(|i| self.terrain[i].is_buildable() && self.slope_unchecked(x, y) == 0)
    }

    /// The height in steps of corner `(cx, cy)`, the north-west corner of tile `(cx, cy)`, or
    /// `None` outside `0..=width` by `0..=height`.
    #[must_use]
    pub fn corner_height(&self, cx: i32, cy: i32) -> Option<u8> {
        self.corner_index(cx, cy).map(|i| self.heights[i])
    }

    /// The corner heights of tile `(x, y)` as `[north-west, north-east, south-west,
    /// south-east]`, or `None` out of bounds.
    #[must_use]
    pub fn tile_corners(&self, x: i32, y: i32) -> Option<[u8; 4]> {
        self.in_bounds(x, y).then(|| self.corners_unchecked(x, y))
    }

    /// The slope of tile `(x, y)`: its highest corner minus its lowest, in steps. `None` out of
    /// bounds.
    #[must_use]
    pub fn slope(&self, x: i32, y: i32) -> Option<u8> {
        self.in_bounds(x, y).then(|| self.slope_unchecked(x, y))
    }

    /// The ground height under `pos`, in steps, interpolated bilinearly from the corners of
    /// the tile it lies on. Positions off the map take the height of the nearest map point.
    ///
    /// Exact for flat tiles and ramps, which are planar; the client builds its terrain mesh
    /// from the same corners, so units sit on the drawn ground. The result is rounded down to
    /// a raw [`Fx`] unit.
    #[must_use]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "heights are at most 255 steps, far inside the Fx range"
    )]
    pub fn height_at(&self, pos: FxVec) -> Fx {
        let one = Fx::ONE.raw();
        let clamp = |v: Fx, side: i32| v.raw().clamp(0, side * one);
        let (rx, ry) = (clamp(pos.x, self.width), clamp(pos.y, self.height));
        // The far edge belongs to the last tile.
        let tx = (rx >> Fx::FRAC_BITS).min(self.width - 1);
        let ty = (ry >> Fx::FRAC_BITS).min(self.height - 1);
        let (fx, fy) = (i64::from(rx - tx * one), i64::from(ry - ty * one));
        let [nw, ne, sw, se] = self.corners_unchecked(tx, ty).map(i64::from);
        let one = i64::from(one);
        let north = nw * (one - fx) + ne * fx;
        let south = sw * (one - fx) + se * fx;
        // (north * (1 - fy) + south * fy) carries two factors of `one`; one stays as the
        // fixed-point scale. Heights are at most 255 steps, so this fits an i32.
        let raw = (north * (one - fy) + south * fy) >> Fx::FRAC_BITS;
        Fx::from_raw(raw as i32)
    }

    /// Sets the terrain at `(x, y)`. Leaves the ore amount unchanged.
    ///
    /// # Panics
    /// If `(x, y)` is out of bounds.
    pub fn set_terrain(&mut self, x: i32, y: i32, terrain: Terrain) {
        let i = self.expect_index(x, y);
        self.terrain[i] = terrain;
    }

    /// Sets the ore amount at `(x, y)`.
    ///
    /// # Panics
    /// If `(x, y)` is out of bounds.
    pub fn set_ore(&mut self, x: i32, y: i32, ore: u16) {
        let i = self.expect_index(x, y);
        self.ore[i] = ore;
    }

    /// Marks `(x, y)` as covered by a building or not. Only the world's building placement
    /// should call this (in a running game it must go through [`World::step`](crate::World::step)).
    ///
    /// # Panics
    /// If `(x, y)` is out of bounds.
    pub fn set_blocked(&mut self, x: i32, y: i32, blocked: bool) {
        let i = self.expect_index(x, y);
        self.blocked[i] = blocked;
    }

    /// Sets the height in steps of corner `(cx, cy)`.
    ///
    /// # Panics
    /// If `(cx, cy)` is outside `0..=width` by `0..=height`.
    pub fn set_corner_height(&mut self, cx: i32, cy: i32, height: u8) {
        let i = self.corner_index(cx, cy).unwrap_or_else(|| {
            panic!(
                "corner ({cx}, {cy}) outside {}x{} map",
                self.width, self.height
            )
        });
        self.heights[i] = height;
    }

    /// The height layer in steps, row-major over corners: corner `(cx, cy)` is at index
    /// `cy * (width + 1) + cx`.
    #[must_use]
    pub fn height_layer(&self) -> &[u8] {
        &self.heights
    }

    /// The terrain layer, row-major: tile `(x, y)` is at index `y * width + x`.
    #[must_use]
    pub fn terrain_layer(&self) -> &[Terrain] {
        &self.terrain
    }

    /// The ore layer, row-major: tile `(x, y)` is at index `y * width + x`.
    #[must_use]
    pub fn ore_layer(&self) -> &[u16] {
        &self.ore
    }

    /// The blocked layer, row-major: tile `(x, y)` is at index `y * width + x`.
    #[must_use]
    pub fn blocked_layer(&self) -> &[bool] {
        &self.blocked
    }

    #[expect(
        clippy::cast_sign_loss,
        reason = "in_bounds guarantees a non-negative index"
    )]
    fn index(&self, x: i32, y: i32) -> Option<usize> {
        self.in_bounds(x, y).then(|| (y * self.width + x) as usize)
    }

    #[expect(
        clippy::cast_sign_loss,
        reason = "the bounds check guarantees a non-negative index"
    )]
    fn corner_index(&self, cx: i32, cy: i32) -> Option<usize> {
        (cx >= 0 && cy >= 0 && cx <= self.width && cy <= self.height)
            .then(|| (cy * (self.width + 1) + cx) as usize)
    }

    /// [`Map::tile_corners`] for an in-bounds tile.
    #[expect(
        clippy::cast_sign_loss,
        reason = "callers pass in-bounds tiles, so the index is non-negative"
    )]
    fn corners_unchecked(&self, x: i32, y: i32) -> [u8; 4] {
        let stride = self.width + 1;
        let nw = (y * stride + x) as usize;
        let sw = nw + stride as usize;
        [
            self.heights[nw],
            self.heights[nw + 1],
            self.heights[sw],
            self.heights[sw + 1],
        ]
    }

    /// [`Map::slope`] for an in-bounds tile.
    fn slope_unchecked(&self, x: i32, y: i32) -> u8 {
        let corners = self.corners_unchecked(x, y);
        let (lo, hi) = corners
            .iter()
            .fold((u8::MAX, 0), |(lo, hi), &h| (lo.min(h), hi.max(h)));
        hi - lo
    }

    fn expect_index(&self, x: i32, y: i32) -> usize {
        self.index(x, y)
            .unwrap_or_else(|| panic!("tile ({x}, {y}) outside {}x{} map", self.width, self.height))
    }
}

impl fmt::Debug for Map {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Map")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    /// Coordinates just outside a `w`×`h` map on every side, plus extreme values.
    fn outside(w: i32, h: i32) -> [(i32, i32); 12] {
        [
            (-1, 0),
            (0, -1),
            (-1, -1),
            (w, 0),
            (0, h),
            (w, h),
            (w - 1, h),
            (w, h - 1),
            (-1, h - 1),
            (i32::MIN, 0),
            (0, i32::MAX),
            (i32::MAX, i32::MIN),
        ]
    }

    #[test]
    fn terrain_discriminants_are_frozen() {
        // Part of the checksum and save formats: these values must never change.
        assert_eq!(Terrain::Sand as u8, 0);
        assert_eq!(Terrain::Dunes as u8, 1);
        assert_eq!(Terrain::Rock as u8, 2);
        assert_eq!(Terrain::Mountain as u8, 3);
        assert_eq!(size_of::<Terrain>(), 1);
    }

    #[test]
    fn terrain_all_lists_every_terrain_in_discriminant_order() {
        for (i, terrain) in Terrain::ALL.into_iter().enumerate() {
            assert_eq!(usize::from(terrain as u8), i);
        }
        assert_eq!(Terrain::default(), Terrain::Sand);
    }

    #[test]
    fn terrain_rules() {
        let rules = |t: Terrain| (t.is_passable(), t.is_buildable());
        assert_eq!(rules(Terrain::Sand), (true, false));
        assert_eq!(rules(Terrain::Dunes), (true, false));
        assert_eq!(rules(Terrain::Rock), (true, true));
        assert_eq!(rules(Terrain::Mountain), (false, false));
    }

    #[test]
    fn new_map_is_empty_sand() {
        let map = Map::new(5, 3);
        assert_eq!((map.width(), map.height()), (5, 3));
        assert_eq!(map.terrain_layer().len(), 15);
        assert_eq!(map.ore_layer().len(), 15);
        assert!(map.terrain_layer().iter().all(|&t| t == Terrain::Sand));
        assert!(map.ore_layer().iter().all(|&ore| ore == 0));
        assert_eq!(map.get(4, 2), Some(Tile::default()));
    }

    #[test]
    fn new_accepts_size_limits() {
        let tiny = Map::new(1, 1);
        assert_eq!(tiny.terrain_layer().len(), 1);
        assert!(tiny.in_bounds(0, 0));
        for (x, y) in outside(1, 1) {
            assert!(!tiny.in_bounds(x, y), "({x}, {y})");
        }

        let side = Map::MAX_SIDE;
        let side_len = usize::try_from(side).unwrap();
        let huge = Map::new(side, side);
        assert_eq!(huge.terrain_layer().len(), side_len * side_len);
        assert_eq!(huge.ore_layer().len(), side_len * side_len);
        assert!(huge.in_bounds(side - 1, side - 1));
        assert!(!huge.in_bounds(side, side - 1));
        // The last tile is addressable: the index arithmetic does not overflow at the limit.
        let mut huge = huge;
        huge.set_ore(side - 1, side - 1, 7);
        assert_eq!(huge.ore_layer().last(), Some(&7));

        // Long thin maps are fine too.
        assert_eq!(Map::new(side, 1).terrain_layer().len(), side_len);
        assert_eq!(Map::new(1, side).ore_layer().len(), side_len);
    }

    #[test]
    #[should_panic(expected = "Map::new: size 0x4 outside 1..=1024")]
    fn new_panics_on_zero_width() {
        let _ = Map::new(0, 4);
    }

    #[test]
    #[should_panic(expected = "Map::new: size 4x0 outside")]
    fn new_panics_on_zero_height() {
        let _ = Map::new(4, 0);
    }

    #[test]
    #[should_panic(expected = "Map::new: size -3x4 outside")]
    fn new_panics_on_negative_width() {
        let _ = Map::new(-3, 4);
    }

    #[test]
    #[should_panic(expected = "Map::new: size 4x-2147483648 outside")]
    fn new_panics_on_minimum_height() {
        let _ = Map::new(4, i32::MIN);
    }

    #[test]
    #[should_panic(expected = "Map::new: size 1025x4 outside")]
    fn new_panics_on_oversized_width() {
        let _ = Map::new(Map::MAX_SIDE + 1, 4);
    }

    #[test]
    #[should_panic(expected = "Map::new: size 4x1025 outside")]
    fn new_panics_on_oversized_height() {
        let _ = Map::new(4, Map::MAX_SIDE + 1);
    }

    #[test]
    fn in_bounds_edges() {
        let map = Map::new(7, 4);
        for (x, y) in [(0, 0), (6, 0), (0, 3), (6, 3), (3, 2)] {
            assert!(map.in_bounds(x, y), "({x}, {y})");
        }
        for (x, y) in outside(7, 4) {
            assert!(!map.in_bounds(x, y), "({x}, {y})");
        }
    }

    #[test]
    fn out_of_bounds_queries_are_none_and_blocked() {
        let mut map = Map::new(7, 4);
        // Make every tile passable and buildable so only the bounds can say no.
        for y in 0..4 {
            for x in 0..7 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        for (x, y) in outside(7, 4) {
            assert_eq!(map.get(x, y), None, "({x}, {y})");
            assert!(!map.is_passable(x, y), "({x}, {y})");
            assert!(!map.is_buildable(x, y), "({x}, {y})");
        }
    }

    #[test]
    fn set_and_get_round_trip() {
        let mut map = Map::new(4, 3);
        map.set_terrain(3, 2, Terrain::Mountain);
        map.set_ore(3, 2, u16::MAX);
        map.set_ore(0, 1, 250);
        map.set_terrain(0, 1, Terrain::Dunes);
        assert_eq!(
            map.get(3, 2),
            Some(Tile {
                terrain: Terrain::Mountain,
                ore: u16::MAX
            })
        );
        assert_eq!(
            map.get(0, 1),
            Some(Tile {
                terrain: Terrain::Dunes,
                ore: 250
            })
        );
        // Each setter leaves the other layer alone.
        map.set_terrain(0, 1, Terrain::Rock);
        assert_eq!(map.get(0, 1).map(|t| t.ore), Some(250));
        map.set_ore(3, 2, 0);
        assert_eq!(map.get(3, 2).map(|t| t.terrain), Some(Terrain::Mountain));
        // Untouched tiles stay default.
        assert_eq!(map.get(1, 1), Some(Tile::default()));
    }

    #[test]
    fn passable_and_buildable_follow_terrain() {
        let mut map = Map::new(4, 1);
        for (x, terrain) in (0..).zip(Terrain::ALL) {
            map.set_terrain(x, 0, terrain);
        }
        for (x, terrain) in (0..).zip(Terrain::ALL) {
            assert_eq!(map.is_passable(x, 0), terrain.is_passable(), "{terrain:?}");
            assert_eq!(
                map.is_buildable(x, 0),
                terrain.is_buildable(),
                "{terrain:?}"
            );
        }
        // Ore does not change either rule.
        map.set_ore(2, 0, 100);
        assert!(map.is_passable(2, 0) && map.is_buildable(2, 0));
    }

    #[test]
    fn layers_are_row_major() {
        let (w, h) = (5, 3);
        let mut map = Map::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let id = u16::try_from(y * w + x).unwrap();
                map.set_ore(x, y, id + 1);
                map.set_terrain(x, y, Terrain::ALL[usize::from(id) % Terrain::ALL.len()]);
            }
        }
        for (i, (&ore, &terrain)) in map.ore_layer().iter().zip(map.terrain_layer()).enumerate() {
            assert_eq!(usize::from(ore), i + 1);
            assert_eq!(terrain, Terrain::ALL[i % Terrain::ALL.len()]);
        }
        // Spot-check the documented formula: (x, y) at y * width + x.
        map.set_ore(1, 2, 999);
        assert_eq!(map.ore_layer()[2 * 5 + 1], 999);
    }

    #[test]
    #[should_panic(expected = "tile (5, 0) outside 5x3 map")]
    fn set_terrain_panics_out_of_bounds() {
        Map::new(5, 3).set_terrain(5, 0, Terrain::Rock);
    }

    #[test]
    #[should_panic(expected = "tile (0, -1) outside 5x3 map")]
    fn set_ore_panics_out_of_bounds() {
        Map::new(5, 3).set_ore(0, -1, 1);
    }

    #[test]
    fn equality_compares_size_and_both_layers() {
        let base = Map::new(3, 2);
        assert_eq!(base, Map::new(3, 2));
        assert_eq!(base, base.clone());

        // Same tile count, different shape.
        assert_ne!(base, Map::new(2, 3));

        let mut terrain = base.clone();
        terrain.set_terrain(2, 1, Terrain::Rock);
        assert_ne!(base, terrain);

        let mut ore = base.clone();
        ore.set_ore(2, 1, 1);
        assert_ne!(base, ore);

        // Undoing a change restores equality.
        ore.set_ore(2, 1, 0);
        assert_eq!(base, ore);
    }

    #[test]
    fn new_map_is_flat_at_zero() {
        let map = Map::new(5, 3);
        assert_eq!(map.height_layer().len(), 6 * 4);
        assert!(map.height_layer().iter().all(|&h| h == 0));
        for (cx, cy) in [(0, 0), (5, 0), (0, 3), (5, 3)] {
            assert_eq!(map.corner_height(cx, cy), Some(0), "({cx}, {cy})");
        }
        for (cx, cy) in [(-1, 0), (6, 0), (0, 4), (0, -1), (i32::MIN, i32::MAX)] {
            assert_eq!(map.corner_height(cx, cy), None, "({cx}, {cy})");
        }
        assert_eq!(map.slope(4, 2), Some(0));
        assert_eq!(map.tile_corners(4, 2), Some([0; 4]));
        for (x, y) in outside(5, 3) {
            assert_eq!(map.slope(x, y), None, "({x}, {y})");
            assert_eq!(map.tile_corners(x, y), None, "({x}, {y})");
        }
    }

    #[test]
    fn height_layer_is_row_major_over_corners() {
        let mut map = Map::new(3, 2);
        map.set_corner_height(3, 2, 9);
        map.set_corner_height(1, 0, 5);
        map.set_corner_height(0, 1, 7);
        // 4 corners per row.
        assert_eq!(map.height_layer(), [0, 5, 0, 0, 7, 0, 0, 0, 0, 0, 0, 9]);
        assert_eq!(map.corner_height(3, 2), Some(9));
    }

    #[test]
    fn blocked_tiles_are_impassable_but_keep_their_terrain() {
        let mut map = Map::new(3, 2);
        map.set_terrain(1, 0, Terrain::Rock);
        assert!(map.is_passable(1, 0) && !map.is_blocked(1, 0));
        map.set_blocked(1, 0, true);
        assert!(map.is_blocked(1, 0));
        assert!(!map.is_passable(1, 0));
        assert!(map.is_buildable(1, 0), "terrain rule only");
        assert_eq!(map.get(1, 0).unwrap().terrain, Terrain::Rock);
        assert_eq!(
            map.blocked_layer(),
            [false, true, false, false, false, false]
        );
        assert!(!map.is_blocked(-1, 0) && !map.is_blocked(3, 0));
        map.set_blocked(1, 0, false);
        assert!(map.is_passable(1, 0));
    }

    #[test]
    fn tile_corners_are_nw_ne_sw_se() {
        let mut map = Map::new(3, 3);
        map.set_corner_height(1, 1, 1);
        map.set_corner_height(2, 1, 2);
        map.set_corner_height(1, 2, 3);
        map.set_corner_height(2, 2, 4);
        assert_eq!(map.tile_corners(1, 1), Some([1, 2, 3, 4]));
        assert_eq!(map.slope(1, 1), Some(3));
        // Neighbours share the corners on their common edge.
        assert_eq!(map.tile_corners(0, 1), Some([0, 1, 0, 3]));
        assert_eq!(map.tile_corners(2, 2), Some([4, 0, 0, 0]));
    }

    #[test]
    fn steep_tiles_are_cliffs() {
        let mut map = Map::new(3, 1);
        for x in 0..3 {
            map.set_terrain(x, 0, Terrain::Rock);
        }
        // Tile 0 rises one step (a ramp), tile 1 is level, tile 2 drops two (a cliff).
        for cy in 0..=1 {
            map.set_corner_height(0, cy, 4);
            map.set_corner_height(1, cy, 5);
            map.set_corner_height(2, cy, 5);
            map.set_corner_height(3, cy, 3);
        }
        assert_eq!(map.slope(0, 0), Some(Map::MAX_WALK_SLOPE));
        assert!(map.is_passable(0, 0));
        assert!(!map.is_buildable(0, 0), "buildings need flat ground");
        assert!(map.is_passable(1, 0) && map.is_buildable(1, 0));
        assert_eq!(map.slope(2, 0), Some(2));
        assert!(!map.is_passable(2, 0) && !map.is_buildable(2, 0));

        // One raised corner is enough to make a tile steep.
        let mut map = Map::new(1, 1);
        map.set_corner_height(1, 1, Map::MAX_WALK_SLOPE + 1);
        assert!(!map.is_passable(0, 0));
        // Gentle slopes are walkable whatever terrain says about building.
        map.set_corner_height(1, 1, Map::MAX_WALK_SLOPE);
        assert!(map.is_passable(0, 0));
        // Flat but impassable terrain stays impassable.
        map.set_corner_height(1, 1, 0);
        map.set_terrain(0, 0, Terrain::Mountain);
        assert!(!map.is_passable(0, 0));
    }

    #[test]
    fn a_ramp_climbs_one_level_over_its_length() {
        // Corner columns 0..=4 at 0, 1, 2, 3, 4 steps: every tile has the walkable slope.
        let len = i32::from(Map::STEPS_PER_LEVEL);
        let mut map = Map::new(len, 1);
        for cx in 0..=len {
            for cy in 0..=1 {
                map.set_corner_height(cx, cy, u8::try_from(cx).unwrap());
            }
        }
        assert!((0..len).all(|x| map.is_passable(x, 0)));
        assert_eq!(map.corner_height(len, 0), Some(Map::STEPS_PER_LEVEL));
    }

    #[test]
    fn height_at_interpolates_the_tile_corners() {
        let mut map = Map::new(2, 2);
        // Tile (1, 1): nw 0, ne 4, sw 8, se 12.
        map.set_corner_height(2, 1, 4);
        map.set_corner_height(1, 2, 8);
        map.set_corner_height(2, 2, 12);
        let at = |map: &Map, x: Fx, y: Fx| map.height_at(FxVec::new(x, y));
        let n = Fx::from_int;
        assert_eq!(at(&map, n(1), n(1)), n(0));
        assert_eq!(at(&map, n(2), n(1)), n(4));
        assert_eq!(at(&map, n(1), n(2)), n(8));
        assert_eq!(at(&map, n(2), n(2)), n(12));
        assert_eq!(at(&map, Fx::from_ratio(3, 2), Fx::from_ratio(3, 2)), n(6));
        assert_eq!(at(&map, Fx::from_ratio(7, 4), n(1)), n(3));
        // Tile (0, 0) has no raised corner, so it is flat.
        assert_eq!(at(&map, Fx::HALF, Fx::HALF), n(0));
        // Off the map: the nearest map point.
        assert_eq!(at(&map, n(5), n(9)), n(12));
        assert_eq!(at(&map, n(-3), n(-3)), n(0));
        assert_eq!(at(&map, Fx::MAX, Fx::MIN), n(0));
        assert_eq!(at(&map, Fx::MAX, n(1)), n(4));
        // Rounds down to a raw unit: a third of the way along a one-step rise.
        map.set_corner_height(1, 0, 1);
        map.set_corner_height(1, 1, 1);
        assert_eq!(
            at(&map, Fx::from_ratio(1, 3), Fx::HALF),
            Fx::from_raw(21845)
        );
        // The highest corner value stays exact.
        map.set_corner_height(0, 0, u8::MAX);
        assert_eq!(at(&map, n(0), n(0)), n(255));
    }

    #[test]
    #[should_panic(expected = "corner (4, 0) outside 3x2 map")]
    fn set_corner_height_panics_out_of_bounds() {
        Map::new(3, 2).set_corner_height(4, 0, 1);
    }

    #[test]
    fn equality_compares_heights() {
        let base = Map::new(3, 2);
        let mut raised = base.clone();
        raised.set_corner_height(3, 2, 1);
        assert_ne!(base, raised);
        raised.set_corner_height(3, 2, 0);
        assert_eq!(base, raised);
    }

    #[test]
    fn debug_shows_only_dimensions() {
        assert_eq!(
            format!("{:?}", Map::new(3, 2)),
            "Map { width: 3, height: 2, .. }"
        );
    }
}
