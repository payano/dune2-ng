//! Rally points: choosing one for a producer on the map, and the flags that show them.

use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use game_core::{BuildingId, Command};

use crate::input::CursorMode;
use crate::picking::Pointer;
use crate::sim::{self, LOCAL_PLAYER, PendingCommands, Sim};
use crate::terrain;

const FLAG: Color = Color::srgb(0.95, 0.85, 0.2);
/// Flag pole height above the ground, world units.
const POLE_HEIGHT: f32 = 1.4;

/// Choosing a rally point ([`CursorMode::Rally`]): left click on the ground sets it, right
/// click or Esc cancels; all consumed.
pub(super) fn rally_input(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    pointer: Res<Pointer>,
    sim: Res<Sim>,
    mut mode: ResMut<CursorMode>,
    mut pending: ResMut<PendingCommands>,
) {
    let world = sim.world();
    let Some(producer) = mode.rally() else {
        return;
    };
    if world.building(producer).is_none() {
        *mode = CursorMode::Select;
        return;
    }
    if keys.clear_just_pressed(KeyCode::Escape) || buttons.clear_just_pressed(MouseButton::Right) {
        *mode = CursorMode::Select;
        return;
    }
    if buttons.clear_just_pressed(MouseButton::Left)
        && let Some(hit) = pointer.pick.terrain
    {
        let at = sim::to_fx_vec(Vec2::new(hit.point.x, hit.point.z));
        pending.0.push(Command::SetRally {
            player: LOCAL_PLAYER,
            producer,
            rally: Some(at),
        });
        *mode = CursorMode::Select;
    }
}

#[derive(Resource)]
pub(super) struct FlagAssets {
    pole: Handle<Mesh>,
    flag: Handle<Mesh>,
    material: Handle<StandardMaterial>,
}

/// A rally point flag: which producer's.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RallyFlag(BuildingId);

pub(super) fn spawn_flag_assets(
    mut commands: Commands,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let (Some(mut meshes), Some(mut materials)) = (meshes, materials) else {
        return;
    };
    commands.insert_resource(FlagAssets {
        pole: meshes.add(Cylinder::new(0.04, POLE_HEIGHT)),
        flag: meshes.add(Cuboid::new(0.5, 0.3, 0.03)),
        material: materials.add(StandardMaterial {
            base_color: FLAG,
            unlit: true,
            ..default()
        }),
    });
}

/// One flag per rally point of the local player's producers, on the ground at the point.
pub(super) fn draw_flags(
    mut commands: Commands,
    sim: Res<Sim>,
    assets: Option<Res<FlagAssets>>,
    mut flags: Query<(Entity, &RallyFlag, &mut Transform)>,
) {
    let Some(assets) = assets else {
        return;
    };
    let world = sim.world();
    let wanted: Vec<(BuildingId, Vec3)> = world
        .buildings()
        .iter()
        .filter(|b| b.owner == LOCAL_PLAYER)
        .filter_map(|b| {
            let p = sim::to_vec2(b.production.rally?);
            let y = terrain::ground_height(world, p);
            Some((b.id, Vec3::new(p.x, y, p.y)))
        })
        .collect();
    let mut shown = Vec::new();
    for (entity, flag, mut transform) in &mut flags {
        match wanted.iter().find(|(id, _)| *id == flag.0) {
            Some(&(_, at)) => {
                transform.set_if_neq(Transform::from_translation(at));
                shown.push(flag.0);
            }
            None => commands.entity(entity).despawn(),
        }
    }
    for &(id, at) in &wanted {
        if shown.contains(&id) {
            continue;
        }
        commands.spawn((
            Name::new("rally flag"),
            RallyFlag(id),
            Transform::from_translation(at),
            Visibility::default(),
            children![
                (
                    Mesh3d(assets.pole.clone()),
                    MeshMaterial3d(assets.material.clone()),
                    Transform::from_xyz(0.0, POLE_HEIGHT / 2.0, 0.0),
                    NotShadowCaster,
                ),
                (
                    Mesh3d(assets.flag.clone()),
                    MeshMaterial3d(assets.material.clone()),
                    Transform::from_xyz(0.25, POLE_HEIGHT - 0.15, 0.0),
                    NotShadowCaster,
                ),
            ],
        ));
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use game_core::{Map, Rules, World};

    use super::*;
    use crate::picking::TerrainHit;

    /// An app choosing a rally point for the yard, the cursor on the ground at (5.5, 6.5).
    fn app() -> App {
        let world = super::super::tests::world();
        let mut pointer = Pointer::default();
        pointer.pick.terrain = Some(TerrainHit {
            point: Vec3::new(5.5, 0.0, 6.5),
            tile: IVec2::new(5, 6),
            distance: 10.0,
        });
        let mut app = App::new();
        app.insert_resource(Sim::new(world, 0))
            .insert_resource(pointer)
            .insert_resource(CursorMode::Rally(BuildingId(0)))
            .init_resource::<PendingCommands>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>();
        app
    }

    #[test]
    fn a_left_click_on_the_ground_sets_the_rally_point() {
        let mut app = app();
        (app.world_mut().resource_mut::<ButtonInput<MouseButton>>()).press(MouseButton::Left);
        app.world_mut().run_system_once(rally_input).unwrap();
        let rally = sim::to_fx_vec(Vec2::new(5.5, 6.5));
        assert_eq!(
            app.world().resource::<PendingCommands>().0,
            [Command::SetRally {
                player: LOCAL_PLAYER,
                producer: BuildingId(0),
                rally: Some(rally),
            }]
        );
        assert_eq!(*app.world().resource::<CursorMode>(), CursorMode::Select);
    }

    #[test]
    fn esc_stops_choosing_without_a_command() {
        let mut app = app();
        (app.world_mut().resource_mut::<ButtonInput<KeyCode>>()).press(KeyCode::Escape);
        app.world_mut().run_system_once(rally_input).unwrap();
        assert!(app.world().resource::<PendingCommands>().0.is_empty());
        assert_eq!(*app.world().resource::<CursorMode>(), CursorMode::Select);
    }

    #[test]
    fn a_lost_producer_ends_the_choice() {
        let mut app = app();
        let empty = World::new(Rules::default(), Map::new(8, 8), 0);
        app.insert_resource(Sim::new(empty, 0));
        app.world_mut().run_system_once(rally_input).unwrap();
        assert_eq!(*app.world().resource::<CursorMode>(), CursorMode::Select);
    }
}
