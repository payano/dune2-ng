//! The shipped unit roster's roles (X-02, #25), checked by running fights with the shipped
//! rules: each armed unit beats what it should and loses to its counter.
//!
//! - tank: beats raiders and artillery; loses to lancers.
//! - raider: fast and light; beats lancers and artillery, kills harvesters sooner than
//!   tanks do; loses to tanks.
//! - lancer (anti-armour): beats tanks; loses to raiders and artillery.
//! - artillery: long range, lobbed shells; beats lancers and outranges gun turrets; loses to
//!   raiders and tanks, which close in before its slow shells tell.

use game_core::{Map, Terrain};

use super::*;

/// Fight sizes every matchup is tried at.
const COUNTS: [u32; 3] = [1, 3, 5];
/// Seeds every matchup is tried with.
const SEEDS: [u64; 3] = [1, 2, 3];

fn rules() -> Rules {
    game_data::load_shipped_rules().expect("shipped rules")
}

/// `count` `a`s against as many `b`s.
fn fight(rules: &Rules, a: &str, b: &str, count: u32, seed: u64) -> Report {
    let setup = Setup {
        side: [a.to_owned(), b.to_owned()],
        count,
        seed,
    };
    Fight::run(rules, setup).expect("shipped unit types")
}

/// Asserts that `winner` beats `loser` at every size and seed, from either side of the arena.
fn beats(rules: &Rules, winner: &str, loser: &str) {
    for count in COUNTS {
        for seed in SEEDS {
            for side in 0..2 {
                let names = if side == 0 {
                    [winner, loser]
                } else {
                    [loser, winner]
                };
                let report = fight(rules, names[0], names[1], count, seed);
                assert_eq!(
                    report.end,
                    End::Won(side),
                    "{count} {winner} against {count} {loser}, seed {seed}: {report:?}"
                );
            }
        }
    }
}

#[test]
fn tanks_beat_raiders_and_artillery() {
    let rules = rules();
    beats(&rules, "tank", "raider");
    beats(&rules, "tank", "artillery");
}

#[test]
fn lancers_beat_tanks() {
    beats(&rules(), "lancer", "tank");
}

#[test]
fn raiders_beat_lancers_and_artillery() {
    let rules = rules();
    beats(&rules, "raider", "lancer");
    beats(&rules, "raider", "artillery");
}

#[test]
fn artillery_beats_lancers() {
    beats(&rules(), "artillery", "lancer");
}

#[test]
fn raiders_kill_harvesters_sooner_than_tanks() {
    let rules = rules();
    for count in COUNTS {
        for seed in SEEDS {
            let time = |hunter| {
                let report = fight(&rules, hunter, "harvester", count, seed);
                assert_eq!(report.end, End::Won(0), "{hunter}: {report:?}");
                report.ticks
            };
            let (raiders, tanks) = (time("raider"), time("tank"));
            assert!(
                raiders < tanks,
                "{count} each, seed {seed}: raiders {raiders} ticks, tanks {tanks}"
            );
        }
    }
}

/// Health `count` `hunter`s have lost when they are done attack-moving past a powered gun
/// turret on a flat rock field, and whether the turret still stands.
fn against_turret(rules: &Rules, hunter: &str, count: u32) -> (u64, bool) {
    let kind = |name| rules.building_kind(name).expect("shipped building");
    let unit = rules.unit_kind(hunter).expect("shipped unit");
    // All rock, so the buildings can stand anywhere.
    let mut map = Map::new(40, 16);
    for y in 0..16 {
        for x in 0..40 {
            map.set_terrain(x, y, Terrain::Rock);
        }
    }
    let mut world = World::new(rules.clone(), map, 1);
    world
        .spawn_building(player(1), kind("power_plant"), (36, 2))
        .expect("room for the power plant");
    let turret = world
        .spawn_building(player(1), kind("gun_turret"), (30, 8))
        .expect("room for the turret");
    for i in 0..count {
        let at = FxVec::tile_center(4, 6 + 2 * i32::try_from(i).expect("few units"));
        world.spawn_unit(player(0), unit, at);
    }
    let units: Vec<_> = world.units().iter().map(|u| u.id).collect();
    world.step(&[Command::Order {
        player: player(0),
        units,
        order: Order::AttackMove(FxVec::tile_center(36, 8)),
        queue: false,
    }]);
    while world.tick() < TIME_LIMIT && world.units().iter().any(|u| u.order.is_some()) {
        world.step(&[]);
    }
    let health = u64::from(rules.unit(unit).expect("shipped").health);
    let left: u64 = world.units().iter().map(|u| u64::from(u.health)).sum();
    let standing = world.building(turret).is_some();
    (health * u64::from(count) - left, standing)
}

#[test]
fn artillery_outranges_gun_turrets() {
    let rules = rules();
    let (lost, standing) = against_turret(&rules, "artillery", 2);
    assert!(!standing, "the artillery destroys the turret");
    assert_eq!(lost, 0, "from beyond the turret's range");
    let (lost, _) = against_turret(&rules, "tank", 2);
    assert!(lost > 0, "tanks have to come within the turret's range");
}
