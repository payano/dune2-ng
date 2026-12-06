//! The simulation's only source of randomness: a seeded PCG32 generator.
//!
//! The world owns exactly one [`Rng`] and draws from it in a fixed order during
//! [`World::step`](crate::World::step), so every peer sees the same sequence. Never create
//! generators from anything but a seed that all peers share.

/// PCG32 (PCG-XSH-RR, 64-bit state, 32-bit output) on a fixed stream.
///
/// The whole generator state is one `u64`, readable with [`Rng::state`] for checksums and save
/// games. Deliberately not `Copy`: duplicating a generator by accident would replay its draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rng {
    state: u64,
}

impl Rng {
    const MULTIPLIER: u64 = 6_364_136_223_846_793_005;
    /// Stream 54 of the PCG reference implementation (`(54 << 1) | 1`), so the output can be
    /// checked against its published test vectors.
    const INCREMENT: u64 = (54 << 1) | 1;

    /// Creates a generator seeded like the reference `pcg32_srandom_r(seed, 54)`.
    #[must_use]
    pub fn new(seed: u64) -> Rng {
        let mut rng = Rng { state: 0 };
        rng.next_u32();
        rng.state = rng.state.wrapping_add(seed);
        rng.next_u32();
        rng
    }

    /// The full generator state. Two generators with equal state produce equal sequences.
    #[must_use]
    pub const fn state(&self) -> u64 {
        self.state
    }

    /// The next uniformly distributed `u32`. Advances the state by one step.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "PCG output permutation keeps the low 32 bits by design"
    )]
    pub fn next_u32(&mut self) -> u32 {
        let old = self.state;
        self.state = old
            .wrapping_mul(Self::MULTIPLIER)
            .wrapping_add(Self::INCREMENT);
        let xorshifted = (((old >> 18) ^ old) >> 27) as u32;
        let rotation = (old >> 59) as u32;
        xorshifted.rotate_right(rotation)
    }

    /// A uniformly distributed integer in the half-open range `[lo, hi)`, without modulo bias.
    ///
    /// Uses rejection sampling on [`Rng::next_u32`], so it consumes one or more draws; the
    /// number of draws depends only on the generator state, so it stays deterministic.
    ///
    /// # Panics
    /// If `lo >= hi`.
    pub fn range(&mut self, lo: i32, hi: i32) -> i32 {
        assert!(lo < hi, "Rng::range: empty range {lo}..{hi}");
        todo!("M1-03")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_pcg_reference_vectors() {
        // First outputs of the PCG reference demo: pcg32_srandom_r(&rng, 42, 54).
        let mut rng = Rng::new(42);
        let expected = [
            0xa15c_02b7,
            0x7b47_f409,
            0xba1d_3330,
            0x83d2_f293,
            0xbfa4_784b,
            0xcbed_606e,
        ];
        for value in expected {
            assert_eq!(rng.next_u32(), value);
        }
    }
}
