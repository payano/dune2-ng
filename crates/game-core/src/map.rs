//! The tile map: a terrain layer and an ore layer, both stored row-major.
//!
//! Coordinates are `i32` tile coordinates with `(0, 0)` at the top-left (north-west) corner;
//! `x` grows east, `y` grows south. Queries take any coordinate and treat out-of-bounds tiles
//! as impassable and unbuildable, so callers don't need to bounds-check first.

use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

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
}

impl Map {
    /// The largest accepted width and height. Well above the planned 256×256 maximum, and small
    /// enough that any position or offset on the map fits comfortably in an [`Fx`](crate::Fx).
    pub const MAX_SIDE: i32 = 1024;

    /// Creates a map of all [`Terrain::Sand`] without ore.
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

    /// Whether ground units may enter `(x, y)`. `false` out of bounds.
    #[must_use]
    pub fn is_passable(&self, x: i32, y: i32) -> bool {
        self.index(x, y)
            .is_some_and(|i| self.terrain[i].is_passable())
    }

    /// Whether the terrain at `(x, y)` allows building. `false` out of bounds. Occupancy by
    /// units and buildings is the world's concern, not the map's.
    #[must_use]
    pub fn is_buildable(&self, x: i32, y: i32) -> bool {
        self.index(x, y)
            .is_some_and(|i| self.terrain[i].is_buildable())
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

    #[expect(
        clippy::cast_sign_loss,
        reason = "in_bounds guarantees a non-negative index"
    )]
    fn index(&self, x: i32, y: i32) -> Option<usize> {
        self.in_bounds(x, y).then(|| (y * self.width + x) as usize)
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
