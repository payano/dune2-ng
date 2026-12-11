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

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
mod vec;

use core::fmt;
use core::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Sub, SubAssign};

pub use vec::FxVec;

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
