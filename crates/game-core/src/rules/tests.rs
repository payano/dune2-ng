//! Test rules shared by the whole crate's tests, and the tests of the table lookups.

use super::*;
use alloc::string::ToString;
use alloc::vec;

/// The kind of the turret [`with_turret`] adds.
pub(crate) const TURRET: BuildingKind = BuildingKind(3);

/// [`rules`] with a fourth building type, an armed `turret`: 1×1, made at the yard (100
/// credits), uses 10 power, fires the `gun`; sees 4 tiles.
pub(crate) fn with_turret() -> Rules {
    let mut rules = rules();
    rules.buildings.push(BuildingType {
        name: "turret".to_string(),
        width: 1,
        height: 1,
        refinery: false,
        power: -10,
        recipe: Some(Recipe {
            made_at: BuildingKind(0),
            cost: 100,
            ticks: 4,
            needs_base: BaseLevel::FIRST,
        }),
        health: 500,
        armour: ArmourKind(1),
        sight: 4,
        weapon: Some(WeaponKind(0)),
        wall: false,
    });
    rules
}

/// The weapon [`with_mortar`] adds.
pub(crate) const MORTAR_WEAPON: WeaponKind = WeaponKind(1);
/// The unit type [`with_mortar`] adds.
pub(crate) const MORTAR: UnitKind = UnitKind(2);

/// [`rules`] with a second weapon, a `mortar` that lobs shells in arcs rising a step per
/// tile of the shot's length (40 damage to any armour, 8 tiles, every 5 ticks, half a tile
/// per tick, hitting within half a tile of where they land), and a third unit type that
/// carries it: like the unit, but made for 150 credits.
pub(crate) fn with_mortar() -> Rules {
    let mut rules = rules();
    rules.weapons.push(WeaponType {
        name: "mortar".to_string(),
        damage: 40,
        range: Fx::from_int(8),
        reload: 5,
        projectile_speed: Fx::HALF,
        flight: Flight::Arc {
            rise: Fx::ONE,
            hit_radius: Fx::HALF,
        },
        versus: vec![100, 100],
    });
    let gun_unit = rules.units[0].clone();
    rules.units.push(UnitType {
        name: "mortar".to_string(),
        recipe: Some(Recipe {
            made_at: BuildingKind(0),
            cost: 150,
            ticks: 4,
            needs_base: BaseLevel::FIRST,
        }),
        weapon: Some(MORTAR_WEAPON),
        ..gun_unit
    });
    rules
}

/// [`rules`] with base levels made at the yard: level 2 for 100 credits in 10 ticks, with the
/// plant standing; level 3 for 200 credits in 20 ticks.
pub(crate) fn with_levels() -> Rules {
    let mut rules = rules();
    rules.base_levels = Some(BaseLevels {
        at: BuildingKind(0),
        upgrades: vec![
            LevelUpgrade {
                cost: 100,
                ticks: 10,
                needs: vec![BuildingKind(1)],
            },
            LevelUpgrade {
                cost: 200,
                ticks: 20,
                needs: vec![],
            },
        ],
    });
    rules
}

/// The kind of the wall [`with_wall`] adds.
pub(crate) const WALL: BuildingKind = BuildingKind(3);

/// [`rules`] with a fourth building type, a `wall`: 1×1, placed from the yard for 20
/// credits, 200 hit points of heavy armour, sees 1 tile.
pub(crate) fn with_wall() -> Rules {
    let mut rules = rules();
    rules.buildings.push(BuildingType {
        name: "wall".to_string(),
        width: 1,
        height: 1,
        refinery: false,
        power: 0,
        recipe: Some(Recipe {
            made_at: BuildingKind(0),
            cost: 20,
            ticks: 0,
            needs_base: BaseLevel::FIRST,
        }),
        health: 200,
        armour: ArmourKind(1),
        sight: 1,
        weapon: None,
        wall: true,
    });
    rules
}

/// Rules for unit tests: a unit type at a quarter tile per tick, a harvester as fast
/// (carries 100 ore, gathers 40/s, unloads 100/s), and three building types (3×3 yard,
/// 2×2 refinery, 1×1) that may stand at most 2 tiles from their owner's base. The yard
/// makes everything else: the unit (100 credits, 4 ticks), the harvester (200, 6), the
/// refinery (300, 5) and the 1×1 (50, 2). Power: the yard supplies 20, the 2×2 uses 10
/// and the 1×1 supplies 30; short of power, production runs at no less than 25%.
/// Combat: armour types `light` and `heavy`; the unit (100 hit points, light) carries a
/// `gun` (10 damage, half against heavy, 3 tiles, every 5 ticks, shells at half a tile
/// per tick); the harvester has 200 points of heavy armour, buildings 500. Units chase
/// 2 tiles beyond their range.
pub(crate) fn rules() -> Rules {
    let at_yard = |cost, ticks| {
        Some(Recipe {
            made_at: BuildingKind(0),
            cost,
            ticks,
            needs_base: BaseLevel::FIRST,
        })
    };
    Rules {
        units: vec![
            UnitType {
                name: "unit".to_string(),
                speed: Fx::from_ratio(1, 4),
                harvester: None,
                recipe: at_yard(100, 4),
                health: 100,
                armour: ArmourKind(0),
                weapon: Some(WeaponKind(0)),
                sight: 5,
            },
            UnitType {
                name: "harvester".to_string(),
                speed: Fx::from_ratio(1, 4),
                harvester: Some(HarvesterStats {
                    capacity: 100,
                    gather_rate: 40,
                    unload_rate: 100,
                }),
                recipe: at_yard(200, 6),
                health: 200,
                armour: ArmourKind(1),
                weapon: None,
                sight: 4,
            },
        ],
        buildings: vec![
            BuildingType {
                name: "yard".to_string(),
                width: 3,
                height: 3,
                refinery: false,
                power: 20,
                recipe: None,
                health: 500,
                armour: ArmourKind(1),
                sight: 4,
                weapon: None,
                wall: false,
            },
            BuildingType {
                name: "plant".to_string(),
                width: 2,
                height: 2,
                refinery: true,
                power: -10,
                recipe: at_yard(300, 5),
                health: 500,
                armour: ArmourKind(1),
                sight: 4,
                weapon: None,
                wall: false,
            },
            BuildingType {
                name: "post".to_string(),
                width: 1,
                height: 1,
                refinery: false,
                power: 30,
                recipe: at_yard(50, 2),
                health: 500,
                armour: ArmourKind(1),
                sight: 4,
                weapon: None,
                wall: false,
            },
        ],
        build_distance: 2,
        low_power_min_speed: 25,
        armours: vec!["light".to_string(), "heavy".to_string()],
        weapons: vec![WeaponType {
            name: "gun".to_string(),
            damage: 10,
            range: Fx::from_int(3),
            reload: 5,
            projectile_speed: Fx::HALF,
            flight: Flight::Direct,
            versus: vec![100, 50],
        }],
        chase_range: Fx::from_int(2),
        wreck_ticks: 100,
        ruin_ticks: 200,
        threat_margin: Fx::ONE,
        threat_ticks: 100,
        high_ground: HighGround::default(),
        storm: None,
        base_levels: None,
    }
}

/// [`rules`] with storms: 2 tiles across the middle, drifting a quarter tile per tick, hitting
/// for 10 (light armour all of it, heavy half) every 4 ticks; each lasts 40 ticks after a calm
/// of 10.
pub(crate) fn with_storm() -> Rules {
    Rules {
        storm: Some(StormType {
            radius: Fx::from_int(2),
            speed: Fx::from_ratio(1, 4),
            damage: 10,
            interval: 4,
            versus: vec![100, 50],
            duration: 40,
            calm: 10,
        }),
        ..rules()
    }
}

#[test]
fn test_rules_are_valid_and_looked_up_by_name() {
    let rules = rules();
    assert_eq!(rules.validate(), Ok(()));
    assert_eq!(rules.unit_kind("unit"), Some(UnitKind(0)));
    assert_eq!(rules.building_kind("post"), Some(BuildingKind(2)));
    assert_eq!(rules.building_kind("nope"), None);
    assert_eq!(rules.building(BuildingKind(1)).unwrap().width, 2);
    assert!(rules.unit(UnitKind(2)).is_none());
    assert_eq!(rules.building_kinds().count(), 3);
    let yard = BuildingKind(0);
    assert_eq!(
        rules.made_at(yard),
        [
            Item::Unit(UnitKind(0)),
            Item::Unit(UnitKind(1)),
            Item::Building(BuildingKind(1)),
            Item::Building(BuildingKind(2)),
        ]
    );
    assert!(rules.is_producer(yard) && !rules.is_producer(BuildingKind(1)));
    // It makes units too: no builder (see the AI's rules for one).
    assert!(!rules.is_builder(yard) && !rules.is_builder(BuildingKind(1)));
    assert!(rules.made_at(BuildingKind(2)).is_empty());
    assert_eq!(rules.recipe(Item::Building(yard)), None);
    assert_eq!(rules.recipe(Item::Unit(UnitKind(1))).unwrap().cost, 200);
    assert_eq!(rules.recipe(Item::Unit(UnitKind(7))), None);
    assert!(Rules::default().validate().is_ok());
}

#[test]
fn damage_follows_the_armour_table() {
    let r = rules();
    let gun = r.unit_weapon(UnitKind(0)).expect("armed");
    assert_eq!(gun.damage_to(ArmourKind(0)), 10);
    assert_eq!(gun.damage_to(ArmourKind(1)), 5);
    assert!(r.unit_weapon(UnitKind(1)).is_none());
    let mut big = gun.clone();
    (big.damage, big.versus[0]) = (Rules::MAX_HEALTH, Rules::MAX_VERSUS);
    assert_eq!(big.damage_to(ArmourKind(0)), 10 * Rules::MAX_HEALTH);
}
