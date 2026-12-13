//! How long a simulation tick takes with big armies (#36), and the checksum each run ends with:
//! `cargo run --release -p game-setup --example tick_time -- [<units per side>...]` (default
//! 50, 200 and 500). Equal checksums before and after a change show it only changed the speed.
//!
//! For each army size, on a flat map: `idle`, two armies too far apart to see each other, and
//! `battle`, the same armies sent at each other. Then `game`, the computer player against
//! itself on a generated start: what a tick costs in real play.

use std::time::{Duration, Instant};

use game_core::ai::Ai;
use game_core::command::{Command, Order};
use game_core::{FxVec, PlayerId, Rules, UnitId, World};

/// Units per side unless the command line names others.
const DEFAULT_ARMIES: [i32; 3] = [50, 200, 500];
/// The side of the flat map, in tiles.
const SIDE: i32 = 128;
/// Tiles between the armies at the start: out of sight of each other.
const GAP: i32 = 30;
/// Ticks an idle or battle run lasts: 30 seconds at 20 ticks a second, long enough to meet
/// and fight.
const ARMY_TICKS: u32 = 600;
/// Ticks the game lasts unless it is decided sooner: 20 minutes.
const GAME_TICKS: u32 = 24_000;
/// The seed of the game's start.
const GAME_SEED: u64 = 5;

/// What one run's ticks took.
#[derive(Default)]
struct Ticks {
    total: Duration,
    worst: Duration,
    count: u32,
    /// The most units alive at once.
    most_units: usize,
}

impl Ticks {
    /// Steps `world` once with `commands`, timed.
    fn step(&mut self, world: &mut World, commands: &[Command]) {
        self.most_units = self.most_units.max(world.units().len());
        let clock = Instant::now();
        world.step(commands);
        let took = clock.elapsed();
        self.total += took;
        self.worst = self.worst.max(took);
        self.count += 1;
    }

    fn print(&self, name: &str, world: &World) {
        println!(
            "{name:<7} {:>5} units: mean {:>6} µs, worst {:>6} µs over {:>5} ticks, checksum {:016x}",
            self.most_units,
            self.total.as_micros() / u128::from(self.count.max(1)),
            self.worst.as_micros(),
            self.count,
            world.checksum()
        );
    }
}

/// Two armies of `size` units each, of every armed type in turn, in square blocks [`GAP`]
/// tiles apart on a flat map; and each army's units.
fn armies(size: i32, rules: &Rules) -> Result<(World, [Vec<UnitId>; 2]), String> {
    let armed: Vec<_> = rules
        .units
        .iter()
        .filter(|t| t.weapon.is_some())
        .map(|t| rules.unit_kind(&t.name).ok_or("a unit type without a kind"))
        .collect::<Result<_, _>>()?;
    let row = (1..).find(|r| r * r >= size).unwrap_or(1);
    if size < 1 || GAP / 2 + row > SIDE / 2 {
        return Err(format!("an army of {size} does not fit the map"));
    }
    let map = game_setup::blank::new_map(SIDE, SIDE).map;
    let mut world = World::new(rules.clone(), map, 1);
    let mut army = |player: u8| -> Vec<UnitId> {
        (0..size)
            .map(|i| {
                let ahead = GAP / 2 + i % row;
                let x = match player {
                    0 => SIDE / 2 - 1 - ahead,
                    _ => SIDE / 2 + ahead,
                };
                let y = (SIDE - row) / 2 + i / row;
                let kind = armed[i.unsigned_abs() as usize % armed.len()];
                world.spawn_unit(PlayerId(player), kind, FxVec::tile_center(x, y))
            })
            .collect()
    };
    let ids = [army(0), army(1)];
    Ok((world, ids))
}

/// Runs two armies of `size`, idle or (`fight`) sent at each other's place.
fn run_armies(name: &str, size: i32, fight: bool, rules: &Rules) -> Result<(), String> {
    let (mut world, ids) = armies(size, rules)?;
    let mut orders = Vec::new();
    if fight {
        for (player, units) in (0..).zip(ids) {
            let x = if player == 0 {
                SIDE / 2 + GAP
            } else {
                SIDE / 2 - GAP
            };
            orders.push(Command::Order {
                player: PlayerId(player),
                units,
                order: Order::AttackMove(FxVec::tile_center(x, SIDE / 2)),
                queue: false,
            });
        }
    }
    let mut ticks = Ticks::default();
    for _ in 0..ARMY_TICKS {
        ticks.step(&mut world, &orders);
        orders.clear();
    }
    ticks.print(name, &world);
    Ok(())
}

/// Plays the shipped computer player (hard) against itself; its thinking is not timed.
fn run_game(rules: &Rules) -> Result<(), String> {
    let config = game_data::load_shipped_ai(rules)
        .map_err(|e| e.to_string())?
        .hard;
    let mut world = game_setup::start(GAME_SEED, rules).world;
    let mut ais: Vec<Ai> = (0..game_setup::PLAYERS)
        .map(|p| Ai::new(PlayerId(p), config.clone()))
        .collect();
    let mut ticks = Ticks::default();
    while ticks.count < GAME_TICKS && world.outcome().is_none() {
        let commands: Vec<_> = ais.iter_mut().flat_map(|ai| ai.think(&world)).collect();
        ticks.step(&mut world, &commands);
    }
    ticks.print("game", &world);
    Ok(())
}

fn main() -> Result<(), String> {
    let rules = game_data::load_shipped_rules().map_err(|e| e.to_string())?;
    let mut sizes = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().map_err(|_| format!("not a count: {arg}")))
        .collect::<Result<Vec<i32>, _>>()?;
    if sizes.is_empty() {
        sizes.extend(DEFAULT_ARMIES);
    }
    for size in sizes {
        run_armies("idle", size, false, &rules)?;
        run_armies("battle", size, true, &rules)?;
    }
    run_game(&rules)
}
