//! Footprints: the rectangles of tiles buildings cover.

/// A rectangle of tiles: origin (north-west) and size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Footprint {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Footprint {
    pub(crate) const fn new((x, y): (i32, i32), (w, h): (i32, i32)) -> Footprint {
        Footprint { x, y, w, h }
    }

    pub(crate) const fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    /// Every tile, row-major.
    pub(crate) fn tiles(self) -> impl Iterator<Item = (i32, i32)> {
        (self.y..self.y + self.h).flat_map(move |y| (self.x..self.x + self.w).map(move |x| (x, y)))
    }

    /// Tiles of empty space between `self` and `other` (Chebyshev): `0` if they touch at an
    /// edge or corner or overlap.
    pub(crate) fn gap(self, other: Footprint) -> i32 {
        let dx = (other.x - (self.x + self.w)).max(self.x - (other.x + other.w));
        let dy = (other.y - (self.y + self.h)).max(self.y - (other.y + other.h));
        dx.max(dy).max(0)
    }
}

#[cfg(test)]
mod tests {
    use super::Footprint;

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
}
