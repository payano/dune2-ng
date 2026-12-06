//! Coordinate hashing and value noise for procedural pixel art.
//!
//! Everything here is a pure function of its arguments, so generated art depends only on the
//! map, never on time or call order. This is client-side presentation: it uses floats and is
//! not part of the deterministic simulation.

/// A well-mixed 32-bit hash of a 2D integer coordinate and a `salt` that selects an
/// independent stream (one per texture layer).
#[must_use]
pub fn hash(x: i32, y: i32, salt: u32) -> u32 {
    let mut h = x.cast_unsigned().wrapping_mul(0x8DA6_B343)
        ^ y.cast_unsigned().wrapping_mul(0xD816_3841)
        ^ salt.wrapping_mul(0xCB1A_B31F);
    // Finaliser from "Prospecting for hash functions" (lowbias32): full avalanche on all bits.
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846C_A68B);
    h ^= h >> 16;
    h
}

/// [`hash`] mapped to `[0, 1)`.
#[must_use]
pub fn unit(x: i32, y: i32, salt: u32) -> f32 {
    // The top 24 bits fit an f32 mantissa exactly, so the result is uniform and below 1.
    const SCALE: f32 = 1.0 / (1u32 << 24) as f32;
    (hash(x, y, salt) >> 8) as f32 * SCALE
}

/// Smooth value noise in `[0, 1]` at pixel `(x, y)`, with random values on a lattice of
/// `cell`-pixel squares, blended with a smoothstep. Continuous across cell borders, so it
/// makes soft patches, wobbles and contour lines.
///
/// # Panics
/// If `cell` is not positive.
#[must_use]
pub fn value(x: i32, y: i32, cell: i32, salt: u32) -> f32 {
    assert!(cell > 0, "noise::value: cell size {cell} must be positive");
    let (cx, cy) = (x.div_euclid(cell), y.div_euclid(cell));
    let inv_cell = 1.0 / cell as f32;
    let tx = smoothstep(x.rem_euclid(cell) as f32 * inv_cell);
    let ty = smoothstep(y.rem_euclid(cell) as f32 * inv_cell);
    let top = lerp(unit(cx, cy, salt), unit(cx + 1, cy, salt), tx);
    let bottom = lerp(unit(cx, cy + 1, salt), unit(cx + 1, cy + 1, salt), tx);
    lerp(top, bottom, ty)
}

/// The Voronoi cell around a pixel: see [`cellular`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    /// Lattice coordinate of the cell's seed point; identifies the cell.
    pub id: (i32, i32),
    /// Distance in pixels from the pixel to the nearest border with another cell.
    pub border_distance: f32,
}

/// The Voronoi cell containing pixel `(x, y)`, for seed points placed randomly in each
/// `cell`-pixel lattice square. Cells look like irregular plates; borders like cracks.
///
/// # Panics
/// If `cell` is not positive.
#[must_use]
pub fn cellular(x: i32, y: i32, cell: i32, salt: u32) -> Cell {
    assert!(
        cell > 0,
        "noise::cellular: cell size {cell} must be positive"
    );
    let (cx, cy) = (x.div_euclid(cell), y.div_euclid(cell));
    let pixel = (x as f32 + 0.5, y as f32 + 0.5);
    let seed = |sx: i32, sy: i32| {
        let jitter = |axis_salt: u32| unit(sx, sy, salt ^ axis_salt) * cell as f32;
        (
            (sx * cell) as f32 + jitter(0),
            (sy * cell) as f32 + jitter(0x9E37_79B9),
        )
    };
    let distance_sq = |(px, py): (f32, f32)| (px - pixel.0).powi(2) + (py - pixel.1).powi(2);

    // The usual 3×3 search: a seed two squares away is nearer only in rare corner cases,
    // which shift a border slightly but deterministically.
    let ids: [(i32, i32); 9] =
        std::array::from_fn(|i| (cx + i as i32 % 3 - 1, cy + i as i32 / 3 - 1));
    let seeds = ids.map(|(sx, sy)| seed(sx, sy));
    let distances = seeds.map(distance_sq);
    let nearest = (0..seeds.len())
        .min_by(|&a, &b| distances[a].total_cmp(&distances[b]))
        .expect("nine seeds");
    // Distance to the bisector between the nearest seed and each other one.
    let border_distance = (0..seeds.len())
        .filter(|&i| i != nearest)
        .map(|i| {
            let (dx, dy) = (seeds[i].0 - seeds[nearest].0, seeds[i].1 - seeds[nearest].1);
            (distances[i] - distances[nearest]) / (2.0 * (dx * dx + dy * dy).sqrt())
        })
        .fold(f32::INFINITY, f32::min);
    Cell {
        id: ids[nearest],
        border_distance,
    }
}

/// Linear interpolation from `a` (at `t = 0`) to `b` (at `t = 1`).
#[must_use]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn smoothstep(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_a_pure_function() {
        assert_eq!(hash(12, -7, 3), hash(12, -7, 3));
        assert_eq!(
            hash(i32::MIN, i32::MAX, u32::MAX),
            hash(i32::MIN, i32::MAX, u32::MAX)
        );
    }

    #[test]
    fn hash_separates_coordinates_and_salts() {
        let base = hash(5, 9, 1);
        assert_ne!(base, hash(9, 5, 1), "x and y must not be interchangeable");
        assert_ne!(base, hash(6, 9, 1));
        assert_ne!(base, hash(5, 10, 1));
        assert_ne!(base, hash(5, 9, 2));
    }

    #[test]
    fn unit_is_in_range_and_roughly_uniform() {
        const SIDE: i32 = 128;
        const BUCKETS: usize = 8;
        let mut counts = [0u32; BUCKETS];
        for y in 0..SIDE {
            for x in 0..SIDE {
                let u = unit(x, y, 7);
                assert!((0.0..1.0).contains(&u), "unit({x}, {y}) = {u}");
                counts[(u * BUCKETS as f32) as usize] += 1;
            }
        }
        let expected = (SIDE * SIDE) as f32 / BUCKETS as f32;
        for (bucket, &count) in counts.iter().enumerate() {
            let deviation = (count as f32 - expected).abs() / expected;
            assert!(deviation < 0.05, "bucket {bucket}: {count} vs {expected}");
        }
    }

    #[test]
    fn value_matches_lattice_at_cell_corners() {
        for (x, y) in [(0i32, 0i32), (8, 16), (-8, -24), (800, -8)] {
            let expected = unit(x.div_euclid(8), y.div_euclid(8), 4);
            assert_eq!(value(x, y, 8, 4), expected, "({x}, {y})");
        }
    }

    #[test]
    fn value_is_bounded_and_continuous() {
        const CELL: i32 = 6;
        // Smoothstep's slope peaks at 1.5, so a one-pixel step changes the value by at most
        // 1.5 / CELL of the full range.
        let max_step = 1.5 / CELL as f32 + 1e-6;
        for y in -20..20 {
            for x in -20..20 {
                let v = value(x, y, CELL, 11);
                assert!((0.0..=1.0).contains(&v), "value({x}, {y}) = {v}");
                assert!(
                    (v - value(x + 1, y, CELL, 11)).abs() <= max_step,
                    "({x}, {y}) east"
                );
                assert!(
                    (v - value(x, y + 1, CELL, 11)).abs() <= max_step,
                    "({x}, {y}) south"
                );
            }
        }
    }

    #[test]
    #[should_panic(expected = "cell size 0 must be positive")]
    fn value_rejects_empty_cells() {
        let _ = value(0, 0, 0, 0);
    }

    #[test]
    fn cellular_splits_the_plane_into_plates() {
        const CELL: i32 = 10;
        let mut ids = Vec::new();
        for y in -30..30 {
            for x in -30..30 {
                let here = cellular(x, y, CELL, 9);
                assert!(here.border_distance >= 0.0, "({x}, {y}): {here:?}");
                assert_eq!(here, cellular(x, y, CELL, 9));
                // A pixel whose neighbour lies in another cell is near the border between them.
                let east = cellular(x + 1, y, CELL, 9);
                if east.id != here.id {
                    assert!(here.border_distance <= 1.0, "({x}, {y}): {here:?}");
                }
                ids.push(here.id);
            }
        }
        ids.sort_unstable();
        ids.dedup();
        // 60×60 pixels hold about 36 cells of 10×10.
        assert!((20..=60).contains(&ids.len()), "{} cells", ids.len());
    }

    #[test]
    #[should_panic(expected = "cell size -1 must be positive")]
    fn cellular_rejects_empty_cells() {
        let _ = cellular(0, 0, -1, 0);
    }

    #[test]
    fn lerp_hits_both_ends() {
        assert_eq!(lerp(2.0, 6.0, 0.0), 2.0);
        assert_eq!(lerp(2.0, 6.0, 1.0), 6.0);
        assert_eq!(lerp(2.0, 6.0, 0.25), 3.0);
    }
}
