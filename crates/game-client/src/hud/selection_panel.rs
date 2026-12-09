//! The selection panel, bottom centre: what is selected. Hidden with nothing selected.
//!
//! - One unit: its type and owner's state: a harvester's load (also as a bar) and job, or
//!   whether the unit is moving.
//! - Several: how many, and a button per type with its count. Left click on a type keeps only
//!   that type selected; Shift+click drops it from the selection.

use std::collections::BTreeSet;

use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use game_core::{Job, UnitId, UnitKind, World};

use super::display_name;
use super::style::{BUTTON_BG, BUTTON_HOVER, DIM, MARGIN, PANEL_BG, TEXT, TRACK, set_text, text};
use super::{HudBlock, HudInputSet, HudPanelsSet, counted, minimap};
use crate::input::selection::Selection;
use crate::sim::Sim;

const WIDTH: f32 = 300.0;
const CARGO: Color = Color::srgb(0.16, 0.68, 0.64);

pub struct SelectionPanelPlugin;

impl Plugin for SelectionPanelPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn).add_systems(
            Update,
            (
                input.in_set(HudInputSet).in_set(HudPanelsSet),
                refresh.after(HudInputSet),
            ),
        );
    }
}

/// The selected units' types and how many of each, in type order.
pub fn groups(world: &World, selection: &BTreeSet<UnitId>) -> Vec<(UnitKind, usize)> {
    let mut groups: Vec<(UnitKind, usize)> = Vec::new();
    for unit in selection.iter().filter_map(|&id| world.unit(id)) {
        match groups.binary_search_by_key(&unit.kind, |g| g.0) {
            Ok(i) => groups[i].1 += 1,
            Err(i) => groups.insert(i, (unit.kind, 1)),
        }
    }
    groups
}

/// A click on the `kind` button: only units of that kind stay selected, or with `shift`
/// they leave the selection.
pub fn narrow(world: &World, selection: &mut BTreeSet<UnitId>, kind: UnitKind, shift: bool) {
    selection.retain(|&id| world.unit(id).is_some_and(|u| (u.kind == kind) != shift));
}

/// The type name of `kind`.
fn unit_name(world: &World, kind: UnitKind) -> String {
    world
        .rules()
        .unit(kind)
        .map_or_else(|| "?".into(), |t| display_name(&t.name))
}

/// What one selected unit is doing: a harvester's load and job, else moving or idle.
pub fn detail(world: &World, id: UnitId) -> String {
    let Some(unit) = world.unit(id) else {
        return String::new();
    };
    let moving = unit.target.is_some();
    let Some(harvest) = unit.harvest else {
        return if moving { "Moving" } else { "Idle" }.into();
    };
    let capacity = world
        .rules()
        .unit(unit.kind)
        .and_then(|t| t.harvester)
        .map_or(0, |h| h.capacity);
    let job = match harvest.job {
        Job::Gather if moving => "driving to ore",
        Job::Gather => "harvesting",
        Job::Return(_) => "returning to refinery",
        Job::Unload(_) => "unloading",
        Job::Rest(_) => "waiting: no ore in reach",
        Job::Manual if moving => "moving (ordered)",
        Job::Manual => "stopped",
    };
    format!("Ore {}/{capacity} - {job}", harvest.cargo)
}

/// A harvester's load as a share of its capacity; `None` for other units.
pub fn cargo(world: &World, id: UnitId) -> Option<f32> {
    let unit = world.unit(id)?;
    let harvest = unit.harvest?;
    let capacity = world.rules().unit(unit.kind)?.harvester?.capacity;
    #[expect(clippy::cast_precision_loss, reason = "a bar")]
    Some(harvest.cargo as f32 / capacity.max(1) as f32)
}

#[derive(Component)]
struct PanelRoot;
#[derive(Component)]
struct Title;
#[derive(Component)]
struct Detail;
#[derive(Component)]
struct CargoTrack;
#[derive(Component)]
struct CargoFill;
#[derive(Component)]
struct Groups;
#[derive(Component, Clone, Copy)]
struct GroupButton(UnitKind);

fn spawn(mut commands: Commands) {
    let left = MARGIN * 2.0 + minimap::SIZE as f32 + minimap::PADDING * 2.0;
    commands.spawn((
        Name::new("selection panel"),
        PanelRoot,
        HudBlock,
        Node {
            position_type: PositionType::Absolute,
            left: px(left),
            bottom: px(MARGIN),
            width: px(WIDTH),
            flex_direction: FlexDirection::Column,
            row_gap: px(6.0),
            padding: UiRect::all(px(8.0)),
            display: Display::None,
            ..default()
        },
        BackgroundColor(PANEL_BG),
        children![
            (Title, text("", 16.0, TEXT)),
            (Detail, text("", 13.0, DIM)),
            (
                CargoTrack,
                Node {
                    height: px(6.0),
                    ..default()
                },
                BackgroundColor(TRACK),
                children![(
                    CargoFill,
                    Node {
                        width: percent(0.0),
                        height: percent(100.0),
                        ..default()
                    },
                    BackgroundColor(CARGO),
                )],
            ),
            (
                Groups,
                Node {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: px(4.0),
                    row_gap: px(4.0),
                    ..default()
                },
            ),
        ],
    ));
}

fn input(
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    sim: Res<Sim>,
    mut selection: ResMut<Selection>,
    groups: Query<(&Hovered, &GroupButton)>,
) {
    if !buttons.just_pressed(MouseButton::Left) {
        return;
    }
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    if let Some((_, button)) = groups.iter().find(|(h, _)| h.0) {
        narrow(sim.world(), &mut selection.0, button.0, shift);
    }
}

#[expect(
    clippy::type_complexity,
    reason = "one disjoint query per part of the panel"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: one parameter per part it updates"
)]
fn refresh(
    mut commands: Commands,
    sim: Res<Sim>,
    selection: Res<Selection>,
    mut root: Single<&mut Node, (With<PanelRoot>, Without<CargoTrack>, Without<CargoFill>)>,
    mut texts: ParamSet<(
        Single<&mut Text, With<Title>>,
        Single<&mut Text, With<Detail>>,
    )>,
    mut track: Single<&mut Node, (With<CargoTrack>, Without<CargoFill>, Without<PanelRoot>)>,
    mut fill: Single<&mut Node, (With<CargoFill>, Without<CargoTrack>, Without<PanelRoot>)>,
    group_box: Single<Entity, With<Groups>>,
    mut buttons: Query<(&GroupButton, &Hovered, &mut BackgroundColor)>,
    mut shown: Local<Vec<(UnitKind, usize)>>,
) {
    let world = sim.world();
    let now = groups(world, &selection.0);
    let display = if now.is_empty() {
        Display::None
    } else {
        Display::Flex
    };
    if root.display != display {
        root.display = display;
    }
    let total: usize = now.iter().map(|g| g.1).sum();
    let single = (total == 1)
        .then(|| {
            selection
                .0
                .iter()
                .copied()
                .find(|&id| world.unit(id).is_some())
        })
        .flatten();
    let title = match (single, now.first()) {
        (Some(_), Some(&(kind, _))) => unit_name(world, kind),
        _ => format!("{total} units"),
    };
    set_text(&mut texts.p0(), title);
    set_text(
        &mut texts.p1(),
        single.map_or_else(String::new, |id| detail(world, id)),
    );
    let load = single.and_then(|id| cargo(world, id));
    let track_display = if load.is_some() {
        Display::Flex
    } else {
        Display::None
    };
    if track.display != track_display {
        track.display = track_display;
    }
    let width = percent(load.unwrap_or(0.0).clamp(0.0, 1.0) * 100.0);
    if fill.width != width {
        fill.width = width;
    }

    // The type buttons, for several units; rebuilt when the counts change.
    let wanted = if single.is_some() { Vec::new() } else { now };
    if *shown != wanted {
        commands.entity(*group_box).despawn_children();
        for &(kind, count) in &wanted {
            let label = counted(&unit_name(world, kind), count);
            commands.entity(*group_box).with_child((
                GroupButton(kind),
                Hovered::default(),
                Node {
                    padding: UiRect::axes(px(8.0), px(3.0)),
                    ..default()
                },
                BackgroundColor(BUTTON_BG),
                children![text(label, 13.0, TEXT)],
            ));
        }
        *shown = wanted;
    }
    for (_, hovered, mut background) in &mut buttons {
        background.set_if_neq(BackgroundColor(if hovered.0 {
            BUTTON_HOVER
        } else {
            BUTTON_BG
        }));
    }
}

#[cfg(test)]
mod tests {
    use game_core::{Map, PlayerId, Terrain};

    use super::*;

    fn world() -> (World, UnitKind, UnitKind) {
        let rules = game_data::load_shipped_rules().expect("shipped data");
        let tank = rules.unit_kind("tank").unwrap();
        let harvester = rules.unit_kind("harvester").unwrap();
        let mut map = Map::new(8, 8);
        for y in 0..8 {
            for x in 0..8 {
                map.set_terrain(x, y, Terrain::Sand);
            }
        }
        let mut world = World::new(rules, map, 0);
        for (i, kind) in [tank, harvester, tank, tank].into_iter().enumerate() {
            let x = i32::try_from(i).unwrap();
            world.spawn_unit(PlayerId(0), kind, game_core::FxVec::tile_center(x, 1));
        }
        (world, tank, harvester)
    }

    fn all() -> BTreeSet<UnitId> {
        (0..4).map(UnitId).collect()
    }

    #[test]
    fn groups_count_each_type_in_type_order() {
        let (world, tank, harvester) = world();
        let mut expected = vec![(tank, 3), (harvester, 1)];
        expected.sort();
        assert_eq!(groups(&world, &all()), expected);
        let mut with_missing = all();
        with_missing.insert(UnitId(99));
        assert_eq!(groups(&world, &with_missing), expected);
        assert!(groups(&world, &BTreeSet::new()).is_empty());
    }

    #[test]
    fn a_type_button_keeps_or_drops_that_type() {
        let (world, tank, harvester) = world();
        let mut selection = all();
        narrow(&world, &mut selection, harvester, false);
        assert_eq!(selection, [UnitId(1)].into());
        let mut selection = all();
        narrow(&world, &mut selection, harvester, true);
        assert_eq!(selection, [UnitId(0), UnitId(2), UnitId(3)].into());
        let _ = tank;
    }

    #[test]
    fn details_tell_what_a_unit_does() {
        let (world, _, _) = world();
        assert_eq!(detail(&world, UnitId(0)), "Idle");
        let harvester = detail(&world, UnitId(1));
        assert!(harvester.starts_with("Ore 0/"), "{harvester}");
        assert_eq!(cargo(&world, UnitId(1)), Some(0.0));
        assert_eq!(cargo(&world, UnitId(0)), None);
        assert_eq!(detail(&world, UnitId(42)), "");
    }
}
