//! The starting setup until missions exist: a generated map and two players, each with a
//! construction yard and a small group of units, west and east of the map centre. R starts
//! over on a new random map.
//!
//! Setup is the world's initial state ([`World::spawn_building`], [`World::spawn_unit`] before
//! the first step); after that everything goes through [`World::step`]. Owners and unit types
//! live in the sim; the [`Roster`] holds only how they are drawn: a team colour per player and
//! a model per unit type.

use bevy::prelude::*;
use game_core::mapgen::{self, MapGenParams};
use game_core::{BuildingKind, FxVec, PlayerId, Rules, UnitKind, World};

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

/// Gives every player a construction yard on the rock site nearest its side of the map centre
/// and its group of units on the open tiles nearest the yard (or the side point if there is
/// no site).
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
        // Units gather around the yard's centre, or the side point without one.
        let gather = base.unwrap_or(home);
        spawn_group(world, owner, gather);
    }
}

/// Places `owner`'s yard on the valid site whose centre is nearest `home`; returns the yard's
/// centre tile.
fn place_yard(
    world: &mut World,
    owner: PlayerId,
    kind: BuildingKind,
    home: (i32, i32),
) -> Option<(i32, i32)> {
    let ty = world.rules().building(kind)?;
    let (w, h) = (ty.width, ty.height);
    let (width, height) = (world.map().width(), world.map().height());
    let mut sites: Vec<(i32, i32)> = (0..=height - h)
        .flat_map(|y| (0..=width - w).map(move |x| (x, y)))
        .collect();
    let centre_of = |(x, y): (i32, i32)| (x + w / 2, y + h / 2);
    sites.sort_by_key(|&site| (distance_sq(centre_of(site), home), site.1, site.0));
    sites
        .into_iter()
        .find(|&site| world.spawn_building(owner, kind, site).is_ok())
        .map(centre_of)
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
    fn every_player_gets_a_yard_and_a_group() {
        for seed in [0, 1, next_seed(0)] {
            let world = start(seed, rules());
            let yard = world.rules().building_kind(START_BUILDING).unwrap();
            assert_eq!(world.buildings().len(), usize::from(PLAYERS), "seed {seed}");
            for player in 0..PLAYERS {
                let owner = PlayerId(player);
                let yards = world
                    .buildings()
                    .iter()
                    .filter(|b| b.owner == owner && b.kind == yard)
                    .count();
                assert_eq!(yards, 1, "seed {seed}, player {player}");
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
    fn the_west_base_is_player_0s() {
        let mut world = World::new(rules(), rock_map(60, 30), 0);
        set_up_players(&mut world);
        let b = world.buildings();
        assert_eq!(b.len(), 2);
        assert_eq!((b[0].owner, b[1].owner), (PlayerId(0), PlayerId(1)));
        assert!(b[0].origin.0 < 30 && b[1].origin.0 >= 30, "{b:?}");
        // On an open map the yard is centred on its side point.
        assert_eq!(b[0].origin, (19, 14));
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
