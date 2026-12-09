//! Building placement (M2-05): placing a building that production has made ready.
//!
//! - A left click on a ready building in the production panel
//!   ([`build_panel`](crate::hud::build_panel)) starts placing it ([`CursorMode::Place`]); the
//!   mode ends by itself when that building is no longer ready (cancelled from the panel, or
//!   placed by an earlier click).
//! - While placing, a translucent box over the footprint (the *ghost*) follows the tile under
//!   the cursor: green if [`World::can_place`] allows the local player to build there, red if
//!   not ([`Preview`] holds the verdict).
//! - Left click issues [`Command::PlaceBuilding`] when the preview is green and leaves the
//!   mode. A click on red only logs the reason. The sim checks the same rules again when the
//!   command executes, and takes the ready building from its queue.
//! - Right click or Esc cancels placing; the building stays ready.
//!
//! # Walls (M3-17)
//! A wall is never queued: its panel button starts placing it whenever the local player has
//! a building that makes it. Pressing the left button starts a line on the tile under the
//! cursor; dragging stretches it, straight along whichever axis the cursor moved most; a
//! ghost per tile shows which segments will go up ([`wall_ghosts`]: each must pass the rules,
//! counting the segments before it as base for the build distance, and be paid for from what
//! the ones before it leave). Releasing sends one [`Command::PlaceBuilding`] per green
//! segment, in order from the start; each is paid when the sim places it. The mode stays on
//! for the next line until right click or Esc.
//!
//! # Input priority
//! Placement runs before selection and before Esc-quits ([`CursorInput`]), and *consumes*
//! the buttons it uses (`clear_just_pressed`): a click that places does not also select, a
//! right click that cancels does not also order a move, and Esc that cancels does not quit.
//! Selection is switched off while placing ([`cursor_free`](super::cursor_free)).
//!
//! Screenshot mode can show a fixed ghost with `--ghost NAME,X,Y` ([`ScreenGhost`]), or a
//! line of walls with `--ghost wall,X,Y,X2,Y2`.

use std::fmt;

use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use game_core::{BuildingKind, Command, PlaceError, World};

use super::{CursorInput, CursorMode};
use crate::picking::{PickingSet, Pointer};
use crate::scenario::LOCAL_PLAYER;
use crate::sim::{PendingCommands, Sim};
use crate::terrain::STEP_HEIGHT;
use crate::view::buildings::footprint_placement;

/// Ghost colours: allowed and not allowed.
const GHOST_OK: Color = Color::srgba(0.25, 1.0, 0.35, 0.45);
const GHOST_BAD: Color = Color::srgba(1.0, 0.18, 0.12, 0.5);
/// Ghost box height (world units) above the highest corner under it.
const GHOST_HEIGHT: f32 = 0.5;

pub struct PlacementPlugin;

impl Plugin for PlacementPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CursorMode>()
            .init_resource::<Preview>()
            .init_resource::<WallDrag>()
            .add_systems(Startup, spawn_ghost)
            .add_systems(
                Update,
                (
                    place.run_if(not(resource_exists::<ScreenGhost>)),
                    preview_on_screen.run_if(resource_exists::<ScreenGhost>),
                    draw_ghost,
                )
                    .chain()
                    .in_set(CursorInput)
                    .after(PickingSet),
            );
    }
}

/// The ghosts this frame: what, where, and the rules' verdict; one, or a line of walls.
/// Empty when not placing or the cursor is off the map.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct Preview(pub Vec<Ghost>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ghost {
    pub kind: BuildingKind,
    /// North-west tile of the footprint.
    pub origin: (i32, i32),
    pub verdict: Result<(), Refusal>,
}

/// Why a ghost is red.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// A placement rule.
    Rule(PlaceError),
    /// A wall segment the credits left after the ones before it do not pay for.
    Credits,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Rule(error) => error.fmt(f),
            Refusal::Credits => f.write_str("not enough credits"),
        }
    }
}

/// Screenshot mode: a ghost of `kind` at `origin`, every frame; for a wall, the line
/// dragged from there `to` this tile, if given.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenGhost {
    pub kind: BuildingKind,
    pub origin: (i32, i32),
    pub to: Option<(i32, i32)>,
}

/// A line of walls being dragged: the tile the left button went down on and the tile under
/// the cursor now.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WallDrag(pub Option<((i32, i32), (i32, i32))>);

/// Whether the local player can place `kind` now: a ready one waits in a queue, or, for a
/// wall, they own a building that makes it.
pub fn can_start(world: &World, kind: BuildingKind) -> bool {
    let rules = world.rules();
    let own = || world.buildings().iter().filter(|b| b.owner == LOCAL_PLAYER);
    match rules.building(kind) {
        Some(ty) if ty.wall => ty
            .recipe
            .is_some_and(|r| own().any(|b| b.kind == r.made_at)),
        Some(_) => own().any(|b| b.production.ready_building(rules) == Some(kind)),
        None => false,
    }
}

/// The tiles of a wall line dragged from `from` to `to`: straight along the axis the drag
/// moved most (ties: west to east), from `from` up to `to`'s column or row.
pub fn wall_line(from: (i32, i32), to: (i32, i32)) -> Vec<(i32, i32)> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    if dx.abs() >= dy.abs() {
        (0..=dx.abs())
            .map(|i| (from.0 + i * dx.signum(), from.1))
            .collect()
    } else {
        (0..=dy.abs())
            .map(|i| (from.0, from.1 + i * dy.signum()))
            .collect()
    }
}

/// The ghosts of a line of `kind` walls on `tiles`, in order, as the sim will judge the
/// commands one after another: a segment too far from the base is fine within the build
/// distance of a green one before it, and each green one spends its cost from the credits.
pub fn wall_ghosts(world: &World, kind: BuildingKind, tiles: &[(i32, i32)]) -> Vec<Ghost> {
    let rules = world.rules();
    let cost = rules
        .building(kind)
        .and_then(|t| t.recipe)
        .map_or(0, |r| r.cost);
    let mut credits = world.credits(LOCAL_PLAYER);
    let mut placed: Vec<(i32, i32)> = Vec::new();
    let gap = |a: (i32, i32), b: (i32, i32)| (a.0 - b.0).abs().max((a.1 - b.1).abs()) - 1;
    tiles
        .iter()
        .map(|&tile| {
            let mut verdict = world
                .can_place(LOCAL_PLAYER, kind, tile)
                .map_err(Refusal::Rule);
            if verdict == Err(Refusal::Rule(PlaceError::TooFar))
                && placed.iter().any(|&p| gap(p, tile) <= rules.build_distance)
            {
                verdict = Ok(());
            }
            if verdict.is_ok() && credits < cost {
                verdict = Err(Refusal::Credits);
            }
            if verdict.is_ok() {
                credits -= cost;
                placed.push(tile);
            }
            Ghost {
                kind,
                origin: tile,
                verdict,
            }
        })
        .collect()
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
        verdict: world
            .can_place(LOCAL_PLAYER, kind, origin)
            .map_err(Refusal::Rule),
    }
}

/// Follows the cursor, places on left click (walls: on releasing a drag), cancels on right
/// click or Esc (see the module docs for how the buttons are consumed). Ends placing when the
/// building can no longer be placed ([`can_start`]).
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: one parameter per resource it reads"
)]
fn place(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    pointer: Res<Pointer>,
    sim: Res<Sim>,
    mut mode: ResMut<CursorMode>,
    mut preview: ResMut<Preview>,
    mut drag: ResMut<WallDrag>,
    mut pending: ResMut<PendingCommands>,
) {
    let Some(kind) = mode.placing() else {
        preview.set_if_neq(Preview(Vec::new()));
        drag.set_if_neq(WallDrag(None));
        return;
    };
    let mut stop = |mode: &mut CursorMode| {
        *mode = CursorMode::Select;
        preview.set_if_neq(Preview(Vec::new()));
        drag.set_if_neq(WallDrag(None));
    };
    // No longer ready: cancelled from the panel, or placed by an earlier click. (A new world,
    // R, keeps the rules, so the kind stays valid; guard anyway.)
    let world = sim.world();
    let Some(ty) = world
        .rules()
        .building(kind)
        .filter(|_| can_start(world, kind))
    else {
        stop(&mut mode);
        return;
    };
    if keys.clear_just_pressed(KeyCode::Escape) || buttons.clear_just_pressed(MouseButton::Right) {
        stop(&mut mode);
        info!("placement cancelled");
        return;
    }
    let under = pointer
        .pick
        .terrain
        .map(|hit| origin_under(Vec2::new(hit.point.x, hit.point.z), (ty.width, ty.height)));
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    if ty.wall {
        if !alt && buttons.clear_just_pressed(MouseButton::Left) {
            drag.0 = under.map(|tile| (tile, tile));
        }
        if let (Some((start, _)), Some(tile)) = (drag.0, under) {
            drag.0 = Some((start, tile));
        }
        let tiles = match drag.0 {
            Some((from, to)) => wall_line(from, to),
            None => under.into_iter().collect(),
        };
        let ghosts = wall_ghosts(sim.world(), kind, &tiles);
        if drag.0.is_some() && !buttons.pressed(MouseButton::Left) {
            buttons.clear_just_released(MouseButton::Left);
            drag.0 = None;
            let refused = ghosts.iter().filter(|g| g.verdict.is_err()).count();
            if refused > 0 {
                info!(
                    "{refused} of {} wall segments cannot be built",
                    ghosts.len()
                );
            }
            pending
                .0
                .extend((ghosts.iter()).filter(|g| g.verdict.is_ok()).map(|g| {
                    Command::PlaceBuilding {
                        owner: LOCAL_PLAYER,
                        kind,
                        origin: g.origin,
                    }
                }));
        }
        preview.set_if_neq(Preview(ghosts));
        return;
    }
    let current = under.map(|origin| ghost(sim.world(), kind, origin));
    preview.set_if_neq(Preview(current.into_iter().collect()));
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
            *mode = CursorMode::Select;
            preview.set_if_neq(Preview(Vec::new()));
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
    let world = sim.world();
    let wall = world.rules().building(screen.kind).is_some_and(|t| t.wall);
    let current = match screen.to {
        Some(to) if wall => wall_ghosts(world, screen.kind, &wall_line(screen.origin, to)),
        _ => vec![ghost(world, screen.kind, screen.origin)],
    };
    if !*logged {
        *logged = true;
        for ghost in &current {
            info!("--ghost at {:?}: {:?}", ghost.origin, ghost.verdict);
        }
    }
    preview.set_if_neq(Preview(current));
}

/// The ghost's mesh (a unit cube) and its two materials.
#[derive(Resource)]
struct GhostAssets {
    mesh: Handle<Mesh>,
    ok: Handle<StandardMaterial>,
    bad: Handle<StandardMaterial>,
}

/// One ghost box; there are as many as the longest preview so far needed.
#[derive(Component)]
struct GhostBox;

fn ghost_box(assets: &GhostAssets) -> impl Bundle {
    (
        Name::new("placement ghost"),
        GhostBox,
        Mesh3d(assets.mesh.clone()),
        MeshMaterial3d(assets.bad.clone()),
        Transform::default(),
        Visibility::Hidden,
        NotShadowCaster,
    )
}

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
        mesh: meshes.add(Cuboid::new(1.0, 1.0, 1.0)),
        ok: material(GHOST_OK),
        bad: material(GHOST_BAD),
    };
    commands.spawn(ghost_box(&assets));
    commands.insert_resource(assets);
}

/// Places a ghost box over each previewed footprint, coloured by its verdict; hides the
/// boxes left over, and adds boxes when the preview has more ghosts than there are.
fn draw_ghost(
    mut commands: Commands,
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
    let mut shown = preview.0.iter();
    for (mut transform, mut visibility, mut material) in &mut ghosts {
        let Some(ghost) = shown.next() else {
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
    // Shown from the next frame on.
    for _ in shown {
        commands.spawn(ghost_box(&assets));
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
        // Enough for a few walls, not a long line.
        world.set_credits(PlayerId(0), 200);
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

    /// What a click on a ready building (or a wall) in the panel does. Produces `kind` at the
    /// yard first if it is not ready yet (in a fresh world, with credits to pay for it).
    fn start_placing(app: &mut App, kind: BuildingKind) {
        let sim = app.world().resource::<Sim>();
        if !can_start(sim.world(), kind) {
            let mut world = sim.world().clone();
            world.set_credits(LOCAL_PLAYER, 100_000);
            let yard = world.buildings()[0].id;
            world.step(&[Command::Queue {
                player: LOCAL_PLAYER,
                producer: yard,
                item: game_core::Item::Building(kind),
            }]);
            while !can_start(&world, kind) {
                world.step(&[]);
            }
            app.insert_resource(Sim::new(world, 0));
        }
        *app.world_mut().resource_mut::<CursorMode>() = CursorMode::Place(kind);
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
        let refinery = BuildingKind(1);
        start_placing(&mut app, refinery);

        // Too far from the yard: red, and a click does nothing.
        aim(&mut app, 12.0, 12.5);
        app.update();
        let preview = app.world().resource::<Preview>().0[0];
        assert_eq!(preview.verdict, Err(Refusal::Rule(PlaceError::TooFar)));
        click(&mut app, MouseButton::Left);
        assert!(app.world().resource::<PendingCommands>().0.is_empty());
        assert!(app.world().resource::<CursorMode>().placing().is_some());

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
        assert_eq!(app.world().resource::<CursorMode>().placing(), None);
        assert!(app.world().resource::<Preview>().0.is_empty());
    }

    #[test]
    fn placing_ends_when_the_building_is_no_longer_ready() {
        let mut app = app();
        let plant = BuildingKind(2);
        start_placing(&mut app, plant);
        app.update();
        assert_eq!(app.world().resource::<CursorMode>().placing(), Some(plant));
        // Cancelled from the panel: nothing is ready to place any more.
        let mut sim = app.world_mut().resource_mut::<Sim>();
        let yard = sim.world().buildings()[0].id;
        sim.step(&[Command::Cancel {
            player: LOCAL_PLAYER,
            producer: yard,
            item: game_core::Item::Building(plant),
        }]);
        app.update();
        assert_eq!(*app.world().resource::<CursorMode>(), CursorMode::Select);
        assert!(app.world().resource::<Preview>().0.is_empty());
    }

    #[test]
    fn wall_lines_run_along_the_axis_dragged_most() {
        assert_eq!(wall_line((3, 4), (3, 4)), [(3, 4)]);
        assert_eq!(wall_line((3, 4), (6, 5)), [(3, 4), (4, 4), (5, 4), (6, 4)]);
        assert_eq!(wall_line((3, 4), (2, 1)), [(3, 4), (3, 3), (3, 2), (3, 1)]);
        assert_eq!(wall_line((3, 4), (1, 6)), [(3, 4), (2, 4), (1, 4)], "a tie");
    }

    fn press(app: &mut App, down: bool) {
        let mut buttons = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        buttons.clear();
        if down {
            buttons.press(MouseButton::Left);
        } else {
            buttons.release(MouseButton::Left);
        }
        app.update();
    }

    fn wall_kind(app: &App) -> BuildingKind {
        let sim = app.world().resource::<Sim>();
        sim.world()
            .rules()
            .building_kind("wall")
            .expect("shipped wall")
    }

    #[test]
    fn dragging_a_wall_line_places_each_segment_that_passes() {
        let mut app = app();
        let wall = wall_kind(&app);
        {
            let sim = app.world().resource::<Sim>();
            assert!(can_start(sim.world(), wall), "the yard makes walls");
        }
        start_placing(&mut app, wall);
        // The yard covers (2..5, 2..5). Press west of it at (0, 7), drag east to (13, 8):
        // a line along row 7 from x = 0 to 13.
        aim(&mut app, 0.5, 7.5);
        press(&mut app, true);
        aim(&mut app, 13.5, 8.2);
        app.update();
        let preview = app.world().resource::<Preview>().0.clone();
        assert_eq!(preview.len(), 14);
        assert!(preview.iter().all(|g| g.origin.1 == 7 && g.kind == wall));
        // Every segment reaches the base through the ones before it; the start money pays.
        let rules = app.world().resource::<Sim>().world().rules().clone();
        let cost = rules.building(wall).unwrap().recipe.unwrap().cost;
        let credits = app.world().resource::<Sim>().world().credits(LOCAL_PLAYER);
        let affordable = usize::try_from(credits / cost).unwrap();
        let ok = preview.iter().filter(|g| g.verdict.is_ok()).count();
        assert!(affordable > 2 && affordable < 14, "{affordable}");
        assert_eq!(ok, affordable, "{preview:?}");
        assert!(app.world().resource::<PendingCommands>().0.is_empty());

        press(&mut app, false);
        let sent = app.world().resource::<PendingCommands>().0.clone();
        let expected: Vec<Command> = (0..i32::try_from(ok).unwrap())
            .map(|x| Command::PlaceBuilding {
                owner: LOCAL_PLAYER,
                kind: wall,
                origin: (x, 7),
            })
            .collect();
        assert_eq!(sent, expected);
        // Still placing walls, ready for the next line.
        assert_eq!(app.world().resource::<CursorMode>().placing(), Some(wall));
        assert_eq!(app.world().resource::<WallDrag>().0, None);
    }

    #[test]
    fn wall_ghosts_count_the_segments_before_them_and_the_credits() {
        let mut app = app();
        let wall = wall_kind(&app);
        let sim = app.world_mut().resource_mut::<Sim>();
        let world = sim.world();
        let cost = world.rules().building(wall).unwrap().recipe.unwrap().cost;
        // Far from the base: red, however long the line.
        let far = wall_ghosts(world, wall, &wall_line((10, 12), (14, 12)));
        assert!(
            far.iter()
                .all(|g| g.verdict == Err(Refusal::Rule(PlaceError::TooFar)))
        );
        // Across the yard: the tiles on it are red, the ones after it green again.
        let across = wall_ghosts(world, wall, &wall_line((0, 3), (7, 3)));
        let verdicts: Vec<bool> = across.iter().map(|g| g.verdict.is_ok()).collect();
        assert_eq!(
            verdicts,
            [true, true, false, false, false, true, true, true]
        );
        // Only as many as the credits pay for.
        let credits = world.credits(LOCAL_PLAYER);
        let n = i32::try_from(credits / cost).unwrap();
        let long = wall_ghosts(world, wall, &wall_line((5, 6), (5 + n + 1, 6)));
        assert_eq!(
            long.iter().filter(|g| g.verdict.is_ok()).count(),
            usize::try_from(n).unwrap()
        );
        assert_eq!(long.last().unwrap().verdict, Err(Refusal::Credits));
    }

    #[test]
    fn esc_and_right_click_cancel_and_are_consumed() {
        let mut app = app();
        start_placing(&mut app, BuildingKind(2));
        aim(&mut app, 7.0, 3.5);
        app.update();
        assert_eq!(app.world().resource::<Preview>().0.len(), 1);
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.press(KeyCode::Escape);
        app.update();
        assert_eq!(app.world().resource::<CursorMode>().placing(), None);
        let keys = app.world().resource::<ButtonInput<KeyCode>>();
        assert!(
            !keys.just_pressed(KeyCode::Escape),
            "consumed: Esc does not quit"
        );

        start_placing(&mut app, BuildingKind(2));
        let mut buttons = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        buttons.press(MouseButton::Right);
        app.update();
        assert_eq!(app.world().resource::<CursorMode>().placing(), None);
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
