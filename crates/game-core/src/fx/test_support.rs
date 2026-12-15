//! Helpers shared by the [`Fx`](super::Fx) and [`FxVec`](super::FxVec) tests.

use super::Fx;

/// `SplitMix64`: a tiny deterministic generator, so property tests need no external crates
/// and do not depend on the simulation's `Rng`.
pub(super) struct TestRng(pub(super) u64);

impl TestRng {
    pub(super) fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Any `i32`, uniformly.
    pub(super) fn raw(&mut self) -> i32 {
        u32::try_from(self.next_u64() >> 32).unwrap().cast_signed()
    }

    /// A value in `lo..=hi` (the modulo bias is irrelevant here).
    pub(super) fn range(&mut self, lo: i32, hi: i32) -> i32 {
        let span = u64::try_from(i64::from(hi) - i64::from(lo)).unwrap() + 1;
        let offset = i64::try_from(self.next_u64() % span).unwrap();
        i32::try_from(i64::from(lo) + offset).unwrap()
    }

    /// A raw value whose magnitude is spread over all scales from 1 raw unit up to
    /// `2^max_bits`, so tiny and huge values are both well represented.
    pub(super) fn log_scaled(&mut self, max_bits: u32) -> i32 {
        let bits = u32::try_from(self.next_u64() % u64::from(max_bits + 1)).unwrap();
        let limit = i32::try_from((1_i64 << bits) - 1).unwrap();
        self.range(0, limit)
    }
}

/// Raw values around every boundary where rounding or overflow behaviour changes.
pub(super) const EDGE_RAWS: [i32; 15] = [
    0,
    1,
    -1,
    2,
    -2,
    0x7FFF,
    0x8000,
    -0x8000,
    0xFFFF,
    0x1_0000,
    -0x1_0000,
    0x1_0001,
    -0x1_0001,
    i32::MAX,
    i32::MIN,
];

/// Raw units per tile, for building positions.
pub(super) const TILE: i32 = 1 << Fx::FRAC_BITS;
