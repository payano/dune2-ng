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
    /// number of draws depends only on the generator state, so it stays deterministic. Every
    /// span up to the full `i32::MIN..i32::MAX` is supported.
    ///
    /// The mapping from draws to results is part of the determinism contract (replays and save
    /// games depend on it): changing the algorithm changes every game.
    ///
    /// # Algorithm
    /// Lemire's multiply-shift with rejection ("Fast Random Integer Generation in an Interval",
    /// 2019). The 64-bit product `x * span` of a draw `x` maps it onto `[0, span)` via its high
    /// half; its low half decides acceptance. Exactly `2^32 mod span` of the `2^32` possible
    /// draws are rejected, which leaves every result reachable from exactly `floor(2^32 / span)`
    /// draws, so the distribution is exactly uniform. Unlike classic threshold rejection
    /// (`x % span` below a multiple of `span`) the common path needs no division: the threshold
    /// `2^32 mod span` is only computed when the low half falls below `span`, which for the
    /// small spans a game uses is rare.
    ///
    /// # Panics
    /// If `lo >= hi`.
    pub fn range(&mut self, lo: i32, hi: i32) -> i32 {
        assert!(lo < hi, "Rng::range: empty range {lo}..{hi}");
        // `hi - lo` without overflow; `lo < hi` puts it in `1..=u32::MAX`.
        let span = hi.abs_diff(lo);
        let offset = self.below(span);
        // `offset < span`, so `lo + offset < hi`: the addition never actually wraps.
        lo.wrapping_add_unsigned(offset)
    }

    /// A uniformly distributed `u32` in `[0, span)` by Lemire's method (see [`Rng::range`]).
    /// `span` must be non-zero.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "splits the 64-bit product into its 32-bit halves"
    )]
    fn below(&mut self, span: u32) -> u32 {
        debug_assert!(span != 0, "Rng::below: zero span");
        let mut product = u64::from(self.next_u32()) * u64::from(span);
        if (product as u32) < span {
            // 2^32 mod span, in 32-bit arithmetic: (2^32 - span) mod span.
            let threshold = span.wrapping_neg() % span;
            while (product as u32) < threshold {
                product = u64::from(self.next_u32()) * u64::from(span);
            }
        }
        (product >> 32) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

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

    /// How many `next_u32` steps lead from `before` to `after`; panics past `limit`.
    fn draws_between(before: &Rng, after: &Rng, limit: usize) -> usize {
        let mut probe = before.clone();
        for steps in 0..=limit {
            if probe == *after {
                return steps;
            }
            probe.next_u32();
        }
        panic!("more than {limit} draws apart");
    }

    #[test]
    fn same_seed_gives_same_sequence() {
        let mut a = Rng::new(0x0123_4567_89ab_cdef);
        let mut b = Rng::new(0x0123_4567_89ab_cdef);
        assert_eq!(a, b);
        for _ in 0..1000 {
            assert_eq!(a.next_u32(), b.next_u32());
            assert_eq!(a.range(-50, 50), b.range(-50, 50));
            assert_eq!(a.state(), b.state());
        }
    }

    #[test]
    fn different_seeds_give_different_sequences() {
        // Neighbouring seeds, including 0, must not share a prefix of their output.
        let mut prefixes: Vec<[u32; 4]> = (0..256)
            .map(|seed| {
                let mut rng = Rng::new(seed);
                core::array::from_fn(|_| rng.next_u32())
            })
            .collect();
        prefixes.sort_unstable();
        prefixes.dedup();
        assert_eq!(prefixes.len(), 256);
        assert_ne!(Rng::new(1).state(), Rng::new(2).state());
    }

    #[test]
    fn equal_state_means_equal_future() {
        let mut original = Rng::new(9);
        for _ in 0..17 {
            original.next_u32();
        }
        let mut copy = original.clone();
        assert_eq!(copy.state(), original.state());
        for _ in 0..100 {
            assert_eq!(copy.range(0, 1000), original.range(0, 1000));
        }
    }

    // Frozen outputs of `range`. Changing them changes every game, replay and save, so a failure
    // here means the change breaks compatibility. Cross-checked against an independent
    // implementation (Python, threshold always computed) of the same algorithm.
    #[test]
    fn range_matches_frozen_vectors() {
        let mut rng = Rng::new(42);
        let digits: [i32; 16] = core::array::from_fn(|_| rng.range(0, 10));
        assert_eq!(digits, [6, 4, 7, 5, 7, 7, 7, 5, 8, 9, 1, 1, 9, 2, 1, 1]);

        let mut rng = Rng::new(42);
        let signed: [i32; 8] = core::array::from_fn(|_| rng.range(-1000, 1000));
        assert_eq!(signed, [260, -37, 454, 29, 497, 593, 498, 9]);

        let mut rng = Rng::new(7);
        let full: [i32; 6] = core::array::from_fn(|_| rng.range(i32::MIN, i32::MAX));
        assert_eq!(
            full,
            [
                609_532_354,
                -332_234_821,
                -1_718_893_316,
                929_459_681,
                959_199_831,
                -40_984_850
            ]
        );
    }

    #[test]
    fn range_rejection_matches_frozen_vectors() {
        // Span 2^31 + 1 rejects almost half of all draws, so this pins the rejection path:
        // the expected draw counts include retries.
        let mut rng = Rng::new(7);
        let expected = [
            (-1_933_188_482, 3),
            (-609_011_983, 1),
            (-594_141_908, 1),
            (-1_094_234_249, 1),
            (-397_919_545, 1),
            (-440_394_081, 6),
        ];
        for (value, draws) in expected {
            let before = rng.clone();
            assert_eq!(rng.range(i32::MIN, 1), value);
            assert_eq!(draws_between(&before, &rng, 64), draws);
        }
    }

    #[test]
    fn range_stays_within_bounds() {
        let spans = [
            (0, 1),
            (0, 2),
            (0, 3),
            (0, 7),
            (-1, 0),
            (-3, 4),
            (-1000, 1000),
            (i32::MIN, i32::MIN + 1),
            (i32::MIN, i32::MIN + 3),
            (i32::MAX - 1, i32::MAX),
            (i32::MAX - 3, i32::MAX),
            (i32::MIN, 0),
            (0, i32::MAX),
            (-1, i32::MAX),
            (i32::MIN, 1),
            (i32::MIN, i32::MAX),
        ];
        let mut rng = Rng::new(3);
        for (lo, hi) in spans {
            let mut min = i32::MAX;
            let mut max = i32::MIN;
            for _ in 0..10_000 {
                let value = rng.range(lo, hi);
                assert!((lo..hi).contains(&value), "{value} outside {lo}..{hi}");
                min = min.min(value);
                max = max.max(value);
            }
            // Small spans must hit both ends; 10_000 draws over at most 8 values miss one with
            // probability below 8 * (7/8)^10_000.
            if hi.abs_diff(lo) <= 8 {
                assert_eq!((min, max), (lo, hi - 1), "span {lo}..{hi} not covered");
            }
        }
    }

    #[test]
    fn full_span_reaches_both_signs() {
        let mut rng = Rng::new(11);
        let values: Vec<i32> = (0..1000).map(|_| rng.range(i32::MIN, i32::MAX)).collect();
        assert!(values.iter().any(|&v| v < i32::MIN / 2));
        assert!(values.iter().any(|&v| v > i32::MAX / 2));
    }

    #[test]
    fn span_one_returns_lo_with_one_draw() {
        let mut rng = Rng::new(5);
        for lo in [i32::MIN, -1, 0, 1, i32::MAX - 1] {
            for _ in 0..100 {
                let before = rng.clone();
                assert_eq!(rng.range(lo, lo + 1), lo);
                // Span 1 never rejects; the draw is still consumed, keeping call sites in step.
                assert_eq!(draws_between(&before, &rng, 1), 1);
            }
        }
    }

    #[test]
    fn small_spans_are_roughly_uniform() {
        const PER_BUCKET: u32 = 10_000;
        let mut rng = Rng::new(2024);
        for span in [2_i32, 3, 6, 10] {
            let mut counts = [0_u32; 10];
            for _ in 0..PER_BUCKET * span.unsigned_abs() {
                let value = rng.range(-5, span - 5);
                counts[usize::try_from(value + 5).unwrap()] += 1;
            }
            // One standard deviation is about 100; 5% is 500, i.e. about five sigma.
            for &count in &counts[..usize::try_from(span).unwrap()] {
                assert!(
                    count.abs_diff(PER_BUCKET) < PER_BUCKET / 20,
                    "span {span}: {counts:?}"
                );
            }
        }
    }

    #[test]
    fn large_span_has_no_modulo_bias() {
        // Span 3 * 2^30: 2^32 = span + 2^30, so a plain `draw % span` would make the lowest third
        // of the range twice as likely as each other third (1/2 vs 1/4).
        const DRAWS: u32 = 30_000;
        let (lo, hi) = (i32::MIN, 1_i32 << 30);
        assert_eq!(hi.abs_diff(lo), 3 << 30);
        let mut rng = Rng::new(77);
        let mut counts = [0_u32; 3];
        for _ in 0..DRAWS {
            let offset = rng.range(lo, hi).abs_diff(lo);
            counts[usize::try_from(offset >> 30).unwrap()] += 1;
        }
        for count in counts {
            assert!(count.abs_diff(DRAWS / 3) < DRAWS / 3 / 20, "{counts:?}");
        }
    }

    #[test]
    #[should_panic(expected = "empty range")]
    fn range_panics_on_empty_range() {
        Rng::new(0).range(4, 4);
    }

    #[test]
    #[should_panic(expected = "empty range")]
    fn range_panics_on_reversed_range() {
        Rng::new(0).range(i32::MAX, i32::MIN);
    }
}
