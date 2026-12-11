//! Power: buildings supply or use it, and a player short of it produces more slowly and its
//! armed buildings reload more slowly (see [`combat`](crate::units::combat)).
//!
//! # Rules
//! - Every building of a player counts while it stands: one whose type has positive
//!   [`power`](crate::BuildingType::power) supplies that much, one with negative power uses it.
//!   A ready building still waiting in a queue counts for nothing until it is placed.
//! - A player is **short** when they use more than they supply. Their production then runs at
//!   the supplied share of the use, but never below the rules'
//!   [`low_power_min_speed`](crate::Rules::low_power_min_speed) percent ([`Power::speed`]).
//! - Slowed production advances on some ticks and waits on the others ([`Power::advances`]):
//!   at speed `n/d` an item advances on tick `t` when `⌊(t+1)·n/d⌋ > ⌊t·n/d⌋`, so it makes
//!   exactly `n/d` of the ticks' progress over any run, evenly spread, with no state of its
//!   own. Each advance costs what it costs at full power: an item costs the same, it only
//!   takes longer. All of a player's producers advance on the same ticks.
//! - Power changes take effect in the tick after: it is counted at the start of production,
//!   after the tick's commands (so a plant placed this tick already helps).

use crate::base::building::Building;
use crate::rules::{PlayerId, Rules};

/// A player's power: what their buildings supply and use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Power {
    /// Power supplied by the player's buildings.
    pub supplied: u32,
    /// Power used by the player's buildings.
    pub used: u32,
}

impl Power {
    /// Sums the power of `owner`'s `buildings`.
    #[must_use]
    pub fn of(rules: &Rules, buildings: &[Building], owner: PlayerId) -> Power {
        let mut power = Power::default();
        for b in buildings.iter().filter(|b| b.owner == owner) {
            let p = rules.building(b.kind).map_or(0, |t| t.power);
            if p > 0 {
                power.supplied = power.supplied.saturating_add(p.unsigned_abs());
            } else {
                power.used = power.used.saturating_add(p.unsigned_abs());
            }
        }
        power
    }

    /// Whether the buildings use more than they supply.
    #[must_use]
    pub const fn is_short(self) -> bool {
        self.used > self.supplied
    }

    /// Production speed as a fraction `(numerator, denominator)` of full speed: `(1, 1)` with
    /// enough power, else `max(supplied, used × min_speed / 100) / used`.
    #[must_use]
    pub fn speed(self, min_speed: u32) -> (u64, u64) {
        if !self.is_short() {
            return (1, 1);
        }
        let floor = u64::from(self.used) * u64::from(min_speed.min(100));
        let num = (u64::from(self.supplied) * 100).max(floor);
        (num, u64::from(self.used) * 100)
    }

    /// Whether production advances on `tick` (see the module rules).
    #[must_use]
    pub fn advances(self, min_speed: u32, tick: u64) -> bool {
        let (num, den) = self.speed(min_speed);
        if num >= den {
            return true;
        }
        let (num, den, t) = (u128::from(num), u128::from(den), u128::from(tick));
        (t + 1) * num / den > t * num / den
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn power(supplied: u32, used: u32) -> Power {
        Power { supplied, used }
    }

    fn advances_in(p: Power, min: u32, ticks: u64) -> u64 {
        (0..ticks).filter(|&t| p.advances(min, t)).count() as u64
    }

    #[test]
    fn enough_power_is_full_speed() {
        for p in [power(0, 0), power(10, 10), power(100, 30)] {
            assert!(!p.is_short());
            assert_eq!(p.speed(25), (1, 1));
            assert_eq!(advances_in(p, 25, 100), 100);
        }
    }

    #[test]
    fn short_power_slows_to_the_supplied_share_but_not_below_the_floor() {
        assert!(power(50, 100).is_short());
        assert_eq!(advances_in(power(50, 100), 25, 100), 50);
        assert_eq!(advances_in(power(30, 40), 25, 400), 300);
        assert_eq!(advances_in(power(10, 100), 25, 100), 25);
        assert_eq!(advances_in(power(0, 100), 25, 100), 25);
        assert_eq!(advances_in(power(0, 100), 0, 1000), 0);
        assert_eq!(advances_in(power(0, 100), 100, 100), 100);
    }

    #[test]
    fn slowed_ticks_are_spread_evenly() {
        // Two thirds: never two waits in a row, never three advances in a row.
        let p = power(20, 30);
        let pattern: alloc::vec::Vec<bool> = (0..30).map(|t| p.advances(0, t)).collect();
        for w in pattern.windows(2) {
            assert!(w[0] || w[1], "{pattern:?}");
        }
        for w in pattern.windows(3) {
            assert!(!(w[0] && w[1] && w[2]), "{pattern:?}");
        }
        // Huge ticks do not overflow.
        assert_eq!(advances_in(power(1, 3), 0, 3), 1);
        let late = (u64::MAX - 300..u64::MAX)
            .filter(|&t| p.advances(0, t))
            .count();
        assert_eq!(late, 200);
    }
}
