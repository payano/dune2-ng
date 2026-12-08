//! Exact decimal numbers in data files, and their conversion to fixed point.
//!
//! # Why strings
//! The simulation is fixed point ([`Fx`], 16.16) and must be bit-identical on every machine.
//! A RON literal like `2.5` is handed to serde as an `f64`, so a balance value would pass
//! through floating point on its way in. Fractional values are therefore written as decimal
//! *strings*, `"2.5"`, and parsed here with integer maths only.
//!
//! # Format
//! An optional `-`, one to [`Decimal::MAX_INT_DIGITS`] digits, and optionally a `.` followed by
//! one to [`Decimal::MAX_FRACTION_DIGITS`] digits. Nothing else: no `+`, exponent, spaces or
//! digit separators. `"2"`, `"2.5"`, `"-0.125"` and `"0.0001"` are valid.
//!
//! # Conversion
//! A [`Decimal`] is the exact rational `units / 10^scale`. [`Decimal::to_fx_per`] divides it by
//! a whole number (a time base: per second → per tick) and rounds **toward zero** to the
//! nearest raw fixed-point unit (1/65536), like [`Fx::from_ratio`]: `raw = units × 65536 /
//! (10^scale × divisor)` in `i64`, truncated. Pure integer arithmetic, so every machine gets
//! the same raw value. Values that are multiples of 1/65536 (`"0.5"`, `"2.5"` tiles/s at 20
//! ticks/s = 1/8 tile per tick) convert exactly; others (`"1.5"` tiles/s = 0.075 tile per
//! tick) lose less than one raw unit, always the same way.

use std::fmt;
use std::str::FromStr;

use game_core::Fx;
use serde::{Deserialize, Serialize};

/// An exact decimal value read from a data file (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Decimal {
    /// The value times `10^scale`.
    units: i64,
    /// Fraction digits, `0..=MAX_FRACTION_DIGITS`.
    scale: u32,
}

/// Why a string is not a [`Decimal`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecimalError(String);

impl fmt::Display for DecimalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "`{}` is not a decimal number like \"2.5\" (at most {} digits before and {} after \
             the point)",
            self.0,
            Decimal::MAX_INT_DIGITS,
            Decimal::MAX_FRACTION_DIGITS
        )
    }
}

impl std::error::Error for DecimalError {}

impl Decimal {
    /// Most digits before the point.
    pub const MAX_INT_DIGITS: usize = 6;
    /// Most digits after the point.
    pub const MAX_FRACTION_DIGITS: usize = 4;

    /// The value `units / 10^scale`.
    ///
    /// # Panics
    /// If `scale` exceeds [`Decimal::MAX_FRACTION_DIGITS`].
    #[must_use]
    pub fn new(units: i64, scale: u32) -> Decimal {
        assert!(scale as usize <= Self::MAX_FRACTION_DIGITS);
        Decimal { units, scale }
    }

    /// The value times `10^scale`, and `scale`.
    #[must_use]
    pub const fn parts(self) -> (i64, u32) {
        (self.units, self.scale)
    }

    /// The value divided by `divisor`, rounded toward zero to a raw [`Fx`] unit (see the
    /// module docs); `None` if `divisor` is not positive or the result does not fit an `Fx`.
    #[must_use]
    pub fn to_fx_per(self, divisor: i32) -> Option<Fx> {
        if divisor <= 0 {
            return None;
        }
        let den = 10i64.pow(self.scale) * i64::from(divisor);
        // |units| < 10^10 and the scale factor is 2^16, so the product fits an i64.
        let raw = self.units * i64::from(Fx::ONE.raw()) / den;
        i32::try_from(raw).ok().map(Fx::from_raw)
    }

    /// The value rounded toward zero to a raw [`Fx`] unit; `None` if it does not fit.
    #[must_use]
    pub fn to_fx(self) -> Option<Fx> {
        self.to_fx_per(1)
    }
}

impl FromStr for Decimal {
    type Err = DecimalError;

    fn from_str(s: &str) -> Result<Decimal, DecimalError> {
        let error = || DecimalError(s.to_string());
        let (negative, digits) = match s.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, s),
        };
        let (int, frac) = match digits.split_once('.') {
            Some((int, frac)) => (int, Some(frac)),
            None => (digits, None),
        };
        let all_digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        if !all_digits(int) || int.len() > Self::MAX_INT_DIGITS {
            return Err(error());
        }
        if let Some(frac) = frac
            && (!all_digits(frac) || frac.len() > Self::MAX_FRACTION_DIGITS)
        {
            return Err(error());
        }
        let frac = frac.unwrap_or("");
        let mut units: i64 = 0;
        for b in int.bytes().chain(frac.bytes()) {
            units = units * 10 + i64::from(b - b'0');
        }
        Ok(Decimal {
            units: if negative { -units } else { units },
            scale: u32::try_from(frac.len()).map_err(|_| error())?,
        })
    }
}

impl TryFrom<String> for Decimal {
    type Error = DecimalError;

    fn try_from(s: String) -> Result<Decimal, DecimalError> {
        s.parse()
    }
}

impl fmt::Display for Decimal {
    /// The canonical form: as many fraction digits as the scale, so parsing it gives back the
    /// same value and scale.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.units < 0 { "-" } else { "" };
        let abs = self.units.unsigned_abs();
        if self.scale == 0 {
            return write!(f, "{sign}{abs}");
        }
        let pow = 10u64.pow(self.scale);
        let width = self.scale as usize;
        write!(f, "{sign}{}.{:0width$}", abs / pow, abs % pow)
    }
}

impl From<Decimal> for String {
    fn from(d: Decimal) -> String {
        d.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Decimal {
        s.parse().unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn parses_exactly() {
        assert_eq!(d("2.5").parts(), (25, 1));
        assert_eq!(d("2").parts(), (2, 0));
        assert_eq!(d("-0.125").parts(), (-125, 3));
        assert_eq!(d("0.0001").parts(), (1, 4));
        assert_eq!(d("007.50").parts(), (750, 2));
        assert_eq!(d("999999.9999").parts(), (9_999_999_999, 4));
    }

    #[test]
    fn rejects_everything_else() {
        for bad in [
            "", "-", ".", "1.", ".5", "+1", "1e3", "1.2.3", " 1", "1 ", "1_000", "0x10", "1,5",
            "1.23456", "1234567", "--1", "NaN", "inf",
        ] {
            assert!(bad.parse::<Decimal>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn converts_to_fixed_point_with_integer_maths() {
        // Exact: multiples of 1/65536.
        assert_eq!(d("0.5").to_fx(), Some(Fx::from_raw(32_768)));
        assert_eq!(d("-2").to_fx(), Some(Fx::from_int(-2)));
        assert_eq!(d("2.5").to_fx_per(20), Some(Fx::from_ratio(1, 8)));
        // Inexact: truncated toward zero, the same as Fx::from_ratio.
        assert_eq!(d("1.5").to_fx_per(20), Some(Fx::from_ratio(3, 40)));
        assert_eq!(d("1.5").to_fx_per(20), Some(Fx::from_raw(4915)));
        assert_eq!(d("0.0001").to_fx(), Some(Fx::from_raw(6)));
        assert_eq!(d("-0.0001").to_fx(), Some(Fx::from_raw(-6)));
        assert_eq!(d("0.1").to_fx(), Some(Fx::from_raw(6553)));
        // Out of range or a bad divisor.
        assert_eq!(d("999999").to_fx(), None);
        assert_eq!(d("32767").to_fx(), Some(Fx::from_int(32_767)));
        assert_eq!(d("1").to_fx_per(0), None);
        assert_eq!(d("1").to_fx_per(-1), None);
    }

    #[test]
    fn display_round_trips() {
        for s in ["2.5", "2", "-0.125", "0.0001", "-3", "10.10", "0.0000"] {
            let value = d(s);
            assert_eq!(value.to_string(), s);
            assert_eq!(d(&value.to_string()), value);
        }
        assert_eq!(d("007.50").to_string(), "7.50");
        assert_eq!(Decimal::new(-5, 2).to_string(), "-0.05");
    }
}
