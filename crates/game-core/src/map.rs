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
    fn debug_shows_only_dimensions() {
        assert_eq!(
            format!("{:?}", Map::new(3, 2)),
            "Map { width: 3, height: 2, .. }"
        );
    }
}
