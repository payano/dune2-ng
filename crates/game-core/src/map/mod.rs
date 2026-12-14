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
//!
//! # Submodules
//! The rest of the map domain lives beside the tile map: [`relief`] (plateau levels and ramps),
//! [`mapgen`] (the seeded generator) and [`vision`] (what each player sees of the map).

use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use crate::fx::{Fx, FxVec};

pub(crate) mod grid;
pub mod mapgen;
pub mod relief;
pub mod vision;

/// The squared distance between two tiles, in tiles squared.
#[must_use]
pub const fn tile_distance_sq(a: (i32, i32), b: (i32, i32)) -> i32 {
    let (dx, dy) = (a.0 - b.0, a.1 - b.1);
    dx * dx + dy * dy
}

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
    /// enough that any position or offset on the map fits comfortably in an [`Fx`].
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
        let len = grid::len(width, height);
        Map {
            width,
            height,
            terrain: vec![Terrain::Sand; len],
            ore: vec![0; len],
            blocked: vec![false; len],
            heights: vec![0; grid::len(width + 1, height + 1)],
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

    /// The plateau level tile `(x, y)` stands at: its lowest corner in whole levels
    /// ([`Map::STEPS_PER_LEVEL`]), rounded down, so a ramp counts as its foot's level until it
    /// reaches the top. `0` off the map.
    #[must_use]
    pub fn level_at(&self, x: i32, y: i32) -> u8 {
        self.tile_corners(x, y).map_or(0, |c| {
            c.into_iter().min().unwrap_or(0) / Self::STEPS_PER_LEVEL
        })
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
        let Some(i) = self.corner_index(cx, cy) else {
            grid::off_grid("corner", (cx, cy), (self.width + 1, self.height + 1));
        };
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

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        grid::index(self.width, self.height, x, y)
    }

    /// Corners form a `(width + 1)`×`(height + 1)` grid.
    fn corner_index(&self, cx: i32, cy: i32) -> Option<usize> {
        grid::index(self.width + 1, self.height + 1, cx, cy)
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

    /// The index of tile `(x, y)`, which the caller documents must be on the map.
    #[track_caller]
    fn expect_index(&self, x: i32, y: i32) -> usize {
        self.index(x, y)
            .unwrap_or_else(|| grid::off_grid("tile", (x, y), (self.width, self.height)))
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
mod tests;
