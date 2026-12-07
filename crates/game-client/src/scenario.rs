//! The starting setup until missions exist: a generated map and two small groups of units in
//! two placeholder team colours near the map centre. R starts over on a new random map.
//!
//! Setup is the world's initial state ([`World::spawn_unit`] before the first step); after
//! that everything goes through [`World::step`]. The simulation has no owners or unit types
//! yet, so which model and colour each unit is drawn with is recorded here, client-side, in
//! the [`Roster`]: a placeholder until the sim knows teams and unit types.

use std::collections::BTreeMap;

use bevy::math::IVec2;
use bevy::prelude::*;
use game_core::mapgen::{self, MapGenParams};
use game_core::{Fx, Map, UnitId, World};

use crate::models::{ModelKind, TeamColor};
use crate::sim::{PendingCommands, Sim, to_fx_vec};

/// Key that starts over on a new random map.
pub const NEW_MAP_KEY: KeyCode = KeyCode::KeyR;

/// How each unit is drawn: its model and team colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub kind: ModelKind,
    pub team: TeamColor,
}

/// The look of every unit, by id. Units missing here are drawn as [`Roster::DEFAULT_LOOK`].
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct Roster(pub BTreeMap<UnitId, Look>);

impl Roster {
    pub const DEFAULT_LOOK: Look = Look {
        kind: ModelKind::Tank,
        team: TeamColor::Blue,
    };

    pub fn look(&self, id: UnitId) -> Look {
        self.0.get(&id).copied().unwrap_or(Self::DEFAULT_LOOK)
    }
}

/// The two placeholder teams.
const TEAMS: [TeamColor; 2] = [TeamColor::Blue, TeamColor::Red];

/// Tiles per tick. Placeholder balance values until unit stats live in the data files.
fn speed(kind: ModelKind) -> Fx {
    match kind {
        // 2.5 tiles/s.
        ModelKind::Tank => Fx::from_ratio(1, 8),
        // 1.5 tiles/s.
        ModelKind::Harvester => Fx::from_ratio(3, 40),
    }
}

/// The area the starting units stand in, in tiles: each team gets one half.
const AREA: IVec2 = IVec2::new(10, 5);

/// One team's group, as (kind, x, y) in tiles inside its half of [`AREA`] (5 × 5).
const GROUP: [(ModelKind, f32, f32); 6] = [
    (ModelKind::Harvester, 1.5, 1.2),
    (ModelKind::Harvester, 3.5, 1.2),
    (ModelKind::Tank, 1.0, 3.0),
    (ModelKind::Tank, 2.5, 3.0),
    (ModelKind::Tank, 4.0, 3.0),
    (ModelKind::Tank, 2.5, 4.3),
];

/// Builds the starting world from `seed` (map and simulation alike) and the looks of its
/// units.
pub fn start(seed: u64) -> (World, Roster) {
    let map = mapgen::generate(&MapGenParams {
        seed,
        ..MapGenParams::default()
    });
    let mut world = World::new(map, seed);
    let roster = spawn_units(&mut world);
    (world, roster)
}

/// Spawns the two starting groups on flat walkable ground as close to the map centre as there
/// is room; squeezed into a smaller flat area if there is no room for the full one.
fn spawn_units(world: &mut World) -> Roster {
    let mut roster = Roster::default();
    let fallback = [AREA, IVec2::new(6, 3), IVec2::new(2, 1), IVec2::ONE];
    let Some((corner, size)) = fallback
        .into_iter()
        .find_map(|size| Some((find_flat_area(world.map(), size)?, size)))
    else {
        warn!("no walkable tile for the starting units");
        return roster;
    };
    // Layout positions are in [`AREA`] units; a smaller area squeezes them in.
    let scale = size.as_vec2() / AREA.as_vec2();
    for (half, team) in TEAMS.into_iter().enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "two teams")]
        let offset = Vec2::new(half as f32 * 5.0, 0.0);
        for (kind, x, y) in GROUP {
            let at = corner.as_vec2() + (offset + Vec2::new(x, y)) * scale;
            // Kept off the area's far edges, so a squeezed layout stays on its tiles.
            let at = at.clamp(
                corner.as_vec2() + 0.05,
                (corner + size).as_vec2() - Vec2::splat(0.05),
            );
            let id = world.spawn_unit(to_fx_vec(at), speed(kind));
            roster.0.insert(id, Look { kind, team });
        }
    }
    roster
}

/// The north-west tile of a `size` area of flat, passable tiles at one height, as close to
/// the map centre as possible; `None` if the map has none.
fn find_flat_area(map: &Map, size: IVec2) -> Option<IVec2> {
    let centre = IVec2::new(map.width(), map.height()) / 2 - size / 2;
    let mut best: Option<(i32, IVec2)> = None;
    for y in 0..=map.height() - size.y {
        for x in 0..=map.width() - size.x {
            let at = IVec2::new(x, y);
            let distance = (at - centre).length_squared();
            if best.is_some_and(|(d, _)| d <= distance) {
                continue;
            }
            if is_flat(map, at, size) {
                best = Some((distance, at));
            }
        }
    }
    best.map(|(_, at)| at)
}

fn is_flat(map: &Map, corner: IVec2, size: IVec2) -> bool {
    let Some(height) = map.corner_height(corner.x, corner.y) else {
        return false;
    };
    (0..size.y).all(|dy| {
        (0..size.x).all(|dx| {
            let (x, y) = (corner.x + dx, corner.y + dy);
            map.is_passable(x, y) && map.tile_corners(x, y) == Some([height; 4])
        })
    })
}

/// The seed after `seed` for R: a fixed sequence (SplitMix64), so a session's maps can be
/// found again from the seeds the overlay shows.
pub fn next_seed(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// R: a fresh world on a new random map with the starting units. Orders not yet executed
/// belong to the old world and are dropped.
pub fn new_map_on_key(
    keys: Res<ButtonInput<KeyCode>>,
    mut sim: ResMut<Sim>,
    mut roster: ResMut<Roster>,
    mut pending: ResMut<PendingCommands>,
) {
    if !keys.just_pressed(NEW_MAP_KEY) {
        return;
    }
    let seed = next_seed(sim.seed());
    let (world, new_roster) = start(seed);
    info!("new map from seed {seed:#018x}");
    sim.replace(world, seed);
    *roster = new_roster;
    pending.0.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_flat_area_nearest_the_centre() {
        let mut map = Map::new(20, 20);
        // A flat open map: the area sits right in the middle.
        assert_eq!(
            find_flat_area(&map, IVec2::new(4, 2)),
            Some(IVec2::new(8, 9))
        );
        // A bump in the middle pushes it aside.
        map.set_corner_height(10, 10, 1);
        let found = find_flat_area(&map, IVec2::new(4, 2)).unwrap();
        assert!(is_flat(&map, found, IVec2::new(4, 2)));
        assert!(!(found.x <= 10 && 10 <= found.x + 4 && found.y <= 10 && 10 <= found.y + 2));
        assert!((found - IVec2::new(8, 9)).length_squared() <= 4);
    }

    #[test]
    fn a_raised_plateau_counts_as_flat() {
        let mut map = Map::new(6, 6);
        for cy in 0..=6 {
            for cx in 0..=6 {
                map.set_corner_height(cx, cy, 4);
            }
        }
        assert!(is_flat(&map, IVec2::ZERO, IVec2::new(6, 6)));
        assert_eq!(find_flat_area(&map, IVec2::new(7, 1)), None);
    }

    #[test]
    fn two_groups_of_two_teams_on_walkable_ground() {
        for seed in [0, 1, next_seed(0)] {
            let (world, roster) = start(seed);
            assert_eq!(world.units().len(), 2 * GROUP.len(), "seed {seed}");
            assert_eq!(roster.0.len(), world.units().len());
            for team in TEAMS {
                let count = roster.0.values().filter(|l| l.team == team).count();
                assert_eq!(count, GROUP.len());
            }
            for unit in world.units() {
                let (x, y) = unit.pos.tile();
                assert!(world.map().is_passable(x, y), "seed {seed}: {unit:?}");
            }
        }
    }

    #[test]
    fn squeezed_into_a_single_tile_when_nothing_bigger_is_flat() {
        let mut world = World::new(Map::new(1, 1), 0);
        let roster = spawn_units(&mut world);
        assert_eq!(roster.0.len(), 2 * GROUP.len());
        assert!(world.units().iter().all(|u| u.pos.tile() == (0, 0)));
    }

    #[test]
    fn the_same_seed_gives_the_same_start() {
        let (a, ra) = start(7);
        let (b, rb) = start(7);
        assert_eq!(a.checksum(), b.checksum());
        assert_eq!(ra, rb);
        assert_ne!(a.checksum(), start(8).0.checksum());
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
        use game_core::{Command, FxVec};

        use crate::sim::SimPlugin;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(SimPlugin)
            .insert_resource(Sim::new(World::new(Map::new(4, 4), 0), 0))
            .init_resource::<Roster>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Update, new_map_on_key);
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .0
            .push(Command::Move {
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
        assert_eq!(sim.world().checksum(), start(next_seed(0)).0.checksum());
        assert_eq!(app.world().resource::<Roster>().0.len(), 2 * GROUP.len());
        assert!(app.world().resource::<PendingCommands>().0.is_empty());
    }

    #[test]
    fn a_missing_look_is_the_default() {
        assert_eq!(Roster::default().look(UnitId(3)), Roster::DEFAULT_LOOK);
    }
}
