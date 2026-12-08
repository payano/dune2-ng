//! Building placement (M2-05), a debug mode until the build panel exists (M2-09).
//!
//! - B cycles through the building types in the rules, then back to off.
//! - While placing, a translucent box over the footprint (the *ghost*) follows the tile under
//!   the cursor: green if [`World::can_place`] allows the local player to build there, red if
//!   not ([`Preview`] holds the verdict).
//! - Left click issues [`Command::PlaceBuilding`] when the preview is green and leaves the
//!   mode; Shift keeps placing. A click on red only logs the reason. The sim checks the same
//!   rules again when the command executes.
//! - Right click or Esc cancels.
//!
//! # Input priority
//! Placement runs before selection and before Esc-quits ([`PlacementInput`]), and *consumes*
//! the buttons it uses (`clear_just_pressed`): a click that places does not also select, a
//! right click that cancels does not also order a move, and Esc that cancels does not quit.
//! Selection is switched off while placing ([`is_placing`]).
//!
//! Screenshot mode can show a fixed ghost with `--ghost NAME,X,Y` ([`ScreenGhost`]).

use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use game_core::{BuildingKind, Command, PlaceError, World};

use crate::buildings::footprint_placement;
use crate::picking::{PickingSet, Pointer};
use crate::scenario::LOCAL_PLAYER;
use crate::sim::{PendingCommands, Sim};
use crate::terrain::STEP_HEIGHT;

/// Key that cycles through the building types (debug placement mode).
pub const PLACE_KEY: KeyCode = KeyCode::KeyB;
/// Ghost colours: allowed and not allowed.
const GHOST_OK: Color = Color::srgba(0.25, 1.0, 0.35, 0.45);
const GHOST_BAD: Color = Color::srgba(1.0, 0.18, 0.12, 0.5);
/// Ghost box height (world units) above the highest corner under it.
const GHOST_HEIGHT: f32 = 0.5;

pub struct PlacementPlugin;

impl Plugin for PlacementPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Placement>()
            .init_resource::<Preview>()
            .add_systems(Startup, spawn_ghost)
            .add_systems(
                Update,
                (
                    (cycle_kind, place).run_if(not(resource_exists::<ScreenGhost>)),
                    preview_on_screen.run_if(resource_exists::<ScreenGhost>),
                    draw_ghost,
                )
                    .chain()
                    .in_set(PlacementInput)
                    .after(PickingSet),
            );
    }
}

/// Placement input; selection and Esc-quits run after it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PlacementInput;

/// The building type being placed, if any.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Placement(pub Option<BuildingKind>);

/// The ghost this frame: what, where, and the rules' verdict. `None` when not placing or the
/// cursor is off the map.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Preview(pub Option<Ghost>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ghost {
    pub kind: BuildingKind,
    /// North-west tile of the footprint.
    pub origin: (i32, i32),
    pub verdict: Result<(), PlaceError>,
}

/// Screenshot mode: a ghost of `kind` at `origin`, every frame.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenGhost {
    pub kind: BuildingKind,
    pub origin: (i32, i32),
}

/// Run condition: a building is being placed.
pub fn is_placing(placement: Option<Res<Placement>>) -> bool {
    placement.is_some_and(|p| p.0.is_some())
}

/// The next placement state for B: off → the first type → … → the last type → off.
pub fn next_kind(current: Option<BuildingKind>, count: usize) -> Option<BuildingKind> {
    let next = current.map_or(0, |kind| usize::from(kind.0) + 1);
    (next < count)
        .then(|| u16::try_from(next).ok().map(BuildingKind))
        .flatten()
}

/// The footprint origin that centres a `size` footprint on the map point `p` (tile units):
/// an odd side centres on the tile under `p`, an even side on the tile corner nearest `p`.
pub fn origin_under(p: Vec2, size: (i32, i32)) -> (i32, i32) {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "map coordinates are small"
    )]
    let axis = |v: f32, s: i32| (v - s as f32 / 2.0 + 0.5).floor() as i32;
    (axis(p.x, size.0), axis(p.y, size.1))
}

/// The ghost of `kind` at `origin` for the local player.
pub fn ghost(world: &World, kind: BuildingKind, origin: (i32, i32)) -> Ghost {
    Ghost {
        kind,
        origin,
        verdict: world.can_place(LOCAL_PLAYER, kind, origin),
    }
}

fn cycle_kind(keys: Res<ButtonInput<KeyCode>>, sim: Res<Sim>, mut placement: ResMut<Placement>) {
    if keys.just_pressed(PLACE_KEY) {
        placement.0 = next_kind(placement.0, sim.world().rules().buildings.len());
        match placement
            .0
            .and_then(|kind| sim.world().rules().building(kind))
        {
            Some(ty) => info!("placing {} ({}x{})", ty.name, ty.width, ty.height),
            None => info!("placement off"),
        }
    }
}

/// Follows the cursor, places on left click, cancels on right click or Esc (see the module
/// docs for how the buttons are consumed).
fn place(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    pointer: Res<Pointer>,
    sim: Res<Sim>,
    mut placement: ResMut<Placement>,
    mut preview: ResMut<Preview>,
    mut pending: ResMut<PendingCommands>,
) {
    let Some(kind) = placement.0 else {
        preview.set_if_neq(Preview(None));
        return;
    };
    // A new world (R) keeps the rules, so the kind stays valid; guard anyway.
    let Some(ty) = sim.world().rules().building(kind) else {
        placement.0 = None;
        return;
    };
    if keys.clear_just_pressed(KeyCode::Escape) || buttons.clear_just_pressed(MouseButton::Right) {
        placement.0 = None;
        preview.set_if_neq(Preview(None));
        info!("placement cancelled");
        return;
    }
    let current = pointer.pick.terrain.map(|hit| {
        let origin = origin_under(Vec2::new(hit.point.x, hit.point.z), (ty.width, ty.height));
        ghost(sim.world(), kind, origin)
    });
    preview.set_if_neq(Preview(current));
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    if alt || !buttons.just_pressed(MouseButton::Left) {
        return;
    }
    buttons.clear_just_pressed(MouseButton::Left);
    let Some(ghost) = current else {
        return;
    };
    match ghost.verdict {
        Ok(()) => {
            pending.0.push(Command::PlaceBuilding {
                owner: LOCAL_PLAYER,
                kind,
                origin: ghost.origin,
            });
            if !keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]) {
                placement.0 = None;
                preview.set_if_neq(Preview(None));
            }
        }
        Err(error) => info!("cannot build at {:?}: {error}", ghost.origin),
    }
}

fn preview_on_screen(
    screen: Res<ScreenGhost>,
    sim: Res<Sim>,
    mut preview: ResMut<Preview>,
    mut logged: Local<bool>,
) {
    let current = ghost(sim.world(), screen.kind, screen.origin);
    if !*logged {
        *logged = true;
        info!("--ghost at {:?}: {:?}", current.origin, current.verdict);
    }
    preview.set_if_neq(Preview(Some(current)));
}

/// The ghost's mesh (a unit cube) and its two materials.
#[derive(Resource)]
struct GhostAssets {
    ok: Handle<StandardMaterial>,
    bad: Handle<StandardMaterial>,
}

#[derive(Component)]
struct GhostBox;

fn spawn_ghost(
    mut commands: Commands,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let (Some(mut meshes), Some(mut materials)) = (meshes, materials) else {
        return;
    };
    let mut material = |color: Color| {
        materials.add(StandardMaterial {
            base_color: color,
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            ..default()
        })
    };
    let assets = GhostAssets {
        ok: material(GHOST_OK),
        bad: material(GHOST_BAD),
    };
    commands.spawn((
        Name::new("placement ghost"),
        GhostBox,
        Mesh3d(meshes.add(Cuboid::new(1.0, 1.0, 1.0))),
        MeshMaterial3d(assets.bad.clone()),
        Transform::default(),
        Visibility::Hidden,
        NotShadowCaster,
    ));
    commands.insert_resource(assets);
}

/// Places the ghost box over the previewed footprint, coloured by the verdict.
fn draw_ghost(
    preview: Res<Preview>,
    sim: Res<Sim>,
    assets: Option<Res<GhostAssets>>,
    mut ghosts: Query<
        (
            &mut Transform,
            &mut Visibility,
            &mut MeshMaterial3d<StandardMaterial>,
        ),
        With<GhostBox>,
    >,
) {
    let Some(assets) = assets else {
        return;
    };
    let world = sim.world();
    for (mut transform, mut visibility, mut material) in &mut ghosts {
        let Some(ghost) = preview.0 else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        let Some(ty) = world.rules().building(ghost.kind) else {
            continue;
        };
        let size = (ty.width, ty.height);
        let mut at = footprint_placement(world, ghost.origin, size);
        // On uneven ground the box rests on the highest corner under it.
        at.translation.y = highest_corner(world, ghost.origin, size) * STEP_HEIGHT;
        #[expect(clippy::cast_precision_loss, reason = "footprints are a few tiles")]
        let scale = Vec3::new(size.0 as f32 - 0.06, GHOST_HEIGHT, size.1 as f32 - 0.06);
        at.translation.y += GHOST_HEIGHT / 2.0 + 0.02;
        at.scale = scale;
        transform.set_if_neq(at);
        visibility.set_if_neq(Visibility::Inherited);
        let wanted = if ghost.verdict.is_ok() {
            &assets.ok
        } else {
            &assets.bad
        };
        if material.0 != *wanted {
            material.0 = wanted.clone();
        }
    }
}

/// The highest corner height (steps) of the footprint's tiles that lie on the map.
fn highest_corner(world: &World, origin: (i32, i32), size: (i32, i32)) -> f32 {
    let map = world.map();
    let mut highest = 0u8;
    for cy in origin.1..=origin.1 + size.1 {
        for cx in origin.0..=origin.0 + size.0 {
            if let Some(h) = map.corner_height(cx, cy) {
                highest = highest.max(h);
            }
        }
    }
    f32::from(highest)
}

#[cfg(test)]
mod tests {
    use game_core::{Map, PlayerId, Terrain};

    use super::*;

    #[test]
    fn b_cycles_through_the_types_then_off() {
        let k = |i| Some(BuildingKind(i));
        assert_eq!(next_kind(None, 3), k(0));
        assert_eq!(next_kind(k(0), 3), k(1));
        assert_eq!(next_kind(k(2), 3), None);
        assert_eq!(next_kind(None, 0), None);
    }

    #[test]
    fn the_footprint_is_centred_under_the_cursor() {
        // Odd sides: the tile under the cursor is the middle one.
        assert_eq!(origin_under(Vec2::new(5.2, 7.9), (3, 3)), (4, 6));
        assert_eq!(origin_under(Vec2::new(5.2, 7.9), (1, 1)), (5, 7));
        // Even sides: the nearest tile corner is the middle.
        assert_eq!(origin_under(Vec2::new(5.7, 7.2), (2, 2)), (5, 6));
        assert_eq!(origin_under(Vec2::new(5.3, 7.8), (2, 2)), (4, 7));
        assert_eq!(origin_under(Vec2::new(5.3, 7.8), (3, 2)), (4, 7));
        // Off the map's west edge.
        assert_eq!(origin_under(Vec2::new(-0.5, 0.5), (1, 1)), (-1, 0));
    }

    fn app() -> App {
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
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(Sim::new(world, 0))
            .init_resource::<PendingCommands>()
            .init_resource::<Pointer>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .add_plugins(PlacementPlugin);
        app
    }

    /// Points the cursor at map point `(x, y)`.
    fn aim(app: &mut App, x: f32, y: f32) {
        let mut pointer = app.world_mut().resource_mut::<Pointer>();
        #[expect(clippy::cast_possible_truncation, reason = "small test coordinates")]
        let tile = IVec2::new(x.floor() as i32, y.floor() as i32);
        pointer.pick.terrain = Some(crate::picking::TerrainHit {
            point: Vec3::new(x, 0.0, y),
            tile,
            distance: 10.0,
        });
    }

    /// Presses `key` for one frame. There is no `InputPlugin` here, so the frame-end clear of
    /// `just_pressed` is done by hand.
    fn press_key(app: &mut App, key: KeyCode) {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release_all();
        keys.clear();
        keys.press(key);
        app.update();
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release(key);
        keys.clear();
    }

    fn click(app: &mut App, button: MouseButton) {
        let mut buttons = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        buttons.clear();
        buttons.press(button);
        app.update();
        let mut buttons = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        buttons.release(button);
        buttons.clear();
    }

    #[test]
    fn a_click_on_green_places_and_ends_the_mode() {
        let mut app = app();
        press_key(&mut app, PLACE_KEY);
        assert_eq!(app.world().resource::<Placement>().0, Some(BuildingKind(0)));
        press_key(&mut app, PLACE_KEY);
        let refinery = BuildingKind(1);
        assert_eq!(app.world().resource::<Placement>().0, Some(refinery));

        // Too far from the yard: red, and a click does nothing.
        aim(&mut app, 12.0, 12.5);
        app.update();
        let preview = app.world().resource::<Preview>().0.expect("ghost");
        assert_eq!(preview.verdict, Err(PlaceError::TooFar));
        click(&mut app, MouseButton::Left);
        assert!(app.world().resource::<PendingCommands>().0.is_empty());
        assert!(app.world().resource::<Placement>().0.is_some());

        // Next to it: green; the click becomes a command and is consumed.
        aim(&mut app, 7.0, 3.5);
        click(&mut app, MouseButton::Left);
        assert_eq!(
            app.world().resource::<PendingCommands>().0,
            [Command::PlaceBuilding {
                owner: LOCAL_PLAYER,
                kind: refinery,
                origin: (6, 3),
            }]
        );
        assert_eq!(app.world().resource::<Placement>().0, None);
        assert_eq!(app.world().resource::<Preview>().0, None);
    }

    #[test]
    fn esc_and_right_click_cancel_and_are_consumed() {
        let mut app = app();
        press_key(&mut app, PLACE_KEY);
        aim(&mut app, 7.0, 3.5);
        app.update();
        assert!(app.world().resource::<Preview>().0.is_some());
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.press(KeyCode::Escape);
        app.update();
        assert_eq!(app.world().resource::<Placement>().0, None);
        let keys = app.world().resource::<ButtonInput<KeyCode>>();
        assert!(
            !keys.just_pressed(KeyCode::Escape),
            "consumed: Esc does not quit"
        );

        press_key(&mut app, PLACE_KEY);
        let mut buttons = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        buttons.press(MouseButton::Right);
        app.update();
        assert_eq!(app.world().resource::<Placement>().0, None);
        let buttons = app.world().resource::<ButtonInput<MouseButton>>();
        assert!(
            !buttons.just_pressed(MouseButton::Right),
            "consumed: no move order"
        );

        // Not placing: Esc is left alone.
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.clear();
        keys.release_all();
        keys.press(KeyCode::Escape);
        app.update();
        let keys = app.world().resource::<ButtonInput<KeyCode>>();
        assert!(keys.just_pressed(KeyCode::Escape));
    }
}
