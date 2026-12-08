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
use game_core::mapgen::{self, MapGenParams};
use game_core::path::{self, Pathfinder};
use game_core::{
    BuildingId, BuildingKind, FxVec, Map, PlaceError, PlayerId, Rules, UnitKind, World, economy,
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

/// Gives every player a construction yard near its side of the map centre where ore is
/// close by path ([`place_yard`]), a refinery beside it toward that ore, starting credits and
/// its group of units on the open tiles nearest the yard (or the side point if there is no
/// site).
fn set_up_players(world: &mut World) {
    let (width, height) = (world.map().width(), world.map().height());
    let centre = (width / 2, height / 2);
    let yard = world.rules().building_kind(START_BUILDING);
    for player in 0..PLAYERS {
        let owner = PlayerId(player);
        let side = if player % 2 == 0 { -1 } else { 1 };
        let home = (centre.0 + side * BASE_OFFSET, centre.1);
        let base = yard.and_then(|kind| place_yard(world, owner, kind, home));
        match base {
            Some(at) => info!("player {player}'s {START_BUILDING} centred on tile {at:?}"),
            None if yard.is_some() => warn!("no site for player {player}'s {START_BUILDING}"),
            None => {}
        }
        // The refinery beside the yard, where ore is closest by path.
        if let (Some(at), Some(kind)) = (base, world.rules().building_kind(START_REFINERY))
            && place_refinery(world, owner, kind, at).is_none()
        {
            warn!("no site for player {player}'s {START_REFINERY}");
        }
        world.set_credits(owner, START_CREDITS);
        // Units gather around the yard's centre, or the side point without one.
        let gather = base.unwrap_or(home);
        spawn_group(world, owner, gather);
    }
}

/// How far a base may move from the site nearest its side point to be nearer ore: the most
/// tiles between the two sites' centres.
const BASE_RANGE: i32 = 30;

/// Yard sites compared for their way to ore lie on a grid of this many tiles (plus the
/// nearest site), so the candidates spread over the area instead of overlapping.
const BASE_GRID: i32 = 3;

/// The path cost of one straight step on sand ([`path`]): a base moved one tile further from
/// its side point must bring ore at least this much closer.
const STEP_COST: u32 = 4 * path::STRAIGHT_COST;

/// Places `owner`'s yard near `home` where ore is close by path. Candidates are the valid
/// site nearest `home` and the valid sites on a [`BASE_GRID`] within [`BASE_RANGE`] of it,
/// scored by [`closest_to_ore`] plus [`STEP_COST`] per tile they lie from the nearest site.
/// With no ore in reach, the site nearest `home`. Returns the yard's centre tile.
fn place_yard(
    world: &mut World,
    owner: PlayerId,
    kind: BuildingKind,
    home: (i32, i32),
) -> Option<(i32, i32)> {
    let (w, h) = footprint(world, kind)?;
    let centre_of = |(x, y): (i32, i32)| (x + w / 2, y + h / 2);
    // Valid but for nearness to a base, which a first building cannot have.
    let mut valid_sites = sites_by_distance(world, (w, h), home).filter(|&site| {
        matches!(
            world.can_place(owner, kind, site),
            Ok(()) | Err(PlaceError::TooFar)
        )
    });
    let nearest = valid_sites.next()?;
    let away = |site| distance_sq(centre_of(site), centre_of(nearest));
    let candidates: Vec<(i32, i32)> = std::iter::once(nearest)
        .chain(valid_sites.filter(|&(x, y)| {
            x % BASE_GRID == 0 && y % BASE_GRID == 0 && away((x, y)) <= BASE_RANGE.pow(2)
        }))
        .collect();
    let detour = |site| STEP_COST * away(site).isqrt().unsigned_abs();
    let site = closest_to_ore(world.map(), (w, h), &candidates, detour).unwrap_or(nearest);
    world.spawn_building(owner, kind, site).ok()?;
    Some(centre_of(site))
}

/// Places `owner`'s refinery where the rules allow, preferring the site closest to ore by
/// path ([`closest_to_ore`]), then the one nearest `yard`.
fn place_refinery(
    world: &mut World,
    owner: PlayerId,
    kind: BuildingKind,
    yard: (i32, i32),
) -> Option<BuildingId> {
    let size = footprint(world, kind)?;
    let candidates: Vec<(i32, i32)> = sites_by_distance(world, size, yard)
        .filter(|&site| world.can_place(owner, kind, site).is_ok())
        .collect();
    let site = closest_to_ore(world.map(), size, &candidates, |_| 0)
        .or_else(|| candidates.first().copied())?;
    world.spawn_building(owner, kind, site).ok()
}

/// Of `candidates` (sites for a `size` footprint, best first on ties), the one with the
/// lowest score: the cheapest path from beside it (the middle of each side) to the ore
/// nearest that point ([`economy::nearest_ore`], [`path::path_cost`]), plus `penalty(site)`.
/// `None` if no ore is reachable from any of them.
fn closest_to_ore(
    map: &Map,
    (w, h): (i32, i32),
    candidates: &[(i32, i32)],
    penalty: impl Fn((i32, i32)) -> u32,
) -> Option<(i32, i32)> {
    let mut pathfinder = Pathfinder::new(map);
    // Keys: (score, candidate rank).
    let mut best: Option<(u32, usize)> = None;
    for (rank, &(x, y)) in candidates.iter().enumerate() {
        let sides = [
            (x + w / 2, y - 1),
            (x + w / 2, y + h),
            (x - 1, y + h / 2),
            (x + w, y + h / 2),
        ];
        for start in sides
            .into_iter()
            .filter(|&(sx, sy)| map.is_passable(sx, sy))
        {
            let Some(ore) = economy::nearest_ore(map, start, &[]) else {
                continue;
            };
            let score = penalty((x, y)) + path::path_cost(map, &pathfinder.find(start, ore));
            if best.is_none_or(|b| (score, rank) < b) {
                best = Some((score, rank));
            }
        }
    }
    best.map(|(_, rank)| candidates[rank])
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
/// (ties in row order), leaving a free ring around buildings.
fn spawn_group(world: &mut World, owner: PlayerId, gather: (i32, i32)) {
    let map = world.map();
    let open = |x: i32, y: i32| {
        map.is_passable(x, y)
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

/// The seed after `seed` for R: a fixed sequence (SplitMix64), so a session's maps can be
/// found again from the seeds the overlay shows.
pub fn next_seed(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// R: a fresh world on a new random map with the same rules and the starting setup. Orders
/// not yet executed belong to the old world and are dropped.
pub fn new_map_on_key(
    keys: Res<ButtonInput<KeyCode>>,
    mut sim: ResMut<Sim>,
    mut pending: ResMut<PendingCommands>,
) {
    if !keys.just_pressed(NEW_MAP_KEY) {
        return;
    }
    let seed = next_seed(sim.seed());
    let world = start(seed, sim.world().rules().clone());
    info!("new map from seed {seed:#018x}");
    sim.replace(world, seed);
    pending.0.clear();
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
        // The first map (seed 0, what the game opens with) and the next two R gives: every
        // player's harvesters bring in ore within three minutes of game time.
        let mut seed = 0;
        for _ in 0..3 {
            let mut world = start(seed, rules());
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
            .push(Command::Move {
                player: LOCAL_PLAYER,
                units: vec![UnitId(0)],
                target: FxVec::tile_center(1, 1),
            });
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
