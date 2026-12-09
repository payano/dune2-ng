//! The starting setup until missions exist: a generated map and two players, each with a
//! construction yard, a refinery, starting credits and a small group of units (harvesters
//! among them, which start working at once), west and east of the map centre. R starts over
//! on a new random map.
//!
//! Setup is the world's initial state ([`World::spawn_building`], [`World::spawn_unit`] before
//! the first step); after that everything goes through [`World::step`]. Owners and unit types
//! live in the sim; the [`Roster`] holds only how they are drawn: a team colour per player and
//! a model per unit type.

use bevy::prelude::*;
use game_core::mapgen::{self, MapGenParams, ore};
use game_core::path::{self, Pathfinder};
use game_core::{
    Ai, AiConfig, BuildingId, BuildingKind, Command, FxVec, Item, Map, PlaceError, PlayerId, Rules,
    Terrain, UnitKind, World,
};
use game_data::MapData;
use game_data::map_file::Placed;

use crate::models::{ModelKind, ModelRecipes, TeamColor};
use crate::sim::{PendingCommands, Sim};

pub mod check;

/// Key that starts over on a new random map.
pub const NEW_MAP_KEY: KeyCode = KeyCode::KeyR;

/// The player at this computer: the only one whose units can be selected and ordered.
pub const LOCAL_PLAYER: PlayerId = PlayerId(0);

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

/// How far west (player 0) and east (player 1) of the map centre the bases are sought, in
/// tiles.
const BASE_OFFSET: i32 = 10;

/// How sim players and unit types are drawn. Purely client-side: the sim knows owners and
/// kinds, this maps them to a team colour and a model.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct Roster {
    /// Model per unit kind, indexed by [`UnitKind`].
    models: Vec<ModelKind>,
}

impl Roster {
    /// The model for unit kinds the client has none for: the first recipe's.
    pub const DEFAULT_MODEL: ModelKind = ModelKind(0);

    /// Models for the unit types in `rules`, matched by name to the `recipes`.
    pub fn new(rules: &Rules, recipes: &ModelRecipes) -> Roster {
        let models = rules
            .units
            .iter()
            .map(|unit| {
                (recipes.recipes().iter())
                    .position(|recipe| recipe.name == unit.name)
                    .and_then(|i| u16::try_from(i).ok())
                    .map_or_else(
                        || {
                            warn!(
                                "no model for unit type `{}`, drawn as `{}`",
                                unit.name,
                                recipes.recipes()[0].name
                            );
                            Self::DEFAULT_MODEL
                        },
                        ModelKind,
                    )
            })
            .collect();
        Roster { models }
    }

    /// The model of a `kind` unit.
    pub fn model(&self, kind: UnitKind) -> ModelKind {
        self.models
            .get(usize::from(kind.0))
            .copied()
            .unwrap_or(Self::DEFAULT_MODEL)
    }

    /// The colour of `player`'s units and buildings: the palette in order, repeating.
    pub fn team(player: PlayerId) -> TeamColor {
        TeamColor::ALL[usize::from(player.0) % TeamColor::ALL.len()]
    }
}

/// Builds the starting world from `seed` (map and simulation alike) with `rules`. Where a base
/// lacks room for a proper base, rock is grown around it ([`pave_cramped_bases`]) and the
/// bases are placed again on that map.
pub fn start(seed: u64, rules: Rules) -> World {
    start_with(&default_params(seed), rules)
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
/// # Panics
/// If `!params.is_valid()`.
pub fn start_with(params: &MapGenParams, rules: Rules) -> World {
    let seed = params.seed;
    let map = mapgen::generate(params);
    let mut world = World::new(rules.clone(), map, seed);
    set_up_players(&mut world);
    // On a paved map the bases are sought again, and may move to sites still cramped.
    for _ in 0..PAVE_ROUNDS {
        let Some(paved) = pave_cramped_bases(&world, world_map_bare(&world), seed) else {
            break;
        };
        world = World::new(rules.clone(), paved, seed);
        set_up_players(&mut world);
    }
    world
}

/// The map [`start`] sets up on for `seed` (paved where bases were cramped), without its
/// buildings, with every player's start: the tile its yard is centred on. What `--save-map`
/// writes, so a generated map can be kept, edited and played again with [`start_on_map`].
///
/// # Errors
/// A player got no construction yard on this map.
pub fn start_map(seed: u64, rules: Rules) -> Result<MapData, String> {
    start_map_with(&default_params(seed), rules)
}

/// [`start_map`] for any generator settings: the map [`start_with`] sets up on, with its
/// starts. What the editor's generator makes.
///
/// # Errors
/// The settings are not valid, or a player got no construction yard on this map.
pub fn start_map_with(params: &MapGenParams, rules: Rules) -> Result<MapData, String> {
    if !params.is_valid() {
        return Err(format!("invalid generator settings: {params:?}"));
    }
    let seed = params.seed;
    let world = start_with(params, rules);
    let yard = world.rules().building_kind(START_BUILDING);
    let starts = (0..PLAYERS)
        .map(|player| {
            world
                .buildings()
                .iter()
                .find(|b| b.owner == PlayerId(player) && Some(b.kind) == yard)
                .map(|b| (b.origin.0 + b.size.0 / 2, b.origin.1 + b.size.1 / 2))
                .ok_or_else(|| {
                    format!("seed {seed:#x} has no site for player {player}'s {START_BUILDING}")
                })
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
/// beside each yard toward its own ore (ore nearer its start than any other, as
/// [`place_refinery`] places it at a generated start) for every player the map gives none,
/// then starting credits and units: the units the map places for a player, or the starting
/// group as on a generated map if it places none. Nothing is moved or paved: the map is as its
/// maker left it. Buildings and units placed for starts not played are left out.
///
/// # Errors
/// Too few starts, a yard that does not fit on its start, no site for a refinery, or a placed
/// building or unit of an unknown type or that does not fit, each naming the player and
/// where.
pub fn start_on_map(data: &MapData, seed: u64, rules: Rules) -> Result<World, String> {
    let players = usize::from(PLAYERS);
    if data.starts.len() < players {
        return Err(format!(
            "the map has {} start positions; this game needs {players}",
            data.starts.len()
        ));
    }
    if data.starts.len() > players {
        info!(
            "the map has {} start positions; the first {players} are played",
            data.starts.len()
        );
    }
    let starts = &data.starts[..players];
    let yard = rules
        .building_kind(START_BUILDING)
        .ok_or_else(|| format!("no building type '{START_BUILDING}' in the rules"))?;
    let refinery = rules.building_kind(START_REFINERY);
    let played = |p: &&Placed| p.player < PLAYERS;
    let buildings: Vec<Placed> = data.buildings.iter().filter(played).cloned().collect();
    let mut world = World::new(rules, data.map.clone(), seed);
    let setup = build_start_bases(&mut world, starts, &buildings, yard, refinery);
    if let Some((i, problem)) = setup.buildings.first() {
        let b = &buildings[*i];
        return Err(format!(
            "player {}'s {} at {:?}: {problem}",
            b.player, b.kind, b.at
        ));
    }
    // The building each base's units gather by: the refinery, or else the yard.
    let mut lasts = Vec::new();
    for (player, (base, &(x, y))) in setup.bases.into_iter().zip(starts).enumerate() {
        let base =
            base.map_err(|problem| format!("player {player}'s start ({x}, {y}): {problem}"))?;
        lasts.push(base.refinery.unwrap_or(base.yard));
    }
    // Units last, so none stands where a refinery would go.
    for ((player, &start), (origin, size)) in (0..PLAYERS).zip(starts).zip(lasts) {
        let owner = PlayerId(player);
        world.set_credits(owner, START_CREDITS);
        let placed: Vec<&Placed> = data.units.iter().filter(|u| u.player == player).collect();
        if placed.is_empty() {
            let region = home_region(world.map(), origin, size);
            spawn_group(&mut world, owner, start, region);
        }
        for unit in placed {
            let kind = placed_unit(&world, unit).map_err(|problem| {
                format!(
                    "player {player}'s {} at {:?}: {problem}",
                    unit.kind, unit.at
                )
            })?;
            world.spawn_unit(owner, kind, FxVec::tile_center(unit.at.0, unit.at.1));
        }
    }
    Ok(world)
}

/// Why a building or unit a map places is left out of a game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PieceProblem {
    /// The rules have no building or unit type of this name.
    Unknown,
    /// The building does not fit where it is placed.
    DoesNotFit(PlaceError),
    /// The unit's tile is not open ground: impassable, or under a building.
    NotOpen,
}

impl std::fmt::Display for PieceProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PieceProblem::Unknown => f.write_str("no such type in the data files"),
            PieceProblem::DoesNotFit(error) => write!(f, "does not fit there ({error})"),
            PieceProblem::NotOpen => f.write_str("not on open ground"),
        }
    }
}

/// The type of a unit a map places, if it can stand where it is placed in `world`.
///
/// # Errors
/// An unknown type, or a tile that is not open ground.
pub fn placed_unit(world: &World, unit: &Placed) -> Result<UnitKind, PieceProblem> {
    let kind = world
        .rules()
        .unit_kind(&unit.kind)
        .ok_or(PieceProblem::Unknown)?;
    let (x, y) = unit.at;
    if !world.map().is_passable(x, y) || world.map().is_blocked(x, y) {
        return Err(PieceProblem::NotOpen);
    }
    Ok(kind)
}

/// The type of a building a map places, if it fits where it is placed in `world`. Like a
/// first building, it needs no base nearby.
///
/// # Errors
/// An unknown type, or it does not fit.
pub fn placed_building(world: &World, building: &Placed) -> Result<BuildingKind, PieceProblem> {
    let kind = world
        .rules()
        .building_kind(&building.kind)
        .ok_or(PieceProblem::Unknown)?;
    match world.can_place(PlayerId(building.player), kind, building.at) {
        Ok(()) | Err(PlaceError::TooFar) => Ok(kind),
        Err(error) => Err(PieceProblem::DoesNotFit(error)),
    }
}

/// Spawns a building a map places, unless its type is unknown or it does not fit.
fn place_placed(world: &mut World, building: &Placed) -> Result<BuildingId, PieceProblem> {
    let kind = placed_building(world, building)?;
    world
        .spawn_building(PlayerId(building.player), kind, building.at)
        .map_err(PieceProblem::DoesNotFit)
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
            && let Ok(kind) = placed_unit(&world, unit)
        {
            let at = FxVec::tile_center(unit.at.0, unit.at.1);
            world.spawn_unit(PlayerId(unit.player), kind, at);
        }
    }
    world
}

/// What [`build_start_bases`] built.
pub struct StartSetup {
    /// Per start, its base or why it got none.
    pub bases: Vec<Result<StartBase, BaseProblem>>,
    /// The placed buildings left out: their index in the list given, and why.
    pub buildings: Vec<(usize, PieceProblem)>,
}

/// Where a base set up on a start of a map file stands ([`build_start_bases`]): each building
/// as its origin and size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartBase {
    pub yard: ((i32, i32), (i32, i32)),
    /// `None` if the rules have no refinery.
    pub refinery: Option<((i32, i32), (i32, i32))>,
}

/// Why a start of a map file gets no base ([`build_start_bases`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BaseProblem {
    /// The construction yard does not fit centred on the start.
    Yard(PlaceError),
    /// No site for the refinery beside the yard.
    Refinery,
}

impl std::fmt::Display for BaseProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BaseProblem::Yard(error) => {
                write!(f, "the {START_BUILDING} does not fit there ({error})")
            }
            BaseProblem::Refinery => {
                write!(
                    f,
                    "no site for the {START_REFINERY} beside the {START_BUILDING}"
                )
            }
        }
    }
}

/// Builds the bases on a map file's `starts`, player `i` on `starts[i]`: every yard (`yard`)
/// centred on its start first, then the `placed` buildings (of players with a start), then a
/// refinery (`refinery`, if the rules have one) beside each yard toward its own ore (ore
/// nearer its start than any other, as [`place_refinery`] places it at a generated start),
/// unless that player was placed a refinery. A start whose yard does not fit gets no refinery
/// either. Nothing is moved or paved: the map is as its maker left it. Shared by
/// [`start_on_map`] and the editor's checks ([`check`]).
fn build_start_bases(
    world: &mut World,
    starts: &[(i32, i32)],
    placed: &[Placed],
    yard: BuildingKind,
    refinery: Option<BuildingKind>,
) -> StartSetup {
    let size = footprint(world, yard).expect("a building type");
    let (w, h) = size;
    let mut bases: Vec<Result<StartBase, BaseProblem>> = Vec::new();
    for (player, &(x, y)) in (0..).zip(starts) {
        let origin = (x - w / 2, y - h / 2);
        let owner = PlayerId(player);
        // A first building has no base to be near.
        let placed = match world.can_place(owner, yard, origin) {
            Ok(()) | Err(PlaceError::TooFar) => world.spawn_building(owner, yard, origin),
            Err(error) => Err(error),
        };
        bases.push(
            placed
                .map(|_| StartBase {
                    yard: (origin, size),
                    refinery: None,
                })
                .map_err(BaseProblem::Yard),
        );
    }
    let mut left_out = Vec::new();
    let mut has_refinery = vec![false; starts.len()];
    for (i, building) in placed.iter().enumerate() {
        let player = usize::from(building.player);
        if player >= starts.len() {
            continue;
        }
        match place_placed(world, building) {
            Ok(id) => {
                let kind = world.building(id).map(|b| b.kind);
                if kind.is_some() && kind == refinery {
                    has_refinery[player] = true;
                    if let Ok(base) = &mut bases[player] {
                        let b = world.building(id).expect("just built");
                        base.refinery = Some((b.origin, b.size));
                    }
                }
            }
            Err(problem) => left_out.push((i, problem)),
        }
    }
    let Some(kind) = refinery else {
        return StartSetup {
            bases,
            buildings: left_out,
        };
    };
    for ((player, &start), base) in (0..).zip(starts).zip(&mut bases) {
        let Ok(at) = base else {
            continue;
        };
        if has_refinery[usize::from(player)] {
            continue;
        }
        let nearest = |tile: (i32, i32)| {
            let own = distance_sq(tile, start);
            starts
                .iter()
                .filter(|&&other| other != start)
                .all(|&other| own < distance_sq(tile, other))
        };
        match place_refinery(world, PlayerId(player), kind, at.yard.0, &|x, y| {
            nearest((x, y))
        }) {
            Some(id) => {
                let b = world.building(id).expect("just built");
                at.refinery = Some((b.origin, b.size));
            }
            None => *base = Err(BaseProblem::Refinery),
        }
    }
    StartSetup {
        bases,
        buildings: left_out,
    }
}

/// How many times [`start`] paves cramped bases and seeks the bases again at most.
const PAVE_ROUNDS: usize = 3;

/// The map of `world` without its buildings: the ground it was set up on.
fn world_map_bare(world: &World) -> Map {
    let mut map = world.map().clone();
    for y in 0..map.height() {
        for x in 0..map.width() {
            map.set_blocked(x, y, false);
        }
    }
    map
}

/// How far around a cramped yard's centre [`pave_cramped_bases`] turns sand into rock at most,
/// in tiles: as far as [`Ai::find_site`] looks for sites.
const PAVE_RADIUS: i32 = game_core::ai::SITE_RADIUS;

/// How near ore [`pave_cramped_bases`] leaves sand alone, in tiles (as the generator keeps rock
/// clear of ore), so ore fields keep their sandy rim and buildings stay off the harvesters' way.
const PAVE_ORE_GAP: i32 = 2;

/// `map` (the one `world` was set up on, before any building) with rock grown around every
/// yard of `world` that lacks room for a proper base ([`room`] under [`full_room`]): flat sand
/// and dunes without ore within [`PAVE_ORE_GAP`] tiles become rock in a circle about the yard's
/// centre, widened a tile at a time up to [`PAVE_RADIUS`] until the base has room. `None` if
/// every base already has room.
fn pave_cramped_bases(world: &World, mut map: Map, seed: u64) -> Option<Map> {
    let yard_kind = world.rules().building_kind(START_BUILDING)?;
    let full = full_room(world, yard_kind);
    // The bases alone on `map`: the starting units stand around the yards and leave later.
    let bases = |map: &Map| {
        let mut bare = World::new(world.rules().clone(), map.clone(), seed);
        for b in world.buildings() {
            // Placed before on this ground, and rock stays rock.
            let _ = bare.spawn_building(b.owner, b.kind, b.origin);
        }
        bare
    };
    let mut paved = false;
    for yard in world.buildings().iter().filter(|b| b.kind == yard_kind) {
        let home = (
            yard.origin.0 + yard.size.0 / 2,
            yard.origin.1 + yard.size.1 / 2,
        );
        if room(&bases(&map), yard.owner, yard_kind, home) >= full {
            continue;
        }
        for radius in 1..=PAVE_RADIUS {
            pave(&mut map, home, radius);
            if room(&bases(&map), yard.owner, yard_kind, home) >= full {
                break;
            }
        }
        info!(
            "rock grown around player {}'s {START_BUILDING} at {home:?} for room to build",
            yard.owner.0
        );
        paved = true;
    }
    paved.then_some(map)
}

/// Turns the flat sand and dunes of `map` within `radius` tiles of `centre`, and without ore
/// within [`PAVE_ORE_GAP`] tiles, into rock.
fn pave(map: &mut Map, centre: (i32, i32), radius: i32) {
    for y in centre.1 - radius..=centre.1 + radius {
        for x in centre.0 - radius..=centre.0 + radius {
            let sandy = map
                .get(x, y)
                .is_some_and(|t| matches!(t.terrain, Terrain::Sand | Terrain::Dunes));
            let near_ore = (-PAVE_ORE_GAP..=PAVE_ORE_GAP).any(|dy| {
                (-PAVE_ORE_GAP..=PAVE_ORE_GAP)
                    .any(|dx| map.get(x + dx, y + dy).is_some_and(|t| t.ore > 0))
            });
            if distance_sq((x, y), centre) <= radius * radius
                && sandy
                && map.slope(x, y) == Some(0)
                && !near_ore
            {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
    }
}

/// Gives every player a base on its own side of the map centre ([`place_base`]): a
/// construction yard near its side point but where ore is a short drive away, and a refinery
/// beside it toward that ore. Then starting credits and its group of units on the open tiles
/// nearest the yard from which they can drive to the refinery (or around the side point if
/// there is no base).
///
/// Players are set up in turn, each base placed knowing the ones before it. If that leaves a
/// player whose nearest ore field is nearer an enemy base than its own ([`without_own_ore`]),
/// the setup starts over with those players placed last, so they pick their sites knowing
/// where the enemy stands; the second setup is kept if every player then has ore of its own.
fn set_up_players(world: &mut World) {
    let fresh = world.clone();
    let order: Vec<u8> = (0..PLAYERS).collect();
    set_up_in_order(world, &order);
    let short = without_own_ore(world);
    if short.is_empty() {
        return;
    }
    let (mut last, mut first): (Vec<u8>, Vec<u8>) = order
        .into_iter()
        .partition(|&p| short.contains(&PlayerId(p)));
    first.append(&mut last);
    let mut retry = fresh;
    set_up_in_order(&mut retry, &first);
    if without_own_ore(&retry).is_empty() {
        info!("bases placed again in the order {first:?}, so every player has ore of its own");
        *world = retry;
    } else {
        warn!("players {short:?} have no ore field nearer their base than an enemy's");
    }
}

/// [`set_up_players`] with the players in `order`.
fn set_up_in_order(world: &mut World, order: &[u8]) {
    let (width, height) = (world.map().width(), world.map().height());
    let centre = (width / 2, height / 2);
    let yard = world.rules().building_kind(START_BUILDING);
    let refinery = world.rules().building_kind(START_REFINERY);
    for &player in order {
        let owner = PlayerId(player);
        let side = if player % 2 == 0 { -1 } else { 1 };
        let home = (centre.0 + side * BASE_OFFSET, centre.1);
        // At least HALF_MARGIN tiles into its own half of the map.
        let own_half = |x: i32| side * (x - centre.0) >= HALF_MARGIN;
        // Ore on its own side of the centre line (a column on it holds none).
        let own_ore = |x: i32, _| side * (2 * x + 1 - width) > 0;
        let base = yard
            .and_then(|kind| place_base(world, owner, kind, refinery, home, own_half, &own_ore));
        match base {
            Some(at) => info!("player {player}'s {START_BUILDING} centred on tile {at:?}"),
            None if yard.is_some() => warn!("no site for player {player}'s {START_BUILDING}"),
            None => {}
        }
        if base.is_some()
            && refinery.is_some()
            && world.buildings().last().map(|b| b.kind) != refinery
        {
            warn!("no site for player {player}'s {START_REFINERY}");
        }
        world.set_credits(owner, START_CREDITS);
        // Units gather around the yard's centre, or the side point without one, where they
        // can drive to the base's last building (the refinery, or else the yard).
        let region = base.and_then(|_| {
            let last = world.buildings().last()?;
            home_region(world.map(), last.origin, last.size)
        });
        spawn_group(world, owner, base.unwrap_or(home), region);
    }
}

/// How far from the map's centre line, into its own half, a yard's centre must lie (where the
/// map has such sites), so two bases drawn to the same ore never share a spot or wall each
/// other's harvesters in.
const HALF_MARGIN: i32 = 6;

/// The path cost of one straight step on sand ([`path`]): a base moved one tile further from
/// its side point must bring ore at least this much closer.
const STEP_COST: u32 = 4 * path::STRAIGHT_COST;

/// How many yard sites that count [`place_base`] compares, once one of them gives every base
/// ore of its own.
const BASE_TRIES: usize = 24;

/// How many yard sites [`place_base`] tries at most, looking for one that gives every base ore
/// of its own and room to grow, before it settles for the best of the rest (or the nearest).
/// Past the first [`BASE_TRIES`] that count, it tries only sites that [`OwnOreGuess`] expects
/// to give every base ore of its own.
const MAX_BASE_TRIES: usize = 240;

/// [`room`] counts up to this many of each building the yard makes: a proper base, room for
/// the AI's build order (no kind more than twice) and as much again for the player.
const ROOM_COPIES: usize = 4;

/// Places `owner`'s yard (`kind`) and refinery (`refinery`, if the rules have one) near `home`
/// where its own ore is close by path.
///
/// Its own ore is the ore on tiles passing `own_ore` (all ore, if none does): ore on the
/// far side of the map, even when a short drive away, is the enemy's to take, and harvesters
/// sent there drive into its guns. Every valid yard site whose centre column passes `own_half`
/// (or every valid site, if none does) is scored by its drive to own ore ([`drive_to_ore`])
/// plus [`STEP_COST`] per tile it lies from the valid site nearest `home`. The best
/// [`BASE_TRIES`] are tried on a copy of the world, with the refinery beside the yard
/// ([`place_refinery`]); a trial counts if the refinery fits and every base still touches the
/// region richest in ore once both stand ([`reaches_ore`]), since buildings can wall in the
/// ground a site was scored from. Of those, one with room for one of each building the yard
/// makes ([`room`]) wins, then one where every base's nearest ore field is its own
/// ([`without_own_ore`]), then the one with the most room to build on (up to a proper base,
/// [`full_room`]; [`pave_cramped_bases`] makes room where no site has it), then
/// the lowest drive to own ore from the refinery (the yard's site may touch ground near ore
/// that the refinery cannot stand on) plus the same distance cost, then the better-scored
/// site. Until a trial has both that room and ore of its own for every base, trials go on past
/// the first [`BASE_TRIES`] that count, up to [`MAX_BASE_TRIES`] sites. With no trial that counts, or
/// no ore in reach, the site nearest `home`. Returns the yard's centre tile.
fn place_base(
    world: &mut World,
    owner: PlayerId,
    kind: BuildingKind,
    refinery: Option<BuildingKind>,
    home: (i32, i32),
    own_half: impl Fn(i32) -> bool,
    own_ore: &dyn Fn(i32, i32) -> bool,
) -> Option<(i32, i32)> {
    let (w, h) = footprint(world, kind)?;
    let centre_of = |(x, y): (i32, i32)| (x + w / 2, y + h / 2);
    // Valid but for nearness to a base, which a first building cannot have.
    let mut valid: Vec<(i32, i32)> = sites_by_distance(world, (w, h), home)
        .filter(|&site| {
            matches!(
                world.can_place(owner, kind, site),
                Ok(()) | Err(PlaceError::TooFar)
            )
        })
        .collect();
    if valid.iter().any(|&site| own_half(centre_of(site).0)) {
        valid.retain(|&site| own_half(centre_of(site).0));
    }
    let nearest = *valid.first()?;
    let to_ore = to_ore(world.map(), own_ore);
    let mut scored: Vec<(u32, usize)> = valid
        .iter()
        .enumerate()
        .filter_map(|(rank, &site)| {
            let drive = drive_to_ore(world.map(), site, (w, h), &to_ore)?;
            let away = distance_sq(centre_of(site), centre_of(nearest));
            Some((drive + STEP_COST * away.isqrt().unsigned_abs(), rank))
        })
        .collect();
    scored.sort_unstable();
    // Whether the yard and, if the rules have one, the refinery both went up.
    let build = |world: &mut World, site| {
        world.spawn_building(owner, kind, site).is_ok()
            && refinery.is_none_or(|refinery| {
                place_refinery(world, owner, refinery, site, own_ore).is_some()
            })
    };
    // Room for one of each building: enough to grow (a proper base is more, see `room`).
    let some = full_room(world, kind) / ROOM_COPIES;
    // The best trial base so far, by (room for one of each, own ore, most room up to a proper
    // base, lowest score, earliest try).
    type Rank = (bool, bool, std::cmp::Reverse<usize>, u32, usize);
    let mut best: Option<(Rank, World, (i32, i32))> = None;
    let (mut counted, mut tries) = (0, 0);
    // Drives from every ore field, for a quick guess whether a site leaves every base ore of
    // its own, made only once the first trials are done.
    let mut guess: Option<OwnOreGuess> = None;
    for (attempt, &(_, rank)) in scored.iter().enumerate() {
        let good_found = (best.as_ref())
            .is_some_and(|((_, short, std::cmp::Reverse(room), ..), ..)| !short && *room >= some);
        if (counted >= BASE_TRIES && good_found) || tries >= MAX_BASE_TRIES {
            break;
        }
        let site = valid[rank];
        if counted >= BASE_TRIES
            && !guess
                .get_or_insert_with(|| OwnOreGuess::new(world, owner))
                .own(world.map(), site, (w, h))
        {
            continue;
        }
        tries += 1;
        let mut trial = world.clone();
        if !build(&mut trial, site) || !reaches_ore(&trial, owner) {
            continue;
        }
        let short = !without_own_ore(&trial).is_empty();
        // Past the first trials that count, only one with ore of its own and room can win.
        if counted >= BASE_TRIES && short {
            continue;
        }
        let room = room(&trial, owner, kind, centre_of(site));
        if counted >= BASE_TRIES && room < some {
            continue;
        }
        counted += 1;
        // The drive from the base's last building: the refinery, where harvesters unload.
        let last = trial.buildings().last().expect("just built");
        let Some(drive) = drive_to_ore(
            trial.map(),
            last.origin,
            last.size,
            &self::to_ore(trial.map(), own_ore),
        ) else {
            continue;
        };
        let away = distance_sq(centre_of(site), centre_of(nearest));
        let key = (
            room < some,
            short,
            std::cmp::Reverse(room),
            drive + STEP_COST * away.isqrt().unsigned_abs(),
            attempt,
        );
        if best.as_ref().is_none_or(|(best, ..)| key < *best) {
            best = Some((key, trial, site));
        }
    }
    if let Some((_, trial, site)) = best {
        *world = trial;
        return Some(centre_of(site));
    }
    // Without a refinery the yard alone still stands.
    build(world, nearest);
    world
        .buildings()
        .iter()
        .any(|b| b.owner == owner)
        .then(|| centre_of(nearest))
}

/// How many buildings `owner`, with its yard (`yard`) centred on `home`, can put up where the AI
/// would ([`Ai::find_site`]) with a free tile all round each, on a copy of `world`: one of each
/// building the yard makes (walls aside, which go up side by side) in turn, round after round,
/// until one does not fit or [`ROOM_COPIES`] rounds are done. Some generated starts sit on a
/// rock patch with room for the yard and refinery but little else, where a base never grows.
fn room(world: &World, owner: PlayerId, yard: BuildingKind, home: (i32, i32)) -> usize {
    let mut trial = world.clone();
    let ai = Ai::new(owner, AiConfig::default());
    let kinds = room_kinds(&trial, yard);
    let rounds = core::iter::repeat_n(&kinds, ROOM_COPIES).flatten();
    rounds
        .take_while(|&&kind| {
            ai.find_site(&trial, kind, home).is_some_and(|site| {
                let size = footprint(&trial, kind).expect("a building type");
                let lane =
                    ring(trial.map(), site, size).all(|(x, y)| !trial.map().is_blocked(x, y));
                lane && trial.spawn_building(owner, kind, site).is_ok()
            })
        })
        .count()
}

/// The buildings [`room`] fits: those the yard (`yard`) makes, walls aside.
fn room_kinds(world: &World, yard: BuildingKind) -> Vec<BuildingKind> {
    let rules = world.rules();
    (rules.made_at(yard).into_iter())
        .filter_map(|item| match item {
            Item::Building(kind) => Some(kind),
            Item::Unit(_) => None,
        })
        .filter(|&kind| rules.building(kind).is_some_and(|t| !t.wall))
        .collect()
}

/// [`room`] for a base with room enough: [`ROOM_COPIES`] of each building.
fn full_room(world: &World, yard: BuildingKind) -> usize {
    ROOM_COPIES * room_kinds(world, yard).len()
}

/// Whether every player's last building, `owner`'s included, touches the walkable region that
/// holds the most ore (on a tie, the lowest-numbered one), so a new base neither walls itself
/// in nor an earlier one, not even with a little ore beside it.
fn reaches_ore(world: &World, owner: PlayerId) -> bool {
    let map = world.map();
    let pathfinder = Pathfinder::new(map);
    let mut ore = std::collections::BTreeMap::<u32, u32>::new();
    for y in 0..map.height() {
        for x in 0..map.width() {
            let amount = map.get(x, y).map_or(0, |t| u32::from(t.ore));
            if let (true, Some(region)) = (amount > 0, pathfinder.region(x, y)) {
                *ore.entry(region).or_default() += amount;
            }
        }
    }
    let Some(richest) = ore
        .iter()
        .max_by_key(|&(&region, &amount)| (amount, std::cmp::Reverse(region)))
        .map(|(&region, _)| region)
    else {
        return false;
    };
    let mut owners: Vec<PlayerId> = world.buildings().iter().map(|b| b.owner).collect();
    owners.sort_unstable();
    owners.dedup();
    owners.contains(&owner)
        && owners.into_iter().all(|player| {
            world
                .buildings()
                .iter()
                .rfind(|b| b.owner == player)
                .is_some_and(|b| {
                    ring(map, b.origin, b.size)
                        .any(|(x, y)| pathfinder.region(x, y) == Some(richest))
                })
        })
}

/// Places `owner`'s refinery where the rules allow, preferring the site with the shortest drive
/// to its own ore (on a tile passing `own_ore`, see [`to_ore`]; [`drive_to_ore`]), then the one nearest the yard at `yard_site`.
fn place_refinery(
    world: &mut World,
    owner: PlayerId,
    kind: BuildingKind,
    yard_site: (i32, i32),
    own_ore: &dyn Fn(i32, i32) -> bool,
) -> Option<BuildingId> {
    let size = footprint(world, kind)?;
    let candidates: Vec<(i32, i32)> = sites_by_distance(world, size, yard_site)
        .filter(|&site| world.can_place(owner, kind, site).is_ok())
        .collect();
    let to_ore = to_ore(world.map(), own_ore);
    let site = best_site(world.map(), size, &candidates, &to_ore, |_| 0)
        .or_else(|| candidates.first().copied())?;
    world.spawn_building(owner, kind, site).ok()
}

/// For every tile, the cost of the cheapest drive from it to ore on a tile passing `own`, or
/// to any ore if no ore tile does ([`ore::drive_costs`]).
fn to_ore(map: &Map, own: &dyn Fn(i32, i32) -> bool) -> Vec<u32> {
    let ore = |x, y| map.get(x, y).is_some_and(|t| t.ore > 0);
    let any_own = (0..map.height()).any(|y| (0..map.width()).any(|x| own(x, y) && ore(x, y)));
    ore::drive_costs(map, |x, y| ore(x, y) && (own(x, y) || !any_own))
}

/// The ore fields of `map`: its 8-connected groups of ore tiles, each as row-major tile
/// indices, in the order of their first tiles.
fn ore_fields(map: &Map) -> Vec<Vec<usize>> {
    let ore = |x, y| map.get(x, y).is_some_and(|t| t.ore > 0);
    let mut seen = vec![false; map.terrain_layer().len()];
    let mut fields = Vec::new();
    for y in 0..map.height() {
        for x in 0..map.width() {
            if !ore(x, y) || seen[tile_index(map, x, y)] {
                continue;
            }
            seen[tile_index(map, x, y)] = true;
            let mut field = vec![(x, y)];
            let mut next = 0;
            while let Some(&(fx, fy)) = field.get(next) {
                next += 1;
                for (dx, dy) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))) {
                    let (nx, ny) = (fx + dx, fy + dy);
                    if ore(nx, ny) && !seen[tile_index(map, nx, ny)] {
                        seen[tile_index(map, nx, ny)] = true;
                        field.push((nx, ny));
                    }
                }
            }
            fields.push(field.iter().map(|&(x, y)| tile_index(map, x, y)).collect());
        }
    }
    fields
}

/// For every player with a building, by player: the drive from its last building (the
/// refinery, where harvesters unload) to each ore field of [`ore_fields`] (`u32::MAX` if none
/// reaches it).
fn field_drives(world: &World) -> Vec<(PlayerId, Vec<u32>)> {
    let map = world.map();
    let fields = ore_fields(map);
    let mut owners: Vec<PlayerId> = world.buildings().iter().map(|b| b.owner).collect();
    owners.sort_unstable();
    owners.dedup();
    owners
        .into_iter()
        .map(|player| {
            let last = (world.buildings().iter())
                .rfind(|b| b.owner == player)
                .expect("an owner has a building");
            let ring: Vec<(i32, i32)> = ring(map, last.origin, last.size).collect();
            let costs = ore::drive_costs(map, |x, y| ring.contains(&(x, y)));
            let drives = (fields.iter())
                .map(|field| field.iter().map(|&i| costs[i]).min().unwrap_or(u32::MAX))
                .collect();
            (player, drives)
        })
        .collect()
}

/// A quick guess at whether a base placed at a site leaves every player with ore of its own
/// ([`without_own_ore`]), without building it: from every ore field's drive to every tile,
/// and with the site's yard footprint standing in for its refinery.
struct OwnOreGuess {
    /// Per ore field ([`ore_fields`]), the drive from it to every tile, row-major.
    from_field: Vec<Vec<u32>>,
    /// The other players' drives to every field, as [`field_drives`] gives them.
    others: Vec<(PlayerId, Vec<u32>)>,
    /// The player placing a base.
    owner: PlayerId,
}

impl OwnOreGuess {
    fn new(world: &World, owner: PlayerId) -> OwnOreGuess {
        let map = world.map();
        let mut field_of = vec![None; map.terrain_layer().len()];
        let fields = ore_fields(map);
        for (f, field) in fields.iter().enumerate() {
            for &i in field {
                field_of[i] = Some(f);
            }
        }
        let from_field = (0..fields.len())
            .map(|f| ore::drive_costs(map, |x, y| field_of[tile_index(map, x, y)] == Some(f)))
            .collect();
        let others = (field_drives(world).into_iter())
            .filter(|(player, _)| *player != owner)
            .collect();
        OwnOreGuess {
            from_field,
            others,
            owner,
        }
    }

    /// Whether a `size` base at `site` likely leaves every player ore of its own.
    fn own(&self, map: &Map, site: (i32, i32), size: (i32, i32)) -> bool {
        let ring: Vec<(i32, i32)> = ring(map, site, size).collect();
        let drives = (self.from_field.iter())
            .map(|costs| {
                (ring.iter())
                    .map(|&(x, y)| costs[tile_index(map, x, y)])
                    .min()
                    .unwrap_or(u32::MAX)
            })
            .collect();
        let mut all = self.others.clone();
        all.push((self.owner, drives));
        short_of_ore(&all).is_empty()
    }
}

/// The players with a building whose nearest ore field by path from their last building (see
/// [`field_drives`]) is not nearer that building than every other player's, or who reach no
/// ore: players without ore of their own, short of driving past an enemy base.
fn without_own_ore(world: &World) -> Vec<PlayerId> {
    short_of_ore(&field_drives(world))
}

/// Of players with their drives to every ore field (see [`field_drives`]), those whose nearest
/// field is not nearer them than every other player, or who reach no ore.
fn short_of_ore(drives: &[(PlayerId, Vec<u32>)]) -> Vec<PlayerId> {
    (drives.iter())
        .filter(|(player, own)| {
            let nearest = (0..own.len()).min_by_key(|&f| own[f]);
            !nearest.is_some_and(|f| {
                own[f] != u32::MAX
                    && (drives.iter())
                        .filter(|(other, _)| other != player)
                        .all(|(_, theirs)| own[f] < theirs[f])
            })
        })
        .map(|&(player, _)| player)
        .collect()
}

/// The cheapest drive to ore from a passable tile touching a `size` footprint at `site` (edge
/// or corner), from the costs `to_ore`; `None` if no such tile reaches ore.
fn drive_to_ore(map: &Map, (x, y): (i32, i32), (w, h): (i32, i32), to_ore: &[u32]) -> Option<u32> {
    ring(map, (x, y), (w, h))
        .map(|(rx, ry)| to_ore[tile_index(map, rx, ry)])
        .filter(|&cost| cost != u32::MAX)
        .min()
}

/// The on-map tiles touching a `(w, h)` footprint at `(x, y)` at an edge or corner, row by row.
fn ring(map: &Map, (x, y): (i32, i32), (w, h): (i32, i32)) -> impl Iterator<Item = (i32, i32)> {
    ((y - 1)..=(y + h))
        .flat_map(move |ry| ((x - 1)..=(x + w)).map(move |rx| (rx, ry)))
        .filter(move |&(rx, ry)| {
            map.in_bounds(rx, ry) && (!(x..x + w).contains(&rx) || !(y..y + h).contains(&ry))
        })
}

/// Of `candidates` (sites for a `size` footprint, best first on ties), the one with the lowest
/// drive to ore ([`drive_to_ore`]) plus `penalty(site)`. `None` if no ore is in reach of any.
fn best_site(
    map: &Map,
    size: (i32, i32),
    candidates: &[(i32, i32)],
    to_ore: &[u32],
    penalty: impl Fn((i32, i32)) -> u32,
) -> Option<(i32, i32)> {
    candidates
        .iter()
        .enumerate()
        .filter_map(|(rank, &site)| {
            let drive = drive_to_ore(map, site, size, to_ore)?;
            Some((drive.saturating_add(penalty(site)), rank))
        })
        .min()
        .map(|(_, rank)| candidates[rank])
}

/// The walkable region a building at `site` is reached from: that of the passable tile
/// touching it with the shortest drive to ore, or of the first passable one if none reaches
/// ore. `None` if nothing passable touches it.
fn home_region(map: &Map, site: (i32, i32), size: (i32, i32)) -> Option<u32> {
    let pathfinder = Pathfinder::new(map);
    let to_ore = to_ore(map, &|_, _| true);
    let passable: Vec<(i32, i32)> = ring(map, site, size)
        .filter(|&(x, y)| map.is_passable(x, y))
        .collect();
    let best = passable
        .iter()
        .min_by_key(|&&(x, y)| to_ore[tile_index(map, x, y)])?;
    pathfinder.region(best.0, best.1)
}

/// Row-major index of in-bounds tile `(x, y)`.
fn tile_index(map: &Map, x: i32, y: i32) -> usize {
    usize::try_from(y * map.width() + x).expect("on the map")
}

/// The footprint of `kind`.
fn footprint(world: &World, kind: BuildingKind) -> Option<(i32, i32)> {
    world.rules().building(kind).map(|t| (t.width, t.height))
}

/// Every origin where a `(w, h)` footprint fits on the map, its centre nearest `point`
/// first (ties in row order).
fn sites_by_distance(
    world: &World,
    (w, h): (i32, i32),
    point: (i32, i32),
) -> impl Iterator<Item = (i32, i32)> + use<> {
    let map = world.map();
    let mut sites: Vec<(i32, i32)> = (0..=map.height() - h)
        .flat_map(|y| (0..=map.width() - w).map(move |x| (x, y)))
        .collect();
    sites.sort_by_key(|&(x, y)| (distance_sq((x + w / 2, y + h / 2), point), y, x));
    sites.into_iter()
}

/// Spawns `owner`'s [`GROUP`] one unit per tile on the passable tiles nearest `gather`
/// (ties in row order), leaving a free ring around buildings; only in `region` (a walkable
/// region of [`Pathfinder::region`]) if given and it has room.
fn spawn_group(world: &mut World, owner: PlayerId, gather: (i32, i32), region: Option<u32>) {
    let map = world.map();
    let pathfinder = Pathfinder::new(map);
    let in_region = |x: i32, y: i32| region.is_none_or(|r| pathfinder.region(x, y) == Some(r));
    let open = |x: i32, y: i32| {
        map.is_passable(x, y)
            && in_region(x, y)
            && (-1..=1).all(|dy| (-1..=1).all(|dx| !map.is_blocked(x + dx, y + dy)))
    };
    let mut tiles: Vec<(i32, i32)> = (0..map.height())
        .flat_map(|y| (0..map.width()).map(move |x| (x, y)))
        .filter(|&(x, y)| open(x, y))
        .collect();
    if tiles.is_empty() {
        // A cramped map: any passable tile will do.
        tiles = (0..map.height())
            .flat_map(|y| (0..map.width()).map(move |x| (x, y)))
            .filter(|&(x, y)| map.is_passable(x, y))
            .collect();
    }
    tiles.sort_by_key(|&tile| (distance_sq(tile, gather), tile.1, tile.0));
    if tiles.is_empty() {
        warn!("no walkable tile for player {}'s units", owner.0);
        return;
    }
    let kinds: Vec<UnitKind> = GROUP
        .iter()
        .filter_map(|name| world.rules().unit_kind(name))
        .collect();
    for (i, kind) in kinds.into_iter().enumerate() {
        // More units than tiles: they share the last ones (the sim spreads them out).
        let (x, y) = tiles[i.min(tiles.len() - 1)];
        world.spawn_unit(owner, kind, FxVec::tile_center(x, y));
    }
}

fn distance_sq(a: (i32, i32), b: (i32, i32)) -> i32 {
    (a.0 - b.0).pow(2) + (a.1 - b.1).pow(2)
}

/// Orders that queue the types named in `names` for `player`, each at the player's
/// producer with the lowest id that makes it.
///
/// # Errors
/// The first name that is no unit or building type, or that no producer of `player` makes.
pub fn produce_orders(
    world: &World,
    player: PlayerId,
    names: &[String],
) -> Result<Vec<Command>, String> {
    let rules = world.rules();
    names
        .iter()
        .map(|name| {
            let item = rules
                .unit_kind(name)
                .map(Item::Unit)
                .or_else(|| rules.building_kind(name).map(Item::Building))
                .ok_or_else(|| format!("no unit or building type '{name}'"))?;
            let made_at = rules
                .recipe(item)
                .ok_or_else(|| format!("'{name}' is not produced"))?
                .made_at;
            let producer = world
                .buildings()
                .iter()
                .find(|b| b.owner == player && b.kind == made_at)
                .ok_or_else(|| format!("player {} has nothing that makes '{name}'", player.0))?;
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

/// R: [`new_map`].
pub fn new_map_on_key(
    keys: Res<ButtonInput<KeyCode>>,
    mut sim: ResMut<Sim>,
    mut pending: ResMut<PendingCommands>,
    mut ais: Option<ResMut<crate::ai::AiPlayers>>,
) {
    if keys.just_pressed(NEW_MAP_KEY) {
        new_map(&mut sim, &mut pending, ais.as_deref_mut());
    }
}

/// A fresh world on a new random map with the same rules and the starting setup, and fresh
/// computer players. Orders not yet executed belong to the old world and are dropped.
pub fn new_map(
    sim: &mut Sim,
    pending: &mut PendingCommands,
    ais: Option<&mut crate::ai::AiPlayers>,
) {
    let seed = next_seed(sim.seed());
    let world = start(seed, sim.world().rules().clone());
    info!("new map from seed {seed:#018x}");
    sim.replace(world, seed);
    pending.0.clear();
    if let Some(ais) = ais {
        ais.restart();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn rules() -> Rules {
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
        let world = start(0, rules());
        let rules = world.rules();
        let names = |list: &[&str]| list.iter().map(|&n| n.to_owned()).collect::<Vec<_>>();
        let orders = produce_orders(&world, LOCAL_PLAYER, &names(&["power_plant"])).unwrap();
        let yard = world
            .buildings()
            .iter()
            .find(|b| b.owner == LOCAL_PLAYER && b.kind == BuildingKind(0))
            .unwrap();
        assert_eq!(
            orders,
            [Command::Queue {
                player: LOCAL_PLAYER,
                producer: yard.id,
                item: Item::Building(rules.building_kind("power_plant").unwrap()),
            }]
        );
        // No factory at the start; the yard itself is not produced; unknown names.
        for bad in ["tank", "construction_yard", "nope"] {
            let error = produce_orders(&world, LOCAL_PLAYER, &names(&[bad])).unwrap_err();
            assert!(error.contains(bad), "{error}");
        }
    }

    #[test]
    fn every_player_gets_a_yard_a_refinery_credits_and_a_group() {
        for seed in [0, 1, next_seed(0)] {
            let world = start(seed, rules());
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
        let mut seed = 0;
        for _ in 0..12 {
            let mut world = start(seed, unarmed.clone());
            for _ in 0..3 * 60 * game_core::TICKS_PER_SECOND {
                world.step(&[]);
            }
            for player in 0..PLAYERS {
                let credits = world.credits(PlayerId(player));
                assert!(
                    credits >= START_CREDITS + 1000,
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
                        let started = start(seed, rules.clone());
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
                        check_own_ore(&start(seed, rules.clone()), seed);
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
                        let data = start_map(seed, rules.clone()).unwrap();
                        let text = data.to_text().unwrap();
                        let loaded = game_data::map_file::map_from_str(&text).unwrap();
                        assert!(loaded == data, "seed {seed:#x}: the file changed the map");
                        let world = start_on_map(&loaded, seed, rules.clone()).unwrap();
                        let generated = start(seed, rules.clone());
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
            let world = start_on_map(&data, 0, rules()).unwrap_or_else(|e| panic!("{e}"));
            check_loaded_start(&world, &path.display().to_string());
        }
    }

    #[test]
    fn a_loaded_map_names_the_start_that_does_not_work() {
        let data = |starts| MapData::new(rock_map(40, 20), game_core::Relief::flat(40, 20), starts);
        let world = start_on_map(&data(vec![(10, 10), (30, 10)]), 0, rules()).unwrap();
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
        let error = start_on_map(&data(vec![(10, 10), (39, 10)]), 0, rules()).unwrap_err();
        assert!(error.contains("player 1's start (39, 10)"), "{error}");
        assert!(error.contains("off the map"), "{error}");
        let error = start_on_map(&data(vec![(10, 10), (11, 10)]), 0, rules()).unwrap_err();
        assert!(error.contains("player 1's start (11, 10)"), "{error}");
        let error = start_on_map(&data(vec![(10, 10)]), 0, rules()).unwrap_err();
        assert!(error.contains("1 start positions"), "{error}");
    }

    #[test]
    fn the_west_base_is_player_0s() {
        let mut world = World::new(rules(), rock_map(60, 30), 0);
        set_up_players(&mut world);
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
        set_up_players(&mut world);
        assert!(world.buildings().is_empty());
        assert_eq!(world.units().len(), 2 * GROUP.len());
        assert!(world.units().iter().all(|u| u.pos.tile() == (0, 0)));
    }

    #[test]
    fn the_roster_maps_unit_types_to_models() {
        let rules = rules();
        let recipes = ModelRecipes::load_shipped().unwrap();
        let roster = Roster::new(&rules, &recipes);
        let index = |name: &str| {
            let i = recipes
                .recipes()
                .iter()
                .position(|r| r.name == name)
                .unwrap();
            ModelKind(u16::try_from(i).unwrap())
        };
        let tank = rules.unit_kind("tank").unwrap();
        let harvester = rules.unit_kind("harvester").unwrap();
        assert_eq!(roster.model(tank), index("tank"));
        assert_eq!(roster.model(harvester), index("harvester"));
        assert_eq!(roster.model(UnitKind(999)), Roster::DEFAULT_MODEL);
        assert_eq!(Roster::team(PlayerId(0)), TeamColor::Blue);
        assert_eq!(Roster::team(PlayerId(1)), TeamColor::Red);
        assert_eq!(Roster::team(PlayerId(4)), TeamColor::Blue);
    }

    #[test]
    fn the_same_seed_gives_the_same_start() {
        let (a, b) = (start(7, rules()), start(7, rules()));
        assert_eq!(a.checksum(), b.checksum());
        assert_ne!(a.checksum(), start(8, rules()).checksum());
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

    #[test]
    fn r_starts_over_on_the_next_seed() {
        use game_core::{Command, UnitId};

        use crate::sim::SimPlugin;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(SimPlugin)
            .insert_resource(Sim::new(World::new(rules(), Map::new(4, 4), 0), 0))
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Update, new_map_on_key);
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .0
            .push(Command::move_to(
                LOCAL_PLAYER,
                vec![UnitId(0)],
                FxVec::tile_center(1, 1),
            ));
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(NEW_MAP_KEY);
        app.update();
        let sim = app.world().resource::<Sim>();
        assert_eq!(sim.generation(), 1);
        assert_eq!(sim.seed(), next_seed(0));
        assert_eq!(
            sim.world().checksum(),
            start(next_seed(0), rules()).checksum()
        );
        assert!(app.world().resource::<PendingCommands>().0.is_empty());
    }

    /// A new 64×64 editor map: starts (16, 16) and (47, 47) on rock pads of radius 10.
    fn pads() -> MapData {
        crate::editor::edit::new_map(64, 64)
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
        let world = start_on_map(&data, 1, rules()).expect("plays");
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
        let world = start_on_map(&data, 1, rules()).expect("plays");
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
            start_on_map(&data, 1, rules()).unwrap_err()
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
        let world = start_on_map(&data, 1, rules()).expect("plays");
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
}
