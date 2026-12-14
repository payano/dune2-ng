//! The base levels of `buildings.ron` ([`BaseLevelsDef`]) as the simulation's table.

use game_core::{BaseLevels, LevelUpgrade};

use super::tables::Names;
use crate::ticks::seconds_to_ticks;
use crate::{BUILDINGS_FILE, BaseLevelsDef, DataError};

/// The base levels of `buildings.ron`, if it has them: building names looked up, times in
/// ticks.
pub(super) fn base_levels(
    def: Option<&BaseLevelsDef>,
    names: &Names<'_>,
) -> Result<Option<BaseLevels>, DataError> {
    let Some(def) = def else {
        return Ok(None);
    };
    let error = |message: String| DataError::Value {
        file: BUILDINGS_FILE.into(),
        message: format!("base_levels: {message}"),
    };
    let building = |name: &str| {
        (names.building(name)).ok_or_else(|| error(format!("unknown building `{name}`")))
    };
    let upgrades = (def.upgrades.iter())
        .map(|u| {
            Ok(LevelUpgrade {
                cost: u.cost,
                ticks: seconds_to_ticks(u.time)
                    .ok_or_else(|| error(format!("time {} out of range", u.time)))?,
                needs: u
                    .needs
                    .iter()
                    .map(|n| building(n))
                    .collect::<Result<_, _>>()?,
            })
        })
        .collect::<Result<_, DataError>>()?;
    Ok(Some(BaseLevels {
        at: building(&def.at)?,
        upgrades,
    }))
}

#[cfg(test)]
mod tests {
    use game_core::{BaseLevel, BuildingKind, Item, RulesError};

    use crate::{DataError, rules_from_str};

    const UNITS: &str = r#"#![enable(implicit_some)] (units: [(name: "t", speed: "1", health: 10, sight: 3, armour: "a",
        build: (at: "yard", cost: 10, time: "1", needs_base: 2))])"#;
    const WEAPONS: &str = r#"(chase_range: "2", wreck_time: "1.5", ruin_time: "0",
        threat_margin: "1.5", threat_time: "2", high_ground_sight: 2, high_ground_range: "0.5",
        armours: ["a"], weapons: [])"#;

    /// `buildings.ron` with a yard and a plant and these `base_levels`.
    fn buildings(levels: &str) -> String {
        format!(
            r#"#![enable(implicit_some)] (build_distance: 2, low_power_min_speed: 25, buildings: [
                (name: "yard", size: (3, 3), health: 10, armour: "a", sight: 3),
                (name: "plant", size: (2, 2), health: 10, armour: "a", sight: 3,
                    build: (at: "yard", cost: 5, time: "2")),
            ], {levels})"#
        )
    }

    #[test]
    fn levels_are_read_with_their_names_and_times() {
        let levels = r#"base_levels: (at: "yard", upgrades: [
            (cost: 100, time: "2.5", needs: ["plant"]), (cost: 200, time: "1")])"#;
        let rules = rules_from_str(UNITS, &buildings(levels), WEAPONS).expect("valid");
        let at_yard = rules.made_at(BuildingKind(0));
        assert!(at_yard.ends_with(&[Item::BaseLevel(BaseLevel(2)), Item::BaseLevel(BaseLevel(3))]));
        let upgrade = rules.level_upgrade(BaseLevel(2)).expect("level 2");
        assert_eq!((upgrade.cost, upgrade.ticks), (100, 50));
        assert_eq!(upgrade.needs, [BuildingKind(1)]);
        assert_eq!(
            rules.units[0].recipe.map(|r| r.needs_base),
            Some(BaseLevel(2))
        );
        let plant = rules.buildings[1].recipe.map(|r| r.needs_base);
        assert_eq!(plant, Some(BaseLevel::FIRST), "level 1 when left out");
    }

    #[test]
    fn bad_levels_are_reported() {
        let err = |levels: &str| rules_from_str(UNITS, &buildings(levels), WEAPONS).unwrap_err();
        let unknown =
            err(r#"base_levels: (at: "yard", upgrades: [(cost: 1, time: "1", needs: ["x"])])"#);
        assert!(matches!(unknown, DataError::Value { .. }), "{unknown}");
        let short = err(r#"base_levels: (at: "nowhere", upgrades: [(cost: 1, time: "1")])"#);
        assert!(matches!(short, DataError::Value { .. }), "{short}");
        // Without levels, the unit's level 2 is out of reach.
        assert!(matches!(
            err(""),
            DataError::Rules {
                error: RulesError::BadBaseLevels
            }
        ));
    }
}
