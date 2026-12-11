//! Draws the simulation's buildings (M2-05): one model per [`World`] building the local player
//! knows of, in its owner's colour, standing on the ground under its footprint. Enemy
//! buildings show once seen and stay as last seen while out of sight (see `fog/mod.rs`).
//! Buildings never move, so models are only spawned (new or first seen) and despawned
//! (known to be gone, or a new world).
//!
//! # Construction (M2-11)
//! A building placed during play goes up before the player's eyes: scaffold first, then the
//! building rises out of its slab, over [`CONSTRUCT_TICKS`] of game time. This is only a
//! view: the sim's building is complete (powered, producing) from the tick it is placed.
//! Counting sim ticks, not seconds, makes it pause with the game and follow its speed.
//! Buildings already standing when a world is first shown (the start) are shown finished.
//!
//! # Turrets (M3-16)
//! An armed building's model has a turret part. It turns toward what the building aims at
//! ([`game_core::Building::aim`], seen from its muzzle) at [`TURRET_RATE`] (game time), and
//! holds its heading when it aims at nothing. Enemy turrets turn only while the local player
//! sees them; out of sight they stay as last seen.
//!
//! # Walls (M3-17)
//! A wall segment is a post; each one that has a wall of the same owner next to it east or
//! south also carries the stretch of wall to it ([`WallJoins`]), so a line reads as one
//! wall. Joins follow the walls the local player knows of: a gap shot in a line opens at
//! once. Walls are placed at once in the sim, so they are shown standing, never going up.

use bevy::prelude::*;
use game_core::{BuildingId, Target, World};

use crate::fog::{self, Fog};
use crate::models::Roster;
use crate::models::{
    BuildingModel, ModelLibrary, PartName, TurretYaw, set_construction, spawn_building,
    spawn_wall_join,
};
use crate::sim::{self, PiecesSeen, Sim};
use crate::terrain::{self};
use crate::view::units::{facing_yaw, turn_towards};

/// How long the construction animation runs, in sim ticks (2.5 s at 1x).
pub const CONSTRUCT_TICKS: u64 = 50;

/// How fast a building's turret turns, in radians per second of game time.
pub const TURRET_RATE: f32 = 4.0;

/// Heading of a new building's turret: facing south, toward the default camera.
const START_YAW: f32 = std::f32::consts::PI;

pub struct BuildingsPlugin;

impl Plugin for BuildingsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                sync_buildings,
                join_walls,
                animate_construction,
                aim_building_turrets,
            )
                .chain()
                .after(fog::FogSet),
        );
    }
}

/// On a building model's root: which sim building it shows.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildingView(pub BuildingId);

/// On a building model's root while it is shown going up: the sim tick it first appeared.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Construction {
    pub start: u64,
}

/// Screenshot mode only (`--construct`): show these buildings under construction, held at
/// `progress` (0 to 1).
#[derive(Resource, Debug, Clone)]
pub struct ShotConstruct {
    pub buildings: Vec<BuildingId>,
    pub progress: f32,
}

/// How far (0 to 1) a building that appeared at tick `start` is built at tick `now` plus
/// `overstep` (the fraction of the next tick already passed).
pub fn construction_progress(start: u64, now: u64, overstep: f32) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "a few dozen ticks")]
    let elapsed = now.saturating_sub(start) as f32 + overstep;
    #[expect(clippy::cast_precision_loss, reason = "a constant")]
    let total = CONSTRUCT_TICKS as f32;
    (elapsed / total).clamp(0.0, 1.0)
}

/// The map point (tile units) at the centre of a footprint.
pub fn footprint_centre(origin: (i32, i32), size: (i32, i32)) -> Vec2 {
    #[expect(clippy::cast_precision_loss, reason = "tile coordinates on a map")]
    let v = |o: i32, s: i32| o as f32 + s as f32 / 2.0;
    Vec2::new(v(origin.0, size.0), v(origin.1, size.1))
}

/// Where a footprint's model stands: on the ground at the footprint's centre. Footprints are
/// flat (a placement rule), so that is their whole ground.
pub fn footprint_placement(world: &World, origin: (i32, i32), size: (i32, i32)) -> Transform {
    let c = footprint_centre(origin, size);
    Transform::from_xyz(c.x, terrain::ground_height(world, c), c.y)
}

/// Keeps one model per building the local player knows of ([`fog::known_buildings`]: their
/// own, and enemy buildings as last seen): spawns the new, despawns the forgotten.
fn sync_buildings(
    mut commands: Commands,
    sim: Res<Sim>,
    library: Option<Res<ModelLibrary>>,
    screen: Option<Res<ShotConstruct>>,
    fog: Option<Res<Fog>>,
    views: Query<(Entity, &BuildingView)>,
    mut last: Local<(PiecesSeen, Option<BuildingId>)>,
) {
    let Some(library) = library else {
        return;
    };
    let world = sim.world();
    let (generation, newest) = &mut *last;
    // A new world, or buildings changed in the editor: all drawn again.
    let fresh = sim.pieces_replaced(generation);
    if fresh {
        *newest = None;
    }
    let known = fog::known_buildings(fog.as_deref(), world);
    let mut shown = Vec::new();
    for (entity, view) in &views {
        if fresh || known.binary_search_by_key(&view.0, |r| r.id).is_err() {
            commands.entity(entity).despawn();
        } else {
            shown.push(view.0);
        }
    }
    shown.sort_unstable();
    for building in &known {
        let id = building.id;
        if shown.binary_search(&id).is_ok() {
            continue;
        }
        let at = footprint_placement(world, building.origin, building.size);
        let team = Roster::team(building.owner);
        let held = screen
            .as_ref()
            .filter(|s| s.buildings.contains(&id))
            .map(|s| s.progress);
        // Placed since the last frame in a running world: shown going up. (Enemy buildings
        // first seen later are shown as they stand.)
        let is_wall = world
            .rules()
            .building(building.kind)
            .is_some_and(|t| t.wall);
        let placed_now = !fresh && !is_wall && newest.is_none_or(|n| id > n);
        let rising = placed_now.then_some(0.0);
        let construction = held.or(rising);
        if let Some(entity) = spawn_building(
            &mut commands,
            &library,
            building.kind,
            team,
            at,
            construction,
        ) {
            commands.entity(entity).insert(BuildingView(id));
            if world.rules().building_weapon(building.kind).is_some() {
                commands.entity(entity).insert(TurretYaw(START_YAW));
            }
            if held.is_none() && rising.is_some() {
                commands.entity(entity).insert(Construction {
                    start: world.tick(),
                });
            }
        }
    }
    if let Some(last) = world.buildings().last() {
        *newest = Some(newest.map_or(last.id, |n| n.max(last.id)));
    }
}

/// On a wall model's root: which neighbours its joins reach (see the module docs).
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WallJoins {
    pub east: bool,
    pub south: bool,
}

/// Which of the neighbours east and south of each known wall are known walls of the same
/// owner, by building id.
pub fn wall_joins(world: &World, known: &[game_core::Remembered]) -> Vec<(BuildingId, WallJoins)> {
    let rules = world.rules();
    let walls: std::collections::BTreeMap<(i32, i32), game_core::PlayerId> = known
        .iter()
        .filter(|r| rules.building(r.kind).is_some_and(|t| t.wall))
        .map(|r| (r.origin, r.owner))
        .collect();
    let joined = |tile: (i32, i32), owner| walls.get(&tile) == Some(&owner);
    known
        .iter()
        .filter_map(|r| {
            let &owner = walls.get(&r.origin)?;
            let (x, y) = r.origin;
            let joins = WallJoins {
                east: joined((x + 1, y), owner),
                south: joined((x, y + 1), owner),
            };
            Some((r.id, joins))
        })
        .collect()
}

/// A building model as [`join_walls`] sees it: its sim building, model, joins and parts.
type WallModel = (
    Entity,
    &'static BuildingView,
    &'static BuildingModel,
    Option<&'static WallJoins>,
    Option<&'static Children>,
);

/// Gives each wall model the joins to its neighbours (see the module docs), respawning them
/// when a neighbour comes or goes.
fn join_walls(
    mut commands: Commands,
    sim: Res<Sim>,
    library: Option<Res<ModelLibrary>>,
    fog: Option<Res<Fog>>,
    walls: Query<WallModel>,
    parts: Query<&PartName>,
) {
    let Some(library) = library else {
        return;
    };
    let world = sim.world();
    let known = fog::known_buildings(fog.as_deref(), world);
    let wanted = wall_joins(world, &known);
    for (entity, view, model, joins, children) in &walls {
        let Ok(i) = wanted.binary_search_by_key(&view.0, |w| w.0) else {
            continue;
        };
        let want = wanted[i].1;
        if joins == Some(&want) {
            continue;
        }
        for &child in children.into_iter().flatten() {
            if parts.get(child) == Ok(&PartName::Join) {
                commands.entity(child).despawn();
            }
        }
        for (on, south) in [(want.east, false), (want.south, true)] {
            if on {
                spawn_wall_join(&mut commands, &library, model.team, entity, south);
            }
        }
        commands.entity(entity).insert(want);
    }
}

/// Turns each armed building's turret toward its aim (see the module docs).
fn aim_building_turrets(
    sim: Res<Sim>,
    fog: Option<Res<Fog>>,
    time: Res<Time<Virtual>>,
    mut turrets: Query<(&BuildingView, &mut TurretYaw)>,
) {
    let world = sim.world();
    let max_step = TURRET_RATE * time.delta_secs();
    for (view, mut yaw) in &mut turrets {
        let Some(building) = world.building(view.0) else {
            continue;
        };
        if !fog::sees(fog.as_deref(), world, Target::Building(view.0)) {
            continue;
        }
        let muzzle = game_core::units::combat::muzzle(building);
        let Some(aim) = building
            .aim
            .and_then(|t| world.target_point(t, muzzle))
            .and_then(|p| facing_yaw(sim::to_vec2(p) - sim::to_vec2(muzzle)))
        else {
            continue;
        };
        let turned = turn_towards(yaw.0, aim, max_step);
        if (turned - yaw.0).abs() > 1e-6 {
            yaw.0 = turned;
        }
    }
}

/// Moves each building under construction along, and finishes it at the end.
fn animate_construction(
    mut commands: Commands,
    sim: Res<Sim>,
    fixed: Res<Time<Fixed>>,
    rising: Query<(Entity, &Construction, &Children)>,
    mut parts: Query<(&PartName, &mut Transform)>,
) {
    let now = sim.world().tick();
    let overstep = fixed.overstep_fraction();
    for (entity, construction, children) in &rising {
        let progress = construction_progress(construction.start, now, overstep);
        set_construction(&mut commands, children, &mut parts, progress);
        if progress >= 1.0 {
            commands.entity(entity).remove::<Construction>();
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use game_core::{Command, Map, PlayerId, Terrain};

    use super::*;
    use crate::models::{BuildingModel, ModelRecipes, ModelsPlugin, PartName, TeamColour};
    use crate::sim::{PendingCommands, SimEvents, step_world};

    #[test]
    fn construction_runs_over_its_ticks() {
        assert_eq!(construction_progress(10, 10, 0.0), 0.0);
        assert_eq!(
            construction_progress(10, 5, 0.5),
            0.5 / CONSTRUCT_TICKS as f32
        );
        assert!((construction_progress(10, 10 + CONSTRUCT_TICKS / 2, 0.0) - 0.5).abs() < 1e-6);
        assert_eq!(construction_progress(10, 10 + CONSTRUCT_TICKS, 0.3), 1.0);
    }

    /// The building roots and the part names under each, by building id.
    fn parts(app: &mut App) -> Vec<(BuildingId, bool, Vec<PartName>)> {
        let mut out = app
            .world_mut()
            .run_system_once(
                |roots: Query<(&BuildingView, &Children, Has<Construction>)>,
                 names: Query<&PartName>| {
                    roots
                        .iter()
                        .map(|(v, children, rising)| {
                            let names = children.iter().filter_map(|c| names.get(c).ok());
                            (v.0, rising, names.copied().collect::<Vec<_>>())
                        })
                        .collect::<Vec<_>>()
                },
            )
            .expect("query");
        out.sort_by_key(|(id, _, _)| *id);
        out
    }

    #[test]
    fn footprints_are_centred() {
        assert_eq!(footprint_centre((2, 3), (3, 2)), Vec2::new(3.5, 4.0));
        assert_eq!(footprint_centre((0, 0), (1, 1)), Vec2::new(0.5, 0.5));
    }

    fn rock_world() -> World {
        let rules = game_data::load_shipped_rules().expect("shipped data");
        let mut map = Map::new(16, 16);
        for y in 0..16 {
            for x in 0..16 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        let mut world = World::new(rules, map, 0);
        let yard = world.rules().building_kind("construction_yard").unwrap();
        world.spawn_building(PlayerId(0), yard, (2, 2)).unwrap();
        world.spawn_building(PlayerId(1), yard, (10, 10)).unwrap();
        world.set_credits(PlayerId(0), 1000);
        world
    }

    fn shown(app: &mut App) -> Vec<(BuildingView, BuildingModel, Vec3)> {
        let mut out = app
            .world_mut()
            .run_system_once(|q: Query<(&BuildingView, &BuildingModel, &Transform)>| {
                q.iter()
                    .map(|(v, m, t)| (*v, *m, t.translation))
                    .collect::<Vec<_>>()
            })
            .expect("query");
        out.sort_by_key(|(v, _, _)| v.0);
        out
    }

    #[test]
    fn an_armed_buildings_turret_turns_to_its_aim() {
        use bevy::time::TimeUpdateStrategy;
        use std::time::Duration;

        let mut world = rock_world();
        let rules = world.rules().clone();
        let turret = rules.building_kind("gun_turret").unwrap();
        // The yard supplies 20, the turret uses 15. A tank 4 tiles east of its middle.
        let id = world.spawn_building(PlayerId(0), turret, (6, 3)).unwrap();
        let tank = rules.unit_kind("tank").unwrap();
        world.spawn_unit(PlayerId(1), tank, game_core::FxVec::tile_center(10, 3));
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<fog::FoggedMaterial>()
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                50,
            )))
            .insert_resource(Sim::new(world, 0))
            .init_resource::<PendingCommands>()
            .init_resource::<SimEvents>()
            .insert_resource(ModelRecipes::load_shipped().expect("shipped recipes"))
            .add_plugins((ModelsPlugin, BuildingsPlugin));
        app.update();
        app.update();
        let yaw = |app: &mut App| {
            app.world_mut()
                .run_system_once(move |q: Query<(&BuildingView, &TurretYaw)>| {
                    q.iter().find(|(v, _)| v.0 == id).map(|(_, y)| y.0)
                })
                .expect("query")
        };
        // Built with its gun to the south; only the turret has a turret part.
        assert_eq!(yaw(&mut app), Some(START_YAW));
        let has_turret = |names: &[PartName]| names.contains(&PartName::Turret);
        let all = parts(&mut app);
        assert!(
            all.iter()
                .all(|(b, _, names)| has_turret(names) == (*b == id))
        );
        // Once it aims at the tank, the gun swings round to the east, a step a frame.
        app.world_mut().run_system_once(step_world).expect("step");
        let aim = app
            .world()
            .resource::<Sim>()
            .world()
            .building(id)
            .unwrap()
            .aim;
        assert!(aim.is_some());
        app.update();
        let first = yaw(&mut app).unwrap();
        assert!(
            first != START_YAW && first > -std::f32::consts::FRAC_PI_2,
            "{first}"
        );
        for _ in 0..40 {
            app.update();
        }
        let east = facing_yaw(Vec2::X).unwrap();
        let end = yaw(&mut app).unwrap();
        assert!((end - east).abs() < 1e-4, "{end} vs {east}");
    }

    fn joins(app: &mut App) -> Vec<(BuildingId, usize)> {
        parts(app)
            .into_iter()
            .map(|(id, _, names)| (id, names.iter().filter(|&&n| n == PartName::Join).count()))
            .collect()
    }

    #[test]
    fn walls_join_their_neighbours_of_the_same_owner() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<fog::FoggedMaterial>()
            .insert_resource(Sim::new(rock_world(), 0))
            .init_resource::<PendingCommands>()
            .init_resource::<SimEvents>()
            .insert_resource(ModelRecipes::load_shipped().expect("shipped recipes"))
            .add_plugins((ModelsPlugin, BuildingsPlugin));
        app.update();
        let wall = app
            .world()
            .resource::<Sim>()
            .world()
            .rules()
            .building_kind("wall")
            .unwrap();
        let place = |app: &mut App, tiles: &[(i32, i32)]| {
            app.world_mut()
                .resource_mut::<PendingCommands>()
                .0
                .extend(tiles.iter().map(|&origin| Command::PlaceBuilding {
                    owner: PlayerId(0),
                    kind: wall,
                    origin,
                }));
            app.world_mut().run_system_once(step_world).expect("step");
            app.update();
            app.update();
        };
        // An L: three along row 6, then one south of the last.
        place(&mut app, &[(6, 6), (7, 6), (8, 6), (8, 7)]);
        let ids = |n: u32| BuildingId(n);
        assert_eq!(
            joins(&mut app)[2..],
            [(ids(2), 1), (ids(3), 1), (ids(4), 1), (ids(5), 0)]
        );
        // Walls are shown standing at once.
        assert!(parts(&mut app)[2..].iter().all(|(_, rising, _)| !rising));
        // A new one at the west end joins on; the others keep theirs.
        place(&mut app, &[(5, 6)]);
        assert_eq!(joins(&mut app)[6], (ids(6), 1));
        assert_eq!(joins(&mut app)[2], (ids(2), 1));
    }

    #[test]
    fn a_gap_or_another_owner_breaks_the_join() {
        let world = rock_world();
        let wall = world.rules().building_kind("wall").unwrap();
        let record = |id, owner, origin| game_core::Remembered {
            id: BuildingId(id),
            owner: PlayerId(owner),
            kind: wall,
            origin,
            size: (1, 1),
        };
        let both = |east, south| WallJoins { east, south };
        // (6, 6) and (8, 6) with no wall between; (6, 7) under (6, 6) is player 1's.
        let known = [
            record(10, 0, (6, 6)),
            record(11, 0, (8, 6)),
            record(12, 1, (6, 7)),
            record(13, 1, (7, 7)),
        ];
        assert_eq!(
            wall_joins(&world, &known),
            [
                (BuildingId(10), both(false, false)),
                (BuildingId(11), both(false, false)),
                (BuildingId(12), both(true, false)),
                (BuildingId(13), both(false, false)),
            ]
        );
    }

    #[test]
    fn one_model_per_building_in_its_owners_colour() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<fog::FoggedMaterial>()
            .insert_resource(Sim::new(rock_world(), 0))
            .init_resource::<PendingCommands>()
            .init_resource::<SimEvents>()
            .insert_resource(ModelRecipes::load_shipped().expect("shipped recipes"))
            .add_plugins((ModelsPlugin, BuildingsPlugin));
        app.update();
        app.update();
        let models = shown(&mut app);
        assert_eq!(models.len(), 2);
        // The start's buildings stand finished: no scaffold, not rising.
        for (_, rising, names) in parts(&mut app) {
            assert!(!rising);
            assert!(names.contains(&PartName::Body) && !names.contains(&PartName::Scaffold));
        }
        assert_eq!(models[0].1.team, TeamColour::Blue);
        assert_eq!(models[1].1.team, TeamColour::Red);
        assert_eq!(models[0].2, Vec3::new(3.5, 0.0, 3.5));

        // A building placed during play appears; a new world replaces them all.
        let plant = app
            .world()
            .resource::<Sim>()
            .world()
            .rules()
            .building_kind("power_plant")
            .unwrap();
        // Produced at the yard, then placed.
        let step = |app: &mut App, command: Option<Command>| {
            app.world_mut()
                .resource_mut::<PendingCommands>()
                .0
                .extend(command);
            app.world_mut().run_system_once(step_world).expect("step");
        };
        step(
            &mut app,
            Some(Command::Queue {
                player: PlayerId(0),
                producer: BuildingId(0),
                item: game_core::Item::Building(plant),
            }),
        );
        let ticks = app
            .world()
            .resource::<Sim>()
            .world()
            .rules()
            .building(plant)
            .and_then(|t| t.recipe)
            .expect("produced")
            .ticks;
        for _ in 1..ticks {
            step(&mut app, None);
        }
        step(
            &mut app,
            Some(Command::PlaceBuilding {
                owner: PlayerId(0),
                kind: plant,
                origin: (5, 2),
            }),
        );
        app.update();
        app.update();
        assert_eq!(shown(&mut app).len(), 3);
        // Placed during play: it goes up, scaffold first.
        let placed = parts(&mut app).pop().unwrap();
        assert!(placed.1, "rising");
        assert!(placed.2.contains(&PartName::Scaffold));
        for _ in 0..CONSTRUCT_TICKS {
            step(&mut app, None);
        }
        app.update();
        app.update();
        let placed = parts(&mut app).pop().unwrap();
        assert!(!placed.1, "finished");
        assert!(!placed.2.contains(&PartName::Scaffold));
        assert!(placed.2.contains(&PartName::Body));
        app.world_mut()
            .resource_mut::<Sim>()
            .replace(rock_world(), 1);
        app.update();
        app.update();
        assert_eq!(shown(&mut app).len(), 2);
    }
}
