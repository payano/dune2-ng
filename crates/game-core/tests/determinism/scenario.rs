//! The scenario: a generated map, a base and units per player, and a command script drawn up
//! front from its own seed, like a replay.

use game_core::{
    BaseLevel, BuildingId, BuildingKind, Command, Fx, FxVec, Item, MapGenParams, Order, PlayerId,
    Rng, Target, UnitId, UnitKind, World, map::mapgen,
};

use crate::rules::{FACTORY, REFINERY, WALL, YARD, rules};

/// More ticks than the 1000 the backlog asks for: 100 s of game time.
pub(crate) const TICKS: usize = 2000;
const UNITS: u32 = 40;
/// Harvesters per player, spawned after the other units next to the owner's refinery.
const HARVESTERS: u32 = 4;
pub(crate) const PLAYERS: u8 = 2;

const START_CREDITS: u32 = 3000;

/// Everything that defines a game run. Peers agree on all of it before the first tick.
#[derive(Clone)]
pub(crate) struct Scenario {
    pub(crate) map: MapGenParams,
    pub(crate) world_seed: u64,
    /// Seed for unit placement and the command script. Stands in for the players.
    pub(crate) script_seed: u64,
}

impl Scenario {
    pub(crate) fn base() -> Scenario {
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
    pub(crate) fn build(&self) -> (World, Vec<Vec<Command>>) {
        let map = mapgen::generate(&self.map);
        let (width, height) = (map.width(), map.height());
        let mut world = World::new(rules(), map, self.world_seed);
        world.set_storms(true);
        let mut rng = Rng::new(self.script_seed);

        let yards = place_bases(&mut world, &mut rng);
        let producers = producers_of(&world);
        let script = Script::new(&world, &yards, &producers, width, height);
        spawn_units(&mut world, &mut rng, &yards);
        let mut log: Vec<Vec<Command>> = (0..TICKS).map(|_| script.tick(&mut rng)).collect();
        // Every yard starts on level 2 before the script fills its queue, and later tries
        // level 3 (needs a refinery standing) and a level the rules do not have.
        for (tick, level) in [(0, 2), (TICKS / 3, 3), (TICKS / 2, 4)] {
            let upgrades = (0..PLAYERS).map(|player| Command::Queue {
                player: PlayerId(player),
                producer: producers[usize::from(player)][0],
                item: Item::BaseLevel(BaseLevel(level)),
            });
            log[tick].splice(0..0, upgrades);
        }
        let log = add_walls(log, self.script_seed, &yards);
        (world, log)
    }
}

/// A yard per player, on the first site that passes the rules from a random start, with a
/// refinery and a factory near it and the starting credits. Returns the yards' origins.
fn place_bases(world: &mut World, rng: &mut Rng) -> Vec<(i32, i32)> {
    let (width, height) = (world.map().width(), world.map().height());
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
    yards
}

/// Every player's producers (yard first).
fn producers_of(world: &World) -> Vec<Vec<BuildingId>> {
    (0..PLAYERS)
        .map(|player| {
            let rules = world.rules();
            world
                .buildings()
                .iter()
                .filter(|b| b.owner == PlayerId(player) && rules.is_producer(b.kind))
                .map(|b| b.id)
                .collect()
        })
        .collect()
}

/// Spawns the units, mixed across the map and of every kind but the harvester (the last
/// kind), then each player's harvesters near its yard.
fn spawn_units(world: &mut World, rng: &mut Rng, yards: &[(i32, i32)]) {
    let (width, height) = (world.map().width(), world.map().height());
    let kinds = i32::try_from(world.rules().units.len()).unwrap() - 1;
    for _ in 0..UNITS {
        let pos = loop {
            let pos = random_pos(rng, 0, width, 0, height);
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
            let pos = random_pos(rng, yx - 6, yx + 9, yy - 6, yy + 9);
            let (tx, ty) = pos.tile();
            if world.map().is_passable(tx, ty) {
                world.spawn_unit(owner, harvester, pos);
                spawned += 1;
            }
        }
    }
}

/// What the command script picks from: the players' bases, the map size, and the numbers of
/// kinds and units.
struct Script<'a> {
    yards: &'a [(i32, i32)],
    producers: &'a [Vec<BuildingId>],
    all_producers: Vec<BuildingId>,
    refineries: Vec<BuildingId>,
    unit_kinds: i32,
    /// Every kind but the wall, which is last: walls get a script of their own
    /// (`add_walls`).
    building_kinds: i32,
    all_units: u32,
    width: i32,
    height: i32,
}

impl<'a> Script<'a> {
    fn new(
        world: &World,
        yards: &'a [(i32, i32)],
        producers: &'a [Vec<BuildingId>],
        width: i32,
        height: i32,
    ) -> Script<'a> {
        Script {
            yards,
            producers,
            all_producers: producers.iter().flatten().copied().collect(),
            refineries: world
                .buildings()
                .iter()
                .filter(|b| b.kind == REFINERY)
                .map(|b| b.id)
                .collect(),
            unit_kinds: i32::try_from(world.rules().units.len()).unwrap(),
            building_kinds: i32::try_from(world.rules().buildings.len()).unwrap() - 1,
            all_units: UNITS + HARVESTERS * u32::from(PLAYERS),
            width,
            height,
        }
    }

    /// One tick's commands. Most ticks carry no orders; busy ticks carry several, in a fixed
    /// order.
    fn tick(&self, rng: &mut Rng) -> Vec<Command> {
        let count = match rng.range(0, 8) {
            0 => 1,
            1 => rng.range(2, 5),
            _ => 0,
        };
        (0..count).map(|_| self.command(rng)).collect()
    }

    /// One command, of a random player.
    fn command(&self, rng: &mut Rng) -> Command {
        let player = rng.range(0, i32::from(PLAYERS));
        let owner = PlayerId(u8::try_from(player).unwrap());
        match rng.range(0, 8) {
            0 | 1 => self.placement(rng, owner),
            2..=4 => self.production(rng, owner),
            _ => self.order(rng, owner),
        }
    }

    /// Places a building somewhere around the owner's yard: it needs a ready one of that
    /// kind, and many sites break a rule.
    fn placement(&self, rng: &mut Rng, owner: PlayerId) -> Command {
        let (yx, yy) = self.yards[usize::from(owner.0)];
        Command::PlaceBuilding {
            owner,
            // Any kind but the yard, which is never made.
            kind: BuildingKind(u16::try_from(rng.range(1, self.building_kinds)).unwrap()),
            origin: (rng.range(yx - 4, yx + 5), rng.range(yy - 4, yy + 5)),
        }
    }

    /// Production: mostly at the player's own producers, sometimes the other player's
    /// (ignored), any item (some not made there).
    fn production(&self, rng: &mut Rng, owner: PlayerId) -> Command {
        let own = &self.producers[usize::from(owner.0)];
        let pool = if rng.range(0, 10) == 0 || own.is_empty() {
            &self.all_producers
        } else {
            own
        };
        let producer =
            pool[usize::try_from(rng.range(0, i32::try_from(pool.len()).unwrap())).unwrap()];
        let item = if rng.range(0, 2) == 0 {
            Item::Unit(UnitKind(
                u16::try_from(rng.range(0, self.unit_kinds)).unwrap(),
            ))
        } else {
            Item::Building(BuildingKind(
                u16::try_from(rng.range(0, self.building_kinds)).unwrap(),
            ))
        };
        match rng.range(0, 6) {
            0 => Command::Cancel {
                player: owner,
                producer,
                item,
            },
            1 => Command::SetRally {
                player: owner,
                producer,
                // Some off the map or on mountains: ignored.
                rally: (rng.range(0, 4) != 0)
                    .then(|| random_pos(rng, -2, self.width + 2, -2, self.height + 2)),
            },
            _ => Command::Queue {
                player: owner,
                producer,
                item,
            },
        }
    }

    /// Mostly moves; now and then a harvest at a tile (ore or not), an unload at a building
    /// (a refinery or not, either player's, or gone), an attack on a unit or building (of
    /// either player, or gone), an attack-move or a guard. Only harvesters harvest and
    /// unload, so those name harvesters more often; only armed units take the rest.
    fn order(&self, rng: &mut Rng, owner: PlayerId) -> Command {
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
                    UnitId(id - UNITS + self.all_units)
                } else if rng.range(0, if for_harvesters { 2 } else { 30 }) == 0 {
                    UnitId(UNITS + id % (self.all_units - UNITS))
                } else {
                    UnitId(id)
                }
            })
            .collect();
        // Some targets lie off the map or on mountains: ignored orders.
        let target = random_pos(rng, -2, self.width + 2, -2, self.height + 2);
        let order = match kind {
            0 => Order::Harvest(target.tile()),
            // Mostly a refinery (either player's), else any id.
            1 => Order::Unload(if rng.range(0, 4) == 0 || self.refineries.is_empty() {
                BuildingId(u32::try_from(rng.range(0, 12)).unwrap())
            } else {
                let n = i32::try_from(self.refineries.len()).unwrap();
                self.refineries[usize::try_from(rng.range(0, n)).unwrap()]
            }),
            2 | 3 => Order::Attack(if rng.range(0, 3) == 0 {
                let id = rng.range(0, i32::try_from(self.all_units).unwrap() + 3);
                Target::Unit(UnitId(u32::try_from(id).unwrap()))
            } else {
                Target::Building(BuildingId(u32::try_from(rng.range(0, 8)).unwrap()))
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
    }
}

/// Walls, from their own seed: now and then a player drags a short line of them, north to
/// south or west to east, somewhere around its yard.
fn add_walls(log: Vec<Vec<Command>>, script_seed: u64, yards: &[(i32, i32)]) -> Vec<Vec<Command>> {
    let mut wall_rng = Rng::new(script_seed ^ 0x1234);
    log.into_iter()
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
        .collect()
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
