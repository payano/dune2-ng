//! Seconds at 1× game speed, as written in the data files, to whole ticks.

use game_core::TICKS_PER_SECOND;

use crate::Decimal;

/// Seconds at 1× game speed as whole ticks, rounded down; `None` if under one tick or out
/// of range.
pub(crate) fn seconds_to_ticks(seconds: Decimal) -> Option<u32> {
    lifetime_ticks(seconds).filter(|&t| t > 0)
}

/// Seconds at 1× game speed as whole ticks, rounded down, zero allowed; `None` if negative
/// or out of range.
pub(crate) fn lifetime_ticks(seconds: Decimal) -> Option<u32> {
    let (units, scale) = seconds.parts();
    units
        .checked_mul(i64::from(TICKS_PER_SECOND))
        .map(|t| t / 10i64.pow(scale))
        .and_then(|t| u32::try_from(t).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(text: &str) -> Decimal {
        text.parse().expect("a decimal")
    }

    #[test]
    fn seconds_round_down_to_ticks() {
        assert_eq!(seconds_to_ticks(seconds("2.57")), Some(51));
        assert_eq!(seconds_to_ticks(seconds("0.05")), Some(1));
        assert_eq!(seconds_to_ticks(seconds("0.04")), None, "under one tick");
        assert_eq!(seconds_to_ticks(seconds("-1")), None);
    }

    #[test]
    fn lifetimes_may_be_zero_but_not_negative() {
        assert_eq!(lifetime_ticks(seconds("0")), Some(0));
        assert_eq!(lifetime_ticks(seconds("1.5")), Some(30));
        assert_eq!(lifetime_ticks(seconds("-1")), None);
    }
}
