//! The rule tables of the data files: unit, building and weapon types, with the names they
//! give looked up ([`Names`]).

use std::collections::BTreeMap;

use game_core::{
    ArmourKind, BaseLevel, BuildingKind, BuildingType, Flight, Fx, HarvesterStats, Recipe,
    StormType, TICKS_PER_SECOND, UnitType, WeaponKind, WeaponType,
};

use crate::ticks::seconds_to_ticks;
use crate::{
    BuildDef, BuildingDef, BuildingsFile, DataEntry, DataError, Decimal, StormDef, UnitDef,
    UnitsFile, ValueProblem, WeaponDef, WeaponsFile,
};

/// [`TICKS_PER_SECOND`] as the divisor [`Decimal::to_fx_per`] takes.
fn ticks_per_second() -> i32 {
    i32::try_from(TICKS_PER_SECOND).expect("20 ticks per second fit an i32")
}

/// The tables names in the files are looked up in: building types, armour and weapon types.
pub(super) struct Names<'a> {
    pub(super) buildings: &'a BuildingsFile,
    pub(super) weapons: &'a WeaponsFile,
}

impl Names<'_> {
    /// The armour type named `armour`.
    fn armour(&self, armour: &str) -> Result<ArmourKind, ValueProblem> {
        (self.weapons.armours.iter())
            .position(|a| a == armour)
            .and_then(|i| u16::try_from(i).ok())
            .map(ArmourKind)
            .ok_or_else(|| ValueProblem::UnknownArmour(armour.into()))
    }

    /// The percentages of `versus` (by armour name) per armour type, 100 for those left out.
    fn versus(&self, versus: &BTreeMap<String, u32>) -> Result<Vec<u32>, ValueProblem> {
        let mut table = vec![100; self.weapons.armours.len()];
        for (name, &pct) in versus {
            let ArmourKind(i) = self.armour(name)?;
            table[usize::from(i)] = pct;
        }
        Ok(table)
    }

    /// The weapon type named `weapon`, if one is given.
    fn weapon(&self, weapon: Option<&String>) -> Result<Option<WeaponKind>, ValueProblem> {
        let Some(weapon) = weapon else {
            return Ok(None);
        };
        (self.weapons.weapons.iter())
            .position(|w| &w.name == weapon)
            .and_then(|i| u16::try_from(i).ok())
            .map(|i| Some(WeaponKind(i)))
            .ok_or_else(|| ValueProblem::UnknownWeapon(weapon.clone()))
    }

    /// How a type is produced, if it is.
    fn recipe(&self, build: Option<&BuildDef>) -> Result<Option<Recipe>, ValueProblem> {
        let Some(def) = build else {
            return Ok(None);
        };
        Ok(Some(Recipe {
            made_at: self.building(&def.at)?,
            cost: def.cost,
            ticks: def.time.map_or(Ok(0), |time| ticks("build time", time))?,
            needs_base: BaseLevel(def.needs_base),
        }))
    }

    /// The building type named `name` in `buildings.ron`.
    pub(super) fn building(&self, name: &str) -> Result<BuildingKind, ValueProblem> {
        (self.buildings.buildings.iter())
            .position(|b| b.name == name)
            .and_then(|i| u16::try_from(i).ok())
            .map(BuildingKind)
            .ok_or_else(|| ValueProblem::UnknownBuilding(name.into()))
    }
}

/// `tiles` as a distance, or the problem with `field`.
pub(super) fn distance(field: &'static str, tiles: Decimal) -> Result<Fx, ValueProblem> {
    (tiles.to_fx()).ok_or(ValueProblem::OutOfRange {
        field,
        value: tiles,
    })
}

/// `seconds` as ticks, at least one, or the problem with `field`.
pub(super) fn ticks(field: &'static str, seconds: Decimal) -> Result<u32, ValueProblem> {
    seconds_to_ticks(seconds).ok_or(ValueProblem::OutOfRange {
        field,
        value: seconds,
    })
}

/// `per_second` tiles a second as tiles per tick, or the problem with `field`.
fn speed(field: &'static str, per_second: Decimal) -> Result<Fx, ValueProblem> {
    (per_second.to_fx_per(ticks_per_second())).ok_or(ValueProblem::OutOfRange {
        field,
        value: per_second,
    })
}

/// The unit types of `units.ron`.
pub(super) fn unit_types(units: &UnitsFile, names: &Names<'_>) -> Result<Vec<UnitType>, DataError> {
    let unit_type = |def: &UnitDef| {
        Ok(UnitType {
            name: def.name.clone(),
            speed: speed("speed", def.speed)?,
            harvester: def.harvester.map(|h| HarvesterStats {
                capacity: h.capacity,
                gather_rate: h.gather_rate,
                unload_rate: h.unload_rate,
            }),
            recipe: names.recipe(def.build.as_ref())?,
            health: def.health,
            armour: names.armour(&def.armour)?,
            weapon: names.weapon(def.weapon.as_ref())?,
            sight: def.sight,
        })
    };
    (units.units.iter())
        .map(|def| {
            unit_type(def).map_err(|problem| DataError::Value {
                entry: DataEntry::Unit(def.name.clone()),
                problem,
            })
        })
        .collect()
}

/// The building types of `buildings.ron`.
pub(super) fn building_types(
    buildings: &BuildingsFile,
    names: &Names<'_>,
) -> Result<Vec<BuildingType>, DataError> {
    let building_type = |def: &BuildingDef| {
        Ok(BuildingType {
            name: def.name.clone(),
            width: def.size.0,
            height: def.size.1,
            refinery: def.refinery,
            power: def.power,
            recipe: names.recipe(def.build.as_ref())?,
            health: def.health,
            armour: names.armour(&def.armour)?,
            sight: def.sight,
            weapon: names.weapon(def.weapon.as_ref())?,
            wall: def.wall,
        })
    };
    (buildings.buildings.iter())
        .map(|def| {
            building_type(def).map_err(|problem| DataError::Value {
                entry: DataEntry::Building(def.name.clone()),
                problem,
            })
        })
        .collect()
}

/// The weapon types of `weapons.ron`.
pub(super) fn weapon_types(
    weapons: &WeaponsFile,
    names: &Names<'_>,
) -> Result<Vec<WeaponType>, DataError> {
    let weapon_type = |def: &WeaponDef| {
        Ok(WeaponType {
            name: def.name.clone(),
            damage: def.damage,
            range: distance("range", def.range)?,
            reload: ticks("reload", def.reload)?,
            projectile_speed: speed("projectile speed", def.projectile_speed)?,
            flight: match &def.arc {
                None => Flight::Direct,
                Some(arc) => Flight::Arc {
                    rise: distance("arc rise", arc.rise)?,
                    hit_radius: distance("arc hit radius", arc.hit_radius)?,
                },
            },
            versus: names.versus(&def.versus)?,
        })
    };
    (weapons.weapons.iter())
        .map(|def| {
            weapon_type(def).map_err(|problem| DataError::Value {
                entry: DataEntry::Weapon(def.name.clone()),
                problem,
            })
        })
        .collect()
}

/// The storm `def` of `weapons.ron`.
pub(super) fn storm_type(def: &StormDef, names: &Names<'_>) -> Result<StormType, ValueProblem> {
    Ok(StormType {
        radius: distance("radius", def.radius)?,
        speed: speed("speed", def.speed)?,
        damage: def.damage,
        interval: ticks("interval", def.interval)?,
        versus: names.versus(&def.versus)?,
        duration: ticks("duration", def.duration)?,
        calm: ticks("calm", def.calm)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parse_buildings, parse_units, parse_weapons, rules_from_str};
    use game_core::{HighGround, Rules, RulesError, UnitKind};

    /// Checks that `loaded` fails on a value of `entry` with `problem`.
    #[track_caller]
    fn assert_refused(loaded: Result<Rules, DataError>, entry: DataEntry, problem: ValueProblem) {
        match loaded {
            Err(DataError::Value {
                entry: e,
                problem: p,
            }) => assert_eq!((e, p), (entry, problem)),
            other => panic!("expected {problem:?} in {entry:?}, got {other:?}"),
        }
    }

    /// [`ValueProblem::OutOfRange`] with `value` read as a data file gives it.
    fn out_of_range(field: &'static str, value: &str) -> ValueProblem {
        let value = value.parse().expect("a decimal");
        ValueProblem::OutOfRange { field, value }
    }

    #[test]
    fn names_are_looked_up_in_their_tables() {
        let buildings = parse_buildings(
            r#"(build_distance: 2, low_power_min_speed: 25, buildings: [(name: "yard", size: (2, 2), health: 10, sight: 3, armour: "a")])"#,
        )
        .expect("buildings");
        let weapons = parse_weapons(
            r#"(chase_range: "2", wreck_time: "0", ruin_time: "0", threat_margin: "1", threat_time: "1",
            high_ground_sight: 0, high_ground_range: "0", armours: ["a", "b"], weapons: [(name: "w", damage: 5, range: "3", reload: "1", projectile_speed: "10")])"#,
        )
        .expect("weapons");
        let names = Names {
            buildings: &buildings,
            weapons: &weapons,
        };
        assert_eq!(names.armour("b"), Ok(ArmourKind(1)));
        assert_eq!(
            names.armour("c"),
            Err(ValueProblem::UnknownArmour("c".into()))
        );
        let w = "w".to_owned();
        assert_eq!(names.weapon(Some(&w)), Ok(Some(WeaponKind(0))));
        assert_eq!(names.weapon(None), Ok(None));
        let wall = BuildDef {
            at: "yard".into(),
            cost: 5,
            time: None,
            needs_base: 1,
        };
        let recipe = names.recipe(Some(&wall)).unwrap().unwrap();
        assert_eq!((recipe.made_at, recipe.ticks), (BuildingKind(0), 0));
    }

    /// A minimal `weapons.ron` for the inline examples: armour `a`, weapon `w`.
    const WEAPONS: &str = r#"(chase_range: "2", wreck_time: "1.5", ruin_time: "0",
        threat_margin: "1.5", threat_time: "2", high_ground_sight: 2, high_ground_range: "0.5",
        armours: ["a"], weapons: [(name: "w",
        damage: 5, range: "3", reload: "1", projectile_speed: "10")])"#;

    #[test]
    fn a_storm_is_read_with_its_armour_names_and_times() {
        let units = r#"(units: [(name: "t", speed: "1", health: 10, sight: 3, armour: "a")])"#;
        let buildings = r#"(build_distance: 2, low_power_min_speed: 25, buildings: [])"#;
        let with_storm = |storm: &str| {
            let weapons = WEAPONS.replace("])", &format!("], storm: ({storm}))"));
            format!("#![enable(implicit_some)] {weapons}")
        };
        let storm = |fields: &str| rules_from_str(units, buildings, &with_storm(fields));
        let good = r#"radius: "2.5", speed: "2", damage: 7, interval: "0.5", duration: "30",
            calm: "60", versus: {"a": 40}"#;
        let rules = storm(good).unwrap();
        assert_eq!(
            rules.storm,
            Some(StormType {
                radius: Fx::from_ratio(5, 2),
                speed: Fx::from_ratio(1, 10),
                damage: 7,
                interval: 10,
                versus: vec![40],
                duration: 600,
                calm: 1200,
            })
        );
        assert_eq!(
            rules_from_str(units, buildings, WEAPONS).unwrap().storm,
            None
        );
        assert_refused(
            storm(&good.replace(r#""a": 40"#, r#""z": 40"#)),
            DataEntry::Storm,
            ValueProblem::UnknownArmour("z".into()),
        );
        assert_refused(
            storm(&good.replace(r#"calm: "60""#, r#"calm: "0""#)),
            DataEntry::Storm,
            out_of_range("calm", "0"),
        );
        assert!(matches!(
            storm(&good.replace("damage: 7", "damage: 0")),
            Err(DataError::Rules {
                error: RulesError::BadStorm
            })
        ));
    }

    #[test]
    fn mistakes_are_reported() {
        let buildings = r#"(build_distance: 2, low_power_min_speed: 25, buildings: [(name: "a", size: (2, 2), health: 10, sight: 3, armour: "a")])"#;
        // Unknown and missing fields.
        assert!(parse_units(r#"(units: [(name: "t", speed: "1", colour: 3)])"#).is_err());
        assert!(parse_units(r#"(units: [(name: "t")])"#).is_err());
        // Out of range for the simulation.
        let units = r#"(units: [(name: "t", speed: "-1", health: 10, sight: 3, armour: "a")])"#;
        assert!(matches!(
            rules_from_str(units, buildings, WEAPONS),
            Err(DataError::Rules {
                error: RulesError::NegativeSpeed(_)
            })
        ));
        let units = r#"(units: [(name: "t", speed: "1", health: 10, sight: 3, armour: "a"), (name: "t", speed: "2", health: 10, sight: 3, armour: "a")])"#;
        assert!(matches!(
            rules_from_str(units, buildings, WEAPONS),
            Err(DataError::Rules {
                error: RulesError::DuplicateName(_)
            })
        ));
        let units = r#"(units: [(name: "t", speed: "1", health: 10, sight: 3, armour: "a")])"#;
        let bad = r#"(build_distance: 2, low_power_min_speed: 25, buildings: [(name: "a", size: (0, 2), health: 10, sight: 3, armour: "a")])"#;
        assert!(matches!(
            rules_from_str(units, bad, WEAPONS),
            Err(DataError::Rules {
                error: RulesError::BadFootprint(_)
            })
        ));
        assert!(rules_from_str(units, buildings, WEAPONS).is_ok());
        let idle = r#"#![enable(implicit_some)] (units: [(name: "h", speed: "1", health: 10, sight: 3, armour: "a",
            harvester: (capacity: 10, gather_rate: 0, unload_rate: 5))])"#;
        assert!(matches!(
            rules_from_str(idle, buildings, WEAPONS),
            Err(DataError::Rules {
                error: RulesError::BadHarvester(_)
            })
        ));
        // Production: an unknown producer, a time under one tick.
        let made = |at: &str, time: &str| {
            format!(
                r#"#![enable(implicit_some)] (units: [(name: "t", speed: "1", health: 10, sight: 3, armour: "a",
                    build: (at: "{at}", cost: 5, time: "{time}"))])"#
            )
        };
        assert_refused(
            rules_from_str(&made("nowhere", "1"), buildings, WEAPONS),
            DataEntry::Unit("t".into()),
            ValueProblem::UnknownBuilding("nowhere".into()),
        );
        assert_refused(
            rules_from_str(&made("a", "0.04"), buildings, WEAPONS),
            DataEntry::Unit("t".into()),
            out_of_range("build time", "0.04"),
        );
        let rules = rules_from_str(&made("a", "0.05"), buildings, WEAPONS).unwrap();
        assert_eq!(rules.units[0].recipe.unwrap().ticks, 1);
        let rules = rules_from_str(&made("a", "2.57"), buildings, WEAPONS).unwrap();
        assert_eq!(rules.units[0].recipe.unwrap().ticks, 51);
        // Power out of range; a missing floor.
        let units = r#"(units: [(name: "t", speed: "1", health: 10, sight: 3, armour: "a")])"#;
        let bad = r#"(build_distance: 2, low_power_min_speed: 25,
            buildings: [(name: "a", size: (2, 2), power: -200000, health: 10, sight: 3, armour: "a")])"#;
        assert!(matches!(
            rules_from_str(units, bad, WEAPONS),
            Err(DataError::Rules {
                error: RulesError::BadPower(_)
            })
        ));
        let bad = r#"(build_distance: 2, low_power_min_speed: 101, buildings: [])"#;
        assert!(matches!(
            rules_from_str(units, bad, WEAPONS),
            Err(DataError::Rules {
                error: RulesError::BadLowPowerSpeed(101)
            })
        ));
        assert!(parse_buildings(r#"(build_distance: 2, buildings: [])"#).is_err());
    }

    #[test]
    fn combat_mistakes_are_reported() {
        let buildings = r#"(build_distance: 2, low_power_min_speed: 25,
            buildings: [(name: "b", size: (2, 2), health: 10, sight: 3, armour: "a")])"#;
        let unit = |rest: &str| {
            format!(
                r#"#![enable(implicit_some)]
                (units: [(name: "t", speed: "1", health: 10, sight: 3, {rest})])"#
            )
        };
        let ok = unit(r#"armour: "a", weapon: "w""#);
        let rules = rules_from_str(&ok, buildings, WEAPONS).unwrap();
        let gun = rules.unit_weapon(UnitKind(0)).expect("armed");
        // 10 tiles a second is half a tile a tick; one second is 20 ticks.
        assert_eq!((gun.projectile_speed, gun.reload), (Fx::HALF, 20));
        assert_eq!(gun.versus, [100], "left out: full damage");
        assert_eq!(gun.flight, Flight::Direct, "no arc: direct fire");
        let lob = WEAPONS.replace(
            r#"reload: "1""#,
            r#"reload: "1", arc: Some((rise: "0.5", hit_radius: "0.75"))"#,
        );
        let rules = rules_from_str(&ok, buildings, &lob).unwrap();
        assert_eq!(
            rules.unit_weapon(UnitKind(0)).expect("armed").flight,
            Flight::Arc {
                rise: Fx::HALF,
                hit_radius: Fx::from_ratio(3, 4)
            }
        );
        let steep = lob.replace(r#"rise: "0.5""#, r#"rise: "5""#);
        assert!(matches!(
            rules_from_str(&ok, buildings, &steep),
            Err(DataError::Rules { error: RulesError::BadWeapon(name) }) if name == "w"
        ));
        assert_eq!(rules.chase_range, Fx::from_int(2));
        assert_eq!(
            rules.high_ground,
            HighGround {
                sight: 2,
                range: Fx::HALF
            }
        );
        let wide = WEAPONS.replace(r#"high_ground_range: "0.5""#, r#"high_ground_range: "3""#);
        assert!(matches!(
            rules_from_str(&ok, buildings, &wide),
            Err(DataError::Rules {
                error: RulesError::BadHighGround
            })
        ));
        assert_eq!((rules.wreck_ticks, rules.ruin_ticks), (30, 0));
        assert_eq!(
            (rules.threat_margin, rules.threat_ticks),
            (Fx::from_ratio(3, 2), 40)
        );
        let negative = WEAPONS.replace(r#"ruin_time: "0""#, r#"ruin_time: "-1""#);
        assert_refused(
            rules_from_str(&ok, buildings, &negative),
            DataEntry::Combat,
            out_of_range("ruin_time", "-1"),
        );
        // Unknown names.
        assert_refused(
            rules_from_str(&unit(r#"armour: "z""#), buildings, WEAPONS),
            DataEntry::Unit("t".into()),
            ValueProblem::UnknownArmour("z".into()),
        );
        assert_refused(
            rules_from_str(&unit(r#"armour: "a", weapon: "v""#), buildings, WEAPONS),
            DataEntry::Unit("t".into()),
            ValueProblem::UnknownWeapon("v".into()),
        );
        let bad_building = buildings.replace(r#"armour: "a""#, r#"armour: "q""#);
        assert_refused(
            rules_from_str(&ok, &bad_building, WEAPONS),
            DataEntry::Building("b".into()),
            ValueProblem::UnknownArmour("q".into()),
        );
        let weapons = |change: (&str, &str)| WEAPONS.replace(change.0, change.1);
        let versus = weapons((r#"reload: "1""#, r#"reload: "1", versus: {"x": 50}"#));
        assert_refused(
            rules_from_str(&ok, buildings, &versus),
            DataEntry::Weapon("w".into()),
            ValueProblem::UnknownArmour("x".into()),
        );
        // Out of range.
        let quick = weapons((r#"reload: "1""#, r#"reload: "0.04""#));
        assert_refused(
            rules_from_str(&ok, buildings, &quick),
            DataEntry::Weapon("w".into()),
            out_of_range("reload", "0.04"),
        );
        let far = weapons((r#"range: "3""#, r#"range: "17""#));
        assert!(matches!(
            rules_from_str(&ok, buildings, &far),
            Err(DataError::Rules {
                error: RulesError::BadWeapon(_)
            })
        ));
        let dead = unit(r#"armour: "a""#).replace("health: 10", "health: 0");
        assert!(matches!(
            rules_from_str(&dead, buildings, WEAPONS),
            Err(DataError::Rules {
                error: RulesError::BadHealth(_)
            })
        ));
        let armed_harvester = unit(
            r#"armour: "a", weapon: "w", harvester: (capacity: 1, gather_rate: 1, unload_rate: 1)"#,
        );
        assert!(matches!(
            rules_from_str(&armed_harvester, buildings, WEAPONS),
            Err(DataError::Rules {
                error: RulesError::BadArmament(_)
            })
        ));
        // Health and armour are required.
        assert!(
            parse_units(r#"(units: [(name: "t", speed: "1", sight: 3, armour: "a")])"#).is_err()
        );
        assert!(
            parse_buildings(
                r#"(build_distance: 2, low_power_min_speed: 25,
            buildings: [(name: "b", size: (2, 2), health: 10)])"#
            )
            .is_err()
        );
    }
}
