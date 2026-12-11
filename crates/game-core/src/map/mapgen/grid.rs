//! The generator's view of the map: its tile grid, and masks over it.

use alloc::vec::Vec;

use super::MOUNTAIN_RIM;

/// The map's tile grid, with sides already validated to `1..=Map::MAX_SIDE`.
#[derive(Clone, Copy)]
pub(super) struct Grid {
    pub(super) width: u32,
    pub(super) height: u32,
}

impl Grid {
    /// The number of tiles.
    pub(super) fn len(self) -> usize {
        // Both factors are at most 2^10, so this cannot overflow even a 32-bit usize.
        self.width as usize * self.height as usize
    }

    /// Every tile's coordinates in row-major order, matching the map's layer layout.
    pub(super) fn coords(self) -> impl Iterator<Item = (i32, i32)> {
        let [width, height] = [self.width, self.height].map(u32::cast_signed);
        (0..height).flat_map(move |y| (0..width).map(move |x| (x, y)))
    }

    /// For every tile, its Chebyshev distance to the nearest tile outside `inside`, capped at
    /// [`MOUNTAIN_RIM`]: 0 outside, 1 next to the outside (diagonals included), and so on. Tiles
    /// beyond the map edge do not count as outside.
    ///
    /// A two-pass chamfer transform: the forward pass carries distances from the west and north,
    /// the backward pass from the east and south, which together cover all eight neighbours.
    pub(super) fn rim_distance(self, inside: &[bool]) -> Vec<u8> {
        let (width, height) = (self.width as usize, self.height as usize);
        let mut distance: Vec<u8> = inside
            .iter()
            .map(|&inside| if inside { MOUNTAIN_RIM } else { 0 })
            .collect();
        // Lowers tile `i` to one more than its neighbour `j`. Distances never exceed
        // MOUNTAIN_RIM, so the `+ 1` cannot overflow.
        let relax = |distance: &mut [u8], i: usize, j: usize| {
            distance[i] = distance[i].min(distance[j] + 1);
        };
        for y in 0..height {
            for x in 0..width {
                let i = y * width + x;
                if x > 0 {
                    relax(&mut distance, i, i - 1);
                }
                if y > 0 {
                    let north = i - width;
                    relax(&mut distance, i, north);
                    if x > 0 {
                        relax(&mut distance, i, north - 1);
                    }
                    if x + 1 < width {
                        relax(&mut distance, i, north + 1);
                    }
                }
            }
        }
        for y in (0..height).rev() {
            for x in (0..width).rev() {
                let i = y * width + x;
                if x + 1 < width {
                    relax(&mut distance, i, i + 1);
                }
                if y + 1 < height {
                    let south = i + width;
                    relax(&mut distance, i, south);
                    if x + 1 < width {
                        relax(&mut distance, i, south + 1);
                    }
                    if x > 0 {
                        relax(&mut distance, i, south - 1);
                    }
                }
            }
        }
        distance
    }

    /// `mask` opened by one tile: a tile stays set if it lies in some fully set 3×3 block.
    /// Removes specks and strips under three tiles wide, keeps everything else. Tiles beyond
    /// the map edge count as set, so regions running off the map keep their edge tiles.
    pub(super) fn open(self, mask: &[bool]) -> Vec<bool> {
        let (width, height) = (self.width.cast_signed(), self.height.cast_signed());
        let at = |m: &[bool], x: i32, y: i32| {
            #[expect(clippy::cast_sign_loss, reason = "checked to be on the map")]
            let inside =
                (x >= 0 && y >= 0 && x < width && y < height).then(|| m[(y * width + x) as usize]);
            inside.unwrap_or(true)
        };
        let block =
            |x: i32, y: i32| (-1..=1).flat_map(move |dy| (-1..=1).map(move |dx| (x + dx, y + dy)));
        let eroded: Vec<bool> = self
            .coords()
            .map(|(x, y)| block(x, y).all(|(nx, ny)| at(mask, nx, ny)))
            .collect();
        // Off-map tiles count as not eroded here: only real blocks spread.
        self.coords()
            .map(|(x, y)| {
                block(x, y).any(|(nx, ny)| {
                    nx >= 0 && ny >= 0 && nx < width && ny < height && at(&eroded, nx, ny)
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rng;
    use alloc::string::String;

    #[test]
    fn rim_distance_matches_brute_force() {
        let mut rng = Rng::new(99);
        for (width, height) in [(1, 1), (1, 9), (9, 1), (7, 5), (16, 16)] {
            let grid = Grid { width, height };
            let coords = || (0..height).flat_map(move |y| (0..width).map(move |x| (x, y)));
            for density in [0, 50, 80, 95, 100] {
                let inside: Vec<bool> = coords().map(|_| rng.range(0, 100) < density).collect();
                let distance = grid.rim_distance(&inside);
                for (i, (x, y)) in coords().enumerate() {
                    // Chebyshev distance to the nearest outside tile by exhaustive search,
                    // capped like rim_distance.
                    let nearest = coords()
                        .zip(&inside)
                        .filter(|&(_, &inside)| !inside)
                        .map(|((ox, oy), _)| ox.abs_diff(x).max(oy.abs_diff(y)))
                        .min()
                        .map_or(MOUNTAIN_RIM, |d| {
                            u8::try_from(d.min(u32::from(MOUNTAIN_RIM))).unwrap()
                        });
                    assert_eq!(distance[i], nearest, "({x}, {y}) in {width}x{height}");
                }
            }
        }
    }

    #[test]
    fn open_removes_specks_and_thin_strips() {
        let grid = Grid {
            width: 8,
            height: 5,
        };
        let rows = [
            "#.....##", //
            "...###.#", //
            "##.###..", //
            "...###.#", //
            ".......#",
        ];
        let mask: Vec<bool> = rows
            .iter()
            .flat_map(|row| row.bytes().map(|b| b == b'#'))
            .collect();
        let opened: Vec<String> = grid
            .open(&mask)
            .chunks(8)
            .map(|row| row.iter().map(|&set| if set { '#' } else { '.' }).collect())
            .collect();
        // The 3×3 block survives; the speck, the 2-wide strip and the 1-wide column at the
        // east edge go, although tiles beyond the edge count as set.
        assert_eq!(
            opened,
            ["........", "...###..", "...###..", "...###..", "........"]
        );

        // A full map stays full: off-map tiles count as set while eroding.
        let full = Grid {
            width: 2,
            height: 2,
        };
        assert_eq!(full.open(&[true; 4]), [true; 4]);
    }
}
