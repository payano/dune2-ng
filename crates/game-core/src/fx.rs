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
    pub const fn from_raw(raw: i32) -> Fx {
        Fx(raw)
    }

    /// The raw 16.16 value. Exact; this is what checksums and save files store.
    #[must_use]
    pub const fn raw(self) -> i32 {
        self.0
    }

    /// Converts an integer. Exact for `n` in [`Fx::INT_MIN`]`..=`[`Fx::INT_MAX`]; anything else
    /// is an overflow (see the module docs).
    #[must_use]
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
    pub const fn from_ratio(num: i32, den: i32) -> Fx {
        assert!(den != 0, "Fx::from_ratio with zero denominator");
        Fx(narrow(num as i64 * Self::ONE_I64 / den as i64))
    }

    /// The largest integer less than or equal to `self` (floor, also for negative values).
    #[must_use]
    pub const fn to_int_floor(self) -> i32 {
        self.0 >> Self::FRAC_BITS
    }

    /// Absolute value. `Fx::MIN.abs()` overflows.
    #[must_use]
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
    fn add(self, rhs: Fx) -> Fx {
        Fx(self.0 + rhs.0)
    }
}

impl Sub for Fx {
    type Output = Fx;
    fn sub(self, rhs: Fx) -> Fx {
        Fx(self.0 - rhs.0)
    }
}

impl Neg for Fx {
    type Output = Fx;
    fn neg(self) -> Fx {
        Fx(-self.0)
    }
}

/// Fixed-point product, rounded toward zero.
impl Mul for Fx {
    type Output = Fx;
    fn mul(self, rhs: Fx) -> Fx {
        Fx(narrow(i64::from(self.0) * i64::from(rhs.0) / Fx::ONE_I64))
    }
}

/// Fixed-point quotient, rounded toward zero. Panics if `rhs` is zero.
impl Div for Fx {
    type Output = Fx;
    fn div(self, rhs: Fx) -> Fx {
        Fx(narrow(i64::from(self.0) * Fx::ONE_I64 / i64::from(rhs.0)))
    }
}

/// Scales by an integer. Exact unless it overflows.
impl Mul<i32> for Fx {
    type Output = Fx;
    fn mul(self, rhs: i32) -> Fx {
        Fx(self.0 * rhs)
    }
}

/// Divides by an integer, rounded toward zero. Panics if `rhs` is zero.
impl Div<i32> for Fx {
    type Output = Fx;
    fn div(self, rhs: i32) -> Fx {
        Fx(self.0 / rhs)
    }
}

impl AddAssign for Fx {
    fn add_assign(&mut self, rhs: Fx) {
        *self = *self + rhs;
    }
}

impl SubAssign for Fx {
    fn sub_assign(&mut self, rhs: Fx) {
        *self = *self - rhs;
    }
}

impl MulAssign for Fx {
    fn mul_assign(&mut self, rhs: Fx) {
        *self = *self * rhs;
    }
}

impl DivAssign for Fx {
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
    pub const fn new(x: Fx, y: Fx) -> FxVec {
        FxVec { x, y }
    }

    /// The centre of tile `(tx, ty)`, i.e. `(tx + 0.5, ty + 0.5)`.
    #[must_use]
    pub const fn tile_center(tx: i32, ty: i32) -> FxVec {
        FxVec::new(
            Fx(Fx::from_int(tx).0 + Fx::HALF.0),
            Fx(Fx::from_int(ty).0 + Fx::HALF.0),
        )
    }

    /// The tile containing this position (both components floored). The result may be outside
    /// the map; check it with [`Map::in_bounds`](crate::Map::in_bounds).
    #[must_use]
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
    /// - If `self` is within `max_step` of `target`, returns `target` exactly, so movers land on
    ///   their destination instead of oscillating around it.
    /// - Otherwise returns `self + (target - self) * max_step / distance`, each component
    ///   computed with 64-bit intermediates and rounded toward zero. The step therefore never
    ///   overshoots and never exceeds `max_step`.
    /// - A `max_step` of zero returns `self`. A negative `max_step` is a logic error and panics in
    ///   debug builds.
    #[must_use]
    pub fn step_towards(self, target: FxVec, max_step: Fx) -> FxVec {
        let _ = (target, max_step);
        todo!("M1-02")
    }
}

impl Add for FxVec {
    type Output = FxVec;
    fn add(self, rhs: FxVec) -> FxVec {
        FxVec::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl Sub for FxVec {
    type Output = FxVec;
    fn sub(self, rhs: FxVec) -> FxVec {
        FxVec::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl Neg for FxVec {
    type Output = FxVec;
    fn neg(self) -> FxVec {
        FxVec::new(-self.x, -self.y)
    }
}

/// Scales both components, rounding each toward zero.
impl Mul<Fx> for FxVec {
    type Output = FxVec;
    fn mul(self, rhs: Fx) -> FxVec {
        FxVec::new(self.x * rhs, self.y * rhs)
    }
}

/// Divides both components, rounding each toward zero. Panics if `rhs` is zero.
impl Div<Fx> for FxVec {
    type Output = FxVec;
    fn div(self, rhs: Fx) -> FxVec {
        FxVec::new(self.x / rhs, self.y / rhs)
    }
}

impl AddAssign for FxVec {
    fn add_assign(&mut self, rhs: FxVec) {
        *self = *self + rhs;
    }
}

impl SubAssign for FxVec {
    fn sub_assign(&mut self, rhs: FxVec) {
        *self = *self - rhs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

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
    }
}
