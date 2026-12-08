//! Determinism test (M1-08): the guard for every later simulation change.
//!
//! A scenario is a rules table, a generated map, a world seed, a construction yard and a
//! refinery per player, starting credits, a set of spawned units (some of them harvesters) and a command log (moves and building placements) generated up front
//! from its own seed, like a replay. Two worlds built from the same
//! scenario must agree on [`World::checksum`] after every tick; changing any seed must change
//! it. A frozen hash of the whole checksum trace catches changes between builds, platforms
//! and optimisation levels (run the tests with `--release` too).
//!
//! Uses only the crate's public API, as a peer or a replay player would.

use game_core::{
    BuildingKind, BuildingType, Command, Fx, FxVec, HarvesterStats, Job, Map, MapGenParams,
    PlayerId, Rng, Rules, UnitId, UnitKind, UnitType, World, mapgen,
};

/// More ticks than the 1000 the backlog asks for: 100 s of game time.
const TICKS: usize = 2000;
const UNITS: u32 = 40;
/// Harvesters per player, spawned after the other units next to the owner's refinery.
const HARVESTERS: u32 = 4;
const PLAYERS: u8 = 2;

/// Test rules, written out here so the frozen values do not depend on the shipped data
/// files: unit types from a crawl to a little over a tile per tick, one of them a harvester,
/// and three building sizes, the 3×2 one a refinery.
fn rules() -> Rules {
    let unit = |name: &str, sixteenths| UnitType {
        name: name.into(),
        speed: Fx::from_ratio(sixteenths, 16),
        harvester: None,
    };
    let building = |name: &str, width, height| BuildingType {
        name: name.into(),
        width,
        height,
        refinery: false,
    };
    Rules {
        units: vec![
            unit("crawler", 1),
            unit("slow", 3),
            unit("medium", 8),
            unit("fast", 13),
            unit("racer", 19),
            UnitType {
                harvester: Some(HarvesterStats {
                    capacity: 100,
                    gather_rate: 60,
                    unload_rate: 200,
                }),
                ..unit("harvester", 5)
            },
        ],
        buildings: vec![
            building("yard", 3, 3),
            BuildingType {
                refinery: true,
                ..building("refinery", 3, 2)
            },
            building("small", 2, 2),
        ],
        build_distance: 2,
    }
}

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
        let mut world = World::new(rules(), map, self.world_seed);
        let mut rng = Rng::new(self.script_seed);

        // A yard per player, on the first site that passes the rules from a random start.
        let mut yards = Vec::new();
        for player in 0..PLAYERS {
            let at = loop {
                let at = (rng.range(0, width - 3), rng.range(0, height - 3));
                if world
                    .spawn_building(PlayerId(player), BuildingKind(0), at)
                    .is_ok()
                {
                    break at;
                }
            };
            yards.push(at);
            // A refinery within a few tiles of the yard, where one fits.
            for _ in 0..50 {
                let near = (rng.range(at.0 - 5, at.0 + 6), rng.range(at.1 - 5, at.1 + 6));
                if world
                    .spawn_building(PlayerId(player), BuildingKind(1), near)
                    .is_ok()
                {
                    break;
                }
            }
            world.set_credits(PlayerId(player), 1000 + u32::from(player));
        }

        // Every kind but the harvester, which is last.
        let kinds = i32::try_from(world.rules().units.len()).unwrap() - 1;
        for _ in 0..UNITS {
            let pos = loop {
                let pos = random_pos(&mut rng, 0, width, 0, height);
                let (tx, ty) = pos.tile();
                if world.map().is_passable(tx, ty) {
                    break pos;
                }
            };
            let owner = PlayerId(u8::try_from(rng.range(0, i32::from(PLAYERS))).unwrap());
            let kind = UnitKind(u16::try_from(rng.range(0, kinds)).unwrap());
            world.spawn_unit(owner, kind, pos);
        }
        let harvester = UnitKind(u16::try_from(kinds).unwrap());
        for player in 0..PLAYERS {
            let owner = PlayerId(player);
            let (yx, yy) = yards[usize::from(player)];
            let mut spawned = 0;
            while spawned < HARVESTERS {
                let pos = random_pos(&mut rng, yx - 6, yx + 9, yy - 6, yy + 9);
                let (tx, ty) = pos.tile();
                if world.map().is_passable(tx, ty) {
                    world.spawn_unit(owner, harvester, pos);
                    spawned += 1;
                }
            }
        }
        let all_units = UNITS + HARVESTERS * u32::from(PLAYERS);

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
                        let player = rng.range(0, i32::from(PLAYERS));
                        let owner = PlayerId(u8::try_from(player).unwrap());
                        // One order in four places a building somewhere around the owner's
                        // yard: some fit, many break a rule.
                        if rng.range(0, 4) == 0 {
                            let (yx, yy) = yards[usize::from(owner.0)];
                            return Command::PlaceBuilding {
                                owner,
                                kind: BuildingKind(u16::try_from(rng.range(0, 3)).unwrap()),
                                origin: (rng.range(yx - 4, yx + 5), rng.range(yy - 4, yy + 5)),
                            };
                        }
                        let group = rng.range(1, 7);
                        // A few ids past the last unit: orders for units that do not exist.
                        // Duplicates within a group happen naturally.
                        // Harvesters (the last ids) work on their own and get an order
                        // only now and then.
                        let units = (0..group)
                            .map(|_| {
                                let id = rng.range(0, i32::try_from(UNITS).unwrap() + 3);
                                let id = u32::try_from(id).unwrap();
                                if id >= UNITS {
                                    UnitId(id - UNITS + all_units)
                                } else if rng.range(0, 30) == 0 {
                                    UnitId(UNITS + id % (all_units - UNITS))
                                } else {
                                    UnitId(id)
                                }
                            })
                            .collect();
                        // Some targets lie off the map or on mountains: ignored orders.
                        let target = random_pos(&mut rng, -2, width + 2, -2, height + 2);
                        // Orders name units of either player: only the player's own obey.
                        Command::Move {
                            player: owner,
                            units,
                            target,
                        }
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
    let moves = || {
        commands().filter_map(|c| match c {
            Command::Move {
                player,
                units,
                target,
            } => Some((*player, units, target.tile())),
            Command::PlaceBuilding { .. } => None,
        })
    };
    let ignored = moves()
        .filter(|&(_, _, (tx, ty))| !map.is_passable(tx, ty))
        .count();
    let off_map = moves()
        .filter(|&(_, _, (tx, ty))| !map.in_bounds(tx, ty))
        .count();
    let unknown_ids = moves()
        .flat_map(|(_, units, _)| units)
        .filter(|id| world.unit(**id).is_none())
        .count();
    let foreign_ids = moves()
        .flat_map(|(player, units, _)| units.iter().map(move |id| (player, id)))
        .filter(|&(player, id)| world.unit(*id).is_some_and(|u| u.owner != player))
        .count();
    let placements = commands()
        .filter(|c| matches!(c, Command::PlaceBuilding { .. }))
        .count();
    let busy_ticks = log.iter().filter(|commands| commands.len() > 1).count();

    assert!(commands().count() > 400, "{}", commands().count());
    assert!(off_map > 10, "{off_map}");
    assert!(
        ignored > off_map + 10,
        "{ignored} ignored, {off_map} off the map"
    );
    assert!(unknown_ids > 10, "{unknown_ids}");
    assert!(foreign_ids > 100, "{foreign_ids}");
    assert!(placements > 40, "{placements}");
    assert!(busy_ticks > 100, "{busy_ticks}");
    for player in 0..PLAYERS {
        let units = world.units().iter().filter(|u| u.owner.0 == player);
        assert!(units.count() > 10, "player {player}");
    }

    // Units keep moving through the whole run; most arrive, others stop short in a crowd.
    let (mut world, _) = scenario.build();
    let (mut moving_ticks, mut arrived, mut short) = (0, 0, 0);
    let (mut climbs, mut detours, mut carried_over, mut path_nodes) = (0, 0, 0, 0);
    let mut order_height = vec![None; world.units().len()];
    let (mut placed, mut rejected) = (0, 0);
    let ore_at_start: u64 = world.map().ore_layer().iter().map(|&o| u64::from(o)).sum();
    let (mut gathering, mut unloads, mut manual) = (0, 0, 0);
    for commands in &log {
        let before = world.units().to_vec();
        let buildings_before = world.buildings().len();
        let tried = commands
            .iter()
            .filter(|c| matches!(c, Command::PlaceBuilding { .. }))
            .count();
        world.step(commands);
        let added = world.buildings().len() - buildings_before;
        placed += added;
        rejected += tried - added;
        if world.units().iter().any(|u| u.pos != u.prev_pos) {
            moving_ticks += 1;
        }
        path_nodes += world.path_nodes_last_step();
        for (was, unit) in before.iter().zip(world.units()) {
            if let (Some(a), Some(b)) = (was.harvest, unit.harvest) {
                if b.cargo > a.cargo {
                    gathering += 1;
                }
                if matches!(b.job, Job::Unload(_)) && !matches!(a.job, Job::Unload(_)) {
                    unloads += 1;
                }
                if b.job == Job::Manual && a.job != Job::Manual {
                    manual += 1;
                }
            }
        }
        if world.path_queue().len() > 0 {
            carried_over += 1;
        }
        for ((was, unit), height) in before.iter().zip(world.units()).zip(&mut order_height) {
            if unit.target.is_some() && unit.path.len() > 1 {
                detours += 1;
            }
            if was.target != unit.target && unit.target.is_some() {
                *height = Some(world.map().height_at(unit.pos));
            }
            if let (Some(target), None) = (was.target, unit.target) {
                if unit.pos == target {
                    arrived += 1;
                } else {
                    // Unreachable target, or stopped short in a crowd.
                    short += 1;
                }
                // Arrived on another plateau level than the order was given on.
                let level = Fx::from_int(i32::from(Map::STEPS_PER_LEVEL));
                if let Some(start) = height.take()
                    && (world.map().height_at(unit.pos) - start).abs() >= level
                {
                    climbs += 1;
                }
            }
        }
    }
    assert!(moving_ticks > TICKS * 9 / 10, "{moving_ticks}");
    assert!(arrived > 20, "{arrived}");
    assert!(short > 20, "{short}");
    // Paths lead up and down ramps and around obstacles.
    assert!(climbs > 10, "{climbs}");
    assert!(
        detours > 1000,
        "{detours} unit-ticks on a path with corners"
    );
    assert!(path_nodes > 100_000, "{path_nodes}");
    // Some ticks run out of path budget and finish searches in a later tick.
    assert!(carried_over > 50, "{carried_over}");
    // Harvesters gather, unload and take orders; ore runs down and credits go up.
    let ore_at_end: u64 = world.map().ore_layer().iter().map(|&o| u64::from(o)).sum();
    let earned: u32 = (0..PLAYERS)
        .map(|p| world.credits(PlayerId(p)) - 1000 - u32::from(p))
        .sum();
    assert!(gathering > 500, "{gathering} harvester-ticks gathering");
    assert!(unloads > 15, "{unloads} unloads");
    assert!(manual > 10, "{manual} player orders to harvesters");
    assert!(earned > 1500, "{earned} credits earned");
    assert!(
        ore_at_start - ore_at_end >= u64::from(earned),
        "{ore_at_start} -> {ore_at_end} ore, {earned} earned"
    );
    // Bases grow, and many placements break a rule.
    assert!(placed > 5, "{placed} placed");
    assert!(rejected > 100, "{rejected} rejected");
    for unit in world.units() {
        let (tx, ty) = unit.pos.tile();
        assert!(world.map().is_passable(tx, ty), "{unit:?}");
        assert!(world.building_at(tx, ty).is_none(), "{unit:?}");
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
    assert_eq!(end_a.buildings(), end_b.buildings());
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
        Some(0xf640_46e1_782f_46ea),
        "final checksum"
    );
    assert_eq!(fold(&trace), 0x6751_11ed_db97_6e8f, "trace");
}
