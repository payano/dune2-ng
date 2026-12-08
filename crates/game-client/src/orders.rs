//! Orders (M2-12): smart right-click, Shift-queued orders and waypoint markers.
//!
//! - **Right click** orders the selected units by what is under the cursor ([`smart_orders`]):
//!   - an enemy unit: move to it ([`Intent::Attack`]; a real attack order comes with combat,
//!     M3-02);
//!   - one of the player's refineries: harvesters unload there ([`Order::Unload`]);
//!   - ore: harvesters harvest there ([`Order::Harvest`]), each on its own ore tile near the
//!     click;
//!   - anything else: move there in formation.
//!
//!   Units an order does not fit (a tank told to harvest) move there in formation instead.
//! - **Shift** queues the order after the units' current ones (the sim's [`Command::Order`]
//!   with `queue`). A queued formation is laid out from where the units will be by then.
//! - **Waypoint markers**: the planned route of every selected unit with queued orders (all
//!   selected units while Shift is held): a line from the unit through each order's point,
//!   with a marker per point in the order's colour.
//! - A right click flashes a marker in the colour of what was ordered.
//!
//! Screenshot mode can give orders with `--order` ([`ScreenOrders`]) to show the markers.

use std::collections::BTreeSet;

use bevy::prelude::*;
use game_core::{Command, Order, UnitId, World};

use crate::build_panel::is_choosing_rally;
use crate::picking::Pointer;
use crate::placement::is_placing;
use crate::scenario::LOCAL_PLAYER;
use crate::selection::{Selection, move_orders};
use crate::sim::{self, PendingCommands, Sim};
use crate::terrain::STEP_HEIGHT;
use crate::units::UnitView;

/// How long a right click's marker shows, in seconds.
const FLASH_SECONDS: f32 = 0.5;
/// Markers hover this far over the ground (world units).
const LIFT: f32 = 0.08;
/// Ore tiles further than this (tiles, along x or y) from a harvest click are not used.
const ORE_REACH: i32 = 4;

pub struct OrdersPlugin;

impl Plugin for OrdersPlugin {
    fn build(&self, app: &mut App) {
        app.init_gizmo_group::<OrderGizmos>()
            .init_resource::<Flash>()
            .add_systems(Startup, configure_gizmos)
            .add_systems(
                Update,
                (
                    right_click
                        .run_if(not(is_placing))
                        .run_if(not(is_choosing_rally))
                        .after(crate::picking::PickingSet)
                        .after(crate::hud::HudInput),
                    give_screen_orders.run_if(resource_exists::<ScreenOrders>),
                    draw_routes,
                    draw_flash,
                )
                    .chain(),
            );
    }
}

/// What a right click ordered, for its marker colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    Move,
    Harvest,
    Unload,
    Attack,
}

impl Intent {
    fn color(self) -> Color {
        match self {
            Intent::Move => Color::srgb(0.4, 1.0, 0.4),
            Intent::Harvest => Color::srgb(0.3, 0.95, 0.9),
            Intent::Unload => Color::srgb(1.0, 0.75, 0.2),
            Intent::Attack => Color::srgb(1.0, 0.25, 0.2),
        }
    }

    fn of(order: Order) -> Intent {
        match order {
            Order::Move(_) => Intent::Move,
            Order::Harvest(_) => Intent::Harvest,
            Order::Unload(_) => Intent::Unload,
        }
    }
}

/// Lines and markers for orders, drawn over everything so terrain never hides them.
#[derive(Default, Reflect, GizmoConfigGroup)]
struct OrderGizmos;

fn configure_gizmos(mut store: ResMut<GizmoConfigStore>) {
    let (config, _) = store.config_mut::<OrderGizmos>();
    config.depth_bias = -1.0;
    config.line.width = 2.5;
}

/// The orders for a right click at map point `point` (tile units) on `unit` (if the cursor
/// is on one) with `selection` selected; `queue` with Shift. Only the local player's units are
/// ordered. Returns what was ordered (for the marker) and the commands; none if nothing
/// selected can be ordered there.
pub fn smart_orders(
    world: &World,
    selection: &BTreeSet<UnitId>,
    point: Vec2,
    unit: Option<UnitId>,
    queue: bool,
) -> (Intent, Vec<Command>) {
    let own: BTreeSet<UnitId> = selection
        .iter()
        .copied()
        .filter(|&id| world.unit(id).is_some_and(|u| u.owner == LOCAL_PLAYER))
        .collect();
    let harvesters: Vec<UnitId> = own
        .iter()
        .copied()
        .filter(|&id| world.unit(id).is_some_and(|u| u.harvest.is_some()))
        .collect();
    let order = |units: Vec<UnitId>, order| Command::Order {
        player: LOCAL_PLAYER,
        units,
        order,
        queue,
    };

    // On an enemy: go there (attack orders come with combat).
    if let Some(target) = unit.and_then(|id| world.unit(id))
        && target.owner != LOCAL_PLAYER
    {
        let at = sim::to_vec2(target.pos);
        return (Intent::Attack, move_orders(world, &own, at, queue));
    }

    let (x, y) = sim::to_fx_vec(point).tile();
    let mut commands = Vec::new();
    let intent = if !harvesters.is_empty()
        && let Some(refinery) = world.building_at(x, y).filter(|b| {
            b.owner == LOCAL_PLAYER && world.rules().building(b.kind).is_some_and(|t| t.refinery)
        }) {
        commands.push(order(harvesters.clone(), Order::Unload(refinery.id)));
        Intent::Unload
    } else if !harvesters.is_empty() && world.map().get(x, y).is_some_and(|t| t.ore > 0) {
        let tiles = ore_near(world, (x, y), harvesters.len());
        for (&id, &tile) in harvesters.iter().zip(tiles.iter().cycle()) {
            commands.push(order(vec![id], Order::Harvest(tile)));
        }
        Intent::Harvest
    } else {
        return (Intent::Move, move_orders(world, &own, point, queue));
    };
    let others: BTreeSet<UnitId> = own
        .into_iter()
        .filter(|id| !harvesters.contains(id))
        .collect();
    commands.extend(move_orders(world, &others, point, queue));
    (intent, commands)
}

/// Up to `n` ore tiles nearest `tile` (within [`ORE_REACH`]), nearest first, ties north
/// then west; `tile` itself if it has ore.
fn ore_near(world: &World, (cx, cy): (i32, i32), n: usize) -> Vec<(i32, i32)> {
    let mut tiles: Vec<(i32, i32)> = (cy - ORE_REACH..=cy + ORE_REACH)
        .flat_map(|y| (cx - ORE_REACH..=cx + ORE_REACH).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            world
                .map()
                .get(x, y)
                .is_some_and(|t| t.ore > 0 && world.map().is_passable(x, y))
        })
        .collect();
    tiles.sort_by_key(|&(x, y)| ((x - cx).pow(2) + (y - cy).pow(2), y, x));
    tiles.truncate(n.max(1));
    if tiles.is_empty() {
        tiles.push((cx, cy));
    }
    tiles
}

/// The points a unit's route passes, in tile units: where it is, then each order's point
/// (the current order's, then the queued ones'), skipping orders whose point is gone.
pub fn route(world: &World, id: UnitId) -> Vec<(Vec2, Intent)> {
    let Some(unit) = world.unit(id) else {
        return Vec::new();
    };
    let mut points = vec![(sim::to_vec2(unit.pos), Intent::Move)];
    // The current order (a harvester's own trips are none).
    if let Some(order) = unit.order
        && let Some(p) = order.point(world)
    {
        points.push((sim::to_vec2(p), Intent::of(order)));
    }
    for order in &unit.queue {
        if let Some(p) = order.point(world) {
            points.push((sim::to_vec2(p), Intent::of(*order)));
        }
    }
    points
}

/// The last point of `id`'s route: where it will be once its orders are done.
pub fn route_end(world: &World, id: UnitId) -> Option<Vec2> {
    route(world, id).last().map(|&(p, _)| p)
}

/// A right click's marker.
#[derive(Resource, Default)]
struct Flash(Option<(Vec2, Intent, f32)>);

#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: one parameter per resource it reads"
)]
fn right_click(
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time<Real>>,
    pointer: Res<Pointer>,
    sim: Res<Sim>,
    selection: Res<Selection>,
    views: Query<&UnitView>,
    mut pending: ResMut<PendingCommands>,
    mut flash: ResMut<Flash>,
) {
    if !buttons.just_pressed(MouseButton::Right) || selection.0.is_empty() {
        return;
    }
    let Some(hit) = pointer.pick.terrain else {
        return;
    };
    let point = Vec2::new(hit.point.x, hit.point.z);
    let unit = pointer
        .pick
        .unit
        .and_then(|u| views.get(u.entity).ok().map(|v| v.id));
    let queue = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let world = sim.world();
    let (intent, commands) = smart_orders(world, &selection.0, point, unit, queue);
    if commands.is_empty() {
        return;
    }
    let at = unit
        .and_then(|id| world.unit(id))
        .map_or(point, |u| sim::to_vec2(u.pos));
    flash.0 = Some((at, intent, time.elapsed_secs()));
    pending.0.extend(commands);
}

/// Screenshot mode (`--order`): map points to right-click, in turn, with the local player's
/// units selected; all but the first are queued. Given once the selection is made.
#[derive(Resource, Debug, Clone)]
pub struct ScreenOrders(pub Vec<Vec2>);

fn give_screen_orders(
    mut commands: Commands,
    orders: Res<ScreenOrders>,
    sim: Res<Sim>,
    selection: Res<Selection>,
    mut pending: ResMut<PendingCommands>,
) {
    if selection.0.is_empty() {
        return;
    }
    for (i, &point) in orders.0.iter().enumerate() {
        let (intent, given) = smart_orders(sim.world(), &selection.0, point, None, i > 0);
        info!("--order {point}: {intent:?}, {} commands", given.len());
        pending.0.extend(given);
    }
    commands.remove_resource::<ScreenOrders>();
}

/// A map point (tile units) as a world position just over the ground.
fn lifted(world: &World, p: Vec2) -> Vec3 {
    Vec3::new(
        p.x,
        sim::ground_steps(world, p.x, p.y) * STEP_HEIGHT + LIFT,
        p.y,
    )
}

fn draw_routes(
    keys: Res<ButtonInput<KeyCode>>,
    sim: Res<Sim>,
    selection: Res<Selection>,
    mut gizmos: Gizmos<OrderGizmos>,
) {
    let world = sim.world();
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    for &id in &selection.0 {
        let queued = world.unit(id).is_some_and(|u| !u.queue.is_empty());
        if !queued && !shift {
            continue;
        }
        let points = route(world, id);
        for pair in points.windows(2) {
            let (a, b) = (lifted(world, pair[0].0), lifted(world, pair[1].0));
            gizmos.line(a, b, pair[1].1.color().with_alpha(0.7));
        }
        for &(p, intent) in &points[1..] {
            marker(&mut gizmos, lifted(world, p), 0.22, intent.color());
        }
    }
}

/// A flat ring with a cross, lying on the ground at `at`.
fn marker(gizmos: &mut Gizmos<OrderGizmos>, at: Vec3, radius: f32, color: Color) {
    let flat = Isometry3d::new(at, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2));
    gizmos.circle(flat, radius, color).resolution(16);
    let r = radius * 0.5;
    gizmos.line(at - Vec3::X * r, at + Vec3::X * r, color);
    gizmos.line(at - Vec3::Z * r, at + Vec3::Z * r, color);
}

fn draw_flash(
    time: Res<Time<Real>>,
    sim: Res<Sim>,
    mut flash: ResMut<Flash>,
    mut gizmos: Gizmos<OrderGizmos>,
) {
    let Some((at, intent, start)) = flash.0 else {
        return;
    };
    let age = time.elapsed_secs() - start;
    if age > FLASH_SECONDS {
        flash.0 = None;
        return;
    }
    let t = age / FLASH_SECONDS;
    let color = intent.color().with_alpha(1.0 - t);
    let at = lifted(sim.world(), at);
    // Shrinks onto the point.
    marker(&mut gizmos, at, 0.6 - 0.4 * t, color);
}

#[cfg(test)]
mod tests {
    use game_core::{Map, PlayerId, Terrain};

    use super::*;

    /// A 24×12 sand map: rock at x < 6 with a refinery of player 0 at (1, 1) and a yard at
    /// (1, 6); ore around (14, 6); player 0's tank and two harvesters, and an enemy tank.
    fn world() -> (World, [UnitId; 4]) {
        let rules = game_data::load_shipped_rules().expect("shipped data");
        let mut map = Map::new(24, 12);
        for y in 0..12 {
            for x in 0..6 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        for y in 5..8 {
            for x in 13..16 {
                map.set_ore(x, y, 100);
            }
        }
        let mut world = World::new(rules, map, 0);
        let kind = |n: &str| world.rules().unit_kind(n).unwrap();
        let (tank, harvester) = (kind("tank"), kind("harvester"));
        let yard = world.rules().building_kind("construction_yard").unwrap();
        let refinery = world.rules().building_kind("refinery").unwrap();
        world.spawn_building(PlayerId(0), refinery, (1, 1)).unwrap();
        world.spawn_building(PlayerId(0), yard, (1, 6)).unwrap();
        let ids = [
            world.spawn_unit(PlayerId(0), tank, game_core::FxVec::tile_center(8, 3)),
            world.spawn_unit(PlayerId(0), harvester, game_core::FxVec::tile_center(9, 3)),
            world.spawn_unit(PlayerId(0), harvester, game_core::FxVec::tile_center(10, 3)),
            world.spawn_unit(PlayerId(1), tank, game_core::FxVec::tile_center(20, 9)),
        ];
        (world, ids)
    }

    fn orders(commands: &[Command]) -> Vec<(Vec<UnitId>, Order, bool)> {
        commands
            .iter()
            .map(|c| match c {
                Command::Order {
                    player,
                    units,
                    order,
                    queue,
                } => {
                    assert_eq!(*player, LOCAL_PLAYER);
                    (units.clone(), *order, *queue)
                }
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn right_click_on_ore_sends_harvesters_to_distinct_ore_and_moves_the_rest() {
        let (world, [tank, h1, h2, _]) = world();
        let all = BTreeSet::from([tank, h1, h2]);
        let (intent, commands) = smart_orders(&world, &all, Vec2::new(14.5, 6.5), None, false);
        assert_eq!(intent, Intent::Harvest);
        let given = orders(&commands);
        assert_eq!(given[0], (vec![h1], Order::Harvest((14, 6)), false));
        let Order::Harvest(second) = given[1].1 else {
            panic!("{given:?}");
        };
        assert_ne!(second, (14, 6));
        assert!(world.map().get(second.0, second.1).unwrap().ore > 0);
        assert_eq!(given[2].0, [tank]);
        assert!(matches!(given[2].1, Order::Move(_)));
        assert_eq!(given.len(), 3);
    }

    #[test]
    fn right_click_on_a_refinery_sends_harvesters_to_unload() {
        let (world, [tank, h1, h2, _]) = world();
        let refinery = world.building_at(2, 2).unwrap().id;
        let all = BTreeSet::from([tank, h1, h2]);
        let (intent, commands) = smart_orders(&world, &all, Vec2::new(2.5, 2.0), None, true);
        assert_eq!(intent, Intent::Unload);
        let given = orders(&commands);
        assert_eq!(given[0], (vec![h1, h2], Order::Unload(refinery), true));
        // The tank moves next to it, queued too.
        assert!(given[1..].iter().all(|(u, o, q)| {
            u == &[tank]
                && *q
                && matches!(o, Order::Move(p) if world.map().is_passable(p.tile().0, p.tile().1))
        }));
        // The yard is no refinery: a plain move.
        let (intent, _) = smart_orders(&world, &all, Vec2::new(2.5, 7.5), None, false);
        assert_eq!(intent, Intent::Move);
        // Without harvesters, ore is just ground.
        let tanks = BTreeSet::from([tank]);
        let (intent, _) = smart_orders(&world, &tanks, Vec2::new(14.5, 6.5), None, false);
        assert_eq!(intent, Intent::Move);
    }

    #[test]
    fn right_click_on_an_enemy_heads_for_it_and_foreign_units_get_no_orders() {
        let (world, [tank, _, _, enemy]) = world();
        let (intent, commands) = smart_orders(
            &world,
            &BTreeSet::from([tank, enemy]),
            Vec2::new(3.0, 3.0),
            Some(enemy),
            false,
        );
        assert_eq!(intent, Intent::Attack);
        let given = orders(&commands);
        assert_eq!(given.len(), 1);
        assert_eq!(
            given[0].1,
            Order::Move(game_core::FxVec::tile_center(20, 9))
        );
    }

    #[test]
    fn routes_run_through_the_current_and_queued_orders() {
        let (mut world, [tank, h1, _, _]) = world();
        let (a, b) = (Vec2::new(8.5, 8.5), Vec2::new(12.5, 9.5));
        let all = BTreeSet::from([tank]);
        let mut commands = smart_orders(&world, &all, a, None, false).1;
        commands.extend(smart_orders(&world, &all, b, None, true).1);
        world.step(&commands);
        let points: Vec<Vec2> = route(&world, tank).iter().map(|p| p.0).collect();
        assert_eq!(points.len(), 3);
        assert_eq!(&points[1..], [a, b]);
        assert_eq!(route_end(&world, tank), Some(b));
        // A harvester on its own trips has no route beyond itself.
        assert_eq!(route(&world, h1).len(), 1);
    }
}
