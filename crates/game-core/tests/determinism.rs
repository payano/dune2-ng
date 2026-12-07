//! Determinism test (M1-08): the guard for every later simulation change.
//!
//! A scenario is a generated map, a world seed, a set of spawned units and a command log
//! generated up front from its own seed, like a replay. Two worlds built from the same
//! scenario must agree on [`World::checksum`] after every tick; changing any seed must change
//! it. A frozen hash of the whole checksum trace catches changes between builds, platforms
//! and optimisation levels (run the tests with `--release` too).
//!
//! Uses only the crate's public API, as a peer or a replay player would.

use game_core::{Command, Fx, FxVec, MapGenParams, Rng, UnitId, World, mapgen};

/// More ticks than the 1000 the backlog asks for: 100 s of game time.
const TICKS: usize = 2000;
const UNITS: u32 = 40;

/// Everything that defines a game run. Peers agree on all of it before the first tick.
#[derive(Clone)]
struct Scenario {
    map: MapGenParams,
    world_seed: u64,
    /// Seed for unit placement and the command script. Stands in for the players.
    script_seed: u64,
}

impl Scenario {
    fn base() -> Scenario {
        Scenario {
            map: MapGenParams {
                width: 96,
                height: 80,
                seed: 0xD1CE,
                rock_pct: 22,
                // Above the default, so many orders end against a mountain.
                mountain_pct: 10,
                dunes_pct: 15,
                ore_pct: 8,
            },
            world_seed: 0x5EED,
            script_seed: 0x0C0F_FEE5,
        }
    }

    /// Generates the map, spawns the units and writes the command log for every tick.
    fn build(&self) -> (World, Vec<Vec<Command>>) {
        let map = mapgen::generate(&self.map);
        let (width, height) = (map.width(), map.height());
        let mut world = World::new(map, self.world_seed);
        let mut rng = Rng::new(self.script_seed);

        for _ in 0..UNITS {
            let pos = loop {
                let pos = random_pos(&mut rng, 0, width, 0, height);
                let (tx, ty) = pos.tile();
                if world.map().is_passable(tx, ty) {
                    break pos;
                }
            };
            // From a crawl to a little over a tile per tick.
            world.spawn_unit(pos, Fx::from_ratio(rng.range(1, 20), 16));
        }

        let log = (0..TICKS)
            .map(|_| {
                // Most ticks carry no orders; busy ticks carry several, in a fixed order.
                let count = match rng.range(0, 8) {
                    0 => 1,
                    1 => rng.range(2, 5),
                    _ => 0,
                };
                (0..count)
                    .map(|_| {
                        let group = rng.range(1, 7);
                        // A few ids past the last unit: orders for units that do not exist.
                        // Duplicates within a group happen naturally.
                        let units = (0..group)
                            .map(|_| {
                                let id = rng.range(0, i32::try_from(UNITS).unwrap() + 3);
                                UnitId(u32::try_from(id).unwrap())
                            })
                            .collect();
                        // Some targets lie off the map or on mountains: ignored orders.
                        let target = random_pos(&mut rng, -2, width + 2, -2, height + 2);
                        Command::Move { units, target }
                    })
                    .collect()
            })
            .collect();
        (world, log)
    }
}

/// A position with a random sub-tile offset in tiles `x_lo..x_hi`, `y_lo..y_hi`.
fn random_pos(rng: &mut Rng, x_lo: i32, x_hi: i32, y_lo: i32, y_hi: i32) -> FxVec {
    let mut coord = |lo, hi| {
        let tile = rng.range(lo, hi);
        Fx::from_raw(tile * Fx::ONE.raw() + rng.range(0, Fx::ONE.raw()))
    };
    let x = coord(x_lo, x_hi);
    let y = coord(y_lo, y_hi);
    FxVec::new(x, y)
}

/// Runs a scenario to the end and returns the checksum after every tick, plus the final world.
fn run(scenario: &Scenario) -> (Vec<u64>, World) {
    let (mut world, log) = scenario.build();
    let trace = log
        .iter()
        .map(|commands| {
            world.step(commands);
            world.checksum()
        })
        .collect();
    (trace, world)
}

/// Folds a checksum trace into one value (64-bit FNV-1a over the little-endian bytes).
fn fold(trace: &[u64]) -> u64 {
    trace
        .iter()
        .flat_map(|checksum| checksum.to_le_bytes())
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
}

#[test]
fn the_script_exercises_the_rules() {
    let scenario = Scenario::base();
    let (world, log) = scenario.build();
    let map = world.map();
    let commands = || log.iter().flatten();
    let target_tile = |command: &Command| match command {
        Command::Move { target, .. } => target.tile(),
    };
    let ignored = commands()
        .filter(|c| {
            let (tx, ty) = target_tile(c);
            !map.is_passable(tx, ty)
        })
        .count();
    let off_map = commands()
        .filter(|c| {
            let (tx, ty) = target_tile(c);
            !map.in_bounds(tx, ty)
        })
        .count();
    let unknown_ids = commands()
        .flat_map(|Command::Move { units, .. }| units)
        .filter(|id| world.unit(**id).is_none())
        .count();
    let busy_ticks = log.iter().filter(|commands| commands.len() > 1).count();

    assert!(commands().count() > 400, "{}", commands().count());
    assert!(off_map > 10, "{off_map}");
    assert!(
        ignored > off_map + 10,
        "{ignored} ignored, {off_map} off the map"
    );
    assert!(unknown_ids > 10, "{unknown_ids}");
    assert!(busy_ticks > 100, "{busy_ticks}");

    // Units keep moving through the whole run; some arrive, others stop against an obstacle.
    let (mut world, _) = scenario.build();
    let (mut moving_ticks, mut arrived, mut blocked) = (0, 0, 0);
    for commands in &log {
        let before = world.units().to_vec();
        world.step(commands);
        if world.units().iter().any(|u| u.pos != u.prev_pos) {
            moving_ticks += 1;
        }
        for (was, unit) in before.iter().zip(world.units()) {
            if let (Some(target), None) = (was.target, unit.target) {
                if unit.pos == target {
                    arrived += 1;
                } else {
                    blocked += 1;
                }
            }
        }
    }
    assert!(moving_ticks > TICKS * 9 / 10, "{moving_ticks}");
    assert!(arrived > 20, "{arrived}");
    assert!(blocked > 20, "{blocked}");
    for unit in world.units() {
        let (tx, ty) = unit.pos.tile();
        assert!(world.map().is_passable(tx, ty), "{unit:?}");
    }
}

#[test]
fn same_scenario_gives_identical_checksums_every_tick() {
    let scenario = Scenario::base();
    let (trace_a, end_a) = run(&scenario);
    let (trace_b, end_b) = run(&scenario);
    for (tick, (a, b)) in trace_a.iter().zip(&trace_b).enumerate() {
        assert_eq!(a, b, "desync at tick {tick}");
    }
    assert_eq!(end_a.units(), end_b.units());
    assert_eq!(end_a.tick(), u64::try_from(TICKS).unwrap());
}

#[test]
fn a_world_resumed_from_a_copy_stays_in_step() {
    // A save game or a late-joining peer: a copy taken mid-run continues identically.
    let scenario = Scenario::base();
    let (trace, _) = run(&scenario);
    let (mut world, log) = scenario.build();
    for commands in &log[..TICKS / 2] {
        world.step(commands);
    }
    let mut resumed = world.clone();
    for (tick, commands) in log.iter().enumerate().skip(TICKS / 2) {
        resumed.step(commands);
        assert_eq!(resumed.checksum(), trace[tick], "tick {tick}");
    }
}

#[test]
fn any_different_seed_gives_different_checksums() {
    let (base, _) = run(&Scenario::base());

    // The world seed feeds the simulation's generator, which is part of every checksum.
    let mut other = Scenario::base();
    other.world_seed += 1;
    let (trace, _) = run(&other);
    for (tick, (a, b)) in base.iter().zip(&trace).enumerate() {
        assert_ne!(a, b, "world seed, tick {tick}");
    }

    // Another map or other player input ends in another state.
    let mut other = Scenario::base();
    other.map.seed += 1;
    assert_ne!(base.last(), run(&other).0.last(), "map seed");

    let mut other = Scenario::base();
    other.script_seed += 1;
    assert_ne!(base.last(), run(&other).0.last(), "script seed");
}

// Frozen: a failure means the simulation now computes something different for the same input.
// That is intended when a rule or the checksum layout changes on purpose (update the values in
// the same commit and say why); otherwise it is a determinism bug, for example a platform- or
// optimisation-dependent operation.
#[test]
fn checksum_trace_matches_frozen_value() {
    let (trace, _) = run(&Scenario::base());
    assert_eq!(trace.len(), TICKS);
    assert_eq!(
        trace.last().copied(),
        Some(0xccd1_338d_513a_dd18),
        "final checksum"
    );
    assert_eq!(fold(&trace), 0x45e8_f082_e336_065f, "trace");
}
