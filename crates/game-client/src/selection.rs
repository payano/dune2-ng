//! Selection and move orders (M1-13).
//!
//! - Left click selects the unit under the cursor; on empty ground it clears the selection.
//! - Left drag draws a box and selects the units inside it ([`Picker::box_select`]).
//! - Shift: a click toggles the unit, a box adds its units; clicking empty ground keeps the
//!   selection.
//! - Right click gives the selected units orders (`orders.rs`); moves go in a formation
//!   ([`formation`], [`move_orders`]): one move order per unit, each to its own slot.
//! - Alt with the left button turns the camera (`camera/mod.rs`), so it does not select.
//! - Only the local player's units ([`LOCAL_PLAYER`]) can be selected and ordered: clicking
//!   another player's unit counts as clicking the ground, and boxes skip them. Orders carry
//!   the player, and the sim ignores them for units it does not own.
//! - While a building is being placed (`placement.rs`) the mouse belongs to placement.
//!
//! Selected units get a ring on the ground. Screenshot mode can select with `--select`, a
//! fixed box ([`ScreenSelect`]), to check the box and the rings in an image.
//!
//! The selection is the player's view, not simulation state: it lives here, by [`UnitId`],
//! and only the orders it produces reach the sim.

use std::collections::BTreeSet;
use std::f32::consts::FRAC_PI_2;

use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use game_core::{Command, Order, UnitId, World};

use crate::build_panel::is_choosing_rally;
use crate::models::{Model, ModelKind};
use crate::picking::{Picker, Pointer};
use crate::placement::is_placing;
use crate::scenario::LOCAL_PLAYER;
use crate::sim::{self, Sim};
use crate::units::{UnitView, UnitsSet};

/// A press that moves less than this (logical pixels) is a click, more is a box.
pub const DRAG_THRESHOLD: f32 = 6.0;
/// Distance between formation slots, in tiles: a harvester's length and some room.
pub const SPACING: f32 = 1.25;
/// Ring colour and lift above the ground (world units).
const RING_COLOR: Color = Color::srgb(0.35, 1.0, 0.35);
const RING_LIFT: f32 = 0.04;
/// Inner radius of the ring as a share of its outer radius.
const RING_INNER: f32 = 0.84;
const BOX_BORDER: Color = Color::srgb(0.45, 1.0, 0.45);
const BOX_FILL: Color = Color::srgba(0.45, 1.0, 0.45, 0.12);

pub struct SelectionPlugin;

impl Plugin for SelectionPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Selection>()
            .init_resource::<SelectBox>()
            .add_systems(Startup, (spawn_ring_assets, spawn_box))
            .add_systems(
                Update,
                (
                    forget_missing,
                    select
                        .run_if(not(resource_exists::<ScreenSelect>))
                        .run_if(not(is_placing))
                        .run_if(not(is_choosing_rally)),
                    select_on_screen.run_if(resource_exists::<ScreenSelect>),
                    (draw_rings, draw_box),
                )
                    .chain()
                    .after(UnitsSet)
                    .after(crate::picking::PickingSet)
                    .after(crate::hud::HudInput),
            );
    }
}

/// The selected units.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection(pub BTreeSet<UnitId>);

/// The selection box on screen while dragging (logical pixels), if any.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct SelectBox(pub Option<Rect>);

/// Screenshot mode: a box (logical pixels) to select in, as if dragged; drawn as well.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct ScreenSelect(pub Rect);

/// Whether a press at `start` that is now at `now` has become a drag.
pub fn is_drag(start: Vec2, now: Vec2) -> bool {
    start.distance(now) > DRAG_THRESHOLD
}

/// A click on `hit` (or on no unit). Without Shift the unit becomes the selection (no unit:
/// nothing selected); with Shift it is toggled (no unit: unchanged).
pub fn click(selection: &mut BTreeSet<UnitId>, hit: Option<UnitId>, shift: bool) {
    match (hit, shift) {
        (Some(id), true) => {
            if !selection.remove(&id) {
                selection.insert(id);
            }
        }
        (Some(id), false) => {
            selection.clear();
            selection.insert(id);
        }
        (None, true) => {}
        (None, false) => selection.clear(),
    }
}

/// A box around `ids`: they become the selection, or with Shift are added to it.
pub fn select_box(
    selection: &mut BTreeSet<UnitId>,
    ids: impl IntoIterator<Item = UnitId>,
    shift: bool,
) {
    if !shift {
        selection.clear();
    }
    selection.extend(ids);
}

/// Slots for `units` (id and map position) ordered to `target` (map point, tile units): a
/// compact grid centred on the target, its rows across the direction of travel. Units keep
/// their places relative to each other: the front ones go to the front row, the left ones to
/// the left. Slots where `open` is false (impassable) move to the nearest open points of the
/// same grid; units without an open point within reach get no slot. One unit goes to the
/// target itself.
pub fn formation(
    units: &[(UnitId, Vec2)],
    target: Vec2,
    spacing: f32,
    open: impl Fn(Vec2) -> bool,
) -> Vec<(UnitId, Vec2)> {
    let n = units.len();
    if n == 0 {
        return Vec::new();
    }
    #[expect(clippy::cast_precision_loss, reason = "a handful of units")]
    let centroid = units.iter().map(|&(_, p)| p).sum::<Vec2>() / n as f32;
    // Forward and right in map coordinates (y south): north when there is no direction.
    let forward = (target - centroid).try_normalize().unwrap_or(Vec2::NEG_Y);
    let right = Vec2::new(-forward.y, forward.x);
    let at = |side: f32, ahead: f32| target + (right * side + forward * ahead) * spacing;

    // The grid: `cols` slots per row, the last row centred.
    let cols = n.isqrt() + usize::from(n.isqrt().pow(2) < n);
    let rows = n.div_ceil(cols);
    #[expect(clippy::cast_precision_loss, reason = "a handful of units")]
    let half = |count: usize| (count as f32 - 1.0) / 2.0;
    let mut slots: Vec<(f32, f32)> = Vec::with_capacity(n);
    for row in 0..rows {
        let count = if row + 1 == rows {
            n - cols * row
        } else {
            cols
        };
        for col in 0..count {
            #[expect(clippy::cast_precision_loss, reason = "a handful of units")]
            slots.push((col as f32 - half(count), half(rows) - row as f32));
        }
    }

    // Blocked slots: replaced by the nearest open points on the grid's lattice.
    let blocked = slots.iter().filter(|&&(s, a)| !open(at(s, a))).count();
    if blocked > 0 {
        slots.retain(|&(s, a)| open(at(s, a)));
        let (side_offset, ahead_offset) = (half(cols).fract(), half(rows).fract());
        #[expect(clippy::cast_possible_wrap, reason = "a handful of units")]
        let reach = cols as i32 + 3;
        let mut spare: Vec<(f32, f32)> = Vec::new();
        for j in -reach..=reach {
            for i in -reach..=reach {
                #[expect(clippy::cast_precision_loss, reason = "small grid")]
                let p = (i as f32 + side_offset, j as f32 + ahead_offset);
                if !slots.contains(&p) && open(at(p.0, p.1)) {
                    spare.push(p);
                }
            }
        }
        spare.sort_by(|a, b| {
            (a.0 * a.0 + a.1 * a.1)
                .total_cmp(&(b.0 * b.0 + b.1 * b.1))
                .then(b.1.total_cmp(&a.1))
                .then(a.0.total_cmp(&b.0))
        });
        slots.extend(spare.into_iter().take(blocked));
    }

    // Front to back in rows of `cols`, each row left to right; the units in the same order.
    let in_rows = |items: &mut Vec<(usize, f32, f32)>| {
        items.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.0.cmp(&b.0)));
        for row in items.chunks_mut(cols) {
            row.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        }
    };
    let mut slot_order: Vec<(usize, f32, f32)> = slots
        .iter()
        .enumerate()
        .map(|(i, &(s, a))| (i, s, a))
        .collect();
    in_rows(&mut slot_order);
    let mut unit_order: Vec<(usize, f32, f32)> = units
        .iter()
        .enumerate()
        .map(|(i, &(_, p))| (i, (p - centroid).dot(right), (p - centroid).dot(forward)))
        .collect();
    // Fewer slots than units: the units furthest back are left without one.
    in_rows(&mut unit_order);
    unit_order
        .iter()
        .zip(&slot_order)
        .map(|(&(unit, _, _), &(_, s, a))| (units[unit].0, at(s, a)))
        .collect()
}

/// Whether a map point is on a tile units can stand on, judged on the fixed-point position a
/// command would carry.
fn open_ground(world: &World) -> impl Fn(Vec2) -> bool + '_ {
    |p| {
        let (x, y) = sim::to_fx_vec(p).tile();
        world.map().is_passable(x, y)
    }
}

/// Whether `id` is a unit of the local player, the only ones that can be selected.
pub fn selectable(world: &World, id: UnitId) -> bool {
    world.unit(id).is_some_and(|u| u.owner == LOCAL_PLAYER)
}

/// The move orders for `selection` to `target`: one per unit of the local player, in id
/// order; queued after their current orders if `queue`, and then laid out from where the
/// units will be by then.
pub fn move_orders(
    world: &World,
    selection: &BTreeSet<UnitId>,
    target: Vec2,
    queue: bool,
) -> Vec<Command> {
    formation_orders(world, selection, target, queue, |_, slot| Order::Move(slot))
}

/// Like [`move_orders`], but each unit's order for its slot comes from `order` (unit id,
/// slot point in tile units).
pub fn formation_orders(
    world: &World,
    selection: &BTreeSet<UnitId>,
    target: Vec2,
    queue: bool,
    order: impl Fn(UnitId, game_core::FxVec) -> Order,
) -> Vec<Command> {
    let units: Vec<(UnitId, Vec2)> = selection
        .iter()
        .filter_map(|&id| {
            let unit = world.unit(id).filter(|u| u.owner == LOCAL_PLAYER)?;
            let from = if queue {
                crate::orders::route_end(world, id)?
            } else {
                sim::to_vec2(unit.pos)
            };
            Some((id, from))
        })
        .collect();
    let mut slots = formation(&units, target, SPACING, open_ground(world));
    slots.sort_by_key(|&(id, _)| id);
    slots
        .into_iter()
        .map(|(id, slot)| Command::Order {
            player: LOCAL_PLAYER,
            units: vec![id],
            order: order(id, sim::to_fx_vec(slot)),
            queue,
        })
        .collect()
}

/// Drops units that no longer exist from the selection (all of them for a new world, whose
/// ids start over).
fn forget_missing(
    sim: Res<Sim>,
    mut selection: ResMut<Selection>,
    mut generation: Local<Option<u32>>,
) {
    if generation.replace(sim.generation()) != Some(sim.generation()) {
        selection.set_if_neq(Selection::default());
    }
    let world = sim.world();
    if selection.0.iter().any(|&id| world.unit(id).is_none()) {
        selection.0.retain(|&id| world.unit(id).is_some());
    }
}

/// A left press in progress.
#[derive(Debug, Clone, Copy)]
struct Press {
    start: Vec2,
    last: Vec2,
    dragging: bool,
}

#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: one parameter per resource it reads"
)]
fn select(
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    pointer: Res<Pointer>,
    picker: Picker,
    sim: Res<Sim>,
    views: Query<&UnitView>,
    mut selection: ResMut<Selection>,
    mut shown: ResMut<SelectBox>,
    mut press: Local<Option<Press>>,
) {
    let world = sim.world();
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    if buttons.just_pressed(MouseButton::Left)
        && !alt
        && let Some(at) = pointer.cursor
    {
        *press = Some(Press {
            start: at,
            last: at,
            dragging: false,
        });
    }
    let Some(mut held) = *press else {
        return;
    };
    if let Some(at) = pointer.cursor {
        held.last = at;
    }
    held.dragging |= is_drag(held.start, held.last);
    shown.set_if_neq(SelectBox(
        held.dragging
            .then(|| Rect::from_corners(held.start, held.last)),
    ));
    if !buttons.pressed(MouseButton::Left) {
        if held.dragging {
            let ids = picker
                .box_select(held.start, held.last)
                .into_iter()
                .filter_map(|entity| views.get(entity).ok().map(|v| v.id))
                .filter(|&id| selectable(world, id));
            select_box(&mut selection.0, ids, shift);
        } else {
            let hit = pointer
                .pick
                .unit
                .and_then(|u| views.get(u.entity).ok().map(|v| v.id))
                .filter(|&id| selectable(world, id));
            click(&mut selection.0, hit, shift);
        }
        shown.set_if_neq(SelectBox(None));
        *press = None;
    } else {
        *press = Some(held);
    }
}

/// Screenshot mode: selects what [`ScreenSelect`]'s box holds, every frame (units get their
/// bounds a frame after they spawn), and shows the box.
fn select_on_screen(
    screen: Res<ScreenSelect>,
    picker: Picker,
    sim: Res<Sim>,
    views: Query<&UnitView>,
    mut selection: ResMut<Selection>,
    mut shown: ResMut<SelectBox>,
    mut logged: Local<usize>,
) {
    let rect = screen.0;
    let ids = picker
        .box_select(rect.min, rect.max)
        .into_iter()
        .filter_map(|entity| views.get(entity).ok().map(|v| v.id))
        .filter(|&id| selectable(sim.world(), id));
    let mut next = BTreeSet::new();
    select_box(&mut next, ids, false);
    if next.len() != *logged {
        *logged = next.len();
        info!("--select box {rect:?}: {} units", next.len());
    }
    selection.set_if_neq(Selection(next));
    shown.set_if_neq(SelectBox(Some(rect)));
}

/// The selection ring's mesh (a flat annulus of radius 1) and material.
#[derive(Resource)]
struct RingAssets {
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
}

/// A ring under a selected unit. Not a child of the unit's model: everything under a model
/// counts toward its picking bounds.
#[derive(Component)]
struct SelectionRing(UnitId);

/// Ring radius for each model, in tiles.
fn ring_radius(kind: ModelKind) -> f32 {
    match kind {
        ModelKind::Tank => 0.62,
        ModelKind::Harvester => 0.78,
    }
}

fn spawn_ring_assets(
    mut commands: Commands,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let (Some(mut meshes), Some(mut materials)) = (meshes, materials) else {
        return;
    };
    commands.insert_resource(RingAssets {
        mesh: meshes.add(Annulus::new(RING_INNER, 1.0).mesh().resolution(40)),
        material: materials.add(StandardMaterial {
            base_color: RING_COLOR,
            unlit: true,
            ..default()
        }),
    });
}

/// The ring under a unit placed at `unit`: on the ground, tilted with it.
fn ring_transform(unit: &Transform, radius: f32) -> Transform {
    Transform {
        translation: unit.translation + unit.rotation * Vec3::Y * RING_LIFT,
        // The annulus lies in the XY plane facing +Z; turned to lie flat facing up.
        rotation: unit.rotation * Quat::from_rotation_x(-FRAC_PI_2),
        scale: Vec3::splat(radius),
    }
}

/// One ring per selected unit, following it.
fn draw_rings(
    mut commands: Commands,
    selection: Res<Selection>,
    assets: Option<Res<RingAssets>>,
    views: Query<(&UnitView, &Model, &Transform)>,
    mut rings: Query<(Entity, &SelectionRing, &mut Transform), Without<UnitView>>,
) {
    let Some(assets) = assets else {
        return;
    };
    let mut ringed = Vec::new();
    for (entity, ring, _) in &rings {
        if selection.0.contains(&ring.0) {
            ringed.push(ring.0);
        } else {
            commands.entity(entity).despawn();
        }
    }
    ringed.sort_unstable();
    for (view, model, transform) in &views {
        if selection.0.contains(&view.id) && ringed.binary_search(&view.id).is_err() {
            commands.spawn((
                Name::new("selection ring"),
                SelectionRing(view.id),
                Mesh3d(assets.mesh.clone()),
                MeshMaterial3d(assets.material.clone()),
                ring_transform(transform, ring_radius(model.kind)),
                NotShadowCaster,
            ));
        }
    }
    if rings.is_empty() {
        return;
    }
    // Follow the units (sorted for lookup by id).
    let mut placed: Vec<(UnitId, Transform, f32)> = views
        .iter()
        .map(|(v, m, t)| (v.id, *t, ring_radius(m.kind)))
        .collect();
    placed.sort_unstable_by_key(|p| p.0);
    for (_, ring, mut transform) in &mut rings {
        if let Ok(i) = placed.binary_search_by_key(&ring.0, |p| p.0) {
            *transform = ring_transform(&placed[i].1, placed[i].2);
        }
    }
}

/// The selection box on screen.
#[derive(Component)]
struct BoxNode;

fn spawn_box(mut commands: Commands) {
    commands.spawn((
        Name::new("selection box"),
        BoxNode,
        Node {
            position_type: PositionType::Absolute,
            border: UiRect::all(px(1.0)),
            display: Display::None,
            ..default()
        },
        BorderColor::all(BOX_BORDER),
        BackgroundColor(BOX_FILL),
    ));
}

fn draw_box(shown: Res<SelectBox>, mut node: Single<&mut Node, With<BoxNode>>) {
    if !shown.is_changed() {
        return;
    }
    match shown.0 {
        Some(rect) => {
            node.display = Display::Flex;
            node.left = px(rect.min.x);
            node.top = px(rect.min.y);
            node.width = px(rect.width());
            node.height = px(rect.height());
        }
        None => node.display = Display::None,
    }
}

#[cfg(test)]
mod tests {
    use game_core::{FxVec, Map, PlayerId, Terrain};

    use super::*;

    fn ids(list: &[u32]) -> BTreeSet<UnitId> {
        list.iter().map(|&i| UnitId(i)).collect()
    }

    #[test]
    fn small_moves_are_clicks() {
        let start = Vec2::new(100.0, 100.0);
        assert!(!is_drag(start, start));
        assert!(!is_drag(start, start + Vec2::new(4.0, -4.0)));
        assert!(is_drag(start, start + Vec2::new(7.0, 0.0)));
        assert!(is_drag(start, start - Vec2::new(5.0, 5.0)));
    }

    #[test]
    fn clicks_replace_toggle_and_clear() {
        let mut sel = ids(&[1, 2]);
        click(&mut sel, Some(UnitId(3)), false);
        assert_eq!(sel, ids(&[3]));
        click(&mut sel, Some(UnitId(1)), true);
        assert_eq!(sel, ids(&[1, 3]));
        click(&mut sel, Some(UnitId(3)), true);
        assert_eq!(sel, ids(&[1]));
        click(&mut sel, None, true);
        assert_eq!(sel, ids(&[1]));
        click(&mut sel, None, false);
        assert!(sel.is_empty());
    }

    #[test]
    fn boxes_replace_or_add() {
        let mut sel = ids(&[1]);
        select_box(&mut sel, [UnitId(4), UnitId(5)], true);
        assert_eq!(sel, ids(&[1, 4, 5]));
        select_box(&mut sel, [UnitId(2)], false);
        assert_eq!(sel, ids(&[2]));
        select_box(&mut sel, [], false);
        assert!(sel.is_empty());
    }

    fn line(n: u32, from: Vec2) -> Vec<(UnitId, Vec2)> {
        (0..n)
            .map(|i| (UnitId(i), from + Vec2::new(i as f32, 0.0)))
            .collect()
    }

    #[test]
    fn one_unit_goes_to_the_target() {
        let units = line(1, Vec2::new(3.0, 3.0));
        let target = Vec2::new(10.3, 20.7);
        assert_eq!(
            formation(&units, target, 1.0, |_| true),
            [(UnitId(0), target)]
        );
    }

    #[test]
    fn a_compact_grid_of_distinct_slots_around_the_target() {
        for n in 1..=16 {
            let units = line(n, Vec2::new(0.0, 40.0));
            let target = Vec2::new(20.0, 10.0);
            let slots = formation(&units, target, 1.0, |_| true);
            assert_eq!(slots.len(), n as usize);
            let got: BTreeSet<UnitId> = slots.iter().map(|s| s.0).collect();
            assert_eq!(got.len(), n as usize, "every unit once");
            for (i, a) in slots.iter().enumerate() {
                for b in &slots[i + 1..] {
                    assert!(a.1.distance(b.1) > 0.99, "n {n}: {a:?} {b:?}");
                }
            }
            let centre = slots.iter().map(|s| s.1).sum::<Vec2>() / n as f32;
            assert!(centre.distance(target) < 0.5, "n {n}: centre {centre}");
            let side = (n as f32).sqrt().ceil();
            for s in &slots {
                assert!(s.1.distance(target) <= side * 0.75 + 0.01, "n {n}: {s:?}");
            }
        }
    }

    #[test]
    fn rows_face_the_direction_of_travel_and_keep_left_and_right() {
        // Four units in a row west to east, sent north: a 2×2 grid; the western two take
        // the western slots.
        let units = line(4, Vec2::new(10.0, 30.0));
        let target = Vec2::new(11.5, 10.0);
        let slots = formation(&units, target, 1.0, |_| true);
        let at = |id: u32| slots.iter().find(|s| s.0 == UnitId(id)).unwrap().1;
        assert!(at(0).x < at(1).x || at(0).x < at(3).x);
        assert!(at(0).x < target.x && at(3).x > target.x);
        // Rows across the direction of travel (north): two distinct y values.
        let mut ys: Vec<f32> = slots.iter().map(|s| s.1.y).collect();
        ys.sort_by(f32::total_cmp);
        ys.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        assert_eq!(ys.len(), 2, "{slots:?}");
    }

    #[test]
    fn blocked_slots_move_to_open_ground_nearby() {
        let units = line(9, Vec2::new(0.0, 0.0));
        let target = Vec2::new(20.5, 20.5);
        // A wall: everything east of x = 20.6 is blocked.
        let open = |p: Vec2| p.x < 20.6;
        let slots = formation(&units, target, 1.0, open);
        assert_eq!(slots.len(), 9);
        for (i, a) in slots.iter().enumerate() {
            assert!(open(a.1), "{a:?}");
            for b in &slots[i + 1..] {
                assert!(a.1.distance(b.1) > 0.99);
            }
            assert!(a.1.distance(target) < 4.0, "{a:?}");
        }
    }

    #[test]
    fn nowhere_to_go_means_no_orders() {
        let units = line(3, Vec2::ZERO);
        assert!(formation(&units, Vec2::new(9.0, 9.0), 1.0, |_| false).is_empty());
        assert!(formation(&[], Vec2::ZERO, 1.0, |_| true).is_empty());
    }

    #[test]
    fn orders_are_one_move_per_unit_to_open_tiles() {
        let mut map = Map::new(16, 16);
        map.set_terrain(8, 8, Terrain::Mountain);
        let rules = game_data::load_shipped_rules().expect("shipped data");
        let tank = rules.unit_kind("tank").unwrap();
        let mut world = World::new(rules, map, 0);
        for i in 0..5 {
            world.spawn_unit(LOCAL_PLAYER, tank, FxVec::tile_center(i, 1));
        }
        let theirs = world.spawn_unit(PlayerId(1), tank, FxVec::tile_center(6, 1));
        assert!(selectable(&world, UnitId(0)) && !selectable(&world, theirs));
        assert!(!selectable(&world, UnitId(99)));
        let selection = ids(&[0, 2, 3, 4, 5, 99]);
        let orders = move_orders(&world, &selection, Vec2::new(8.5, 8.5), false);
        assert_eq!(
            orders.len(),
            4,
            "unknown ids and other players' units get no order"
        );
        let mut seen = Vec::new();
        for order in &orders {
            let Command::Order {
                player,
                units,
                order: Order::Move(target),
                queue: false,
            } = order
            else {
                panic!("{order:?}");
            };
            assert_eq!(*player, LOCAL_PLAYER);
            assert_eq!(units.len(), 1);
            let (x, y) = target.tile();
            assert!(world.map().is_passable(x, y), "{order:?}");
            seen.push(units[0]);
        }
        assert_eq!(seen, [UnitId(0), UnitId(2), UnitId(3), UnitId(4)]);
    }

    #[test]
    fn rings_lie_flat_under_the_unit() {
        let unit = Transform::from_xyz(3.0, 1.0, 4.0).with_rotation(Quat::from_rotation_y(1.0));
        let ring = ring_transform(&unit, 0.6);
        let up = ring.rotation * Vec3::Z;
        assert!(up.distance(Vec3::Y) < 1e-5, "{up}");
        assert!((ring.translation - Vec3::new(3.0, 1.0 + RING_LIFT, 4.0)).length() < 1e-5);
    }
}
