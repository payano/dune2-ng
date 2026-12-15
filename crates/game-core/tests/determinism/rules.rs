//! The test rules table and the building kinds the scenario uses by name.

use game_core::{
    ArmourKind, BaseLevel, BaseLevels, BuildingKind, BuildingType, Flight, Fx, HarvesterStats,
    HighGround, LevelUpgrade, Recipe, Rules, StormType, UnitType, WeaponKind, WeaponType,
};

pub(crate) const YARD: BuildingKind = BuildingKind(0);
pub(crate) const REFINERY: BuildingKind = BuildingKind(1);
pub(crate) const FACTORY: BuildingKind = BuildingKind(3);
pub(crate) const TURRET: BuildingKind = BuildingKind(4);
pub(crate) const WALL: BuildingKind = BuildingKind(5);

/// Test rules, written out here so the frozen values do not depend on the shipped data
/// files: unit types from a crawl to a little over a tile per tick, one of them a harvester,
/// all made at the factory; five building types, the 3×2 one a refinery, the 3×2, 2×2 and
/// 1×1 made at the yard, the 1×1 a turret with the `gun` that uses no power (players here
/// stay short of it for long stretches, when turrets reload at the production speed), and a
/// 1×1 wall placed from the yard at once. Power: the yard supplies 30, the refinery and factory use
/// 20 and 30, so every player starts short (production at 60%) until they place a 2×2, which
/// supplies 40. Combat: light, heavy and structure armour; a quick light `gun` and a slow, long
/// `cannon`; the fast unit type and the harvester are unarmed. Units chase 3 tiles beyond range.
/// Wrecks last 15 s and ruins 25 s, well within the run, so some are cleared. Storms of 3 tiles
/// last 20 s after 15 s of calm, so several cross the map in the run. Base levels: the yard
/// upgrades to level 2 and 3 (with a refinery standing); the racer needs level 2.
#[expect(
    clippy::too_many_lines,
    reason = "one rules table, read top to bottom; splitting it would scatter the scenario's numbers"
)]
pub(crate) fn rules() -> Rules {
    let made_needing = |made_at, cost, ticks, needs_base| {
        Some(Recipe {
            made_at,
            cost,
            ticks,
            needs_base,
        })
    };
    let made = |made_at, cost, ticks| made_needing(made_at, cost, ticks, BaseLevel::FIRST);
    let (light, heavy, structure) = (ArmourKind(0), ArmourKind(1), ArmourKind(2));
    let (gun, cannon) = (Some(WeaponKind(0)), Some(WeaponKind(1)));
    let unit = |name: &str, sixteenths: i32, health, armour, weapon| UnitType {
        name: name.into(),
        speed: Fx::from_ratio(sixteenths, 16),
        harvester: None,
        recipe: made(FACTORY, 60 + 20 * sixteenths.unsigned_abs(), 30),
        health,
        armour,
        weapon,
        sight: 4 + sixteenths / 4,
    };
    let building = |name: &str, width, height, cost, power| BuildingType {
        name: name.into(),
        width,
        height,
        refinery: false,
        power,
        recipe: made(YARD, cost, 40),
        health: 500,
        armour: structure,
        sight: 3 + width,
        weapon: None,
        wall: false,
    };
    Rules {
        units: vec![
            unit("crawler", 1, 220, heavy, cannon),
            unit("slow", 3, 160, heavy, gun),
            unit("medium", 8, 120, light, cannon),
            unit("fast", 13, 90, light, None),
            UnitType {
                recipe: made_needing(FACTORY, 440, 30, BaseLevel(2)),
                ..unit("racer", 19, 70, light, gun)
            },
            UnitType {
                harvester: Some(HarvesterStats {
                    capacity: 100,
                    gather_rate: 60,
                    unload_rate: 200,
                }),
                recipe: made(FACTORY, 300, 60),
                ..unit("harvester", 5, 300, heavy, None)
            },
        ],
        buildings: vec![
            BuildingType {
                recipe: None,
                ..building("yard", 3, 3, 0, 30)
            },
            BuildingType {
                refinery: true,
                ..building("refinery", 3, 2, 400, -20)
            },
            building("small", 2, 2, 150, 40),
            // Only at setup: random sites rarely fit a 3×3, and a ready one would hold up
            // the yard for the rest of the run.
            BuildingType {
                recipe: None,
                ..building("factory", 3, 3, 0, -30)
            },
            BuildingType {
                health: 300,
                weapon: gun,
                recipe: made(YARD, 120, 40),
                ..building("turret", 1, 1, 120, 0)
            },
            BuildingType {
                health: 150,
                recipe: made(YARD, 10, 0),
                wall: true,
                ..building("wall", 1, 1, 0, 0)
            },
        ],
        build_distance: 2,
        low_power_min_speed: 25,
        armours: vec!["light".into(), "heavy".into(), "structure".into()],
        weapons: vec![
            WeaponType {
                name: "gun".into(),
                damage: 9,
                range: Fx::from_ratio(5, 2),
                reload: 8,
                projectile_speed: Fx::from_ratio(3, 4),
                flight: Flight::Direct,
                versus: vec![100, 60, 30],
            },
            WeaponType {
                name: "cannon".into(),
                damage: 30,
                range: Fx::from_int(4),
                reload: 30,
                projectile_speed: Fx::from_ratio(2, 5),
                flight: Flight::Direct,
                versus: vec![70, 100, 60],
            },
        ],
        chase_range: Fx::from_int(3),
        wreck_ticks: 300,
        ruin_ticks: 500,
        // Short: the script fights across both bases all game, and harvesters must still earn.
        threat_margin: Fx::ONE,
        threat_ticks: 100,
        high_ground: HighGround {
            sight: 1,
            range: Fx::HALF,
        },
        storm: Some(StormType {
            radius: Fx::from_int(3),
            speed: Fx::from_ratio(1, 10),
            damage: 12,
            interval: 20,
            versus: vec![100, 60, 30],
            duration: 400,
            calm: 300,
        }),
        base_levels: Some(BaseLevels {
            at: YARD,
            upgrades: vec![
                LevelUpgrade {
                    cost: 200,
                    ticks: 40,
                    needs: vec![],
                },
                LevelUpgrade {
                    cost: 300,
                    ticks: 40,
                    needs: vec![REFINERY],
                },
            ],
        }),
    }
}
