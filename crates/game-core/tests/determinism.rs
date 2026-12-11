//! Determinism test (M1-08): the guard for every later simulation change.
//!
//! A scenario is a rules table, a generated map, a world seed, a construction yard, a
//! refinery and a factory per player, starting credits, a set of spawned units (some of them
//! harvesters) and a command log (moves, attacks, attack-moves, guards, production orders,
//! cancels, rally points and building placements) generated up front from its own seed, like a
//! replay. Units of both players start mixed across the map, so they fight from the first tick. Two worlds built from the same
//! scenario must agree on [`World::checksum`] after every tick; changing any seed must change
//! it. A frozen hash of the whole checksum trace catches changes between builds, platforms
//! and optimisation levels (run the tests with `--release` too).
//!
//! Uses only the crate's public API, as a peer or a replay player would.

use std::collections::BTreeMap;

use game_core::{
    ArmourKind, BuildingId, BuildingKind, BuildingType, Command, Event, Fx, FxVec, HarvesterStats,
    Item, Job, Map, MapGenParams, Order, PlayerId, Recipe, Rng, Rules, Sight, Standing, Target,
    Threat, Unit, UnitId, UnitKind, UnitType, WeaponKind, WeaponType, World, WreckId, map::mapgen,
};

/// More ticks than the 1000 the backlog asks for: 100 s of game time.
const TICKS: usize = 2000;
const UNITS: u32 = 40;
/// Harvesters per player, spawned after the other units next to the owner's refinery.
const HARVESTERS: u32 = 4;
const PLAYERS: u8 = 2;

const START_CREDITS: u32 = 3000;
const YARD: BuildingKind = BuildingKind(0);
const REFINERY: BuildingKind = BuildingKind(1);
const FACTORY: BuildingKind = BuildingKind(3);
const TURRET: BuildingKind = BuildingKind(4);
const WALL: BuildingKind = BuildingKind(5);

/// Test rules, written out here so the frozen values do not depend on the shipped data
/// files: unit types from a crawl to a little over a tile per tick, one of them a harvester,
/// all made at the factory; five building types, the 3×2 one a refinery, the 3×2, 2×2 and
/// 1×1 made at the yard, the 1×1 a turret with the `gun` that uses no power (players here
/// stay short of it for long stretches, when turrets reload at the production speed), and a
/// 1×1 wall placed from the yard at once. Power: the yard supplies 30, the refinery and factory use 20 and 30, so
/// every player starts short (production at 60%) until they place a 2×2, which supplies 40.
/// Combat: light, heavy and structure armour; a quick light `gun` and a slow, long `cannon`;
/// the fast unit type and the harvester are unarmed. Units chase 3 tiles beyond range.
/// Wrecks last 15 s and ruins 25 s, well within the run, so some are cleared.
fn rules() -> Rules {
    let made = |made_at, cost, ticks| {
        Some(Recipe {
            made_at,
            cost,
            ticks,
        })
    };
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
            unit("racer", 19, 70, light, gun),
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
                versus: vec![100, 60, 30],
            },
            WeaponType {
                name: "cannon".into(),
                damage: 30,
                range: Fx::from_int(4),
                reload: 30,
                projectile_speed: Fx::from_ratio(2, 5),
                versus: vec![70, 100, 60],
            },
        ],
        chase_range: Fx::from_int(3),
        wreck_ticks: 300,
        ruin_ticks: 500,
        // Short: the script fights across both bases all game, and harvesters must still earn.
        threat_margin: Fx::ONE,
        threat_ticks: 100,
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
        let (world, log, _) = self.build_with_producers();
        (world, log)
    }

    /// [`Scenario::build`], plus every player's producers (yard first).
    fn build_with_producers(&self) -> (World, Vec<Vec<Command>>, Vec<Vec<BuildingId>>) {
        let map = mapgen::generate(&self.map);
        let (width, height) = (map.width(), map.height());
        let mut world = World::new(rules(), map, self.world_seed);
        let mut rng = Rng::new(self.script_seed);

        // A yard per player, on the first site that passes the rules from a random start.
        let mut yards = Vec::new();
        for player in 0..PLAYERS {
            let at = loop {
                let at = (rng.range(0, width - 3), rng.range(0, height - 3));
                if world.spawn_building(PlayerId(player), YARD, at).is_ok() {
                    break at;
                }
            };
            yards.push(at);
            // A refinery and a factory within a few tiles of the yard, where they fit.
            for kind in [REFINERY, FACTORY] {
                for _ in 0..200 {
                    let near = (rng.range(at.0 - 6, at.0 + 7), rng.range(at.1 - 6, at.1 + 7));
                    if world.spawn_building(PlayerId(player), kind, near).is_ok() {
                        break;
                    }
                }
            }
            world.set_credits(PlayerId(player), START_CREDITS + u32::from(player));
        }
        let producers: Vec<Vec<BuildingId>> = (0..PLAYERS)
            .map(|player| {
                let rules = world.rules();
                world
                    .buildings()
                    .iter()
                    .filter(|b| b.owner == PlayerId(player) && rules.is_producer(b.kind))
                    .map(|b| b.id)
                    .collect()
            })
            .collect();
        let all_producers: Vec<BuildingId> = producers.iter().flatten().copied().collect();
        let refineries: Vec<BuildingId> = world
            .buildings()
            .iter()
            .filter(|b| b.kind == REFINERY)
            .map(|b| b.id)
            .collect();
        let unit_kinds = i32::try_from(world.rules().units.len()).unwrap();
        // Every kind but the wall, which is last: walls get a script of their own below.
        let building_kinds = i32::try_from(world.rules().buildings.len()).unwrap() - 1;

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

        let log: Vec<Vec<Command>> = (0..TICKS)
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
                        match rng.range(0, 8) {
                            // Places a building somewhere around the owner's yard: it needs a
                            // ready one of that kind, and many sites break a rule.
                            0 | 1 => {
                                let (yx, yy) = yards[usize::from(owner.0)];
                                return Command::PlaceBuilding {
                                    owner,
                                    // Any kind but the yard, which is never made.
                                    kind: BuildingKind(
                                        u16::try_from(rng.range(1, building_kinds)).unwrap(),
                                    ),
                                    origin: (rng.range(yx - 4, yx + 5), rng.range(yy - 4, yy + 5)),
                                };
                            }
                            // Production: mostly at the player's own producers, sometimes the
                            // other player's (ignored), any item (some not made there).
                            2..=4 => {
                                let own = &producers[usize::from(owner.0)];
                                let pool = if rng.range(0, 10) == 0 || own.is_empty() {
                                    &all_producers
                                } else {
                                    own
                                };
                                let producer = pool[usize::try_from(
                                    rng.range(0, i32::try_from(pool.len()).unwrap()),
                                )
                                .unwrap()];
                                let item = if rng.range(0, 2) == 0 {
                                    Item::Unit(UnitKind(
                                        u16::try_from(rng.range(0, unit_kinds)).unwrap(),
                                    ))
                                } else {
                                    Item::Building(BuildingKind(
                                        u16::try_from(rng.range(0, building_kinds)).unwrap(),
                                    ))
                                };
                                return match rng.range(0, 6) {
                                    0 => Command::Cancel {
                                        player: owner,
                                        producer,
                                        item,
                                    },
                                    1 => Command::SetRally {
                                        player: owner,
                                        producer,
                                        // Some off the map or on mountains: ignored.
                                        rally: (rng.range(0, 4) != 0).then(|| {
                                            random_pos(&mut rng, -2, width + 2, -2, height + 2)
                                        }),
                                    },
                                    _ => Command::Queue {
                                        player: owner,
                                        producer,
                                        item,
                                    },
                                };
                            }
                            _ => {}
                        }
                        // Mostly moves; now and then a harvest at a tile (ore or not), an
                        // unload at a building (a refinery or not, either player's, or gone),
                        // an attack on a unit or building (of either player, or gone), an
                        // attack-move or a guard. Only harvesters harvest and unload, so those
                        // name harvesters more often; only armed units take the rest.
                        let kind = rng.range(0, 12);
                        let for_harvesters = kind < 2;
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
                                } else if rng.range(0, if for_harvesters { 2 } else { 30 }) == 0 {
                                    UnitId(UNITS + id % (all_units - UNITS))
                                } else {
                                    UnitId(id)
                                }
                            })
                            .collect();
                        // Some targets lie off the map or on mountains: ignored orders.
                        let target = random_pos(&mut rng, -2, width + 2, -2, height + 2);
                        let order = match kind {
                            0 => Order::Harvest(target.tile()),
                            // Mostly a refinery (either player's), else any id.
                            1 => Order::Unload(if rng.range(0, 4) == 0 || refineries.is_empty() {
                                BuildingId(u32::try_from(rng.range(0, 12)).unwrap())
                            } else {
                                let n = i32::try_from(refineries.len()).unwrap();
                                refineries[usize::try_from(rng.range(0, n)).unwrap()]
                            }),
                            2 | 3 => Order::Attack(if rng.range(0, 3) == 0 {
                                let id = rng.range(0, i32::try_from(all_units).unwrap() + 3);
                                Target::Unit(UnitId(u32::try_from(id).unwrap()))
                            } else {
                                Target::Building(BuildingId(
                                    u32::try_from(rng.range(0, 8)).unwrap(),
                                ))
                            }),
                            4 => Order::AttackMove(target),
                            5 => Order::Guard(target),
                            _ => Order::Move(target),
                        };
                        // A third of them queued after the units' current orders.
                        let queue = rng.range(0, 3) == 0;
                        // Orders name units of either player: only the player's own obey.
                        Command::Order {
                            player: owner,
                            units,
                            order,
                            queue,
                        }
                    })
                    .collect()
            })
            .collect();
        // Walls, from their own seed: now and then a player drags a short line of them,
        // north to south or west to east, somewhere around its yard.
        let mut wall_rng = Rng::new(self.script_seed ^ 0x1234);
        let log = log
            .into_iter()
            .map(|mut commands| {
                if wall_rng.range(0, 100) == 0 {
                    let owner = PlayerId(u8::try_from(wall_rng.range(0, 2)).unwrap());
                    let (yx, yy) = yards[usize::from(owner.0)];
                    let (x, y) = (
                        wall_rng.range(yx - 5, yx + 8),
                        wall_rng.range(yy - 5, yy + 8),
                    );
                    let across = wall_rng.range(0, 2) == 0;
                    for i in 0..wall_rng.range(2, 6) {
                        let origin = if across { (x + i, y) } else { (x, y + i) };
                        commands.push(Command::PlaceBuilding {
                            owner,
                            kind: WALL,
                            origin,
                        });
                    }
                }
                commands
            })
            .collect();
        (world, log, producers)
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
            Command::Order {
                player,
                units,
                order: Order::Move(target),
                ..
            } => Some((*player, units, target.tile())),
            _ => None,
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
    let count = |f: fn(&Command) -> bool| commands().filter(|c| f(c)).count();
    let queues = count(|c| matches!(c, Command::Queue { .. }));
    let cancels = count(|c| matches!(c, Command::Cancel { .. }));
    let rallies = count(|c| matches!(c, Command::SetRally { .. }));

    assert!(commands().count() > 400, "{}", commands().count());
    assert!(off_map > 10, "{off_map}");
    assert!(
        ignored > off_map + 10,
        "{ignored} ignored, {off_map} off the map"
    );
    assert!(unknown_ids > 10, "{unknown_ids}");
    assert!(foreign_ids > 100, "{foreign_ids}");
    assert!(placements > 100, "{placements}");
    assert!(queues > 100, "{queues}");
    assert!(cancels > 20, "{cancels}");
    assert!(rallies > 20, "{rallies}");
    assert!(busy_ticks > 100, "{busy_ticks}");
    for player in 0..PLAYERS {
        let units = world.units().iter().filter(|u| u.owner.0 == player);
        assert!(units.count() > 10, "player {player}");
    }

    // Units keep moving through the whole run; most arrive, others stop short in a crowd.
    let (mut world, _) = scenario.build();
    let (mut moving_ticks, mut arrived, mut short) = (0, 0, 0);
    let (mut climbs, mut detours, mut carried_over, mut path_nodes) = (0, 0, 0, 0);
    let mut order_height: BTreeMap<UnitId, Fx> = BTreeMap::new();
    let (mut placed, mut rejected) = (0, 0);
    let ore_at_start: u64 = world.map().ore_layer().iter().map(|&o| u64::from(o)).sum();
    let (mut gathering, mut unloads, mut manual, mut unloaded) = (0, 0, 0, 0);
    let (mut paid_ticks, mut refunds, mut rallied) = (0, 0, 0);
    let (mut short_ticks, mut powered_up) = (0, 0);
    let (mut queued, mut queue_started, mut harvest_orders, mut unload_orders) = (0, 0, 0, 0);
    let (mut produced, mut shots, mut hits, mut units_lost, mut buildings_lost) = (0, 0, 0, 0, 0);
    let (mut turret_shots, mut walls_placed, mut walls_paid) = (0, 0, 0);
    let (mut attacks, mut attack_moves, mut guards, mut chasing) = (0, 0, 0, 0);
    let (mut wrecks_cleared, mut wrecks_left, mut defeats) = (0, 0, 0);
    let (mut threatened, mut fled) = (0, 0);
    for player in 0..PLAYERS {
        assert!(world.power(PlayerId(player)).is_short(), "starts short");
    }
    for commands in &log {
        let short_before: Vec<bool> = (0..PLAYERS)
            .map(|p| world.power(PlayerId(p)).is_short())
            .collect();
        let before = world.units().to_vec();
        let was = |unit: &Unit| -> Option<&Unit> {
            before
                .binary_search_by_key(&unit.id, |u| u.id)
                .ok()
                .map(|i| &before[i])
        };
        let last_unit = before.last().map(|u| u.id);
        let buildings_before: Vec<(BuildingId, u32)> =
            world.buildings().iter().map(|b| (b.id, b.health)).collect();
        let projectiles_before: Vec<u32> = world.projectiles().iter().map(|p| p.id.0).collect();
        let wrecks_before: Vec<WreckId> = world.wrecks().iter().map(|w| w.id).collect();
        let tried = commands
            .iter()
            .filter(|c| matches!(c, Command::PlaceBuilding { .. }))
            .count();
        let producing_before: BTreeMap<BuildingId, u32> = world
            .buildings()
            .iter()
            .map(|b| (b.id, b.production.spent))
            .collect();
        let credits_before: Vec<u32> = (0..PLAYERS).map(|p| world.credits(PlayerId(p))).collect();
        world.step(commands);
        for p in 0..PLAYERS {
            let short = world.power(PlayerId(p)).is_short();
            short_ticks += u32::from(short);
            powered_up += u32::from(short_before[usize::from(p)] && !short);
        }
        for b in world.buildings() {
            if producing_before
                .get(&b.id)
                .is_some_and(|&spent| b.production.spent > spent)
            {
                paid_ticks += 1;
            }
        }
        // Combat: shots, hits on units and buildings, losses.
        let new_shots = || {
            (world.projectiles().iter())
                .filter(|p| projectiles_before.binary_search(&p.id.0).is_err())
        };
        shots += new_shots().count();
        // Shots fired from a turret's tile (units never stand on a building).
        turret_shots += new_shots()
            .filter(|p| {
                let (x, y) = p.from.tile();
                world.building_at(x, y).is_some_and(|b| b.kind == TURRET)
            })
            .count();
        for unit in world.units() {
            if let Some(was) = was(unit) {
                hits += usize::from(unit.health < was.health);
                chasing += usize::from(
                    matches!(
                        unit.order,
                        Some(Order::Attack(_)) | Some(Order::AttackMove(_))
                    ) && unit.aim.is_some()
                        && unit.target.is_some(),
                );
                if unit.order != was.order {
                    match unit.order {
                        Some(Order::Attack(_)) => attacks += 1,
                        Some(Order::AttackMove(_)) => attack_moves += 1,
                        Some(Order::Guard(_)) => guards += 1,
                        _ => {}
                    }
                }
            }
        }
        let lost: Vec<UnitId> = before
            .iter()
            .filter(|u| world.unit(u.id).is_none())
            .map(|u| u.id)
            .collect();
        units_lost += lost.len();
        // Every loss and nothing else has an event, in id order, units before buildings,
        // and leaves a wreck.
        let lost_buildings: Vec<BuildingId> = buildings_before
            .iter()
            .filter(|(id, _)| world.building(*id).is_none())
            .map(|&(id, _)| id)
            .collect();
        let (mut unit_events, mut building_events, mut new_wrecks) = (vec![], vec![], vec![]);
        for event in world.events() {
            match *event {
                Event::UnitDestroyed { unit, wreck, .. } => {
                    assert!(building_events.is_empty(), "units first");
                    unit_events.push(unit);
                    new_wrecks.push(wreck.expect("units leave wrecks"));
                }
                Event::BuildingDestroyed {
                    building, wreck, ..
                } => {
                    building_events.push(building);
                    new_wrecks.push(wreck.expect("buildings leave ruins"));
                }
                Event::PlayerDefeated { player } => {
                    assert!(matches!(world.standing(player), Standing::Defeated { .. }));
                    defeats += 1;
                }
            }
        }
        assert_eq!(unit_events, lost);
        assert_eq!(building_events, lost_buildings);
        wrecks_left += new_wrecks.len();
        wrecks_cleared += wrecks_before
            .iter()
            .filter(|id| world.wrecks().binary_search_by_key(id, |w| &w.id).is_err())
            .count();
        let ids: Vec<WreckId> = world.wrecks().iter().map(|w| w.id).collect();
        assert!(ids.is_sorted(), "wrecks sorted by id");
        assert!(new_wrecks.iter().all(|id| ids.contains(id)));
        for &(id, health) in &buildings_before {
            match world.building(id) {
                None => buildings_lost += 1,
                Some(b) => hits += usize::from(b.health < health),
            }
        }
        // Harvesters note threats, and gathering ones in a fresh threat head for safety.
        threatened += usize::from(!world.threats().is_empty());
        for unit in world.units() {
            let (Some(was), Some(now)) = (was(unit), unit.harvest) else {
                continue;
            };
            let fresh = |t: &&Threat| {
                t.owner == unit.owner && t.seen + 2 >= world.tick() && t.covers(was.pos)
            };
            if was.harvest.is_some_and(|h| h.job == Job::Gather)
                && matches!(now.job, Job::Return(_) | Job::Rest(_))
                && now.cargo < 100
                && world.threats().iter().any(|t| fresh(&t))
            {
                fled += 1;
            }
        }
        // A cancel that gave money back: credits rose with no harvester unloading.
        let unloading = world
            .units()
            .iter()
            .any(|u| u.harvest.is_some_and(|h| matches!(h.job, Job::Unload(_))));
        if !unloading
            && (0..PLAYERS).any(|p| world.credits(PlayerId(p)) > credits_before[usize::from(p)])
        {
            refunds += 1;
        }
        for unit in world.units() {
            if last_unit.is_none_or(|last| unit.id > last) {
                produced += 1;
                if unit.target.is_some() {
                    rallied += 1;
                }
            }
        }
        let added = world
            .buildings()
            .iter()
            .filter(|b| {
                buildings_before
                    .binary_search_by_key(&b.id, |x| x.0)
                    .is_err()
            })
            .count();
        placed += added;
        rejected += tried - added;
        for b in world.buildings() {
            if b.kind == WALL
                && buildings_before
                    .binary_search_by_key(&b.id, |x| x.0)
                    .is_err()
            {
                walls_placed += 1;
                let spent = credits_before[usize::from(b.owner.0)] - world.credits(b.owner);
                walls_paid += u32::from(spent >= 10);
            }
        }
        if world.units().iter().any(|u| u.pos != u.prev_pos) {
            moving_ticks += 1;
        }
        path_nodes += world.path_nodes_last_step();
        for (was, unit) in world.units().iter().filter_map(|u| Some((was(u)?, u))) {
            if let (Some(a), Some(b)) = (was.harvest, unit.harvest) {
                if b.cargo > a.cargo {
                    gathering += 1;
                }
                if b.cargo < a.cargo {
                    unloaded += a.cargo - b.cargo;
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
        // Harvesters sent to ore: heading for the ordered tile right after the order.
        for command in commands {
            if let Command::Order {
                units,
                order: Order::Harvest((x, y)),
                ..
            } = command
            {
                harvest_orders += units
                    .iter()
                    .filter_map(|&id| world.unit(id))
                    .filter(|u| u.target == Some(FxVec::tile_center(*x, *y)))
                    .count();
            }
        }
        for (was, unit) in world.units().iter().filter_map(|u| Some((was(u)?, u))) {
            queued += usize::from(!unit.queue.is_empty());
            // A queued order started: the queue shrank without being replaced.
            if unit.queue.len() + 1 == was.queue.len() && unit.queue[..] == was.queue[1..] {
                queue_started += 1;
            }
            if matches!(unit.order, Some(Order::Unload(_))) && was.order != unit.order {
                unload_orders += 1;
            }
        }
        for (was, unit) in world.units().iter().filter_map(|u| Some((was(u)?, u))) {
            if unit.target.is_some() && unit.path.len() > 1 {
                detours += 1;
            }
            if was.target != unit.target && unit.target.is_some() {
                order_height.insert(unit.id, world.map().height_at(unit.pos));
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
                if let Some(start) = order_height.remove(&unit.id)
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
    assert!(carried_over > 20, "{carried_over}");
    // Harvesters gather, unload and take orders; ore runs down and credits go up.
    let ore_at_end: u64 = world.map().ore_layer().iter().map(|&o| u64::from(o)).sum();
    let earned = unloaded;
    assert!(gathering > 500, "{gathering} harvester-ticks gathering");
    assert!(unloads > 15, "{unloads} unloads");
    assert!(manual > 10, "{manual} player orders to harvesters");
    // Orders queue up and start in turn; harvesters are sent to ore and to refineries.
    assert!(queued > 1000, "{queued} unit-ticks with orders queued");
    assert!(queue_started > 20, "{queue_started} queued orders started");
    assert!(harvest_orders > 5, "{harvest_orders} harvest orders");
    assert!(unload_orders > 5, "{unload_orders} unload orders");
    assert!(earned > 1500, "{earned} credits earned");
    assert!(
        ore_at_start - ore_at_end >= u64::from(earned),
        "{ore_at_start} -> {ore_at_end} ore, {earned} earned"
    );
    // Producers pay as they go, units roll out (some to a rally point), cancels refund.
    // (Fewer since M3-01: producers can be destroyed.)
    assert!(paid_ticks > 1000, "{paid_ticks} producer-ticks paid");
    // (Lower since M3-12: harvesters keep away from the fighting, which here is everywhere.)
    assert!(produced > 15, "{produced} units produced");
    // Units fight: shots fly and hit, units and buildings are destroyed, and players' attack,
    // attack-move and guard orders take effect, some of them chasing.
    assert!(shots > 400, "{shots} shots");
    // Turrets are placed and fire (M3-16).
    assert!(turret_shots > 10, "{turret_shots} turret shots");
    // Walls are placed and paid for at once (M3-17).
    assert!(walls_placed > 2, "{walls_placed} walls placed");
    assert!(walls_paid > 0, "{walls_paid} of {walls_placed} walls paid");
    assert!(hits > shots / 2, "{hits} hits");
    assert!(units_lost > 20, "{units_lost} units destroyed");
    assert!(buildings_lost > 0, "no building destroyed");
    assert_eq!(wrecks_left, units_lost + buildings_lost);
    assert!(wrecks_cleared > 10, "{wrecks_cleared} wrecks cleared");
    assert!(
        world.wrecks().len() < wrecks_left,
        "{} wrecks remain",
        world.wrecks().len()
    );
    assert!(attacks > 10, "{attacks} attack orders started");
    // Both bases are still in the fight at the end.
    assert_eq!(defeats, 0);
    assert_eq!(world.outcome(), None);
    for player in 0..PLAYERS {
        assert_eq!(world.standing(PlayerId(player)), Standing::Playing);
    }
    // Each player has explored more than it sees now, and not the whole map.
    for player in 0..PLAYERS {
        let vision = world.vision(PlayerId(player)).expect("owns things");
        let count = |s: Sight| vision.tiles().iter().filter(|&&t| t == s).count();
        let (unexplored, explored, visible) = (
            count(Sight::Unexplored),
            count(Sight::Explored),
            count(Sight::Visible),
        );
        assert!(
            visible > 100 && explored > visible && unexplored > 100,
            "player {player}: {visible} visible, {explored} explored, {unexplored} unexplored"
        );
    }
    assert!(attack_moves > 5, "{attack_moves} attack-moves started");
    assert!(guards > 10, "{guards} guards started");
    assert!(chasing > 1000, "{chasing} unit-ticks chasing");
    assert!(rallied > 10, "{rallied} units sent to a rally point");
    // (Fewer seen since M3-12: harvesters fleeing to unload hide refunds from this count.)
    assert!(refunds > 10, "{refunds} refunds");
    // Harvesters meet the enemy and keep away (M3-12).
    assert!(threatened > 500, "{threatened} ticks with threats");
    assert!(fled > 5, "{fled} harvesters fled");
    // Players run short of power for a while and placing a plant ends it.
    assert!(
        short_ticks > 100,
        "{short_ticks} player-ticks short of power"
    );
    assert!(powered_up > 0, "nobody placed a plant");
    // Bases grow from ready buildings, and many placements break a rule or have none ready.
    assert!(placed > 2, "{placed} placed");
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
        Some(0x2c64_b00f_f1d4_3501),
        "final checksum"
    );
    assert_eq!(fold(&trace), 0xfdff_eb89_cb3c_5f01, "trace");
}
