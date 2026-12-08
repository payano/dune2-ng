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
    UnitKind, World,
};

use crate::models::{ModelKind, TeamColor};
use crate::sim::{PendingCommands, Sim};

/// Key that starts over on a new random map.
pub const NEW_MAP_KEY: KeyCode = KeyCode::KeyR;

/// The player at this computer: the only one whose units can be selected and ordered.
pub const LOCAL_PLAYER: PlayerId = PlayerId(0);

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
    /// The model for unit kinds the client has none for.
    pub const DEFAULT_MODEL: ModelKind = ModelKind::Tank;

    /// Models for the unit types in `rules`, matched by name.
    pub fn new(rules: &Rules) -> Roster {
        let models = rules
            .units
            .iter()
            .map(|unit| {
                ModelKind::ALL
                    .into_iter()
                    .find(|kind| kind.name() == unit.name)
                    .unwrap_or_else(|| {
                        warn!(
                            "no model for unit type `{}`, drawn as {:?}",
                            unit.name,
                            Self::DEFAULT_MODEL
                        );
                        Self::DEFAULT_MODEL
                    })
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

/// Builds the starting world from `seed` (map and simulation alike) with `rules`.
pub fn start(seed: u64, rules: Rules) -> World {
    let map = mapgen::generate(&MapGenParams {
        seed,
        ..MapGenParams::default()
    });
    let mut world = World::new(rules, map, seed);
    set_up_players(&mut world);
    world
}

/// Gives every player a base on its own side of the map centre ([`place_base`]): a
/// construction yard near its side point but where ore is a short drive away, and a refinery
/// beside it toward that ore. Then starting credits and its group of units on the open tiles
/// nearest the yard from which they can drive to the refinery (or around the side point if
/// there is no base).
fn set_up_players(world: &mut World) {
    let (width, height) = (world.map().width(), world.map().height());
    let centre = (width / 2, height / 2);
    let yard = world.rules().building_kind(START_BUILDING);
    let refinery = world.rules().building_kind(START_REFINERY);
    for player in 0..PLAYERS {
        let owner = PlayerId(player);
        let side = if player % 2 == 0 { -1 } else { 1 };
        let home = (centre.0 + side * BASE_OFFSET, centre.1);
        // At least HALF_MARGIN tiles into its own half of the map.
        let own_half = |x: i32| side * (x - centre.0) >= HALF_MARGIN;
        let base = yard.and_then(|kind| place_base(world, owner, kind, refinery, home, own_half));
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

/// How many of the best-scored yard sites [`place_base`] tries before it settles for the
/// nearest.
const BASE_TRIES: usize = 24;

/// [`room`] counts up to this many of each building the yard makes: two covers the AI's build
/// order, which builds no kind more than twice.
const ROOM_COPIES: usize = 2;

/// Places `owner`'s yard (`kind`) and refinery (`refinery`, if the rules have one) near `home`
/// where ore is close by path.
///
/// Every valid yard site whose centre column passes `own_half` (or every valid site, if none
/// does) is scored by its drive to ore ([`drive_to_ore`]) plus [`STEP_COST`] per tile it lies
/// from the valid site nearest `home`. The best [`BASE_TRIES`] are tried on a copy of the
/// world, with the refinery beside the yard ([`place_refinery`]); a trial counts if the
/// refinery fits and every base still touches the region richest in ore once both stand
/// ([`reaches_ore`]), since buildings can wall in the ground a site was scored from. Of those,
/// the one with the most room to build on ([`room`]) wins, then the lowest drive to
/// ore from the refinery (the yard's site may touch ground near ore that the refinery cannot
/// stand on) plus the same distance cost, then the better-scored site. With no trial that
/// counts, or no ore in reach, the site nearest `home`. Returns the yard's centre tile.
fn place_base(
    world: &mut World,
    owner: PlayerId,
    kind: BuildingKind,
    refinery: Option<BuildingKind>,
    home: (i32, i32),
    own_half: impl Fn(i32) -> bool,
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
    let to_ore = to_ore(world.map());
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
            && refinery
                .is_none_or(|refinery| place_refinery(world, owner, refinery, site).is_some())
    };
    // The best trial base so far, by (most room, then lowest score, then earliest try).
    type Rank = (std::cmp::Reverse<usize>, u32, usize);
    let mut best: Option<(Rank, World, (i32, i32))> = None;
    for (attempt, &(_, rank)) in scored.iter().take(BASE_TRIES).enumerate() {
        let mut trial = world.clone();
        let site = valid[rank];
        if !build(&mut trial, site) || !reaches_ore(&trial, owner) {
            continue;
        }
        // The drive from the base's last building: the refinery, where harvesters unload.
        let last = trial.buildings().last().expect("just built");
        let Some(drive) = drive_to_ore(
            trial.map(),
            last.origin,
            last.size,
            &self::to_ore(trial.map()),
        ) else {
            continue;
        };
        let away = distance_sq(centre_of(site), centre_of(nearest));
        let key = (
            std::cmp::Reverse(room(&trial, owner, kind, centre_of(site))),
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
/// would ([`Ai::find_site`]), on a copy of `world`: one of each building the yard makes in
/// turn, round after round, until one does not fit or [`ROOM_COPIES`] rounds are done. Some
/// generated starts sit on a rock patch with room for the yard and refinery but little else,
/// where a base never grows.
fn room(world: &World, owner: PlayerId, yard: BuildingKind, home: (i32, i32)) -> usize {
    let mut trial = world.clone();
    let ai = Ai::new(owner, AiConfig::default());
    let kinds: Vec<BuildingKind> = trial
        .rules()
        .made_at(yard)
        .into_iter()
        .filter_map(|item| match item {
            Item::Building(kind) => Some(kind),
            Item::Unit(_) => None,
        })
        .collect();
    let rounds = core::iter::repeat_n(&kinds, ROOM_COPIES).flatten();
    rounds
        .take_while(|&&kind| {
            ai.find_site(&trial, kind, home)
                .is_some_and(|site| trial.spawn_building(owner, kind, site).is_ok())
        })
        .count()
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
/// to ore ([`drive_to_ore`]), then the one nearest the yard at `yard_site`.
fn place_refinery(
    world: &mut World,
    owner: PlayerId,
    kind: BuildingKind,
    yard_site: (i32, i32),
) -> Option<BuildingId> {
    let size = footprint(world, kind)?;
    let candidates: Vec<(i32, i32)> = sites_by_distance(world, size, yard_site)
        .filter(|&site| world.can_place(owner, kind, site).is_ok())
        .collect();
    let to_ore = to_ore(world.map());
    let site = best_site(world.map(), size, &candidates, &to_ore, |_| 0)
        .or_else(|| candidates.first().copied())?;
    world.spawn_building(owner, kind, site).ok()
}

/// For every tile, the cost of the cheapest drive from it to ore ([`ore::drive_costs`]).
fn to_ore(map: &Map) -> Vec<u32> {
    ore::drive_costs(map, |x, y| map.get(x, y).is_some_and(|t| t.ore > 0))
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
    let to_ore = to_ore(map);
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
    use game_core::{Map, Terrain};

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
        // the yard and refinery, and its AI sat on its credits all game. (Seed 0's player 1
        // has room for three, the most within its reach; its AI fits its whole build order.)
        for seed in 0..24 {
            // The bases alone: the starting units stand around the yards and leave later.
            let started = start(seed, rules());
            let map = mapgen::generate(&MapGenParams {
                seed,
                ..MapGenParams::default()
            });
            let mut world = World::new(rules(), map, seed);
            for b in started.buildings() {
                world.spawn_building(b.owner, b.kind, b.origin).unwrap();
            }
            for player in 0..PLAYERS {
                let owner = PlayerId(player);
                let yard = world.buildings().iter().find(|b| b.owner == owner).unwrap();
                let home = (
                    yard.origin.0 + yard.size.0 / 2,
                    yard.origin.1 + yard.size.1 / 2,
                );
                // At least one of each building the yard makes.
                let kinds = (world.rules().made_at(yard.kind).iter())
                    .filter(|item| matches!(item, Item::Building(_)))
                    .count();
                let room = room(&world, owner, yard.kind, home);
                assert!(
                    room >= kinds,
                    "seed {seed}, player {player}: room for {room} at {:?}",
                    yard.origin
                );
            }
        }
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
        let roster = Roster::new(&rules);
        let tank = rules.unit_kind("tank").unwrap();
        let harvester = rules.unit_kind("harvester").unwrap();
        assert_eq!(roster.model(tank), ModelKind::Tank);
        assert_eq!(roster.model(harvester), ModelKind::Harvester);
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
}
