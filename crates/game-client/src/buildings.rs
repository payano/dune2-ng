//! Draws the simulation's buildings (M2-05): one placeholder model per [`World`] building, in
//! its owner's colour, standing on the ground under its footprint. Buildings never move, so
//! models are only spawned (new building) and despawned (building gone, or a new world).

use bevy::prelude::*;
use game_core::{BuildingId, World};

use crate::models::{ModelLibrary, spawn_building};
use crate::scenario::Roster;
use crate::sim::{self, Sim};
use crate::terrain::STEP_HEIGHT;

pub struct BuildingsPlugin;

impl Plugin for BuildingsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, sync_buildings);
    }
}

/// On a building model's root: which sim building it shows.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildingView(pub BuildingId);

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

fn sync_buildings(
    mut commands: Commands,
    sim: Res<Sim>,
    library: Option<Res<ModelLibrary>>,
    views: Query<(Entity, &BuildingView)>,
    mut generation: Local<Option<u32>>,
) {
    let Some(library) = library else {
        return;
    };
    let world = sim.world();
    let fresh = generation.replace(sim.generation()) != Some(sim.generation());
    let mut shown = Vec::new();
    for (entity, view) in &views {
        if fresh || world.building(view.0).is_none() {
            commands.entity(entity).despawn();
        } else {
            shown.push(view.0);
        }
    }
    shown.sort_unstable();
    for building in world.buildings() {
        if shown.binary_search(&building.id).is_ok() {
            continue;
        }
        let at = footprint_placement(world, building.origin, building.size);
        let team = Roster::team(building.owner);
        if let Some(entity) = spawn_building(&mut commands, &library, building.kind, team, at) {
            commands.entity(entity).insert(BuildingView(building.id));
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use game_core::{Command, Map, PlayerId, Terrain};

    use super::*;
    use crate::models::{BuildingModel, ModelsPlugin, TeamColor};
    use crate::sim::{PendingCommands, step_world};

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
            .insert_resource(Sim::new(rock_world(), 0))
            .init_resource::<PendingCommands>()
            .add_plugins((ModelsPlugin, BuildingsPlugin));
        app.update();
        app.update();
        let models = shown(&mut app);
        assert_eq!(models.len(), 2);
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
        app.world_mut()
            .resource_mut::<Sim>()
            .replace(rock_world(), 1);
        app.update();
        app.update();
        assert_eq!(shown(&mut app).len(), 2);
    }
}
