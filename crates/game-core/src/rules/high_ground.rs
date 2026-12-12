//! What high ground gives in the rules ([`HighGround`]): its sight and reach arithmetic.

use super::Rules;
use crate::fx::Fx;
use crate::map::relief::MAX_LEVEL;

/// What standing on high ground gives a unit or building (M3-09): more sight, and more weapon
/// range against targets below it. Heights count in plateau levels ([`Map::level_at`]).
/// The default gives nothing.
///
/// [`Map::level_at`]: crate::Map::level_at
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct HighGround {
    /// Extra sight per level the viewer stands at, in tiles; the total is capped at
    /// [`Rules::MAX_SIGHT`]. `0..=`[`Rules::MAX_SIGHT`].
    pub sight: i32,
    /// Extra weapon range per level the shooter stands above its target, in tiles; at most
    /// [`MAX_LEVEL`] levels count.
    /// `0..=`[`HighGround::MAX_RANGE`].
    pub range: Fx,
}

impl HighGround {
    /// The most extra range per level, in tiles: across every level a map can have, the bonus
    /// stays within [`Rules::MAX_RANGE`].
    pub const MAX_RANGE: Fx = Fx::from_int(2);

    /// The sight radius, in tiles, of a viewer with a type's `sight` standing at `level`.
    #[must_use]
    pub fn sight_at(&self, sight: i32, level: u8) -> i32 {
        sight
            .saturating_add(self.sight.saturating_mul(i32::from(level)))
            .min(Rules::MAX_SIGHT)
    }

    /// The reach, in tiles, of a weapon reaching `reach` when the shooter stands at
    /// `shooter_level` and its target at `target_level`: longer only when shooting down.
    #[must_use]
    pub fn reach(&self, reach: Fx, shooter_level: u8, target_level: u8) -> Fx {
        let above = shooter_level.saturating_sub(target_level).min(MAX_LEVEL);
        reach + self.range * i32::from(above)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sight_grows_per_level_up_to_the_most_there_is() {
        let high_ground = HighGround {
            sight: 4,
            range: Fx::ZERO,
        };
        assert_eq!(high_ground.sight_at(5, 0), 5);
        assert_eq!(high_ground.sight_at(5, 2), 13);
        assert_eq!(high_ground.sight_at(5, 3), Rules::MAX_SIGHT);
        assert_eq!(high_ground.sight_at(5, u8::MAX), Rules::MAX_SIGHT);
        assert_eq!(HighGround::default().sight_at(5, 8), 5);
    }

    #[test]
    fn the_extra_reach_counts_the_levels_above_the_target_only() {
        let high_ground = HighGround {
            sight: 0,
            range: Fx::HALF,
        };
        let three = Fx::from_int(3);
        assert_eq!(high_ground.reach(three, 2, 0), Fx::from_int(4));
        assert_eq!(high_ground.reach(three, 1, 1), three);
        assert_eq!(
            high_ground.reach(three, 0, 2),
            three,
            "uphill: the weapon's own"
        );
        // At most MAX_LEVEL levels count.
        assert_eq!(high_ground.reach(three, u8::MAX, 0), Fx::from_int(7));
    }
}
