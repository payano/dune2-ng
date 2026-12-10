//! The starting setup until missions exist, without an engine: a map (generated, or a map
//! file) and two players, each with a construction yard, a refinery, starting credits and a
//! small group of units (harvesters among them, which start working at once). Also the map
//! editor's checks on a map's starts ([`check`]) and its blank map ([`blank`]).
//!
//! Setup is the world's initial state ([`World::spawn_building`], [`World::spawn_unit`] before
//! the first step); after that everything goes through [`World::step`]. Every machine of a
//! game builds its starting world here, so the setup follows `game-core`'s determinism rules:
//! no floats, no randomness but the seeds given, no hash-map iteration.
//!
//! The entry points do not log: what is worth telling about a setup comes back as [`Note`]s,
//! and the program decides how to show them.

use game_core::mapgen::{self, MapGenParams};
use game_core::{Command, FxVec, Item, PlayerId, Rules, World};
use game_data::MapData;
use game_data::map_file::Placed;

mod bases;
pub mod blank;
pub mod check;
mod paving;
mod pieces;
mod siting;

pub use bases::{BaseProblem, StartBase};
pub use pieces::{PieceProblem, check_placed_building, check_placed_unit};

use bases::build_start_bases;
use paving::pave_cramped_bases;
pub use paving::room_to_build;
use siting::{home_region, set_up_players, spawn_group, world_map_bare};

/// Seed of the first map and simulation unless `--seed` gives another; R moves on to the
/// next ([`next_seed`]).
pub const START_SEED: u64 = 0;

/// Players in the starting setup.
pub const PLAYERS: u8 = 2;

/// The building every player starts with, by name in `buildings.ron`.
pub const START_BUILDING: &str = "construction_yard";

/// The refinery every player starts with, next to the yard, by name in `buildings.ron`.
pub const START_REFINERY: &str = "refinery";

/// Every player's credits at the start.
pub const START_CREDITS: u32 = 1000;

/// One player's starting units, by unit type name in `units.ron`.
pub const GROUP: [&str; 6] = ["harvester", "harvester", "tank", "tank", "tank", "tank"];

/// How many times [`start`] paves cramped bases and seeks the bases again at most.
const PAVE_ROUNDS: usize = 3;

/// A starting world and what is worth telling about how it was set up.
#[derive(Clone, Debug)]
pub struct Started {
    pub world: World,
    pub notes: Vec<Note>,
}

/// Something worth telling about a setup that still went ahead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    /// The map has more starts than the game has players; the first are played.
    StartsUnplayed { starts: usize },
    /// Rock was grown around this player's yard (centred on `at`) for room to build.
    Paved { player: PlayerId, at: (i32, i32) },
    /// The bases were placed again in this order, so every player has ore of its own.
    Reordered(Vec<u8>),
    /// These players have no ore field nearer their base than an enemy's.
    NoOwnOre(Vec<PlayerId>),
    /// The player's yard is centred on this tile.
    Yard { player: PlayerId, at: (i32, i32) },
    /// No site for the player's yard: it starts without a base.
    NoYardSite(PlayerId),
    /// No site for the player's refinery beside its yard.
    NoRefinerySite(PlayerId),
    /// No walkable tile for the player's starting units: it starts without them.
    NoUnitTile(PlayerId),
}

impl Note {
    /// Whether the setup is worse for it: a player went without something it should have.
    pub fn is_warning(&self) -> bool {
        match self {
            Note::StartsUnplayed { .. }
            | Note::Paved { .. }
            | Note::Reordered(_)
            | Note::Yard { .. } => false,
            Note::NoOwnOre(_)
            | Note::NoYardSite(_)
            | Note::NoRefinerySite(_)
            | Note::NoUnitTile(_) => true,
        }
    }
}

impl std::fmt::Display for Note {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Note::StartsUnplayed { starts } => write!(
                f,
                "the map has {starts} start positions; the first {PLAYERS} are played"
            ),
            Note::Paved { player, at } => write!(
                f,
                "rock grown around player {}'s {START_BUILDING} at {at:?} for room to build",
                player.0
            ),
            Note::Reordered(order) => write!(
                f,
                "bases placed again in the order {order:?}, so every player has ore of its own"
            ),
            Note::NoOwnOre(players) => write!(
                f,
                "players {players:?} have no ore field nearer their base than an enemy's"
            ),
            Note::Yard { player, at } => write!(
                f,
                "player {}'s {START_BUILDING} centred on tile {at:?}",
                player.0
            ),
            Note::NoYardSite(player) => {
                write!(f, "no site for player {}'s {START_BUILDING}", player.0)
            }
            Note::NoRefinerySite(player) => {
                write!(f, "no site for player {}'s {START_REFINERY}", player.0)
            }
            Note::NoUnitTile(player) => {
                write!(f, "no walkable tile for player {}'s units", player.0)
            }
        }
    }
}

/// Why no starting world (or starting map) could be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    /// The generator settings are not valid ([`MapGenParams::is_valid`]).
    InvalidParams(MapGenParams),
    /// A generated map has no site for this player's construction yard.
    NoYardSite { seed: u64, player: u8 },
    /// The map has fewer starts than the game has players.
    TooFewStarts { have: usize },
    /// The rules have no [`START_BUILDING`].
    NoYardType,
    /// A start of the map gets no base.
    Base {
        player: u8,
        start: (i32, i32),
        problem: BaseProblem,
    },
    /// A building or unit the map places for a played start cannot be.
    Piece {
        player: u8,
        kind: String,
        at: (i32, i32),
        problem: PieceProblem,
    },
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::InvalidParams(params) => {
                write!(f, "invalid generator settings: {params:?}")
            }
            StartError::NoYardSite { seed, player } => write!(
                f,
                "seed {seed:#x} has no site for player {player}'s {START_BUILDING}"
            ),
            StartError::TooFewStarts { have } => write!(
                f,
                "the map has {have} start positions; this game needs {PLAYERS}"
            ),
            StartError::NoYardType => {
                write!(f, "no building type '{START_BUILDING}' in the rules")
            }
            StartError::Base {
                player,
                start: (x, y),
                problem,
            } => write!(f, "player {player}'s start ({x}, {y}): {problem}"),
            StartError::Piece {
                player,
                kind,
                at,
                problem,
            } => write!(f, "player {player}'s {kind} at {at:?}: {problem}"),
        }
    }
}

impl std::error::Error for StartError {}

/// Builds the starting world from `seed` (map and simulation alike) with `rules`. Where a base
/// lacks room for a proper base, rock is grown around it (`pave_cramped_bases`) and the
/// bases are placed again on that map. A player without a site for its yard is a [`Note`],
/// not an error: the game still plays.
pub fn start(seed: u64, rules: &Rules) -> Started {
    start_with(&default_params(seed), rules).expect("the default settings are valid")
}

/// The generator settings a game started from `seed` uses: the default mix and size.
pub fn default_params(seed: u64) -> MapGenParams {
    MapGenParams {
        seed,
        ..MapGenParams::default()
    }
}

/// [`start`] on the map `params` generates, the simulation seeded by `params.seed`.
///
/// # Errors
/// [`StartError::InvalidParams`] if `!params.is_valid()`.
pub fn start_with(params: &MapGenParams, rules: &Rules) -> Result<Started, StartError> {
    if !params.is_valid() {
        return Err(StartError::InvalidParams(params.clone()));
    }
    let seed = params.seed;
    let mut world = World::new(rules.clone(), mapgen::generate(params), seed);
    let mut setup = Vec::new();
    set_up_players(&mut world, &mut setup);
    // On a paved map the bases are sought again, and may move to sites still cramped.
    let mut paving = Vec::new();
    for _ in 0..PAVE_ROUNDS {
        let Some(paved) = pave_cramped_bases(&world, world_map_bare(&world), seed, &mut paving)
        else {
            break;
        };
        world = World::new(rules.clone(), paved, seed);
        setup.clear();
        set_up_players(&mut world, &mut setup);
    }
    paving.append(&mut setup);
    Ok(Started {
        world,
        notes: paving,
    })
}

/// The map [`start`] sets up on for `seed` (paved where bases were cramped), without its
/// buildings, with every player's start: the tile its yard is centred on. What `--save-map`
/// writes, so a generated map can be kept, edited and played again with [`start_on_map`].
///
/// Unlike [`start`], a player without a yard is an error here: a map file needs a start for
/// every player.
///
/// # Errors
/// A player got no construction yard on this map.
pub fn start_map(seed: u64, rules: &Rules) -> Result<MapData, StartError> {
    start_map_with(&default_params(seed), rules)
}

/// [`start_map`] for any generator settings: the map [`start_with`] sets up on, with its
/// starts. What the editor's generator makes.
///
/// # Errors
/// The settings are not valid, or a player got no construction yard on this map.
pub fn start_map_with(params: &MapGenParams, rules: &Rules) -> Result<MapData, StartError> {
    let seed = params.seed;
    let world = start_with(params, rules)?.world;
    let yard = world.rules().building_kind(START_BUILDING);
    let starts = (0..PLAYERS)
        .map(|player| {
            world
                .buildings()
                .iter()
                .find(|b| b.owner == PlayerId(player) && Some(b.kind) == yard)
                .map(|b| (b.origin.0 + b.size.0 / 2, b.origin.1 + b.size.1 / 2))
                .ok_or(StartError::NoYardSite { seed, player })
        })
        .collect::<Result<_, _>>()?;
    // The generator's levels and ramps: paving changes only terrain, so they still write
    // the corners of the map played.
    let (_, report) = mapgen::generate_with_report(params);
    let map = world_map_bare(&world);
    let relief = report.relief(&map);
    let data = MapData::new(map, relief, starts);
    debug_assert!(
        data.map == world_map_bare(&world),
        "the generator's relief gives its corners"
    );
    Ok(data)
}

/// Builds the starting world on a loaded map (`--map`), with the simulation seeded by `seed`:
/// every player's construction yard centred on its start (the first [`PLAYERS`] of
/// `data.starts`), then the buildings the map places for those players, then a refinery
/// beside each yard toward its own ore (ore nearer its start than any other, as a generated
/// start places it) for every player the map gives none, then starting credits and units: the
/// units the map places for a player, or the starting group as on a generated map if it places
/// none. Nothing is moved or paved: the map is as its maker left it. Buildings and units placed
/// for starts not played are left out.
///
/// # Errors
/// Too few starts, a yard that does not fit on its start, no site for a refinery, or a placed
/// building or unit of an unknown type or that does not fit, each naming the player and
/// where.
pub fn start_on_map(data: &MapData, seed: u64, rules: &Rules) -> Result<Started, StartError> {
    let players = usize::from(PLAYERS);
    if data.starts.len() < players {
        return Err(StartError::TooFewStarts {
            have: data.starts.len(),
        });
    }
    let mut notes = Vec::new();
    if data.starts.len() > players {
        notes.push(Note::StartsUnplayed {
            starts: data.starts.len(),
        });
    }
    let starts = &data.starts[..players];
    let yard = rules
        .building_kind(START_BUILDING)
        .ok_or(StartError::NoYardType)?;
    let refinery = rules.building_kind(START_REFINERY);
    let played = |p: &&Placed| p.player < PLAYERS;
    let buildings: Vec<Placed> = data.buildings.iter().filter(played).cloned().collect();
    let mut world = World::new(rules.clone(), data.map.clone(), seed);
    let setup = build_start_bases(&mut world, starts, &buildings, yard, refinery);
    if let Some((i, problem)) = setup.buildings.first() {
        let b = &buildings[*i];
        return Err(StartError::Piece {
            player: b.player,
            kind: b.kind.clone(),
            at: b.at,
            problem: problem.clone(),
        });
    }
    // The building each base's units gather by: the refinery, or else the yard.
    let mut lasts = Vec::new();
    for ((player, base), &start) in (0..).zip(setup.bases).zip(starts) {
        let base = base.map_err(|problem| StartError::Base {
            player,
            start,
            problem,
        })?;
        lasts.push(base.refinery.unwrap_or(base.yard));
    }
    // Units last, so none stands where a refinery would go.
    for ((player, &start), (origin, size)) in (0..PLAYERS).zip(starts).zip(lasts) {
        let owner = PlayerId(player);
        world.set_credits(owner, START_CREDITS);
        let placed: Vec<&Placed> = data.units.iter().filter(|u| u.player == player).collect();
        if placed.is_empty() {
            let region = home_region(world.map(), origin, size);
            if !spawn_group(&mut world, owner, start, region) {
                notes.push(Note::NoUnitTile(owner));
            }
        }
        for unit in placed {
            let kind = check_placed_unit(&world, unit).map_err(|problem| StartError::Piece {
                player,
                kind: unit.kind.clone(),
                at: unit.at,
                problem,
            })?;
            world.spawn_unit(owner, kind, FxVec::tile_center(unit.at.0, unit.at.1));
        }
    }
    Ok(Started { world, notes })
}

/// The map editor's world on `data`: never stepped, with what the map itself puts on it so the
/// editor draws it: a construction yard on every start that has room for one, every placed
/// building that fits (all players' starts, played or not) and every placed unit on open
/// ground. Not the refineries or starting groups a game adds.
pub fn editor_world(data: &MapData, seed: u64, rules: &Rules) -> World {
    let mut world = World::new(rules.clone(), data.map.clone(), seed);
    if let Some(yard) = rules.building_kind(START_BUILDING) {
        build_start_bases(&mut world, &data.starts, &data.buildings, yard, None);
    }
    for unit in &data.units {
        if usize::from(unit.player) < data.starts.len()
            && let Ok(kind) = check_placed_unit(&world, unit)
        {
            let at = FxVec::tile_center(unit.at.0, unit.at.1);
            world.spawn_unit(PlayerId(unit.player), kind, at);
        }
    }
    world
}

/// Why [`produce_orders`] cannot queue a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProduceError {
    /// No unit or building type has this name.
    Unknown(String),
    /// The type is not produced anywhere (the construction yard).
    NotProduced(String),
    /// The player has no building that makes the type.
    NoProducer { player: PlayerId, name: String },
}

impl std::fmt::Display for ProduceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProduceError::Unknown(name) => write!(f, "no unit or building type '{name}'"),
            ProduceError::NotProduced(name) => write!(f, "'{name}' is not produced"),
            ProduceError::NoProducer { player, name } => {
                write!(f, "player {} has nothing that makes '{name}'", player.0)
            }
        }
    }
}

impl std::error::Error for ProduceError {}

/// Orders that queue the types named in `names` for `player`, each at the player's
/// producer with the lowest id that makes it.
///
/// # Errors
/// The first name that is no unit or building type, or that no producer of `player` makes.
pub fn produce_orders(
    world: &World,
    player: PlayerId,
    names: &[String],
) -> Result<Vec<Command>, ProduceError> {
    let rules = world.rules();
    names
        .iter()
        .map(|name| {
            let item = rules
                .unit_kind(name)
                .map(Item::Unit)
                .or_else(|| rules.building_kind(name).map(Item::Building))
                .ok_or_else(|| ProduceError::Unknown(name.clone()))?;
            let made_at = rules
                .recipe(item)
                .ok_or_else(|| ProduceError::NotProduced(name.clone()))?
                .made_at;
            let producer = world
                .buildings()
                .iter()
                .find(|b| b.owner == player && b.kind == made_at)
                .ok_or_else(|| ProduceError::NoProducer {
                    player,
                    name: name.clone(),
                })?;
            Ok(Command::Queue {
                player,
                producer: producer.id,
                item,
            })
        })
        .collect()
}

/// The seed after `seed` for R: a fixed sequence (SplitMix64), so a session's maps can be
/// found again from the seeds the overlay shows.
pub fn next_seed(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::siting::{
        STEP_COST, field_drives, full_room, room, set_up_players, without_own_ore, world_map_bare,
    };
    use game_core::{BuildingKind, Map, Terrain};

    fn rules() -> Rules {
        game_data::load_shipped_rules().expect("shipped data loads")
    }

    fn rock_map(width: i32, height: i32) -> Map {
        let mut map = Map::new(width, height);
        for y in 0..height {
            for x in 0..width {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        map
    }

    #[test]
    fn produce_orders_queue_at_the_players_producer() {
        let world = start(0, &rules()).world;
        let rules = world.rules();
        let names = |list: &[&str]| list.iter().map(|&n| n.to_owned()).collect::<Vec<_>>();
        let orders = produce_orders(&world, PlayerId(0), &names(&["power_plant"])).unwrap();
        let yard = world
            .buildings()
            .iter()
            .find(|b| b.owner == PlayerId(0) && b.kind == BuildingKind(0))
            .unwrap();
        assert_eq!(
            orders,
            [Command::Queue {
                player: PlayerId(0),
                producer: yard.id,
                item: Item::Building(rules.building_kind("power_plant").unwrap()),
            }]
        );
        // No factory at the start; the yard itself is not produced; unknown names.
        for bad in ["tank", "construction_yard", "nope"] {
            let error = produce_orders(&world, PlayerId(0), &names(&[bad]))
                .unwrap_err()
                .to_string();
            assert!(error.contains(bad), "{error}");
        }
    }

    #[test]
    fn every_player_gets_a_yard_a_refinery_credits_and_a_group() {
        for seed in [0, 1, next_seed(0)] {
            let world = start(seed, &rules()).world;
            let yard = world.rules().building_kind(START_BUILDING).unwrap();
            let refinery = world.rules().building_kind(START_REFINERY).unwrap();
            assert_eq!(
                world.buildings().len(),
                2 * usize::from(PLAYERS),
                "seed {seed}"
            );
            for player in 0..PLAYERS {
                let owner = PlayerId(player);
                let count = |kind| {
                    world
                        .buildings()
                        .iter()
                        .filter(|b| b.owner == owner && b.kind == kind)
                        .count()
                };
                assert_eq!(count(yard), 1, "seed {seed}, player {player}");
                assert_eq!(count(refinery), 1, "seed {seed}, player {player}");
                assert_eq!(world.credits(owner), START_CREDITS);
                let mut names: Vec<&str> = world
                    .units()
                    .iter()
                    .filter(|u| u.owner == owner)
                    .map(|u| world.rules().unit(u.kind).unwrap().name.as_str())
                    .collect();
                names.sort_unstable();
                let mut expected = GROUP.to_vec();
                expected.sort_unstable();
                assert_eq!(names, expected, "seed {seed}, player {player}");
            }
            for unit in world.units() {
                let (x, y) = unit.pos.tile();
                assert!(world.map().is_passable(x, y), "seed {seed}: {unit:?}");
                // The speed is the unit type's.
                assert_eq!(unit.speed, world.rules().unit(unit.kind).unwrap().speed);
            }
        }
    }

    #[test]
    fn the_starting_harvesters_earn_credits() {
        // The first map (seed 0, what the game opens with) and the next eleven R gives: every
        // player's harvesters bring in ore within three minutes of game time. (Checked on the
        // first 100 seeds when M2-14 landed.) Without weapons: this is about the economy, and
        // on some maps the nearest ore lies by the enemy base, whose tanks shoot harvesters.
        let mut unarmed = rules();
        for unit in &mut unarmed.units {
            unit.weapon = None;
        }
        // At least one full harvester load each, whatever the data makes a load.
        let load = (unarmed.units.iter())
            .filter_map(|unit| unit.harvester.as_ref())
            .map(|harvester| harvester.capacity)
            .min()
            .expect("a harvester type");
        let mut seed = 0;
        for _ in 0..12 {
            let mut world = start(seed, &unarmed).world;
            for _ in 0..3 * 60 * game_core::TICKS_PER_SECOND {
                world.step(&[]);
            }
            for player in 0..PLAYERS {
                let credits = world.credits(PlayerId(player));
                assert!(
                    credits >= START_CREDITS + load,
                    "seed {seed:#x}, player {player}: {credits}"
                );
            }
            seed = next_seed(seed);
        }
    }

    #[test]
    fn every_base_has_room_to_grow() {
        // M3-14: seeds 1 and 2 used to put a base on a rock patch with room for nothing past
        // the yard and refinery, and its AI sat on its credits all game.
        // M3-21: room for one of each was too little to play with; 5 of 40 starts had room
        // for no more than 2 to 4 of a kind, seed 0 (the map the game opens with) for 4.
        let mut seeds: Vec<u64> = (0..24).collect();
        seeds.extend(std::iter::successors(Some(next_seed(0)), |&s| Some(next_seed(s))).take(24));
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let rules = rules();
        let failures = std::sync::Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for chunk in seeds.chunks(seeds.len().div_ceil(threads)) {
                let (rules, failures) = (&rules, &failures);
                scope.spawn(move || {
                    for &seed in chunk {
                        let clock = std::time::Instant::now();
                        let started = start(seed, rules).world;
                        let took = clock.elapsed();
                        for (player, room, full) in bases_room(&started, seed) {
                            println!("seed {seed:#x}, player {player}: room {room}/{full}, setup {took:?}");
                            if room < full {
                                failures.lock().unwrap().push(format!(
                                    "seed {seed:#x}, player {player}: room for {room} of {full}"
                                ));
                            }
                        }
                    }
                });
            }
        });
        let failures = failures.into_inner().unwrap();
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// Per player of `started`: [`room`] around its yard with the bases alone (the starting
    /// units stand around the yards and leave later), and [`full_room`].
    fn bases_room(started: &World, seed: u64) -> Vec<(u8, usize, usize)> {
        // The map as set up (paved, perhaps), without the buildings.
        let mut world = World::new(started.rules().clone(), world_map_bare(started), seed);
        for b in started.buildings() {
            world.spawn_building(b.owner, b.kind, b.origin).unwrap();
        }
        (0..PLAYERS)
            .map(|player| {
                let owner = PlayerId(player);
                let yard = world.buildings().iter().find(|b| b.owner == owner).unwrap();
                let home = (
                    yard.origin.0 + yard.size.0 / 2,
                    yard.origin.1 + yard.size.1 / 2,
                );
                let full = full_room(&world, yard.kind);
                (player, room(&world, owner, yard.kind, home), full)
            })
            .collect()
    }

    #[test]
    fn every_players_nearest_ore_is_its_own() {
        // M3-15: on seed 3 both bases stood on one plateau whose ways out all lie on player
        // 1's side; player 0's nearest fields by path lay 29 and 43 steps from the enemy's
        // refinery but 59 and 72 from its own, and its harvesters drove into the enemy's guns.
        // M3-18: on seeds 15, 22 and 78 no pair of sites fixed it: the plateau both starts
        // share had a single ramp, on one player's side, until large plateaus got more.
        let seeds: Vec<u64> = (0..100).collect();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let rules = rules();
        std::thread::scope(|scope| {
            for chunk in seeds.chunks(seeds.len().div_ceil(threads)) {
                let rules = &rules;
                scope.spawn(move || {
                    for &seed in chunk {
                        check_own_ore(&start(seed, rules).world, seed);
                    }
                });
            }
        });
    }

    /// Panics unless every player's nearest ore field by path is nearer its refinery than any
    /// enemy's.
    fn check_own_ore(world: &World, seed: u64) {
        let drives = field_drives(world);
        for (player, own) in &drives {
            let nearest = (0..own.len()).min_by_key(|&f| own[f]).unwrap();
            for (_, theirs) in drives.iter().filter(|(other, _)| other != player) {
                assert!(
                    own[nearest] < theirs[nearest],
                    "seed {seed}, player {}: nearest field {} steps from its refinery, {} from the enemy's",
                    player.0,
                    own[nearest] / STEP_COST,
                    theirs[nearest] / STEP_COST
                );
            }
        }
        assert!(without_own_ore(world).is_empty(), "seed {seed}");
    }

    #[test]
    fn a_saved_map_plays_with_the_same_bases() {
        // M4-05: a generated start saved as a map file and played from it puts every yard on
        // the same tiles, and the bases pass the start checks: room to grow and ore of their own.
        let mut seeds: Vec<u64> = (0..6).collect();
        seeds.extend(std::iter::successors(Some(next_seed(0)), |&s| Some(next_seed(s))).take(6));
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let rules = rules();
        std::thread::scope(|scope| {
            for chunk in seeds.chunks(seeds.len().div_ceil(threads)) {
                let rules = &rules;
                scope.spawn(move || {
                    for &seed in chunk {
                        let data = start_map(seed, rules).unwrap();
                        let text = data.to_text().unwrap();
                        let loaded = game_data::map_file::map_from_str(&text).unwrap();
                        assert!(loaded == data, "seed {seed:#x}: the file changed the map");
                        let world = start_on_map(&loaded, seed, rules).unwrap().world;
                        let generated = start(seed, rules).world;
                        check_loaded_start(&world, &format!("seed {seed:#x}"));
                        let yards = |w: &World| {
                            let mut yards: Vec<_> = (w.buildings().iter())
                                .filter(|b| b.kind == BuildingKind(0))
                                .map(|b| (b.owner, b.origin))
                                .collect();
                            yards.sort_unstable();
                            yards
                        };
                        assert_eq!(yards(&world), yards(&generated), "seed {seed:#x}");
                    }
                });
            }
        });
    }

    /// Panics unless every player of `world`, started on a loaded map, has a yard, a
    /// refinery, its credits and group, room to grow and ore of its own.
    fn check_loaded_start(world: &World, what: &str) {
        let yard = world.rules().building_kind(START_BUILDING).unwrap();
        let refinery = world.rules().building_kind(START_REFINERY).unwrap();
        for player in 0..PLAYERS {
            let owner = PlayerId(player);
            let kinds: Vec<BuildingKind> = (world.buildings().iter())
                .filter(|b| b.owner == owner)
                .map(|b| b.kind)
                .collect();
            assert_eq!(kinds, [yard, refinery], "{what}, player {player}");
            assert_eq!(world.credits(owner), START_CREDITS);
            let units = world.units().iter().filter(|u| u.owner == owner).count();
            assert_eq!(units, GROUP.len(), "{what}, player {player}");
        }
        for (player, room, full) in bases_room(world, 0) {
            assert!(
                room >= full,
                "{what}, player {player}: room for {room} of {full}"
            );
        }
        check_own_ore(world, 0);
    }

    #[test]
    fn the_shipped_maps_play() {
        let dir = game_data::find_data_dir().unwrap().join("../maps");
        let mut paths: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|e| e == "ron"))
            .collect();
        paths.sort();
        assert!(!paths.is_empty(), "no maps in {}", dir.display());
        for path in paths {
            let data = game_data::load_map(&path).unwrap_or_else(|e| panic!("{e}"));
            let world = start_on_map(&data, 0, &rules())
                .unwrap_or_else(|e| panic!("{e}"))
                .world;
            check_loaded_start(&world, &path.display().to_string());
        }
    }

    #[test]
    fn a_loaded_map_names_the_start_that_does_not_work() {
        let data = |starts| MapData::new(rock_map(40, 20), game_core::Relief::flat(40, 20), starts);
        let world = start_on_map(&data(vec![(10, 10), (30, 10)]), 0, &rules())
            .unwrap()
            .world;
        let yards: Vec<_> = (world.buildings().iter())
            .filter(|b| b.kind == BuildingKind(0))
            .map(|b| {
                (
                    b.owner,
                    b.origin.0 + b.size.0 / 2,
                    b.origin.1 + b.size.1 / 2,
                )
            })
            .collect();
        assert_eq!(yards, [(PlayerId(0), 10, 10), (PlayerId(1), 30, 10)]);
        let error = start_on_map(&data(vec![(10, 10), (39, 10)]), 0, &rules())
            .unwrap_err()
            .to_string();
        assert!(error.contains("player 1's start (39, 10)"), "{error}");
        assert!(error.contains("off the map"), "{error}");
        let error = start_on_map(&data(vec![(10, 10), (11, 10)]), 0, &rules())
            .unwrap_err()
            .to_string();
        assert!(error.contains("player 1's start (11, 10)"), "{error}");
        let error = start_on_map(&data(vec![(10, 10)]), 0, &rules())
            .unwrap_err()
            .to_string();
        assert!(error.contains("1 start positions"), "{error}");
    }

    #[test]
    fn the_west_base_is_player_0s() {
        let mut world = World::new(rules(), rock_map(60, 30), 0);
        set_up_players(&mut world, &mut Vec::new());
        let all = world.buildings();
        assert_eq!(all.len(), 4);
        // Yard, then refinery, per player.
        let b = [&all[0], &all[2]];
        assert_eq!((b[0].owner, b[1].owner), (PlayerId(0), PlayerId(1)));
        assert!(b[0].origin.0 < 30 && b[1].origin.0 >= 30, "{b:?}");
        // On an open map without ore the yard is centred on its side point, with the
        // refinery on the nearest site beside it.
        assert_eq!(b[0].origin, (19, 14));
        for (yard, refinery) in [(&all[0], &all[1]), (&all[2], &all[3])] {
            assert_eq!(yard.owner, refinery.owner);
            let gap_x = (refinery.origin.0 - (yard.origin.0 + yard.size.0))
                .max(yard.origin.0 - (refinery.origin.0 + refinery.size.0));
            let gap_y = (refinery.origin.1 - (yard.origin.1 + yard.size.1))
                .max(yard.origin.1 - (refinery.origin.1 + refinery.size.1));
            assert!(gap_x.max(gap_y) <= 0, "{all:?}");
        }
        for unit in world.units() {
            let yard = &b[usize::from(unit.owner.0)];
            let (x, y) = unit.pos.tile();
            assert!((x - yard.origin.0 - 1).abs() <= 3 && (y - yard.origin.1 - 1).abs() <= 3);
        }
    }

    #[test]
    fn without_rock_there_is_no_yard_but_units_still_come() {
        let mut world = World::new(rules(), Map::new(1, 1), 0);
        set_up_players(&mut world, &mut Vec::new());
        assert!(world.buildings().is_empty());
        assert_eq!(world.units().len(), 2 * GROUP.len());
        assert!(world.units().iter().all(|u| u.pos.tile() == (0, 0)));
    }

    #[test]
    fn the_same_seed_gives_the_same_start() {
        let (a, b) = (start(7, &rules()).world, start(7, &rules()).world);
        assert_eq!(a.checksum(), b.checksum());
        assert_ne!(a.checksum(), start(8, &rules()).world.checksum());
    }

    #[test]
    fn seeds_do_not_repeat_soon() {
        let mut seen = std::collections::BTreeSet::new();
        let mut seed = 0;
        for _ in 0..1000 {
            seed = next_seed(seed);
            assert!(seen.insert(seed));
        }
    }

    /// A new 64×64 editor map: starts (16, 16) and (47, 47) on rock pads of radius 10.
    fn pads() -> MapData {
        blank::new_map(64, 64)
    }

    fn kinds(world: &World, owner: u8) -> (Vec<String>, Vec<String>) {
        let rules = world.rules();
        let buildings = (world.buildings().iter())
            .filter(|b| b.owner == PlayerId(owner))
            .map(|b| rules.building(b.kind).unwrap().name.clone())
            .collect();
        let units = (world.units().iter())
            .filter(|u| u.owner == PlayerId(owner))
            .map(|u| rules.unit(u.kind).unwrap().name.clone())
            .collect();
        (buildings, units)
    }

    #[test]
    fn placed_buildings_and_units_start_the_game() {
        let mut data = pads();
        data.buildings = vec![
            Placed::new(0, "power_plant", (19, 12)),
            Placed::new(0, "refinery", (12, 19)),
            Placed::new(0, "gun_turret", (20, 20)),
            Placed::new(1, "factory", (50, 44)),
        ];
        data.units = vec![
            Placed::new(0, "tank", (22, 16)),
            Placed::new(0, "harvester", (16, 22)),
        ];
        let world = start_on_map(&data, 1, &rules()).expect("plays").world;
        let (b0, u0) = kinds(&world, 0);
        // The yard on the start, then the placed buildings; the placed refinery is the only one.
        assert_eq!(
            b0,
            ["construction_yard", "power_plant", "refinery", "gun_turret"]
        );
        let refinery =
            (world.buildings().iter()).find(|b| b.owner == PlayerId(0) && b.origin == (12, 19));
        assert!(refinery.is_some());
        // Its placed units instead of the starting group.
        assert_eq!(u0, ["tank", "harvester"]);
        let tank = world
            .units()
            .iter()
            .find(|u| u.owner == PlayerId(0))
            .unwrap();
        assert_eq!(tank.pos, FxVec::tile_center(22, 16));
        // Player 1: the yard, its factory and a refinery of its own; the usual group.
        let (b1, u1) = kinds(&world, 1);
        assert_eq!(b1, ["construction_yard", "factory", "refinery"]);
        assert_eq!(u1, GROUP);
    }

    #[test]
    fn a_map_without_placed_pieces_starts_as_before() {
        let data = pads();
        let world = start_on_map(&data, 1, &rules()).expect("plays").world;
        for player in 0..PLAYERS {
            let (b, u) = kinds(&world, player);
            assert_eq!(b, ["construction_yard", "refinery"]);
            assert_eq!(u, GROUP);
        }
    }

    #[test]
    fn placed_pieces_that_do_not_fit_or_are_unknown_stop_the_game() {
        let refused = |buildings: Vec<Placed>, units: Vec<Placed>| {
            let mut data = pads();
            data.buildings = buildings;
            data.units = units;
            start_on_map(&data, 1, &rules()).unwrap_err().to_string()
        };
        // On the yard.
        let error = refused(vec![Placed::new(0, "power_plant", (16, 16))], vec![]);
        assert!(
            error.contains("player 0's power_plant at (16, 16): does not fit"),
            "{error}"
        );
        // Off the rock pad.
        let error = refused(vec![Placed::new(1, "factory", (30, 30))], vec![]);
        assert!(error.contains("needs flat rock"), "{error}");
        let error = refused(vec![Placed::new(0, "castle", (20, 20))], vec![]);
        assert!(
            error.contains("castle") && error.contains("no such type"),
            "{error}"
        );
        let error = refused(vec![], vec![Placed::new(1, "tank", (47, 47))]);
        assert!(
            error.contains("player 1's tank at (47, 47): not on open ground"),
            "{error}"
        );
        let error = refused(vec![], vec![Placed::new(1, "walker", (40, 40))]);
        assert!(error.contains("no such type"), "{error}");
    }

    #[test]
    fn pieces_of_starts_not_played_are_left_out() {
        let mut data = pads();
        data.starts.push((16, 47));
        data.buildings = vec![Placed::new(2, "castle", (0, 0))];
        data.units = vec![Placed::new(2, "tank", (16, 40))];
        let world = start_on_map(&data, 1, &rules()).expect("plays").world;
        assert!(world.buildings().iter().all(|b| b.owner.0 < PLAYERS));
        assert!(world.units().iter().all(|u| u.owner.0 < PLAYERS));
    }

    #[test]
    fn the_editor_world_holds_the_yards_and_what_is_placed() {
        let mut data = pads();
        data.buildings = vec![
            Placed::new(0, "power_plant", (19, 12)),
            // Does not fit: left out of the drawing, the checks say why.
            Placed::new(1, "factory", (30, 30)),
        ];
        data.units = vec![
            Placed::new(1, "tank", (40, 47)),
            Placed::new(0, "tank", (16, 16)),
        ];
        let world = editor_world(&data, 1, &rules());
        let (b0, u0) = kinds(&world, 0);
        let (b1, u1) = kinds(&world, 1);
        assert_eq!(b0, ["construction_yard", "power_plant"]);
        assert_eq!(b1, ["construction_yard"]);
        assert!(u0.is_empty(), "the tank on the yard is left out");
        assert_eq!(u1, ["tank"]);
        assert_eq!(world.tick(), 0);
    }

    #[test]
    fn a_start_tells_where_the_yards_went() {
        let started = start(0, &rules());
        for player in 0..PLAYERS {
            let owner = PlayerId(player);
            let yard = (started.world.buildings().iter())
                .find(|b| b.owner == owner && b.kind == BuildingKind(0))
                .expect("a yard");
            let at = (
                yard.origin.0 + yard.size.0 / 2,
                yard.origin.1 + yard.size.1 / 2,
            );
            assert!(
                started.notes.contains(&Note::Yard { player: owner, at }),
                "{:?}",
                started.notes
            );
        }
        assert!(
            started.notes.iter().all(|note| !note.is_warning()),
            "{:?}",
            started.notes
        );
    }

    #[test]
    fn without_rock_the_missing_yards_are_told() {
        let mut world = World::new(rules(), Map::new(1, 1), 0);
        let mut notes = Vec::new();
        set_up_players(&mut world, &mut notes);
        assert!(notes.contains(&Note::NoYardSite(PlayerId(0))), "{notes:?}");
        assert!(notes.iter().all(Note::is_warning), "{notes:?}");
    }

    #[test]
    fn invalid_settings_are_an_error() {
        let params = MapGenParams {
            width: 0,
            ..default_params(0)
        };
        assert_eq!(
            start_with(&params, &rules()).err(),
            Some(StartError::InvalidParams(params))
        );
    }
}
