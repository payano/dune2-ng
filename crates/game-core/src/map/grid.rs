//! Row-major tile indexing shared by the per-tile layers (map, relief, vision, mapgen).
//!
//! Map sides are at most [`Map::MAX_SIDE`](crate::Map::MAX_SIDE), so every in-bounds index
//! fits a `usize` and is worked out without casts that could lose a sign or wrap.

/// The row-major index of tile `(x, y)` on a `width`×`height` grid, or `None` off it.
#[inline]
pub(crate) fn index(width: i32, height: i32, x: i32, y: i32) -> Option<usize> {
    ((0..width).contains(&x) && (0..height).contains(&y)).then(|| {
        // Both coordinates are non-negative here, so `unsigned_abs` is the value itself.
        y.unsigned_abs() as usize * width.unsigned_abs() as usize + x.unsigned_abs() as usize
    })
}

/// The tile at row-major index `i` on a grid `width` wide: the inverse of [`index`].
#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    reason = "indices into a grid of at most Map::MAX_SIDE² = 2^20 tiles fit an i32"
)]
pub(crate) fn tile_at(width: i32, i: usize) -> (i32, i32) {
    let i = i as i32;
    (i % width, i / width)
}

/// The number of tiles on a `width`×`height` grid; 0 for a non-positive side.
#[inline]
pub(crate) fn len(width: i32, height: i32) -> usize {
    if width <= 0 || height <= 0 {
        return 0;
    }
    width.unsigned_abs() as usize * height.unsigned_abs() as usize
}

/// Stops the game for a tile (or corner) a caller passed off a `width`×`height` grid. This is
/// the documented `# Panics` precondition of the public per-tile setters, as an out-of-range
/// slice index is: an editor or generator bug, never bad map data (loaders check sizes first).
#[cold]
#[track_caller]
#[expect(
    clippy::panic,
    reason = "callers document this precondition under `# Panics`"
)]
pub(crate) fn off_grid(what: &str, (x, y): (i32, i32), (width, height): (i32, i32)) -> ! {
    panic!("{what} ({x}, {y}) outside the {width}x{height} grid")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_is_row_major() {
        assert_eq!(index(4, 3, 0, 0), Some(0));
        assert_eq!(index(4, 3, 3, 0), Some(3));
        assert_eq!(index(4, 3, 0, 1), Some(4));
        assert_eq!(index(4, 3, 3, 2), Some(11));
    }

    #[test]
    fn index_is_none_off_the_grid() {
        for (x, y) in [(-1, 0), (0, -1), (4, 0), (0, 3), (i32::MIN, i32::MAX)] {
            assert_eq!(index(4, 3, x, y), None, "({x}, {y})");
        }
    }

    #[test]
    fn tile_at_undoes_index() {
        for (x, y) in [(0, 0), (3, 0), (0, 1), (3, 2)] {
            assert_eq!(index(4, 3, x, y).map(|i| tile_at(4, i)), Some((x, y)));
        }
    }

    #[test]
    fn len_counts_tiles() {
        assert_eq!(len(4, 3), 12);
        assert_eq!(len(0, 3), 0);
        assert_eq!(len(4, -1), 0);
    }

    #[test]
    #[should_panic(expected = "tile (5, 1) outside the 4x3 grid")]
    fn off_grid_names_the_tile_and_grid() {
        off_grid("tile", (5, 1), (4, 3));
    }
}
