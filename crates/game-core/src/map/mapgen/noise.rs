//! The generator's noise fields.
//!
//! Each field is fractal value noise (fBm): octaves of hashed lattice values, interpolated with
//! smoothstep weights in 16.16 fixed point, each octave half the period and half the weight of
//! the previous one. Lattice values are a pure integer hash of (seed, layer, octave, lattice
//! point), so no generator state threads through the loops. Every octave's lattice is shifted by
//! its own seeded offset, so the lattice lines of different octaves never coincide; that hides
//! the axis-aligned grid plain value noise tends to show. Feature sizes scale with the map up to
//! a cap, so small maps hold a few plateaus and large maps more of them rather than bigger ones.

use alloc::vec::Vec;

use super::Grid;

/// A bijective 64-bit mix with full avalanche (the `SplitMix64` finaliser).
pub(super) const fn mix64(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// The largest value of a noise field; the smallest is 0.
pub(super) const NOISE_MAX: u32 = 0xffff;

/// Fractional bits of lattice positions and interpolation weights.
const FRAC_BITS: u32 = 16;

/// `1.0` in lattice-position fixed point.
const ONE: u64 = 1 << FRAC_BITS;

/// Fractional bits of an octave's per-half-tile step. Finer than [`FRAC_BITS`] so the rounding
/// of the step itself stays below one position unit across the whole map.
const STEP_BITS: u32 = 32;

/// The finest octave period, in tiles. Finer octaves would add per-tile speckle, not shape.
const MIN_PERIOD: u32 = 3;

/// The most octaves a field may have. Octave weights are `2^(octaves - 1)` down to 1, so a
/// weighted sum of noise values stays below `2^MAX_OCTAVES * NOISE_MAX < 2^21`.
const MAX_OCTAVES: u32 = 5;

impl Grid {
    /// The period of the coarsest noise octave, in tiles: a quarter of the longer side, so a map
    /// holds a handful of large features, but no coarser than 40 tiles so large maps get more
    /// features rather than bigger ones.
    fn feature_period(self) -> u32 {
        (self.width.max(self.height) / 4).clamp(MIN_PERIOD, 40)
    }

    /// The centre of tile `(x, y)` along the axes of a field lying in `orientation`, in half
    /// tiles so it stays an integer. Below `2^13` on every axis.
    fn half_position(self, orientation: Orientation, x: u32, y: u32) -> [u32; 2] {
        let (hx, hy) = (2 * x + 1, 2 * y + 1);
        match orientation {
            Orientation::Axes => [hx, hy],
            // Rotated by 45° and scaled by √2; adding 2 · height keeps the second axis
            // non-negative.
            Orientation::Diagonal => [hx + hy, hx + 2 * self.height - hy],
        }
    }

    /// The largest [`Grid::half_position`] on each axis.
    fn half_extent(self, orientation: Orientation) -> [u32; 2] {
        match orientation {
            Orientation::Axes => [2 * self.width - 1, 2 * self.height - 1],
            Orientation::Diagonal => [2 * (self.width + self.height - 1); 2],
        }
    }

    /// `field` at every tile centre, row-major.
    pub(super) fn sample(self, field: &Fbm) -> Vec<u32> {
        let mut values = Vec::with_capacity(self.len());
        for y in 0..self.height {
            for x in 0..self.width {
                values.push(field.sample(self.half_position(field.orientation, x, y)));
            }
        }
        values
    }
}

/// The noise fields of one map, and the tie-break salt of its rankings.
pub(super) struct Fields {
    pub(super) elevation: Fbm,
    pub(super) ridge: Fbm,
    pub(super) dunes: Fbm,
    pub(super) ore: Fbm,
    pub(super) salt: u32,
    /// Orders the ramp sites.
    pub(super) ramp_seed: u64,
}

impl Fields {
    /// Seeds every field of a map on `grid` from `seed`. Feature sizes follow
    /// [`Grid::feature_period`].
    pub(super) fn new(seed: u64, grid: Grid) -> Fields {
        let period = grid.feature_period();
        let layer_seed = |layer: u64| mix64(seed ^ mix64(layer));
        let field = |layer: u64, period: [u32; 2], octaves: u32, orientation: Orientation| {
            let extent = grid.half_extent(orientation);
            Fbm::new(layer_seed(layer), period, octaves, orientation, extent)
        };
        Fields {
            elevation: field(1, [period; 2], 5, Orientation::Axes),
            ridge: field(2, [period / 2; 2], 2, Orientation::Axes),
            dunes: field(3, [period, period / 2], 3, Orientation::Diagonal),
            ore: field(4, [period / 2; 2], 2, Orientation::Axes),
            salt: (layer_seed(5) >> 32) as u32,
            ramp_seed: layer_seed(6),
        }
    }
}

/// How a field's lattice lies on the map.
#[derive(Clone, Copy)]
enum Orientation {
    /// Lattice axes follow the map axes.
    Axes,
    /// Lattice axes follow the map diagonals, so a stretched field does not line up with the
    /// map edges.
    Diagonal,
}

/// A fractal value-noise field: octaves of lattice noise, each with half the period and half the
/// weight of the one before. Values lie in `0..=NOISE_MAX`.
pub(super) struct Fbm {
    orientation: Orientation,
    octaves: Vec<Octave>,
}

impl Fbm {
    /// A field seeded from `seed` whose first octave has lattice `period` (tiles, per axis), with
    /// up to `octaves` octaves, to be sampled at half-tile positions up to `extent`. Octaves
    /// finer than [`MIN_PERIOD`] are left out, but the first is always kept (with each period at
    /// least 1).
    ///
    /// # Panics
    /// If `octaves` is outside `1..=MAX_OCTAVES`.
    fn new(
        seed: u64,
        period: [u32; 2],
        octaves: u32,
        orientation: Orientation,
        extent: [u32; 2],
    ) -> Fbm {
        assert!(
            (1..=MAX_OCTAVES).contains(&octaves),
            "Fbm::new: {octaves} octaves"
        );
        let octaves = (0..octaves)
            .map(|o| (o, period.map(|p| (p >> o).max(1))))
            .take_while(|&(o, [pu, pv])| o == 0 || pu.min(pv) >= MIN_PERIOD)
            .map(|(o, period)| {
                let weight = 1 << (octaves - 1 - o);
                Octave::new(mix64(seed ^ mix64(u64::from(o))), period, weight, extent)
            })
            .collect();
        Fbm {
            orientation,
            octaves,
        }
    }

    /// The field at half-tile position `half` (along the field's own axes).
    fn sample(&self, half: [u32; 2]) -> u32 {
        // The weighted sum stays below 2^21 (see MAX_OCTAVES), and `total` is at least 1.
        let (sum, total) = self.octaves.iter().fold((0, 0), |(sum, total), octave| {
            (
                sum + octave.weight * octave.sample(half),
                total + octave.weight,
            )
        });
        sum / total
    }
}

/// One octave of an [`Fbm`]: hashed lattice values interpolated with smoothstep weights.
struct Octave {
    /// Lattice cells per half tile along each axis, in fixed point with [`STEP_BITS`]
    /// fractional bits: at most `2^(STEP_BITS - 1)`, for a period of one tile.
    step: [u64; 2],
    /// Lattice shift along each axis, 16.16 cells.
    offset: [u64; 2],
    weight: u32,
    /// The first lattice cell the octave's extent touches on each axis.
    origin: [u64; 2],
    /// Lattice points per row of `lattice`.
    columns: u64,
    /// The value of every lattice point from `origin` to one past the extent, row-major. Only a
    /// cache: each entry is the [`lattice_hash`] of its point, so hashing on demand would give
    /// the same field, just several times slower.
    lattice: Vec<u16>,
}

impl Octave {
    /// An octave with lattice `period` (tiles, per axis, at least 1) and fBm `weight`, seeded from
    /// `seed`, to be sampled at half-tile positions up to `extent`.
    fn new(seed: u64, period: [u32; 2], weight: u32, extent: [u32; 2]) -> Octave {
        let offset = mix64(!seed);
        let mut octave = Octave {
            // One half tile is `1 / (2 * period)` cells.
            step: period.map(|p| (1 << STEP_BITS) / (2 * u64::from(p))),
            // 16.16 offsets of up to 2^16 cells: octaves never share lattice lines, and lattice
            // coordinates stay below 2^17.
            offset: [offset & 0xffff_ffff, offset >> 32],
            weight,
            origin: [0; 2],
            columns: 0,
            lattice: Vec::new(),
        };
        // Positions grow with `half`, so half positions 0 and `extent` bound the cells sampled;
        // interpolation also reads the next point on each axis.
        let [first_u, first_v] = [0, 1].map(|axis| octave.position(axis, 0) >> FRAC_BITS);
        let [last_u, last_v] =
            [0, 1].map(|axis| (octave.position(axis, extent[axis]) >> FRAC_BITS) + 1);
        octave.origin = [first_u, first_v];
        octave.columns = last_u - first_u + 1;
        octave.lattice = (first_v..=last_v)
            .flat_map(|v| (first_u..=last_u).map(move |u| lattice_hash(seed, u, v)))
            .collect();
        octave
    }

    /// Half-tile coordinate `half` on `axis` as a 16.16 lattice position. `half` is below 2^13,
    /// so the product stays below 2^44.
    fn position(&self, axis: usize, half: u32) -> u64 {
        ((u64::from(half) * self.step[axis]) >> (STEP_BITS - FRAC_BITS)) + self.offset[axis]
    }

    /// The octave at half-tile position `half`, in `0..=NOISE_MAX`.
    fn sample(&self, half: [u32; 2]) -> u32 {
        let [(u, weight_u), (v, weight_v)] = [0, 1].map(|axis| {
            let position = self.position(axis, half[axis]);
            let cell = (position >> FRAC_BITS) - self.origin[axis];
            (cell, smoothstep(position & (ONE - 1)))
        });
        let corner = |index: u64| u64::from(self.lattice[lattice_index(index)]);
        let top_left = v * self.columns + u;
        let bottom_left = top_left + self.columns;
        let top = lerp(corner(top_left), corner(top_left + 1), weight_u);
        let bottom = lerp(corner(bottom_left), corner(bottom_left + 1), weight_u);
        narrow(lerp(top, bottom, weight_v))
    }
}

/// The value of lattice point `(u, v)` of the octave seeded with `seed`, in `0..=NOISE_MAX`.
/// Coordinates are below 2^32, so packing them into one word is injective.
const fn lattice_hash(seed: u64, u: u64, v: u64) -> u16 {
    (mix64(seed ^ (u << 32 | v)) >> 48) as u16
}

/// Converts an index into an octave's lattice table.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a lattice table has fewer points than the largest map has tiles, 2^20"
)]
const fn lattice_index(index: u64) -> usize {
    index as usize
}

/// Smoothstep `3t² − 2t³` of a 16.16 fraction `t` in `0..ONE`, as a 16.16 weight in `0..=ONE`.
/// The product is below `2^32 · 3 · 2^16 < 2^50`.
const fn smoothstep(t: u64) -> u64 {
    (t * t * (3 * ONE - 2 * t)) >> (2 * FRAC_BITS)
}

/// Blends `a` towards `b` by 16.16 weight `w` in `0..=ONE`. With `a` and `b` in
/// `0..=NOISE_MAX`, the result is too, and the sum below stays under 2^32.
const fn lerp(a: u64, b: u64, w: u64) -> u64 {
    (a * (ONE - w) + b * w) >> FRAC_BITS
}

/// Narrows a noise value (at most [`NOISE_MAX`]) to `u32`.
#[expect(
    clippy::cast_possible_truncation,
    reason = "noise values are at most NOISE_MAX"
)]
const fn narrow(value: u64) -> u32 {
    debug_assert!(value <= NOISE_MAX as u64, "noise value out of range");
    value as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothstep_and_lerp_stay_in_range() {
        assert_eq!(smoothstep(0), 0);
        assert_eq!(smoothstep(ONE / 2), ONE / 2);
        let mut previous = 0;
        for t in 0..ONE {
            let s = smoothstep(t);
            assert!(previous <= s && s <= ONE, "smoothstep({t}) = {s}");
            previous = s;
        }
        let max = u64::from(NOISE_MAX);
        for w in [0, 1, ONE / 3, ONE / 2, ONE - 1, ONE] {
            assert_eq!(lerp(max, max, w), max);
            assert_eq!(lerp(0, 0, w), 0);
            assert!(lerp(0, max, w) <= max);
        }
        assert_eq!(lerp(100, 300, 0), 100);
        assert_eq!(lerp(100, 300, ONE), 300);
        assert_eq!(lerp(100, 300, ONE / 2), 200);
    }

    #[test]
    fn noise_is_smooth_and_spans_its_range() {
        // One octave of period P changes by at most 1.5 · NOISE_MAX / P per tile: smoothstep's
        // steepest slope is 1.5 lattice values per cell. Allow 2 for fixed-point rounding.
        let period = 16;
        let limit = 3 * NOISE_MAX / (2 * period) + 2;
        let grid = Grid {
            width: 200,
            height: 120,
        };
        let width = 200;
        for seed in 0..4 {
            let extent = grid.half_extent(Orientation::Axes);
            let values = grid.sample(&Fbm::new(seed, [period; 2], 1, Orientation::Axes, extent));
            assert!(values.iter().all(|&v| v <= NOISE_MAX));
            assert!(values.iter().any(|&v| v < NOISE_MAX / 4));
            assert!(values.iter().any(|&v| v > NOISE_MAX / 4 * 3));
            for (i, &value) in values.iter().enumerate() {
                let east = (i % width + 1 < width).then(|| i + 1);
                let south = values.get(i + width).map(|_| i + width);
                for j in [east, south].into_iter().flatten() {
                    assert!(value.abs_diff(values[j]) <= limit, "seed {seed}, tile {i}");
                }
            }
        }
    }
}
