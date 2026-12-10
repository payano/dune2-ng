//! The data files converted into the simulation's rule tables ([`to_rules`]), and loading
//! them from a directory.

use std::path::Path;

use game_core::{
    ArmourKind, BuildingKind, BuildingType, HarvesterStats, Recipe, Rules, TICKS_PER_SECOND,
    UnitType, WeaponKind, WeaponType,
};

use crate::ticks::{lifetime_ticks, seconds_to_ticks};
use crate::{
    BUILDINGS_FILE, BuildDef, BuildingsFile, DataError, Decimal, UNITS_FILE, UnitsFile,
    WEAPONS_FILE, WeaponsFile, find_data_dir, parse_buildings, parse_units, parse_weapons,
};

/// Converts parsed files into the simulation's rule tables and validates them.
///
/// Speeds (of units and projectiles) go from tiles per second to tiles per tick
/// (÷ [`TICKS_PER_SECOND`]), rounded toward zero to a raw fixed-point unit
/// ([`Decimal::to_fx_per`]). Production, reload, wreck, ruin and threat times go from seconds to
/// ticks, rounded down; `at`, `armour` and `weapon` names, and the armour names in `versus`, are looked up
/// in their tables.
///
/// # Errors
/// A value out of range, an unknown name, or tables [`Rules::validate`] rejects.
pub fn to_rules(
    units: &UnitsFile,
    buildings: &BuildingsFile,
    weapons: &WeaponsFile,
) -> Result<Rules, DataError> {
    let names = Names { buildings, weapons };
    let rules = Rules {
        // Converted in this order, so the first error reported is the same as ever.
        units: unit_types(units, &names)?,
        weapons: weapon_types(weapons, &names)?,
        buildings: building_types(buildings, &names)?,
        build_distance: buildings.build_distance,
        low_power_min_speed: buildings.low_power_min_speed,
        armours: weapons.armours.clone(),
        chase_range: distance("chase_range", weapons.chase_range)?,
        wreck_ticks: lifetime(WEAPONS_FILE, "wreck_time", weapons.wreck_time)?,
        ruin_ticks: lifetime(WEAPONS_FILE, "ruin_time", weapons.ruin_time)?,
        threat_margin: distance("threat_margin", weapons.threat_margin)?,
        threat_ticks: lifetime(WEAPONS_FILE, "threat_time", weapons.threat_time)?,
    };
    rules
        .validate()
        .map_err(|error| DataError::Rules { error })?;
    Ok(rules)
}

/// [`TICKS_PER_SECOND`] as the divisor [`Decimal::to_fx_per`] takes.
fn ticks_per_second() -> i32 {
    i32::try_from(TICKS_PER_SECOND).expect("20 ticks per second fit an i32")
}

/// The tables names in the files are looked up in: building types, armour and weapon types.
struct Names<'a> {
    buildings: &'a BuildingsFile,
    weapons: &'a WeaponsFile,
}

impl Names<'_> {
    /// The armour type `armour`, named by type `name` in `file`.
    fn armour(&self, file: &str, name: &str, armour: &str) -> Result<ArmourKind, DataError> {
        (self.weapons.armours.iter())
            .position(|a| a == armour)
            .and_then(|i| u16::try_from(i).ok())
            .map(ArmourKind)
            .ok_or_else(|| DataError::Value {
                file: file.into(),
                message: format!("`{name}`: unknown armour `{armour}`"),
            })
    }

    /// The weapon type `weapon`, if any, named by type `name` in `file`.
    fn weapon(
        &self,
        file: &str,
        name: &str,
        weapon: Option<&String>,
    ) -> Result<Option<WeaponKind>, DataError> {
        let Some(weapon) = weapon else {
            return Ok(None);
        };
        (self.weapons.weapons.iter())
            .position(|w| &w.name == weapon)
            .and_then(|i| u16::try_from(i).ok())
            .map(|i| Some(WeaponKind(i)))
            .ok_or_else(|| DataError::Value {
                file: file.into(),
                message: format!("`{name}`: unknown weapon `{weapon}`"),
            })
    }

    /// How type `name` in `file` is produced, if it is.
    fn recipe(
        &self,
        file: &str,
        name: &str,
        build: Option<&BuildDef>,
    ) -> Result<Option<Recipe>, DataError> {
        let Some(def) = build else {
            return Ok(None);
        };
        let error = |message: String| DataError::Value {
            file: file.into(),
            message: format!("`{name}`: {message}"),
        };
        let made_at = (self.buildings.buildings.iter())
            .position(|b| b.name == def.at)
            .and_then(|i| u16::try_from(i).ok())
            .ok_or_else(|| error(format!("built at unknown building `{}`", def.at)))?;
        let ticks = match def.time {
            None => 0,
            Some(time) => seconds_to_ticks(time)
                .ok_or_else(|| error(format!("build time {time} out of range")))?,
        };
        Ok(Some(Recipe {
            made_at: BuildingKind(made_at),
            cost: def.cost,
            ticks,
        }))
    }
}

/// The unit types of `units.ron`.
fn unit_types(units: &UnitsFile, names: &Names<'_>) -> Result<Vec<UnitType>, DataError> {
    (units.units.iter())
        .map(|def| {
            let speed =
                (def.speed.to_fx_per(ticks_per_second())).ok_or_else(|| DataError::Value {
                    file: UNITS_FILE.into(),
                    message: format!("unit `{}`: speed {} out of range", def.name, def.speed),
                })?;
            Ok(UnitType {
                name: def.name.clone(),
                speed,
                harvester: def.harvester.map(|h| HarvesterStats {
                    capacity: h.capacity,
                    gather_rate: h.gather_rate,
                    unload_rate: h.unload_rate,
                }),
                recipe: names.recipe(UNITS_FILE, &def.name, def.build.as_ref())?,
                health: def.health,
                armour: names.armour(UNITS_FILE, &def.name, &def.armour)?,
                weapon: names.weapon(UNITS_FILE, &def.name, def.weapon.as_ref())?,
                sight: def.sight,
            })
        })
        .collect()
}

/// The building types of `buildings.ron`.
fn building_types(
    buildings: &BuildingsFile,
    names: &Names<'_>,
) -> Result<Vec<BuildingType>, DataError> {
    (buildings.buildings.iter())
        .map(|def| {
            Ok(BuildingType {
                name: def.name.clone(),
                width: def.size.0,
                height: def.size.1,
                refinery: def.refinery,
                power: def.power,
                recipe: names.recipe(BUILDINGS_FILE, &def.name, def.build.as_ref())?,
                health: def.health,
                armour: names.armour(BUILDINGS_FILE, &def.name, &def.armour)?,
                sight: def.sight,
                weapon: names.weapon(BUILDINGS_FILE, &def.name, def.weapon.as_ref())?,
                wall: def.wall,
            })
        })
        .collect()
}

/// The weapon types of `weapons.ron`.
fn weapon_types(weapons: &WeaponsFile, names: &Names<'_>) -> Result<Vec<WeaponType>, DataError> {
    (weapons.weapons.iter())
        .map(|def| {
            let error = |what: &str, value: &Decimal| DataError::Value {
                file: WEAPONS_FILE.into(),
                message: format!("weapon `{}`: {what} {value} out of range", def.name),
            };
            let mut versus = vec![100; weapons.armours.len()];
            for (name, &pct) in &def.versus {
                let ArmourKind(i) = names.armour(WEAPONS_FILE, &def.name, name)?;
                versus[usize::from(i)] = pct;
            }
            Ok(WeaponType {
                name: def.name.clone(),
                damage: def.damage,
                range: (def.range.to_fx()).ok_or_else(|| error("range", &def.range))?,
                reload: seconds_to_ticks(def.reload).ok_or_else(|| error("reload", &def.reload))?,
                projectile_speed: (def.projectile_speed.to_fx_per(ticks_per_second()))
                    .ok_or_else(|| error("projectile speed", &def.projectile_speed))?,
                versus,
            })
        })
        .collect()
}

/// `tiles` as a distance, or an error naming `field` of `weapons.ron`.
fn distance(field: &str, tiles: Decimal) -> Result<game_core::Fx, DataError> {
    tiles.to_fx().ok_or_else(|| DataError::Value {
        file: WEAPONS_FILE.into(),
        message: format!("{field} {tiles} out of range"),
    })
}

/// `seconds` as ticks ([`lifetime_ticks`]), or an error naming `field` of `file`.
fn lifetime(file: &str, field: &str, seconds: Decimal) -> Result<u32, DataError> {
    lifetime_ticks(seconds).ok_or_else(|| DataError::Value {
        file: file.into(),
        message: format!("{field} {seconds} out of range"),
    })
}

/// Parses the three files' text and converts them ([`to_rules`]).
///
/// # Errors
/// See [`parse_units`], [`parse_buildings`], [`parse_weapons`] and [`to_rules`].
pub fn rules_from_str(units: &str, buildings: &str, weapons: &str) -> Result<Rules, DataError> {
    to_rules(
        &parse_units(units)?,
        &parse_buildings(buildings)?,
        &parse_weapons(weapons)?,
    )
}

/// Loads the rules from the files in `dir`.
///
/// # Errors
/// A file that cannot be read, parsed or converted.
pub fn load_rules(dir: &Path) -> Result<Rules, DataError> {
    let read = |name: &str| {
        let path = dir.join(name);
        std::fs::read_to_string(&path).map_err(|error| DataError::Io { path, error })
    };
    rules_from_str(
        &read(UNITS_FILE)?,
        &read(BUILDINGS_FILE)?,
        &read(WEAPONS_FILE)?,
    )
}

/// Loads the rules from the shipped data directory ([`find_data_dir`]).
///
/// # Errors
/// No data directory, or see [`load_rules`].
pub fn load_shipped_rules() -> Result<Rules, DataError> {
    load_rules(&find_data_dir().ok_or(DataError::NoDataDir)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_dir::read_shipped as read;
    use crate::parse_buildings;
    use game_core::{Fx, RulesError, UnitKind};

    /// A minimal `weapons.ron` for the inline examples: armour `a`, weapon `w`.
    const WEAPONS: &str = r#"(chase_range: "2", wreck_time: "1.5", ruin_time: "0",
        threat_margin: "1.5", threat_time: "2", armours: ["a"], weapons: [(name: "w",
        damage: 5, range: "3", reload: "1", projectile_speed: "10")])"#;

    #[test]
    fn the_shipped_files_load() {
        let rules = load_shipped_rules().unwrap_or_else(|e| panic!("{e}"));
        assert!(rules.validate().is_ok());
        assert!(!rules.units.is_empty() && !rules.buildings.is_empty());
        // The client looks these up by name.
        for name in ["tank", "harvester"] {
            assert!(rules.unit_kind(name).is_some(), "{name}");
        }
        assert_eq!(
            rules.building_kind("construction_yard"),
            Some(BuildingKind(0))
        );
    }

    #[test]
    fn stats_come_from_the_files() {
        let units = parse_units(&read(UNITS_FILE)).expect("parses");
        let buildings = parse_buildings(&read(BUILDINGS_FILE)).expect("parses");
        let weapons = parse_weapons(&read(WEAPONS_FILE)).expect("parses");
        let rules = to_rules(&units, &buildings, &weapons).expect("valid");
        for (def, ty) in units.units.iter().zip(&rules.units) {
            assert_eq!(def.name, ty.name);
            assert_eq!(Some(ty.speed), def.speed.to_fx_per(20));
        }
        for (def, ty) in buildings.buildings.iter().zip(&rules.buildings) {
            assert_eq!(
                (def.name.as_str(), def.size),
                (ty.name.as_str(), (ty.width, ty.height))
            );
        }
        assert_eq!(rules.build_distance, buildings.build_distance);
        assert_eq!(rules.low_power_min_speed, buildings.low_power_min_speed);
        // Power: the yard and refinery balance; the plant supplies, the factory uses.
        let power = |name| {
            rules
                .building(rules.building_kind(name).unwrap())
                .unwrap()
                .power
        };
        assert_eq!(power("construction_yard") + power("refinery"), 0);
        assert!(power("power_plant") > 0 && power("factory") < 0);
        for (def, ty) in buildings.buildings.iter().zip(&rules.buildings) {
            assert_eq!(def.power, ty.power);
            assert_eq!(def.health, ty.health);
            assert_eq!(weapons.armours[usize::from(ty.armour.0)], def.armour);
            let weapon = ty.weapon.map(|w| rules.weapon(w).unwrap().name.clone());
            assert_eq!(weapon, def.weapon, "{}", def.name);
        }
        // The gun turret is armed, uses power and outranges the tank.
        let turret = rules.building_kind("gun_turret").unwrap();
        let range = |w: &WeaponType| w.range;
        assert!(power("gun_turret") < 0);
        assert!(
            rules.building_weapon(turret).map(range)
                > rules
                    .unit_weapon(rules.unit_kind("tank").unwrap())
                    .map(range)
        );
        // The wall: placed from the yard at once, cheap, one tile, and the only wall.
        let walls: Vec<_> = rules.buildings.iter().filter(|b| b.wall).collect();
        assert_eq!(walls.len(), 1);
        let wall = walls[0];
        assert_eq!(wall.name, "wall");
        let recipe = wall.recipe.expect("placed from the yard");
        assert_eq!(recipe.ticks, 0);
        assert_eq!(
            recipe.made_at,
            rules.building_kind("construction_yard").unwrap()
        );
        assert!(recipe.cost < 100 && wall.power == 0);
        // Combat: the tank fires the cannon; the harvester is unarmed; everything has health.
        for (def, ty) in units.units.iter().zip(&rules.units) {
            assert_eq!(def.health, ty.health);
            assert_eq!(weapons.armours[usize::from(ty.armour.0)], def.armour);
        }
        assert_eq!(rules.armours, weapons.armours);
        let cannon_kind = WeaponKind(0);
        assert_eq!(rules.units[0].weapon, Some(cannon_kind));
        assert_eq!(rules.units[1].weapon, None);
        let cannon = rules.weapon(cannon_kind).expect("a weapon");
        let def = &weapons.weapons[0];
        assert_eq!(cannon.name, def.name);
        assert_eq!(cannon.damage, def.damage);
        assert_eq!(Some(cannon.range), def.range.to_fx());
        assert_eq!(
            Some(cannon.projectile_speed),
            def.projectile_speed.to_fx_per(20)
        );
        let (reload, scale) = def.reload.parts();
        assert_eq!(i64::from(cannon.reload), reload * 20 / 10i64.pow(scale));
        for (i, name) in rules.armours.iter().enumerate() {
            let pct = def.versus.get(name).copied().unwrap_or(100);
            let armour = ArmourKind(u16::try_from(i).unwrap());
            assert_eq!(cannon.damage_to(armour), cannon.damage * pct / 100);
        }
        assert_eq!(Some(rules.chase_range), weapons.chase_range.to_fx());
        // The values shipped today, to the raw unit: 2.5 tiles/s is exactly 1/8 tile per
        // tick; 1.5 tiles/s is 0.075, truncated to 4915/65536.
        let tank = rules.unit(rules.unit_kind("tank").unwrap()).unwrap();
        assert_eq!(tank.speed, Fx::from_ratio(1, 8));
        let harvester = rules.unit(UnitKind(1)).unwrap();
        assert_eq!(harvester.speed.raw(), 4915);
        let yard = rules.building(BuildingKind(0)).unwrap();
        assert_eq!((yard.width, yard.height), (3, 3));
        // Harvesters and refineries.
        assert!(tank.harvester.is_none() && !yard.refinery);
        let stats = harvester.harvester.expect("the harvester harvests");
        let def = units.units[1].harvester.expect("in the file");
        assert_eq!(
            (stats.capacity, stats.gather_rate, stats.unload_rate),
            (def.capacity, def.gather_rate, def.unload_rate)
        );
        let refinery = rules.building_kind("refinery").unwrap();
        assert!(rules.building(refinery).unwrap().refinery);
        assert_eq!(rules.buildings.iter().filter(|b| b.refinery).count(), 1);
        // Production: units at the factory, buildings at the yard, which is not produced.
        let factory = rules.building_kind("factory").unwrap();
        let tank_recipe = tank.recipe.expect("tanks are produced");
        assert_eq!(tank_recipe.made_at, factory);
        let def = units.units[0].build.as_ref().expect("in the file");
        assert_eq!(tank_recipe.cost, def.cost);
        let (time, scale) = def.time.expect("tanks take time").parts();
        assert_eq!(i64::from(tank_recipe.ticks), time * 20 / 10i64.pow(scale));
        assert_eq!(yard.recipe, None);
        for kind in [refinery, factory] {
            let recipe = rules.building(kind).unwrap().recipe.expect("produced");
            assert_eq!(recipe.made_at, BuildingKind(0));
        }
    }

    #[test]
    fn files_round_trip_through_ron() {
        let units = parse_units(&read(UNITS_FILE)).expect("parses");
        let buildings = parse_buildings(&read(BUILDINGS_FILE)).expect("parses");
        let weapons = parse_weapons(&read(WEAPONS_FILE)).expect("parses");
        let pretty = ron::ser::PrettyConfig::default();
        let units_text = ron::ser::to_string_pretty(&units, pretty.clone()).expect("writes");
        let buildings_text =
            ron::ser::to_string_pretty(&buildings, pretty.clone()).expect("writes");
        let weapons_text = ron::ser::to_string_pretty(&weapons, pretty).expect("writes");
        // Decimals are written as strings, never as float literals.
        assert!(units_text.contains("speed: \"2.5\""), "{units_text}");
        assert_eq!(parse_units(&units_text).unwrap(), units);
        assert_eq!(parse_buildings(&buildings_text).unwrap(), buildings);
        assert_eq!(parse_weapons(&weapons_text).unwrap(), weapons);
        assert_eq!(
            rules_from_str(&units_text, &buildings_text, &weapons_text).unwrap(),
            load_shipped_rules().unwrap()
        );
    }

    #[test]
    fn the_same_files_give_the_same_rules_hash() {
        let a = load_shipped_rules().unwrap();
        let b = load_shipped_rules().unwrap();
        assert_eq!(a.hash(), b.hash());
        let mut text = read(UNITS_FILE);
        text = text.replace("\"2.5\"", "\"2.4\"");
        let changed = rules_from_str(&text, &read(BUILDINGS_FILE), &read(WEAPONS_FILE)).unwrap();
        assert_ne!(changed.hash(), a.hash());
        let weapons = read(WEAPONS_FILE).replace("damage: 40", "damage: 41");
        let changed = rules_from_str(&read(UNITS_FILE), &read(BUILDINGS_FILE), &weapons).unwrap();
        assert_ne!(changed.hash(), a.hash());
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
        let error = rules_from_str(&made("nowhere", "1"), buildings, WEAPONS).unwrap_err();
        assert!(error.to_string().contains("nowhere"), "{error}");
        let error = rules_from_str(&made("a", "0.04"), buildings, WEAPONS).unwrap_err();
        assert!(error.to_string().contains("build time"), "{error}");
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
        let error = load_rules(Path::new("/nonexistent")).unwrap_err();
        assert!(matches!(error, DataError::Io { .. }), "{error}");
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
        assert_eq!(rules.chase_range, Fx::from_int(2));
        assert_eq!((rules.wreck_ticks, rules.ruin_ticks), (30, 0));
        assert_eq!(
            (rules.threat_margin, rules.threat_ticks),
            (Fx::from_ratio(3, 2), 40)
        );
        let negative = WEAPONS.replace(r#"ruin_time: "0""#, r#"ruin_time: "-1""#);
        let error = rules_from_str(&ok, buildings, &negative).unwrap_err();
        assert!(error.to_string().contains("ruin_time"), "{error}");
        // Unknown names.
        let error = rules_from_str(&unit(r#"armour: "z""#), buildings, WEAPONS).unwrap_err();
        assert!(error.to_string().contains("unknown armour `z`"), "{error}");
        let error =
            rules_from_str(&unit(r#"armour: "a", weapon: "v""#), buildings, WEAPONS).unwrap_err();
        assert!(error.to_string().contains("unknown weapon `v`"), "{error}");
        let bad_building = buildings.replace(r#"armour: "a""#, r#"armour: "q""#);
        let error = rules_from_str(&ok, &bad_building, WEAPONS).unwrap_err();
        assert!(error.to_string().contains("unknown armour `q`"), "{error}");
        let weapons = |change: (&str, &str)| WEAPONS.replace(change.0, change.1);
        let versus = weapons((r#"reload: "1""#, r#"reload: "1", versus: {"x": 50}"#));
        let error = rules_from_str(&ok, buildings, &versus).unwrap_err();
        assert!(error.to_string().contains("unknown armour `x`"), "{error}");
        // Out of range.
        let quick = weapons((r#"reload: "1""#, r#"reload: "0.04""#));
        let error = rules_from_str(&ok, buildings, &quick).unwrap_err();
        assert!(error.to_string().contains("reload"), "{error}");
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
