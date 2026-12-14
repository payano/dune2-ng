//! Footprints: the rectangles of tiles buildings cover.

use crate::fx::{Fx, FxVec};

/// A rectangle of tiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Footprint {
    /// Its north-west tile.
    pub origin: (i32, i32),
    /// Its width and height in tiles.
    pub size: (i32, i32),
}

impl Footprint {
    /// The footprint with its north-west tile at `origin`, `size` tiles wide and high.
    #[must_use]
    pub const fn new(origin: (i32, i32), size: (i32, i32)) -> Footprint {
        Footprint { origin, size }
    }

    /// Whether tile `(x, y)` lies on it.
    #[must_use]
    pub const fn contains(self, x: i32, y: i32) -> bool {
        let ((x0, y0), (w, h)) = (self.origin, self.size);
        x >= x0 && y >= y0 && x < x0 + w && y < y0 + h
    }

    /// Every tile, row-major.
    pub fn tiles(self) -> impl Iterator<Item = (i32, i32)> {
        let ((x0, y0), (w, h)) = (self.origin, self.size);
        (y0..y0 + h).flat_map(move |y| (x0..x0 + w).map(move |x| (x, y)))
    }

    /// The tiles around it, touching at an edge or corner, row-major; some may be off the map.
    pub fn ring(self) -> impl Iterator<Item = (i32, i32)> {
        let ((x, y), (w, h)) = (self.origin, self.size);
        Footprint::new((x - 1, y - 1), (w + 2, h + 2))
            .tiles()
            .filter(move |&(x, y)| !self.contains(x, y))
    }

    /// Its exact centre, in tile units.
    #[must_use]
    pub fn centre(self) -> FxVec {
        let axis = |origin: i32, size: i32| Fx::from_ratio(2 * origin + size, 2);
        FxVec::new(
            axis(self.origin.0, self.size.0),
            axis(self.origin.1, self.size.1),
        )
    }

    /// The tile at its centre; for an even side, the one just past the middle.
    #[must_use]
    pub const fn middle_tile(self) -> (i32, i32) {
        (
            self.origin.0 + self.size.0 / 2,
            self.origin.1 + self.size.1 / 2,
        )
    }

    /// Tiles of empty space between `self` and `other` (Chebyshev): `0` if they touch at an
    /// edge or corner or overlap.
    #[must_use]
    pub fn gap(self, other: Footprint) -> i32 {
        let axis =
            |a: i32, a_size: i32, b: i32, b_size: i32| (b - (a + a_size)).max(a - (b + b_size));
        let dx = axis(self.origin.0, self.size.0, other.origin.0, other.size.0);
        let dy = axis(self.origin.1, self.size.1, other.origin.1, other.size.1);
        dx.max(dy).max(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    #[test]
    fn gaps_between_footprints() {
        let a = Footprint::new((2, 2), (3, 2));
        assert_eq!(a.gap(Footprint::new((5, 2), (1, 1))), 0, "touching east");
        assert_eq!(a.gap(Footprint::new((5, 4), (1, 1))), 0, "touching corner");
        assert_eq!(a.gap(Footprint::new((6, 2), (1, 1))), 1);
        assert_eq!(a.gap(Footprint::new((0, 0), (1, 1))), 1, "north-west");
        assert_eq!(a.gap(Footprint::new((3, 7), (2, 2))), 3, "south");
        assert_eq!(a.gap(Footprint::new((3, 2), (1, 1))), 0, "overlap");
        assert_eq!(a.gap(Footprint::new((9, 9), (1, 1))), 5);
        assert!(a.contains(4, 3) && !a.contains(5, 3) && !a.contains(2, 4));
        assert_eq!(a.tiles().count(), 6);
        assert_eq!(a.tiles().next(), Some((2, 2)));
    }

    #[test]
    fn centres_are_exact_and_middle_tiles_round_down() {
        assert_eq!(
            Footprint::new((5, 2), (1, 1)).centre(),
            FxVec::tile_center(5, 2)
        );
        let wide = Footprint::new((0, 0), (3, 2));
        assert_eq!(wide.centre(), FxVec::new(Fx::from_ratio(3, 2), Fx::ONE));
        assert_eq!(wide.middle_tile(), (1, 1));
    }

    #[test]
    fn the_ring_is_the_tiles_touching_a_footprint() {
        let ring: Vec<_> = Footprint::new((1, 1), (2, 1)).ring().collect();
        let expected = [
            (0, 0),
            (1, 0),
            (2, 0),
            (3, 0),
            (0, 1),
            (3, 1),
            (0, 2),
            (1, 2),
            (2, 2),
            (3, 2),
        ];
        assert_eq!(ring, expected);
    }
}
