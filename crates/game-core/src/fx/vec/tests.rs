//! Tests for [`FxVec`]: tiles, lengths and `step_towards`.

use super::*;
use crate::Map;
use crate::fx::test_support::{EDGE_RAWS, TILE, TestRng};
use alloc::format;

fn raw_vec(x: i32, y: i32) -> FxVec {
    FxVec::new(Fx::from_raw(x), Fx::from_raw(y))
}

fn dist_sq(v: FxVec) -> u64 {
    let x = u64::from(v.x.raw().unsigned_abs());
    let y = u64::from(v.y.raw().unsigned_abs());
    x * x + y * y
}

/// `|a × b|`, the parallelogram area spanned by `a` and `b`, in raw units squared.
fn cross_abs(a: FxVec, b: FxVec) -> u128 {
    let cross = i128::from(a.x.raw()) * i128::from(b.y.raw())
        - i128::from(a.y.raw()) * i128::from(b.x.raw());
    cross.unsigned_abs()
}

/// Calls `step_towards` and checks every guarantee of its doc contract for that one step.
fn checked_step(from: FxVec, to: FxVec, max_step: Fx) -> FxVec {
    let result = from.step_towards(to, max_step);
    let d = to - from;
    let step = u64::from(max_step.raw().unsigned_abs());
    let ctx = || format!("from {from:?} to {to:?} max_step {max_step:?} -> {result:?}");

    if dist_sq(d) <= step * step {
        assert_eq!(result, to, "within reach must land exactly: {}", ctx());
        return result;
    }
    if step == 0 {
        assert_eq!(result, from, "zero step must stay put: {}", ctx());
        return result;
    }

    let s = result - from;
    assert!(dist_sq(s) <= step * step, "step too long: {}", ctx());
    if step > 4 {
        let min = step - 4;
        assert!(dist_sq(s) > min * min, "step too short: {}", ctx());
    }
    for (si, di) in [(s.x.raw(), d.x.raw()), (s.y.raw(), d.y.raw())] {
        assert!(
            si == 0 || si.signum() == di.signum(),
            "wrong direction: {}",
            ctx()
        );
        assert!(
            si.unsigned_abs() <= di.unsigned_abs(),
            "overshoot: {}",
            ctx()
        );
    }
    // Distance from the line = |d × s| / |d| <= 1 raw unit.
    let cross = cross_abs(d, s);
    assert!(
        cross * cross <= u128::from(dist_sq(d)),
        "off the line: {}",
        ctx()
    );
    assert!(dist_sq(to - result) < dist_sq(d), "no progress: {}", ctx());
    result
}

struct Walk {
    steps: u64,
    /// Largest distance from the original start-target line, in raw units (floored).
    max_deviation: u64,
}

/// Walks from `from` to `to`, checking the contract on every step and the walk-level
/// guarantees (strictly decreasing distance, termination within the L1 distance).
fn walk(from: FxVec, to: FxVec, max_step: Fx) -> Walk {
    let d0 = to - from;
    let len0 = u128::from(dist_sq(d0)).isqrt().max(1);
    let l1 = u64::from(d0.x.raw().unsigned_abs()) + u64::from(d0.y.raw().unsigned_abs());
    let mut pos = from;
    let mut walk = Walk {
        steps: 0,
        max_deviation: 0,
    };
    while pos != to {
        let next = checked_step(pos, to, max_step);
        assert!(dist_sq(to - next) < dist_sq(to - pos));
        pos = next;
        walk.steps += 1;
        assert!(
            walk.steps <= l1,
            "walk does not terminate: {from:?} -> {to:?}"
        );
        let deviation = u64::try_from(cross_abs(d0, pos - from) / len0).unwrap();
        walk.max_deviation = walk.max_deviation.max(deviation);
    }
    walk
}

// ---------------------------------------------------------------------------------------
// FxVec: tiles and length
// ---------------------------------------------------------------------------------------

#[test]
fn length_is_exact_floor() {
    let v = FxVec::new(Fx::from_int(3), Fx::from_int(-4));
    assert_eq!(v.length(), Fx::from_int(5));
    let diagonal = FxVec::new(Fx::ONE, Fx::ONE).length();
    assert_eq!(diagonal, Fx::from_raw(92681)); // floor(sqrt(2) * 65536)
}

#[test]
fn tile_center_round_trips() {
    let center = FxVec::tile_center(-2, 7);
    assert_eq!(
        center,
        FxVec::new(Fx::from_ratio(-3, 2), Fx::from_ratio(15, 2))
    );
    assert_eq!(center.tile(), (-2, 7));
}

#[test]
fn tile_floors_both_components() {
    for tx in -5..=5 {
        for ty in -5..=5 {
            assert_eq!(FxVec::tile_center(tx, ty).tile(), (tx, ty));
            let corner = FxVec::new(Fx::from_int(tx), Fx::from_int(ty));
            assert_eq!(corner.tile(), (tx, ty));
            let just_before = corner - FxVec::new(Fx::EPSILON, Fx::EPSILON);
            assert_eq!(just_before.tile(), (tx - 1, ty - 1));
        }
    }
    let last = Map::MAX_SIDE - 1;
    assert_eq!(FxVec::tile_center(last, last).tile(), (last, last));
}

#[test]
fn length_matches_brute_force_floor_sqrt() {
    let check = |x: i32, y: i32| {
        let len = u128::from(raw_vec(x, y).length().raw().unsigned_abs());
        let n = i128::from(x).pow(2).unsigned_abs() + i128::from(y).pow(2).unsigned_abs();
        assert!(
            len * len <= n && n < (len + 1) * (len + 1),
            "length of ({x}, {y}) is {len}"
        );
    };
    // Every small vector, where rounding dominates.
    for x in -200..=200 {
        for y in -200..=200 {
            check(x, y);
        }
    }
    // Random vectors over the whole non-overflowing range (|components| <= 23170 tiles).
    let limit = 23_170 * TILE;
    let mut rng = TestRng(7);
    for _ in 0..100_000 {
        check(rng.range(-limit, limit), rng.range(-limit, limit));
    }
    // Perfect squares and their neighbours, where floor(sqrt) changes value.
    for k in [3_i32, 5, 4, 1 << 15, 46_340] {
        for delta in -1..=1 {
            check(k * 3 + delta, k * 4);
        }
    }
}

#[test]
fn length_along_an_axis_is_the_magnitude() {
    let mut rng = TestRng(8);
    let values = EDGE_RAWS
        .into_iter()
        .chain((0..10_000).map(|_| rng.raw()))
        .filter(|&v| v != i32::MIN);
    for v in values {
        let magnitude = Fx::from_raw(v.abs());
        assert_eq!(raw_vec(v, 0).length(), magnitude);
        assert_eq!(raw_vec(0, v).length(), magnitude);
    }
    assert_eq!(FxVec::ZERO.length(), Fx::ZERO);
}

#[test]
fn length_is_symmetric_under_mirroring_and_swapping() {
    let mut rng = TestRng(9);
    for _ in 0..10_000 {
        let (x, y) = (rng.raw() >> 2, rng.raw() >> 2);
        let len = raw_vec(x, y).length();
        assert_eq!(raw_vec(-x, y).length(), len);
        assert_eq!(raw_vec(x, -y).length(), len);
        assert_eq!(raw_vec(y, x).length(), len);
    }
}

#[test]
fn length_of_large_vectors() {
    let side = Map::MAX_SIDE * TILE;
    // floor(2^26 * sqrt(2)) = floor(sqrt(2^53)).
    assert_eq!(raw_vec(side, side).length().raw(), 94_906_265);
    assert_eq!(raw_vec(-side, side).length().raw(), 94_906_265);
    // The largest diagonal that still fits: 23170 * sqrt(2) = 32767.17 tiles.
    let big = 23_170 * TILE;
    assert_eq!(raw_vec(big, -big).length().to_int_floor(), 32_767);
    assert_eq!(raw_vec(i32::MAX, 0).length(), Fx::MAX);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "Fx overflow")]
fn length_beyond_fx_max_panics_in_debug() {
    let big = 23_171 * TILE;
    let _ = raw_vec(big, big).length();
}

// ---------------------------------------------------------------------------------------
// FxVec::step_towards
// ---------------------------------------------------------------------------------------

#[test]
fn step_towards_with_zero_max_step_stays_put() {
    let from = FxVec::tile_center(3, 4);
    let to = FxVec::tile_center(9, -2);
    assert_eq!(from.step_towards(to, Fx::ZERO), from);
    assert_eq!(from.step_towards(from, Fx::ZERO), from);
    assert_eq!(from.step_towards(from, Fx::ONE), from);
}

#[test]
fn step_towards_lands_exactly_when_within_reach() {
    let from = FxVec::tile_center(10, 10);
    let to = from + FxVec::new(Fx::from_int(3), Fx::from_int(-4)); // distance exactly 5
    assert_eq!(from.step_towards(to, Fx::from_int(5)), to);
    assert_eq!(from.step_towards(to, Fx::from_int(6)), to);
    assert_eq!(from.step_towards(to, Fx::MAX), to);
    let short = from.step_towards(to, Fx::from_int(5) - Fx::EPSILON);
    assert_ne!(short, to);
    assert_eq!(checked_step(from, to, Fx::from_int(5) - Fx::EPSILON), short);
    // Within reach is decided exactly, not on a rounded length: |(1, 1)| = 1.414 raw.
    assert_eq!(
        raw_vec(0, 0).step_towards(raw_vec(1, 1), Fx::from_raw(2)),
        raw_vec(1, 1)
    );
    assert_ne!(
        raw_vec(0, 0).step_towards(raw_vec(1, 1), Fx::EPSILON),
        raw_vec(1, 1)
    );
}

#[test]
fn step_towards_along_an_axis_is_exact() {
    let origin = FxVec::tile_center(5, 5);
    for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        let dir = FxVec::new(Fx::from_int(dx), Fx::from_int(dy));
        let to = origin + dir * Fx::from_int(10);
        assert_eq!(origin.step_towards(to, Fx::ONE), origin + dir);
        let quarter = Fx::from_ratio(1, 4);
        assert_eq!(origin.step_towards(to, quarter), origin + dir * quarter);
    }
}

#[test]
fn step_towards_holds_its_contract_for_every_small_case() {
    // Every offset in a 41x41 raw square, every step length up to 30 raw units: this covers
    // all the cases where rounding, the minimum progress and the minor-axis fix kick in.
    let from = raw_vec(-7, 13);
    for dx in -20..=20 {
        for dy in -20..=20 {
            for step in 0..=30 {
                checked_step(from, from + raw_vec(dx, dy), Fx::from_raw(step));
            }
        }
    }
}

#[test]
fn step_towards_holds_its_contract_on_random_map_positions() {
    let side = Map::MAX_SIDE * TILE;
    let mut rng = TestRng(10);
    for _ in 0..200_000 {
        let from = raw_vec(rng.range(0, side), rng.range(0, side));
        let to = if rng.next_u64().is_multiple_of(4) {
            // Nearby targets, as when following a path tile by tile.
            from + raw_vec(
                rng.range(-2 * TILE, 2 * TILE),
                rng.range(-2 * TILE, 2 * TILE),
            )
        } else {
            raw_vec(rng.range(0, side), rng.range(0, side))
        };
        checked_step(from, to, Fx::from_raw(rng.log_scaled(28)));
    }
}

#[test]
fn step_towards_handles_extreme_distances() {
    let corner = 16_000 * TILE;
    let cases = [
        (
            raw_vec(0, 0),
            raw_vec(Map::MAX_SIDE * TILE, Map::MAX_SIDE * TILE),
        ),
        (raw_vec(-corner, -corner), raw_vec(corner, corner)),
        (raw_vec(corner, -corner), raw_vec(-corner, corner)),
        (raw_vec(-corner, 0), raw_vec(corner, 1)),
        // Deltas of +-i32::MAX on one or both axes.
        (raw_vec(-(1 << 30), 0), raw_vec(i32::MAX - (1 << 30), 0)),
        (
            raw_vec(-(1 << 30), 1 << 30),
            raw_vec(i32::MAX - (1 << 30), (1 << 30) - i32::MAX),
        ),
    ];
    let steps = [1, 2, 3, 5, 3277, TILE, 1000 * TILE, i32::MAX];
    for (from, to) in cases {
        for step in steps {
            checked_step(from, to, Fx::from_raw(step));
            checked_step(to, from, Fx::from_raw(step));
        }
    }
    // A delta of i32::MIN on both axes: the largest distance squared (2^63) there is.
    let (from, to) = (raw_vec(1 << 30, 1 << 30), raw_vec(-(1 << 30), -(1 << 30)));
    for step in steps {
        checked_step(from, to, Fx::from_raw(step));
    }
}

#[test]
fn step_towards_is_symmetric_under_translation_and_mirroring() {
    let mut rng = TestRng(11);
    let limit = 4000 * TILE;
    for _ in 0..20_000 {
        let from = raw_vec(rng.range(-limit, limit), rng.range(-limit, limit));
        let to = from + raw_vec(rng.range(-limit, limit), rng.range(-limit, limit));
        let max_step = Fx::from_raw(rng.log_scaled(28).max(2));
        let result = from.step_towards(to, max_step);

        let shift = raw_vec(rng.range(-limit, limit), rng.range(-limit, limit));
        assert_eq!(
            (from + shift).step_towards(to + shift, max_step),
            result + shift
        );

        let mirror_x = |v: FxVec| FxVec::new(-v.x, v.y);
        let mirror_y = |v: FxVec| FxVec::new(v.x, -v.y);
        let swap = |v: FxVec| FxVec::new(v.y, v.x);
        for map in [mirror_x, mirror_y, swap] {
            assert_eq!(map(from).step_towards(map(to), max_step), map(result));
        }
    }
}

#[test]
fn step_towards_walks_terminate_and_stay_near_their_line() {
    let c = FxVec::tile_center;
    // (from, to, max_step in raw units)
    let walks = [
        // A unit crossing the largest map diagonal at 0.05 tiles per tick.
        (c(0, 0), c(Map::MAX_SIDE - 1, Map::MAX_SIDE - 1), 3277),
        (c(0, 0), c(Map::MAX_SIDE - 1, 7), 3277),
        (c(3, Map::MAX_SIDE - 1), c(Map::MAX_SIDE - 1, 0), 9000),
        // Slow movers over medium distances.
        (c(0, 0), c(100, 37), 500),
        (c(50, 50), c(0, 1), 100),
        // Degenerate step lengths over short distances.
        (raw_vec(0, 0), raw_vec(1000, 370), 1),
        (raw_vec(0, 0), raw_vec(-999, 1000), 2),
        (raw_vec(0, 0), raw_vec(1000, -1), 3),
        (raw_vec(5, 5), raw_vec(-3000, 2000), 5),
    ];
    for (from, to, step) in walks {
        let max_step = Fx::from_raw(step);
        let result = walk(from, to, max_step);
        let distance = u128::from(dist_sq(to - from)).isqrt();
        if step > 4 {
            // Each step covers more than `step - 4`, so the walk needs at most this many.
            let max_steps = distance.div_ceil(u128::from(step.unsigned_abs() - 4));
            assert!(u128::from(result.steps) <= max_steps);
            // The documented drift bound, distance / (e * (step - 4)) with e > 2.7.
            let bound = distance * 10 / (27 * u128::from(step.unsigned_abs() - 4)) + 1;
            assert!(
                u128::from(result.max_deviation) <= bound,
                "{from:?} -> {to:?} drifted {} raw, bound {bound}",
                result.max_deviation
            );
        }
    }
}

#[test]
fn step_towards_tile_to_tile_moves_stay_on_their_line() {
    // Path following moves between neighbouring tile centres; the drift there must be
    // negligible for every direction and every realistic speed.
    let from = FxVec::tile_center(20, 20);
    for (dx, dy) in [
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
        (-1, 0),
        (-1, -1),
        (0, -1),
        (1, -1),
    ] {
        let to = FxVec::tile_center(20 + dx, 20 + dy);
        for step in [200, 1000, 3277, 6553, 13_107] {
            let result = walk(from, to, Fx::from_raw(step));
            assert!(result.max_deviation <= 1, "{dx},{dy} at {step}");
        }
    }
    // Arbitrary short hops between sub-tile positions.
    let mut rng = TestRng(12);
    for _ in 0..2000 {
        let from = raw_vec(rng.range(0, 64 * TILE), rng.range(0, 64 * TILE));
        let to = from
            + raw_vec(
                rng.range(-2 * TILE, 2 * TILE),
                rng.range(-2 * TILE, 2 * TILE),
            );
        let step = rng.range(1000, 20_000);
        let result = walk(from, to, Fx::from_raw(step));
        // Far below anything visible: a pixel of a 32-pixel tile is 2048 raw units.
        assert!(result.max_deviation <= 64, "{from:?} -> {to:?} at {step}");
    }
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "negative max_step")]
fn step_towards_with_negative_max_step_panics_in_debug() {
    let _ = FxVec::ZERO.step_towards(FxVec::tile_center(1, 1), -Fx::ONE);
}

#[cfg(not(debug_assertions))]
#[test]
fn step_towards_treats_negative_max_step_as_zero_in_release() {
    let to = FxVec::tile_center(1, 1);
    assert_eq!(FxVec::ZERO.step_towards(to, -Fx::ONE), FxVec::ZERO);
    assert_eq!(FxVec::ZERO.step_towards(to, Fx::MIN), FxVec::ZERO);
    assert_eq!(to.step_towards(to, -Fx::ONE), to);
}
