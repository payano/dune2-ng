//! Deterministic 16.16 fixed-point scalars ([`Fx`]) and 2D vectors ([`FxVec`]).
//!
//! All simulation arithmetic goes through these types instead of floats, so every machine
//! computes bit-identical results. World positions are in tile units: tile `(x, y)` covers
//! `[x, x + 1) × [y, y + 1)` and its centre is `(x + 0.5, y + 0.5)`.
//!
//! # Rounding
//! Multiplication and division round toward zero (like Rust's integer `/`), so results are
//! sign-symmetric: `(-a) * b == -(a * b)`. Conversions to integers floor.
//!
//! # Overflow
//! A result outside the representable range is a logic error. Builds with overflow checks
//! (debug, tests) panic; release builds wrap in two's complement, exactly like `i32`. All peers
//! of a lockstep game run the same release build, so wrapping is still deterministic.

use core::fmt;
use core::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Sub, SubAssign};

/// A signed 16.16 fixed-point number with value `raw / 65536`.
///
/// Range is `[-32768, 32768)` with a resolution of `1 / 65536`. Ordering, equality and hashing
/// compare the raw value, so they are exact.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct Fx(i32);

impl Fx {
    /// Number of fractional bits.
    pub const FRAC_BITS: u32 = 16;
    /// `0`.
    pub const ZERO: Fx = Fx(0);
    /// `1`.
    pub const ONE: Fx = Fx(1 << Self::FRAC_BITS);
    /// `0.5`.
    pub const HALF: Fx = Fx(1 << (Self::FRAC_BITS - 1));
    /// The smallest positive value, `1 / 65536`.
    pub const EPSILON: Fx = Fx(1);
    /// The most negative value, `-32768`.
    pub const MIN: Fx = Fx(i32::MIN);
    /// The largest value, `32768 - 1 / 65536`.
    pub const MAX: Fx = Fx(i32::MAX);
    /// The smallest integer accepted by [`Fx::from_int`].
    pub const INT_MIN: i32 = i32::MIN >> Self::FRAC_BITS;
    /// The largest integer accepted by [`Fx::from_int`].
    pub const INT_MAX: i32 = i32::MAX >> Self::FRAC_BITS;

    const FRAC_MASK: u32 = (1 << Self::FRAC_BITS) - 1;
    const ONE_I64: i64 = 1 << Self::FRAC_BITS;

    /// Wraps a raw 16.16 value. Exact.
    #[must_use]
    #[inline]
    pub const fn from_raw(raw: i32) -> Fx {
        Fx(raw)
    }

    /// The raw 16.16 value. Exact; this is what checksums and save files store.
    #[must_use]
    #[inline]
    pub const fn raw(self) -> i32 {
        self.0
    }

    /// A 64-bit raw value as an [`Fx`], under the crate's overflow policy: checked in debug
    /// builds, wrapping like `i32` in release.
    #[must_use]
    #[inline]
    pub(crate) const fn from_raw_wide(raw: i64) -> Fx {
        Fx(narrow(raw))
    }

    /// Converts an integer. Exact for `n` in [`Fx::INT_MIN`]`..=`[`Fx::INT_MAX`]; anything else
    /// is an overflow (see the module docs).
    #[must_use]
    #[inline]
    pub const fn from_int(n: i32) -> Fx {
        debug_assert!(
            n >= Self::INT_MIN && n <= Self::INT_MAX,
            "Fx::from_int overflow"
        );
        Fx(n << Self::FRAC_BITS)
    }

    /// `num / den`, rounded toward zero. Use this for fractional constants, e.g.
    /// `Fx::from_ratio(1, 8)` for `0.125`.
    ///
    /// # Panics
    /// If `den` is zero.
    #[must_use]
    #[inline]
    pub const fn from_ratio(num: i32, den: i32) -> Fx {
        assert!(den != 0, "Fx::from_ratio with zero denominator");
        Fx(narrow(num as i64 * Self::ONE_I64 / den as i64))
    }

    /// The largest integer less than or equal to `self` (floor, also for negative values).
    #[must_use]
    #[inline]
    pub const fn to_int_floor(self) -> i32 {
        self.0 >> Self::FRAC_BITS
    }

    /// Absolute value. `Fx::MIN.abs()` overflows.
    #[must_use]
    #[inline]
    pub const fn abs(self) -> Fx {
        Fx(self.0.abs())
    }
}

/// Narrows a 64-bit intermediate to a raw `Fx` value, applying the crate's overflow policy.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the overflow policy is checked in debug builds and wraps in release, like i32"
)]
const fn narrow(value: i64) -> i32 {
    debug_assert!(
        value >= i32::MIN as i64 && value <= i32::MAX as i64,
        "Fx overflow"
    );
    value as i32
}

impl Add for Fx {
    type Output = Fx;
    #[inline]
    fn add(self, rhs: Fx) -> Fx {
        Fx(self.0 + rhs.0)
    }
}

impl Sub for Fx {
    type Output = Fx;
    #[inline]
    fn sub(self, rhs: Fx) -> Fx {
        Fx(self.0 - rhs.0)
    }
}

impl Neg for Fx {
    type Output = Fx;
    #[inline]
    fn neg(self) -> Fx {
        Fx(-self.0)
    }
}

/// Fixed-point product, rounded toward zero.
impl Mul for Fx {
    type Output = Fx;
    #[inline]
    fn mul(self, rhs: Fx) -> Fx {
        Fx(narrow(i64::from(self.0) * i64::from(rhs.0) / Fx::ONE_I64))
    }
}

/// Fixed-point quotient, rounded toward zero. Panics if `rhs` is zero.
impl Div for Fx {
    type Output = Fx;
    #[inline]
    fn div(self, rhs: Fx) -> Fx {
        Fx(narrow(i64::from(self.0) * Fx::ONE_I64 / i64::from(rhs.0)))
    }
}

/// Scales by an integer. Exact unless it overflows.
impl Mul<i32> for Fx {
    type Output = Fx;
    #[inline]
    fn mul(self, rhs: i32) -> Fx {
        Fx(self.0 * rhs)
    }
}

/// Divides by an integer, rounded toward zero. Panics if `rhs` is zero.
///
/// `Fx::MIN / -1` overflows and follows the module's overflow policy (debug panic, release
/// wrap); a plain `i32` division would panic unconditionally there, even in release builds.
impl Div<i32> for Fx {
    type Output = Fx;
    #[inline]
    fn div(self, rhs: i32) -> Fx {
        Fx(narrow(i64::from(self.0) / i64::from(rhs)))
    }
}

impl AddAssign for Fx {
    #[inline]
    fn add_assign(&mut self, rhs: Fx) {
        *self = *self + rhs;
    }
}

impl SubAssign for Fx {
    #[inline]
    fn sub_assign(&mut self, rhs: Fx) {
        *self = *self - rhs;
    }
}

impl MulAssign for Fx {
    #[inline]
    fn mul_assign(&mut self, rhs: Fx) {
        *self = *self * rhs;
    }
}

impl DivAssign for Fx {
    #[inline]
    fn div_assign(&mut self, rhs: Fx) {
        *self = *self / rhs;
    }
}

/// Decimal with four fractional digits, truncated toward zero, e.g. `-1.5000`. For humans only
/// (debug overlay, test failures); never parse it back.
impl fmt::Display for Fx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let magnitude = self.0.unsigned_abs();
        let int = magnitude >> Self::FRAC_BITS;
        let frac = (u64::from(magnitude & Self::FRAC_MASK) * 10_000) >> Self::FRAC_BITS;
        let sign = if self.0 < 0 { "-" } else { "" };
        write!(f, "{sign}{int}.{frac:04}")
    }
}

/// A 2D vector of [`Fx`], used for world positions and offsets in tile units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FxVec {
    /// Horizontal component; grows to the east (right).
    pub x: Fx,
    /// Vertical component; grows to the south (down).
    pub y: Fx,
}

impl FxVec {
    /// `(0, 0)`.
    pub const ZERO: FxVec = FxVec::new(Fx::ZERO, Fx::ZERO);

    /// Creates a vector from its components.
    #[must_use]
    #[inline]
    pub const fn new(x: Fx, y: Fx) -> FxVec {
        FxVec { x, y }
    }

    /// The centre of tile `(tx, ty)`, i.e. `(tx + 0.5, ty + 0.5)`.
    #[must_use]
    #[inline]
    pub const fn tile_center(tx: i32, ty: i32) -> FxVec {
        FxVec::new(
            Fx(Fx::from_int(tx).0 + Fx::HALF.0),
            Fx(Fx::from_int(ty).0 + Fx::HALF.0),
        )
    }

    /// The tile containing this position (both components floored). The result may be outside
    /// the map; check it with [`Map::in_bounds`](crate::Map::in_bounds).
    #[must_use]
    #[inline]
    pub const fn tile(self) -> (i32, i32) {
        (self.x.to_int_floor(), self.y.to_int_floor())
    }

    /// Euclidean length, rounded down to the nearest raw unit.
    ///
    /// Computed exactly with 64-bit intermediates and an integer square root, so there is no
    /// intermediate overflow; only a result above [`Fx::MAX`] overflows, which needs components
    /// beyond ±23170 tiles.
    #[must_use]
    pub fn length(self) -> Fx {
        let x = u64::from(self.x.0.unsigned_abs());
        let y = u64::from(self.y.0.unsigned_abs());
        Fx(narrow((x * x + y * y).isqrt().cast_signed()))
    }

    /// Moves from `self` toward `target` by at most `max_step` (Euclidean distance).
    ///
    /// - If `self` is within `max_step` of `target` (compared exactly, on squared raw values),
    ///   returns `target` exactly, so movers land on their destination instead of oscillating
    ///   around it. This includes `self == target`.
    /// - Otherwise a `max_step` of zero returns `self`. A negative `max_step` is a logic error:
    ///   it panics in debug builds and is treated as zero in release builds.
    /// - Otherwise the result is `self + s` where, with `d = target - self`:
    ///   - `|s| <= max_step`: it never moves further than allowed;
    ///   - each component of `s` is zero or has the sign of the matching component of `d`, and
    ///     is no larger in magnitude: it never overshoots, on either axis;
    ///   - `|s| > max_step - 4` raw units: rounding never noticeably shortens a step;
    ///   - `s` lies within one raw unit of the line through `self` and `target`;
    ///   - `|d - s| < |d|` strictly, so repeated calls reach `target` in finitely many steps,
    ///     even with `max_step == Fx::EPSILON`.
    ///
    /// # Rounding
    /// All arithmetic is on 64-bit integer magnitudes; the signs of `d` are applied last, so the
    /// result is exactly symmetric under mirroring either axis and under translation. Let
    /// `major` be the larger of `|d.x|` and `|d.y|` (`x` on a tie) and `minor` the other one:
    ///
    /// 1. `major_step = major * max_step / ceil(|d|)`, rounded down. Dividing by the *ceiling*
    ///    of the exact distance guarantees the step never exceeds `max_step`. If this rounds to
    ///    zero (only possible when `max_step` is one raw unit) it is raised to one raw unit, so
    ///    progress never stalls.
    /// 2. `minor_step = minor * major_step / major`, rounded to nearest with ties away from zero,
    ///    which keeps the step on the line toward `target` as closely as the grid allows.
    ///    Rounding toward zero instead would make the minor axis lag systematically.
    /// 3. If that makes `|s|` exceed `max_step`, `minor_step` is lowered by one raw unit, which
    ///    always suffices.
    ///
    /// # Repeated steps
    /// Every call re-aims from the current position, so the sub-raw rounding errors of a walk
    /// are never corrected toward the *original* start-target line. For `max_step > 4` raw units
    /// the walk stays within about `distance / (e * (max_step - 4))` raw units of that line
    /// (`e` = 2.718), and in practice far closer: tile-to-tile moves at 0.05 tiles per tick stay
    /// within a few raw units. Very long walks with tiny steps can drift visibly, and with
    /// `max_step` of only a few raw units the walk degenerates into a staircase; movement that
    /// must follow one long line exactly should interpolate from a fixed origin instead.
    ///
    /// # Overflow
    /// `target - self` must be representable (always true for two positions on a map);
    /// otherwise the module's overflow policy applies. No intermediate value can overflow.
    #[must_use]
    pub fn step_towards(self, target: FxVec, max_step: Fx) -> FxVec {
        debug_assert!(
            max_step >= Fx::ZERO,
            "FxVec::step_towards with negative max_step {max_step}"
        );
        let delta = target - self;
        let abs_x = u64::from(delta.x.0.unsigned_abs());
        let abs_y = u64::from(delta.y.0.unsigned_abs());
        // Magnitudes are at most 2^31 and `step` below 2^31, so no product below reaches 2^64.
        let step = u64::from(max_step.0.max(0).unsigned_abs());
        let step_sq = step * step;
        let dist_sq = abs_x * abs_x + abs_y * abs_y;
        if dist_sq <= step_sq {
            return target;
        }
        if step == 0 {
            return self;
        }

        let x_is_major = abs_x >= abs_y;
        let (major, minor) = if x_is_major {
            (abs_x, abs_y)
        } else {
            (abs_y, abs_x)
        };
        // Now `0 < step < |d| <= ceil(|d|)` and `major >= 1`, so before the raise to one
        // `major_step < major`, and after it `1 <= major_step <= min(step, major)`.
        let major_step = (major * step / isqrt_ceil(dist_sq)).max(1);
        let mut minor_step = (2 * minor * major_step + major) / (2 * major);
        if major_step * major_step + minor_step * minor_step > step_sq {
            // Either the nearest rounding went up and the floor (which lies within the exact
            // line's length) fits, or `major_step` was raised to `step == 1` and the minor step
            // must be zero. In both cases one raw unit less is enough, and `minor_step >= 1`
            // because `major_step <= step` alone always fits.
            minor_step -= 1;
        }
        debug_assert!(major_step * major_step + minor_step * minor_step <= step_sq);

        let (step_x, step_y) = if x_is_major {
            (major_step, minor_step)
        } else {
            (minor_step, major_step)
        };
        self + FxVec::new(signed_like(delta.x, step_x), signed_like(delta.y, step_y))
    }
}

/// `ceil(sqrt(n))`, exact.
fn isqrt_ceil(n: u64) -> u64 {
    let root = n.isqrt();
    if root * root == n { root } else { root + 1 }
}

/// The value with magnitude `magnitude` (at most `|sign_of|`) and the sign of `sign_of`.
fn signed_like(sign_of: Fx, magnitude: u64) -> Fx {
    debug_assert!(magnitude <= u64::from(sign_of.0.unsigned_abs()));
    // `magnitude <= 2^31` fits an i64, and its negation fits an i32.
    let magnitude = magnitude.cast_signed();
    Fx(narrow(if sign_of.0 < 0 { -magnitude } else { magnitude }))
}

impl Add for FxVec {
    type Output = FxVec;
    #[inline]
    fn add(self, rhs: FxVec) -> FxVec {
        FxVec::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl Sub for FxVec {
    type Output = FxVec;
    #[inline]
    fn sub(self, rhs: FxVec) -> FxVec {
        FxVec::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl Neg for FxVec {
    type Output = FxVec;
    #[inline]
    fn neg(self) -> FxVec {
        FxVec::new(-self.x, -self.y)
    }
}

/// Scales both components, rounding each toward zero.
impl Mul<Fx> for FxVec {
    type Output = FxVec;
    #[inline]
    fn mul(self, rhs: Fx) -> FxVec {
        FxVec::new(self.x * rhs, self.y * rhs)
    }
}

/// Divides both components, rounding each toward zero. Panics if `rhs` is zero.
impl Div<Fx> for FxVec {
    type Output = FxVec;
    #[inline]
    fn div(self, rhs: Fx) -> FxVec {
        FxVec::new(self.x / rhs, self.y / rhs)
    }
}

impl AddAssign for FxVec {
    #[inline]
    fn add_assign(&mut self, rhs: FxVec) {
        *self = *self + rhs;
    }
}

impl SubAssign for FxVec {
    #[inline]
    fn sub_assign(&mut self, rhs: FxVec) {
        *self = *self - rhs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Map;
    use alloc::format;
    use alloc::vec::Vec;

    // ---------------------------------------------------------------------------------------
    // Helpers
    // ---------------------------------------------------------------------------------------

    /// SplitMix64: a tiny deterministic generator, so property tests need no external crates
    /// and do not depend on the simulation's `Rng`.
    struct TestRng(u64);

    impl TestRng {
        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        /// Any `i32`, uniformly.
        fn raw(&mut self) -> i32 {
            u32::try_from(self.next_u64() >> 32).unwrap().cast_signed()
        }

        /// A value in `lo..=hi` (the modulo bias is irrelevant here).
        fn range(&mut self, lo: i32, hi: i32) -> i32 {
            let span = u64::try_from(i64::from(hi) - i64::from(lo)).unwrap() + 1;
            let offset = i64::try_from(self.next_u64() % span).unwrap();
            i32::try_from(i64::from(lo) + offset).unwrap()
        }

        /// A raw value whose magnitude is spread over all scales from 1 raw unit up to
        /// `2^max_bits`, so tiny and huge values are both well represented.
        fn log_scaled(&mut self, max_bits: u32) -> i32 {
            let bits = u32::try_from(self.next_u64() % u64::from(max_bits + 1)).unwrap();
            let limit = i32::try_from((1_i64 << bits) - 1).unwrap();
            self.range(0, limit)
        }
    }

    /// Raw values around every boundary where rounding or overflow behaviour changes.
    const EDGE_RAWS: [i32; 15] = [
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
    const TILE: i32 = 1 << Fx::FRAC_BITS;

    fn raw_vec(x: i32, y: i32) -> FxVec {
        FxVec::new(Fx::from_raw(x), Fx::from_raw(y))
    }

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
                assert_rounded_toward_zero(
                    result,
                    i128::from(num) * i128::from(TILE),
                    i128::from(den),
                );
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

    // ---------------------------------------------------------------------------------------
    // FxVec: tiles and length
    // ---------------------------------------------------------------------------------------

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
}
