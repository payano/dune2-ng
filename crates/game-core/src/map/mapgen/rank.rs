//! Picking the best-scoring tiles of a field by rank.
//!
//! A tile's rank key holds its score in the high 32 bits and a seeded bijective scramble of its
//! index in the low 32 bits. Keys are therefore distinct, so exactly the requested number of
//! tiles clears a cut-off, and equal scores are ordered pseudo-randomly: no stripes or other
//! index-order patterns appear where a field is flat.

use alloc::vec::Vec;

/// Which tiles are among the `count` eligible tiles with the highest `scores` (see [`cutoff`]).
pub(super) fn select_top(
    scores: &[u32],
    eligible: impl Fn(usize) -> bool,
    count: usize,
    salt: u32,
) -> Vec<bool> {
    let cut = cutoff(scores, &eligible, count, salt);
    (0..scores.len())
        .map(|i| eligible(i) && cut.is_some_and(|cut| rank_key(scores[i], i, salt) >= cut))
        .collect()
}

/// The [`rank_key`] of the `count`-th best eligible tile, or `None` if `count` is zero. Because
/// keys are distinct, exactly `count` eligible tiles have a key at or above it.
///
/// Runs in expected linear time (quickselect). The result depends only on the set of keys, not
/// on the order the selection visits them, so it is deterministic.
///
/// # Panics
/// If fewer than `count` tiles are eligible: callers size `count` to the eligible tiles.
#[expect(
    clippy::panic,
    reason = "callers size `count` to the eligible tiles, so this only stops a generator bug"
)]
pub(super) fn cutoff(
    scores: &[u32],
    eligible: impl Fn(usize) -> bool,
    count: usize,
    salt: u32,
) -> Option<u64> {
    if count == 0 {
        return None;
    }
    let mut keys: Vec<u64> = (0..scores.len())
        .filter(|&i| eligible(i))
        .map(|i| rank_key(scores[i], i, salt))
        .collect();
    let rest = keys
        .len()
        .checked_sub(count)
        .unwrap_or_else(|| panic!("cannot pick {count} of {} tiles", keys.len()));
    let (_, &mut key, _) = keys.select_nth_unstable(rest);
    Some(key)
}

/// The rank of tile `index` scoring `score`: the score decides, and equal scores fall back to a
/// bijective scramble of the index salted by `salt`, so distinct tiles have distinct keys.
#[expect(
    clippy::cast_possible_truncation,
    reason = "tile indices are below Map::MAX_SIDE^2 = 2^20"
)]
pub(super) fn rank_key(score: u32, index: usize, salt: u32) -> u64 {
    (u64::from(score) << 32) | u64::from(scramble32(index as u32 ^ salt))
}

/// The score part of a [`rank_key`].
pub(super) const fn score_of(key: u64) -> u32 {
    (key >> 32) as u32
}

/// A bijective 32-bit mix ("lowbias32", Chris Wellons): xor-shifts and odd multipliers are each
/// invertible, so distinct inputs give distinct outputs.
const fn scramble32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Map;
    use crate::map::mapgen::{Grid, NOISE_MAX};
    use alloc::vec;

    #[test]
    fn rank_keys_are_distinct_and_ordered_by_score() {
        let tiles = Grid {
            width: Map::MAX_SIDE.unsigned_abs(),
            height: Map::MAX_SIDE.unsigned_abs(),
        }
        .len();
        let mut keys: Vec<u64> = (0..tiles).map(|i| rank_key(7, i, 0x1234)).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), tiles);
        // Any higher score outranks every tie-break.
        assert!(keys.iter().all(|&key| rank_key(8, 0, 0x1234) > key));
        assert!(rank_key(1, 0, u32::MAX) > rank_key(0, tiles - 1, 0));
        assert_eq!(score_of(rank_key(NOISE_MAX, 99, 5)), NOISE_MAX);
    }

    #[test]
    fn ties_are_broken_without_index_patterns() {
        // All-equal scores on a 64x64 grid: half the tiles are picked, spread over every row and
        // column instead of forming a block or stripes in index order.
        let side = 64;
        let scores = vec![NOISE_MAX / 2; side * side];
        for salt in [0, 1, 0xdead_beef] {
            let picked = select_top(&scores, |_| true, side * side / 2, salt);
            assert_eq!(picked.iter().filter(|&&p| p).count(), side * side / 2);
            for line in 0..side {
                let row = (0..side).filter(|&x| picked[line * side + x]).count();
                let column = (0..side).filter(|&y| picked[y * side + line]).count();
                for count in [row, column] {
                    assert!((16..=48).contains(&count), "salt {salt}: line {line}");
                }
            }
        }
    }

    #[test]
    fn select_top_edge_cases() {
        let scores = [5, 1, 9, 9, 3];
        assert_eq!(select_top(&scores, |_| true, 0, 0), [false; 5]);
        assert_eq!(select_top(&scores, |_| true, 5, 0), [true; 5]);
        assert_eq!(
            select_top(&scores, |_| true, 2, 0),
            [false, false, true, true, false]
        );
        // Ineligible tiles are never picked, however well they score.
        assert_eq!(
            select_top(&scores, |i| i != 2, 2, 0),
            [true, false, false, true, false]
        );
        assert_eq!(
            select_top(&scores, |i| i % 2 == 1, 2, 0),
            [false, true, false, true, false]
        );
        assert!(select_top(&[], |_| true, 0, 0).is_empty());
    }

    #[test]
    #[should_panic(expected = "cannot pick 3 of 2 tiles")]
    fn select_top_panics_when_too_few_are_eligible() {
        let _ = select_top(&[1, 2, 3], |i| i > 0, 3, 0);
    }
}
