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

use bevy::prelude::*;
use game_core::{BuildingId, World};

use crate::fog::{self, Fog};
use crate::models::{ModelLibrary, PartName, set_construction, spawn_building};
use crate::scenario::Roster;
use crate::sim::{self, Sim};
use crate::terrain::STEP_HEIGHT;

/// How long the construction animation runs, in sim ticks (2.5 s at 1x).
pub const CONSTRUCT_TICKS: u64 = 50;

pub struct BuildingsPlugin;

impl Plugin for BuildingsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (sync_buildings, animate_construction)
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
pub struct ScreenConstruct {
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
    Transform::from_xyz(c.x, sim::ground_steps(world, c.x, c.y) * STEP_HEIGHT, c.y)
}

/// Keeps one model per building the local player knows of ([`fog::known_buildings`]: their
/// own, and enemy buildings as last seen): spawns the new, despawns the forgotten.
fn sync_buildings(
    mut commands: Commands,
    sim: Res<Sim>,
    library: Option<Res<ModelLibrary>>,
    screen: Option<Res<ScreenConstruct>>,
    fog: Option<Res<Fog>>,
    views: Query<(Entity, &BuildingView)>,
    mut last: Local<(Option<u32>, Option<BuildingId>)>,
) {
    let Some(library) = library else {
        return;
    };
    let world = sim.world();
    let (generation, newest) = &mut *last;
    let fresh = generation.replace(sim.generation()) != Some(sim.generation());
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
        let placed_now = !fresh && newest.is_none_or(|n| id > n);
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
    use crate::models::{BuildingModel, ModelsPlugin, PartName, TeamColor};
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
        assert_eq!(models[0].1.team, TeamColor::Blue);
        assert_eq!(models[1].1.team, TeamColor::Red);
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
