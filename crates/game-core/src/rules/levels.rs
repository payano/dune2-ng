//! The base level tables: what raising a base to its next levels takes (see
//! [`level`](crate::base::level) for the rules a world plays them by).

use alloc::vec::Vec;

use super::{BuildingKind, Recipe, Rules};

/// A player's base level: [`BaseLevel::FIRST`] at the start, up to [`Rules::top_base_level`].
/// Every recipe needs one ([`Recipe::needs_base`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BaseLevel(pub u8);

impl BaseLevel {
    /// The level every player starts at, and drops back to when their last yard is lost.
    pub const FIRST: BaseLevel = BaseLevel(1);

    /// The level after this one.
    #[must_use]
    pub const fn next(self) -> BaseLevel {
        BaseLevel(self.0.saturating_add(1))
    }
}

/// How bases are raised past level 1: the upgrades, made at one building type like anything
/// else (an [`Item::BaseLevel`](crate::Item::BaseLevel) in its queue).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BaseLevels {
    /// The building type whose queue makes the upgrades (the construction yard). A player who
    /// has none of it left drops to [`BaseLevel::FIRST`].
    pub at: BuildingKind,
    /// The upgrade to level 2 first, then to level 3, and so on.
    pub upgrades: Vec<LevelUpgrade>,
}

/// What one upgrade of a base to the next level takes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LevelUpgrade {
    /// Credits, paid a little each tick of production.
    pub cost: u32,
    /// Production time in ticks at full speed. Positive.
    pub ticks: u32,
    /// Building types the player must have standing to queue it and while it is made; each
    /// one exists and none is a wall.
    pub needs: Vec<BuildingKind>,
}

impl Rules {
    /// The highest base level these rules let a player reach: 1 without upgrades.
    #[must_use]
    pub fn top_base_level(&self) -> BaseLevel {
        let upgrades = self.base_levels.as_ref().map_or(0, |l| l.upgrades.len());
        BaseLevel(u8::try_from(upgrades + 1).unwrap_or(u8::MAX))
    }

    /// The upgrade that raises a base to `level`, if these rules have one.
    #[must_use]
    pub fn level_upgrade(&self, level: BaseLevel) -> Option<&LevelUpgrade> {
        let i = usize::from(level.0).checked_sub(2)?;
        self.base_levels.as_ref()?.upgrades.get(i)
    }

    /// The recipe of the upgrade to `level`: made at [`BaseLevels::at`], needing the level
    /// below.
    pub(super) fn level_recipe(&self, level: BaseLevel) -> Option<Recipe> {
        let upgrade = self.level_upgrade(level)?;
        Some(Recipe {
            made_at: self.base_levels.as_ref()?.at,
            cost: upgrade.cost,
            ticks: upgrade.ticks,
            needs_base: BaseLevel(level.0 - 1),
        })
    }

    /// The level upgrades a `producer` building makes, lowest first.
    pub(super) fn levels_made_at(&self, producer: BuildingKind) -> impl Iterator<Item = BaseLevel> {
        let upgrades = (self.base_levels.as_ref())
            .filter(|l| l.at == producer)
            .map_or(0, |l| l.upgrades.len());
        (2..)
            .take(upgrades)
            .filter_map(|l| u8::try_from(l).ok().map(BaseLevel))
    }

    /// Whether the base levels are usable: the upgrades are made at an existing building that
    /// is no wall, take time and need existing buildings that are no walls; there are fewer
    /// than 255 levels, and every recipe needs a level the rules have.
    pub(super) fn base_levels_fit(&self) -> bool {
        let real = |kind: BuildingKind| self.building(kind).is_some_and(|b| !b.wall);
        let upgrades_fit = self.base_levels.as_ref().is_none_or(|l| {
            real(l.at)
                && l.upgrades.len() < usize::from(u8::MAX)
                && (l.upgrades.iter()).all(|u| u.ticks > 0 && u.needs.iter().all(|&k| real(k)))
        });
        let top = self.top_base_level();
        let reachable = |recipe: &Option<Recipe>| {
            recipe.is_none_or(|r| (BaseLevel::FIRST..=top).contains(&r.needs_base))
        };
        upgrades_fit
            && self.units.iter().all(|u| reachable(&u.recipe))
            && self.buildings.iter().all(|b| reachable(&b.recipe))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::tests::{rules as test_rules, with_levels as levelled};

    const YARD: BuildingKind = BuildingKind(0);
    const POST: BuildingKind = BuildingKind(2);

    #[test]
    fn levels_count_from_one() {
        assert_eq!(test_rules().top_base_level(), BaseLevel::FIRST);
        let rules = levelled();
        assert_eq!(rules.top_base_level(), BaseLevel(3));
        assert_eq!(rules.level_upgrade(BaseLevel::FIRST), None);
        assert_eq!(rules.level_upgrade(BaseLevel(3)).map(|u| u.cost), Some(200));
        assert_eq!(rules.level_upgrade(BaseLevel(4)), None);
        let recipe = rules.level_recipe(BaseLevel(3)).expect("level 3");
        assert_eq!((recipe.made_at, recipe.needs_base), (YARD, BaseLevel(2)));
        let made: Vec<_> = rules.levels_made_at(YARD).collect();
        assert_eq!(made, [BaseLevel(2), BaseLevel(3)]);
        assert_eq!(rules.levels_made_at(POST).count(), 0);
    }

    #[test]
    fn levels_fit_only_with_real_buildings_and_reachable_needs() {
        assert!(levelled().base_levels_fit());
        let mut rules = levelled();
        rules.base_levels.as_mut().expect("levels").upgrades[1].ticks = 0;
        assert!(!rules.base_levels_fit(), "an upgrade takes time");
        let mut rules = levelled();
        rules.base_levels.as_mut().expect("levels").at = BuildingKind(99);
        assert!(!rules.base_levels_fit(), "made at a real building");
        let mut rules = test_rules();
        if let Some(r) = rules.units[0].recipe.as_mut() {
            r.needs_base = BaseLevel(2);
        }
        assert!(!rules.base_levels_fit(), "level 2 is out of reach");
    }
}
