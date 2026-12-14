//! Selection.
//!
//! - Left click selects the unit under the cursor; on empty ground it clears the selection.
//! - Left drag draws a box and selects the units inside it ([`Picker::box_select`]).
//! - Shift: a click toggles the unit, a box adds its units; clicking empty ground keeps the
//!   selection.
//! - Right click gives the selected units orders ([`orders`](super::orders)); moves go in a
//!   formation ([`formation`](super::formation)): one move order per unit, each to its own
//!   slot.
//! - Alt with the left button turns the camera (`camera/mod.rs`), so it does not select.
//! - Only the local player's units ([`LOCAL_PLAYER`]) can be selected and ordered: clicking
//!   another player's unit counts as clicking the ground, and boxes skip them. Orders carry
//!   the player, and the sim ignores them for units it does not own.
//! - While a building is being placed ([`placement`](crate::input::placement)) the mouse belongs to
//!   placement.
//!
//! Selected units get a ring on the ground. Screenshot mode can select with `--select`, a
//! fixed box ([`ShotSelect`]), to check the box and the rings in an image.
//!
//! The selection is the player's view, not simulation state: it lives here, by [`UnitId`],
//! and only the orders it produces reach the sim.

use std::collections::BTreeSet;
use std::f32::consts::FRAC_PI_2;

use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use game_core::{UnitId, World};

use super::{CursorInputSet, cursor_free};
use crate::models::Model;
use crate::picking::{Picker, Pointer};
use crate::sim::LOCAL_PLAYER;
use crate::sim::Sim;
use crate::view::units::{UnitView, UnitsSet};

/// A press that moves less than this (logical pixels) is a click, more is a box.
pub const DRAG_THRESHOLD: f32 = 6.0;
/// Ring colour and lift above the ground (world units).
const RING_COLOR: Color = Color::srgb(0.35, 1.0, 0.35);
const RING_LIFT: f32 = 0.04;
/// Inner radius of the ring as a share of its outer radius.
const RING_INNER: f32 = 0.84;
const BOX_BORDER: Color = Color::srgb(0.45, 1.0, 0.45);
const BOX_FILL: Color = Color::srgba(0.45, 1.0, 0.45, 0.12);

/// Selects units and buildings, and draws the rings under them.
pub(super) struct SelectionPlugin;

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
                        .run_if(not(resource_exists::<ShotSelect>))
                        .run_if(cursor_free),
                    select_on_screen.run_if(resource_exists::<ShotSelect>),
                    (draw_rings, draw_box),
                )
                    .chain()
                    .after(UnitsSet)
                    .after(crate::picking::PickingSet)
                    .after(crate::hud::HudInputSet)
                    .after(CursorInputSet),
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
pub struct ShotSelect(pub Rect);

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

/// Whether `id` is a unit of the local player, the only ones that can be selected.
pub fn selectable(world: &World, id: UnitId) -> bool {
    world.unit(id).is_some_and(|u| u.owner == LOCAL_PLAYER)
}

/// Drops units that no longer exist from the selection (all of them for a new world, whose
/// ids start over).
fn forget_missing(
    sim: Res<Sim>,
    mut selection: ResMut<Selection>,
    mut generation: Local<Option<u32>>,
) {
    if sim.world_replaced(&mut generation) {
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

/// Screenshot mode: selects what [`ShotSelect`]'s box holds, every frame (units get their
/// bounds a frame after they spawn), and shows the box.
fn select_on_screen(
    screen: Res<ShotSelect>,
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
                ring_transform(transform, model.ring),
                NotShadowCaster,
            ));
        }
    }
    if rings.is_empty() {
        return;
    }
    // Follow the units (sorted for lookup by id).
    let mut placed: Vec<(UnitId, Transform, f32)> =
        views.iter().map(|(v, m, t)| (v.id, *t, m.ring)).collect();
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

    #[test]
    fn rings_lie_flat_under_the_unit() {
        let unit = Transform::from_xyz(3.0, 1.0, 4.0).with_rotation(Quat::from_rotation_y(1.0));
        let ring = ring_transform(&unit, 0.6);
        let up = ring.rotation * Vec3::Z;
        assert!(up.distance(Vec3::Y) < 1e-5, "{up}");
        assert!((ring.translation - Vec3::new(3.0, 1.0 + RING_LIFT, 4.0)).length() < 1e-5);
    }
}
