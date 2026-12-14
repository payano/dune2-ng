//! Tests of the conversion of the data files into rules, through the files' text.

use super::*;
use crate::data_dir::read_shipped as read;
use crate::parse_buildings;
use game_core::{ArmourKind, BuildingKind, Fx, UnitKind, WeaponKind, WeaponType};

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

/// The shipped files, parsed, and the rules they give.
fn shipped() -> (UnitsFile, BuildingsFile, WeaponsFile, Rules) {
    let units = parse_units(&read(UNITS_FILE)).expect("parses");
    let buildings = parse_buildings(&read(BUILDINGS_FILE)).expect("parses");
    let weapons = parse_weapons(&read(WEAPONS_FILE)).expect("parses");
    let rules = to_rules(&units, &buildings, &weapons).expect("valid");
    (units, buildings, weapons, rules)
}

#[test]
fn unit_stats_come_from_the_files() {
    let (units, _, weapons, rules) = shipped();
    for (def, ty) in units.units.iter().zip(&rules.units) {
        assert_eq!(def.name, ty.name);
        assert_eq!(Some(ty.speed), def.speed.to_fx_per(20));
        assert_eq!(def.health, ty.health);
        assert_eq!(weapons.armours[usize::from(ty.armour.0)], def.armour);
    }
    // The values shipped today, to the raw unit: 2.5 tiles/s is exactly 1/8 tile per
    // tick; 1.5 tiles/s is 0.075, truncated to 4915/65536.
    let tank = rules.unit(rules.unit_kind("tank").unwrap()).unwrap();
    assert_eq!(tank.speed, Fx::from_ratio(1, 8));
    let harvester = rules.unit(UnitKind(1)).unwrap();
    assert_eq!(harvester.speed.raw(), 4915);
    // Harvesters.
    assert!(tank.harvester.is_none());
    let stats = harvester.harvester.expect("the harvester harvests");
    let def = units.units[1].harvester.expect("in the file");
    assert_eq!(
        (stats.capacity, stats.gather_rate, stats.unload_rate),
        (def.capacity, def.gather_rate, def.unload_rate)
    );
}

#[test]
fn building_stats_come_from_the_files() {
    let (_, buildings, weapons, rules) = shipped();
    for (def, ty) in buildings.buildings.iter().zip(&rules.buildings) {
        assert_eq!(
            (def.name.as_str(), def.size),
            (ty.name.as_str(), (ty.width, ty.height))
        );
        assert_eq!(def.power, ty.power);
        assert_eq!(def.health, ty.health);
        assert_eq!(weapons.armours[usize::from(ty.armour.0)], def.armour);
        let weapon = ty.weapon.map(|w| rules.weapon(w).unwrap().name.clone());
        assert_eq!(weapon, def.weapon, "{}", def.name);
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
    let yard = rules.building(BuildingKind(0)).unwrap();
    assert_eq!((yard.width, yard.height), (3, 3));
    assert!(!yard.refinery);
    let refinery = rules.building_kind("refinery").unwrap();
    assert!(rules.building(refinery).unwrap().refinery);
    assert_eq!(rules.buildings.iter().filter(|b| b.refinery).count(), 1);
}

#[test]
fn weapon_stats_come_from_the_files() {
    let (_, _, weapons, rules) = shipped();
    // The gun turret is armed, uses power and outranges the tank.
    let turret = rules.building_kind("gun_turret").unwrap();
    let range = |w: &WeaponType| w.range;
    assert!(rules.building(turret).unwrap().power < 0);
    assert!(
        rules.building_weapon(turret).map(range)
            > rules
                .unit_weapon(rules.unit_kind("tank").unwrap())
                .map(range)
    );
    // The tank fires the cannon; the harvester is unarmed.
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
    assert_eq!(rules.high_ground.sight, weapons.high_ground_sight);
    assert_eq!(
        Some(rules.high_ground.range),
        weapons.high_ground_range.to_fx()
    );
}

#[test]
fn the_storm_comes_from_the_files() {
    let (_, _, weapons, rules) = shipped();
    let def = weapons.storm.expect("the shipped data has storms");
    let storm = rules.storm.expect("converted");
    assert_eq!(Some(storm.radius), def.radius.to_fx());
    assert_eq!(Some(storm.speed), def.speed.to_fx_per(20));
    assert_eq!(storm.damage, def.damage);
    let ticks = |seconds: Decimal| {
        let (units, scale) = seconds.parts();
        u32::try_from(units * 20 / 10i64.pow(scale)).unwrap()
    };
    assert_eq!(storm.interval, ticks(def.interval));
    assert_eq!(storm.duration, ticks(def.duration));
    assert_eq!(storm.calm, ticks(def.calm));
    for (i, name) in rules.armours.iter().enumerate() {
        let pct = def.versus.get(name).copied().unwrap_or(100);
        let armour = ArmourKind(u16::try_from(i).unwrap());
        assert_eq!(storm.damage_to(armour), storm.damage * pct / 100);
    }
}

#[test]
fn production_comes_from_the_files() {
    let (units, _, _, rules) = shipped();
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
    // Units at the factory, buildings at the yard, and a new yard at the factory (#92).
    let factory = rules.building_kind("factory").unwrap();
    let tank = rules.unit(rules.unit_kind("tank").unwrap()).unwrap();
    let tank_recipe = tank.recipe.expect("tanks are produced");
    assert_eq!(tank_recipe.made_at, factory);
    let def = units.units[0].build.as_ref().expect("in the file");
    assert_eq!(tank_recipe.cost, def.cost);
    let (time, scale) = def.time.expect("tanks take time").parts();
    assert_eq!(i64::from(tank_recipe.ticks), time * 20 / 10i64.pow(scale));
    let yard = rules
        .building(BuildingKind(0))
        .unwrap()
        .recipe
        .expect("rebuilt");
    assert_eq!(yard.made_at, factory);
    assert!(rules.is_builder(BuildingKind(0)) && !rules.is_builder(factory));
    let refinery = rules.building_kind("refinery").unwrap();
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
    let buildings_text = ron::ser::to_string_pretty(&buildings, pretty.clone()).expect("writes");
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
fn a_missing_directory_is_an_io_error() {
    let error = load_rules(Path::new("/nonexistent")).unwrap_err();
    assert!(matches!(error, DataError::Io { .. }), "{error}");
}
