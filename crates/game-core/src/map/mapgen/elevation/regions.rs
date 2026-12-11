//! The walkable regions of a map, which ramps join.

use alloc::vec;
use alloc::vec::Vec;

use super::{DIRECTIONS, tile_index};
use crate::map::Map;

/// The walkable regions of a map: 4-connected components of passable tiles. Moving diagonally
/// needs both tiles beside the step to be passable, so these are exactly the areas a ground
/// unit can roam.
pub(super) struct Regions {
    /// Region of each tile, row-major; `None` for impassable tiles.
    pub(super) of_tile: Vec<Option<usize>>,
    /// The first tile of each region in row-major order; regions are numbered in that order.
    pub(super) first: Vec<(i32, i32)>,
    /// Tiles per region.
    size: Vec<usize>,
}

impl Regions {
    pub(super) fn of(map: &Map) -> Regions {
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

    pub(super) fn count(&self) -> usize {
        self.first.len()
    }

    /// The region with the most tiles; the lowest-numbered one on a tie.
    pub(super) fn largest(&self) -> Option<usize> {
        // `max_by_key` returns the last maximum, so compare reversed indices to keep the first.
        (0..self.count()).max_by_key(|&r| (self.size[r], core::cmp::Reverse(r)))
    }

    pub(super) fn at(&self, width: i32, x: i32, y: i32) -> Option<usize> {
        self.of_tile[tile_index(width, x, y)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Terrain;

    /// A sand map `width` × 3 with a mountain column at each of `walls`.
    fn split(width: i32, walls: &[i32]) -> Map {
        let mut map = Map::new(width, 3);
        for &x in walls {
            for y in 0..3 {
                map.set_terrain(x, y, Terrain::Mountain);
            }
        }
        map
    }

    #[test]
    fn regions_are_numbered_by_first_tile() {
        // Columns 0..2 | wall | 3..8.
        let regions = Regions::of(&split(8, &[2]));
        assert_eq!(regions.count(), 2);
        assert_eq!(regions.first, [(0, 0), (3, 0)]);
        assert_eq!(regions.at(8, 1, 2), Some(0));
        assert_eq!(regions.at(8, 2, 1), None);
        assert_eq!(regions.largest(), Some(1));
    }

    #[test]
    fn largest_keeps_the_first_region_on_a_tie() {
        // Columns 0..2 | wall | 3..5 | wall | 6..8: three regions of six tiles.
        let regions = Regions::of(&split(8, &[2, 5]));
        assert_eq!(regions.count(), 3);
        assert_eq!(regions.largest(), Some(0));
        assert_eq!(Regions::of(&split(1, &[0])).largest(), None);
    }
}
