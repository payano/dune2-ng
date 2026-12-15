//! Tests for [`Fx`]: conversions, arithmetic and the overflow policy.

use super::test_support::{EDGE_RAWS, TILE, TestRng};
use super::*;
use alloc::format;
use alloc::vec::Vec;

/// Asserts that `result` is `num / den` rounded toward zero, using only exact `i128`
/// comparisons (an independent spec, not a copy of the implementation's formula).
fn assert_rounded_toward_zero(result: i32, num: i128, den: i128) {
    assert_ne!(den, 0);
    let r = i128::from(result);
    assert!(
        r.abs() * den.abs() <= num.abs() && num.abs() < (r.abs() + 1) * den.abs(),
        "{result} is not trunc({num} / {den})"
    );
    assert!(
        r == 0 || r.signum() == num.signum() * den.signum(),
        "{result} has the wrong sign for {num} / {den}"
    );
}

// ---------------------------------------------------------------------------------------
// Fx: conversions
// ---------------------------------------------------------------------------------------

#[test]
fn integer_conversions_floor() {
    assert_eq!(Fx::from_int(-3).to_int_floor(), -3);
    assert_eq!(Fx::from_ratio(-1, 2).to_int_floor(), -1);
    assert_eq!(Fx::from_ratio(7, 2).to_int_floor(), 3);
    assert_eq!(Fx::from_int(Fx::INT_MIN), Fx::MIN);
}

#[test]
fn mul_and_div_round_toward_zero_symmetrically() {
    let tiny = Fx::EPSILON;
    let half = Fx::HALF;
    assert_eq!(tiny * half, Fx::ZERO);
    assert_eq!(-tiny * half, Fx::ZERO);
    assert_eq!(Fx::ONE / Fx::from_int(3), Fx::from_raw(21845));
    assert_eq!(-Fx::ONE / Fx::from_int(3), Fx::from_raw(-21845));
    assert_eq!(Fx::from_int(-6) * Fx::from_ratio(3, 2), Fx::from_int(-9));
}

#[test]
fn display_truncates_toward_zero() {
    assert_eq!(format!("{}", Fx::from_ratio(-3, 2)), "-1.5000");
    assert_eq!(format!("{}", Fx::from_ratio(1, 3)), "0.3333");
    assert_eq!(format!("{}", Fx::MAX), "32767.9999");
    assert_eq!(format!("{}", Fx::MIN), "-32768.0000");
    assert_eq!(format!("{}", Fx::ZERO), "0.0000");
}

#[test]
fn from_int_round_trips_over_the_whole_range() {
    for n in Fx::INT_MIN..=Fx::INT_MAX {
        let fx = Fx::from_int(n);
        assert_eq!(i64::from(fx.raw()), i64::from(n) * i64::from(TILE));
        assert_eq!(fx.to_int_floor(), n);
    }
    assert_eq!(Fx::from_int(Fx::INT_MAX).raw(), i32::MAX - (TILE - 1));
}

#[test]
fn to_int_floor_floors_every_fraction() {
    let mut rng = TestRng(1);
    let samples = (-3 * TILE..=3 * TILE)
        .chain(EDGE_RAWS)
        .chain((0..10_000).map(|_| rng.raw()));
    for raw in samples {
        let floor = i64::from(Fx::from_raw(raw).to_int_floor());
        let raw = i64::from(raw);
        let tile = i64::from(TILE);
        assert!(
            floor * tile <= raw && raw < (floor + 1) * tile,
            "floor of {raw}"
        );
    }
}

#[test]
fn from_ratio_rounds_toward_zero_for_all_sign_combinations() {
    for num in -300..=300 {
        for den in (-40..=40).filter(|&den| den != 0) {
            let result = Fx::from_ratio(num, den).raw();
            assert_rounded_toward_zero(result, i128::from(num) * i128::from(TILE), i128::from(den));
        }
    }
    assert_eq!(Fx::from_ratio(1, 8).raw(), 8192);
    assert_eq!(Fx::from_ratio(1, 3).raw(), 21845);
    assert_eq!(Fx::from_ratio(-1, 3).raw(), -21845);
    assert_eq!(Fx::from_ratio(1, -3).raw(), -21845);
    assert_eq!(Fx::from_ratio(-1, -3).raw(), 21845);
    assert_eq!(Fx::from_ratio(1, 2), Fx::HALF);
    assert_eq!(Fx::from_ratio(i32::MAX, i32::MAX), Fx::ONE);
    assert_eq!(Fx::from_ratio(i32::MIN, i32::MIN), Fx::ONE);
    assert_eq!(Fx::from_ratio(Fx::INT_MIN, 1), Fx::MIN);
    assert_eq!(Fx::from_ratio(1, i32::MAX), Fx::ZERO);
    assert_eq!(Fx::from_ratio(1, TILE), Fx::EPSILON);
}

#[test]
#[should_panic(expected = "zero denominator")]
fn from_ratio_with_zero_denominator_panics() {
    let _ = Fx::from_ratio(1, 0);
}

// ---------------------------------------------------------------------------------------
// Fx: arithmetic
// ---------------------------------------------------------------------------------------

#[test]
fn add_sub_neg_abs_are_exact() {
    let mut rng = TestRng(2);
    for _ in 0..10_000 {
        // Halved so neither sum nor difference can overflow.
        let a = rng.raw() / 2;
        let b = rng.raw() / 2;
        let (fa, fb) = (Fx::from_raw(a), Fx::from_raw(b));
        assert_eq!((fa + fb).raw(), a + b);
        assert_eq!((fa - fb).raw(), a - b);
        assert_eq!((-fa).raw(), -a);
        assert_eq!(fa.abs().raw(), a.abs());
        assert_eq!(fa < fb, a < b, "ordering compares raw values");
    }
    assert_eq!(Fx::MIN + Fx::MAX, -Fx::EPSILON);
    assert_eq!(Fx::MAX.abs(), Fx::MAX);
    assert_eq!((-Fx::MAX).abs(), Fx::MAX);
}

#[test]
fn mul_rounds_toward_zero_for_all_sign_combinations() {
    let mut rng = TestRng(3);
    let randoms: Vec<i32> = (0..300).map(|_| rng.raw() >> rng.range(0, 31)).collect();
    let values: Vec<i32> = EDGE_RAWS.into_iter().chain(randoms).collect();
    for &a in &values {
        for &b in &values {
            let product = i128::from(a) * i128::from(b);
            let exact = product / i128::from(TILE);
            if i32::try_from(exact).is_err() {
                continue; // overflow: covered by the overflow tests
            }
            let (fa, fb) = (Fx::from_raw(a), Fx::from_raw(b));
            let result = fa * fb;
            assert_rounded_toward_zero(result.raw(), product, i128::from(TILE));
            assert_eq!(result, fb * fa, "commutative");
            if a != i32::MIN && i32::try_from(-exact).is_ok() {
                assert_eq!((-fa) * fb, -result, "sign-symmetric");
            }
        }
    }
    assert_eq!(Fx::EPSILON * Fx::HALF, Fx::ZERO);
    assert_eq!(-Fx::EPSILON * Fx::HALF, Fx::ZERO);
    assert_eq!(Fx::from_int(-6) * Fx::from_ratio(3, 2), Fx::from_int(-9));
    assert_eq!(Fx::MAX * Fx::ONE, Fx::MAX);
    assert_eq!(Fx::MIN * Fx::ONE, Fx::MIN);
}

#[test]
fn div_rounds_toward_zero_for_all_sign_combinations() {
    let mut rng = TestRng(4);
    let randoms: Vec<i32> = (0..300).map(|_| rng.raw() >> rng.range(0, 31)).collect();
    let values: Vec<i32> = EDGE_RAWS.into_iter().chain(randoms).collect();
    for &a in &values {
        for &b in values.iter().filter(|&&b| b != 0) {
            let num = i128::from(a) * i128::from(TILE);
            if i32::try_from(num / i128::from(b)).is_err() {
                continue; // overflow: covered by the overflow tests
            }
            let result = Fx::from_raw(a) / Fx::from_raw(b);
            assert_rounded_toward_zero(result.raw(), num, i128::from(b));
        }
    }
    assert_eq!(Fx::ONE / Fx::from_int(3), Fx::from_raw(21845));
    assert_eq!(-Fx::ONE / Fx::from_int(3), Fx::from_raw(-21845));
    assert_eq!(Fx::ONE / -Fx::from_int(3), Fx::from_raw(-21845));
    assert_eq!(-Fx::ONE / -Fx::from_int(3), Fx::from_raw(21845));
    assert_eq!(Fx::MIN / Fx::ONE, Fx::MIN);
    assert_eq!(Fx::MIN / -Fx::from_int(2), Fx::from_int(16384));
}

#[test]
fn integer_scaling_is_exact_and_integer_division_truncates() {
    let mut rng = TestRng(5);
    for _ in 0..10_000 {
        let a = rng.raw();
        let k = rng.range(-1000, 1000);
        let fa = Fx::from_raw(a);
        if let Ok(exact) = i32::try_from(i64::from(a) * i64::from(k)) {
            assert_eq!((fa * k).raw(), exact);
        }
        if k != 0 && !(a == i32::MIN && k == -1) {
            assert_rounded_toward_zero((fa / k).raw(), i128::from(a), i128::from(k));
        }
    }
    assert_eq!(Fx::from_raw(-7) / 2, Fx::from_raw(-3));
    assert_eq!(Fx::from_raw(7) / -2, Fx::from_raw(-3));
    assert_eq!(Fx::MIN / 1, Fx::MIN);
}

#[test]
#[expect(
    clippy::many_single_char_names,
    reason = "operands and results of arithmetic laws read best as a, b, v, w, x"
)]
fn assign_operators_match_binary_operators() {
    let mut rng = TestRng(6);
    for _ in 0..1000 {
        let a = Fx::from_raw(rng.raw() >> 9);
        let b = Fx::from_raw((rng.raw() >> 9) | 1);
        let mut x = a;
        x += b;
        assert_eq!(x, a + b);
        let mut x = a;
        x -= b;
        assert_eq!(x, a - b);
        let mut x = a;
        x *= b;
        assert_eq!(x, a * b);
        let mut x = a;
        x /= b;
        assert_eq!(x, a / b);

        let v = FxVec::new(a, b);
        let w = FxVec::new(b, a);
        let mut x = v;
        x += w;
        assert_eq!(x, v + w);
        let mut x = v;
        x -= w;
        assert_eq!(x, v - w);
        assert_eq!(-v, FxVec::new(-a, -b));
        assert_eq!(v * b, FxVec::new(a * b, b * b));
        assert_eq!(v / b, FxVec::new(a / b, b / b));
    }
}

#[test]
#[should_panic(expected = "divide by zero")]
fn division_by_zero_panics() {
    let _ = Fx::ONE / Fx::ZERO;
}

#[test]
#[should_panic(expected = "divide by zero")]
fn integer_division_by_zero_panics() {
    let _ = Fx::ONE / 0;
}

// Overflow policy: debug builds (and therefore `cargo test`) panic ...

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "overflow")]
fn add_overflow_panics_in_debug() {
    let _ = Fx::MAX + Fx::EPSILON;
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "Fx overflow")]
fn mul_overflow_panics_in_debug() {
    let _ = Fx::from_int(200) * Fx::from_int(200);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "Fx overflow")]
fn div_overflow_panics_in_debug() {
    let _ = Fx::from_int(2) / Fx::EPSILON;
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "Fx overflow")]
fn integer_div_overflow_panics_in_debug() {
    let _ = Fx::MIN / -1;
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "Fx::from_int overflow")]
fn from_int_overflow_panics_in_debug() {
    let _ = Fx::from_int(Fx::INT_MAX + 1);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "Fx overflow")]
fn from_ratio_overflow_panics_in_debug() {
    let _ = Fx::from_ratio(Fx::INT_MAX + 1, 1);
}

// ... and release builds wrap like `i32` (run with `cargo test --release`).

#[cfg(not(debug_assertions))]
#[test]
fn overflow_wraps_in_release() {
    assert_eq!(Fx::MAX + Fx::EPSILON, Fx::MIN);
    assert_eq!(Fx::MIN - Fx::EPSILON, Fx::MAX);
    assert_eq!(-Fx::MIN, Fx::MIN);
    // 2^31 - 1 times 2 is 2^32 - 2, which wraps to -2.
    assert_eq!(Fx::MAX * Fx::from_int(2), Fx::from_raw(-2));
    assert_eq!(Fx::MIN / -1, Fx::MIN);
    assert_eq!(Fx::MIN / -Fx::ONE, Fx::MIN);
    assert_eq!(Fx::from_int(Fx::INT_MAX + 1), Fx::MIN);
}
