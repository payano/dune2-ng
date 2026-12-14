//! Production panel: the local player's queues, in the heads-up interface's
//! bottom-right corner (credits, power and base level are in its top bar).
//!
//! One section per producer building of the local player (construction yard, factory), each
//! with a button per item it makes ([`items`]). A button shows the item's name, cost and state
//! ([`status`](mod@status)): how many are queued, the progress of the one in production (also as a
//! bar), *waiting for money*, *low power*, or *ready* for a building that waits to be placed; an
//! idle building's button shows the power it supplies or uses. The yard lists the upgrade to the
//! next base level (#30) like any item.
//!
//! A locked item (one that needs a higher base level, or an upgrade whose buildings are
//! missing: [`game_core::World::lock`]) is greyed out and says why instead of its state.
//!
//! - Left click on a button queues one more ([`Command::Queue`]); on a ready building it
//!   starts placing it ([`crate::input::placement`]); on a locked item it does nothing. Walls
//!   are never queued: their button starts placing them at once, a line at a time, each
//!   segment paid when it is placed.
//! - Right click on a button cancels the last one queued ([`Command::Cancel`]), with a refund.
//! - *Rally* in a section header: left click, then left click on the ground sets the
//!   producer's rally point ([`Command::SetRally`]); right click (or Esc) while choosing
//!   cancels, right click on the button clears the point. Rally points show as flags
//!   (`rally`).
//!
//! Clicks on the panel never reach the map: it is a [`HudBlock`], and its input runs in
//! [`HudPanelsSet`], before the interface consumes the clicks.

pub mod items;
mod rally;
pub mod status;

use bevy::ecs::system::SystemParam;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use game_core::{BuildingId, Command, Item, Rules};

pub use self::items::{
    Action, Layout, is_wall, item_name, layout, left_click, lock_note, power_note, shown_lock,
};
pub use self::status::{Status, status};
use super::style::{self, BUTTON_BG, BUTTON_HOVER, DIM, MARGIN, PANEL_BG, TEXT};
use super::{HudBlock, HudInputSet, HudPanelsSet, display_name};
use crate::input::{CursorInputSet, CursorMode};
use crate::picking::PickingSet;
use crate::sim::LOCAL_PLAYER;
use crate::sim::{PendingCommands, Sim};

const BUTTON_READY: Color = Color::srgba(0.16, 0.42, 0.2, 0.95);
const BUTTON_ACTIVE: Color = Color::srgba(0.45, 0.38, 0.12, 0.95);
/// A locked item's button: darker than an idle one, so it reads as out of reach.
const BUTTON_LOCKED: Color = Color::srgba(0.11, 0.11, 0.12, 0.95);
/// A locked item's name and cost.
const LOCKED_TEXT: Color = Color::srgb(0.45, 0.45, 0.44);
const BAR: Color = Color::srgb(0.4, 0.85, 1.0);
/// Width of an item button, logical pixels: wide enough for the longest word of a name and a
/// four-digit cost ("Construction 2500").
const BUTTON_WIDTH: f32 = 148.0;
/// Height of an item button whose name fits on one line, logical pixels.
const BUTTON_MIN_HEIGHT: f32 = 42.0;
/// Least space between an item's name and its cost, logical pixels.
const COST_GAP: f32 = 6.0;
/// Item buttons per row.
const COLUMNS: usize = 4;

/// The build panel: what each producer can make, its queue and its rally point.
pub(super) struct BuildPanelPlugin;

impl Plugin for BuildPanelPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, (spawn_panel, rally::spawn_flag_assets))
            .add_systems(
                Update,
                (
                    (sync_sections, panel_input)
                        .chain()
                        .in_set(HudInputSet)
                        .in_set(HudPanelsSet),
                    rally::rally_input.in_set(CursorInputSet).after(PickingSet),
                    (refresh_buttons, rally::draw_flags).after(CursorInputSet),
                ),
            );
    }
}

/// The panel's root node.
#[derive(Component)]
struct PanelRoot;

/// Holds the producer sections; rebuilt when the producers or what they make change.
#[derive(Component)]
struct Sections;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct ItemButton {
    producer: BuildingId,
    item: Item,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct RallyButton(BuildingId);

/// The line of an [`ItemButton`] with its name and cost.
#[derive(Component)]
struct LabelLine;

/// The name or the cost of an [`ItemButton`]: greyed out while the item is locked.
#[derive(Component)]
struct Label;

/// The status line of an [`ItemButton`] (its second text).
#[derive(Component)]
struct StatusText;

/// The progress bar of an [`ItemButton`].
#[derive(Component)]
struct ProgressBar;

fn spawn_panel(mut commands: Commands) {
    commands.spawn((
        Name::new("production panel"),
        PanelRoot,
        HudBlock,
        Node {
            position_type: PositionType::Absolute,
            right: px(MARGIN),
            bottom: px(MARGIN),
            flex_direction: FlexDirection::Column,
            row_gap: px(6.0),
            padding: UiRect::all(px(8.0)),
            ..default()
        },
        BackgroundColor(PANEL_BG),
        children![(
            Sections,
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(8.0),
                ..default()
            },
        ),],
    ));
}

/// Rebuilds the sections when the layout changes (a producer built, a base level reached, or
/// a new world).
fn sync_sections(
    mut commands: Commands,
    sim: Res<Sim>,
    sections: Single<Entity, With<Sections>>,
    mut shown: Local<Option<Layout>>,
) {
    let world = sim.world();
    let now = layout(world, LOCAL_PLAYER);
    if shown.as_ref() == Some(&now) {
        return;
    }
    let rules = world.rules();
    commands.entity(*sections).despawn_children();
    for (producer, items) in &now {
        let title = world
            .building(*producer)
            .and_then(|b| rules.building(b.kind))
            .map_or_else(String::new, |t| display_name(&t.name));
        let section = commands
            .spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(4.0),
                ..default()
            })
            .with_children(|section| {
                section
                    .spawn(Node {
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        column_gap: px(10.0),
                        ..default()
                    })
                    .with_children(|header| {
                        header.spawn(style::text(title, 15.0, DIM));
                        header.spawn((
                            RallyButton(*producer),
                            Hovered::default(),
                            Node {
                                padding: UiRect::axes(px(8.0), px(2.0)),
                                ..default()
                            },
                            BackgroundColor(BUTTON_BG),
                            children![style::text("Rally", 13.0, TEXT)],
                        ));
                    });
                // Explicit rows rather than `FlexWrap`: with a fractional display scale the
                // wrap point can differ from the width the panel was sized for, and a wrapped
                // row then hangs below the panel, off the screen.
                for chunk in items.chunks(COLUMNS) {
                    section
                        .spawn(Node {
                            flex_direction: FlexDirection::Row,
                            column_gap: px(4.0),
                            flex_shrink: 0.0,
                            ..default()
                        })
                        .with_children(|row| {
                            for &item in chunk {
                                spawn_item_button(row, rules, *producer, item);
                            }
                        });
                }
            })
            .id();
        commands.entity(*sections).add_child(section);
    }
    *shown = Some(now);
}

fn spawn_item_button(
    row: &mut ChildSpawnerCommands,
    rules: &Rules,
    producer: BuildingId,
    item: Item,
) {
    let cost = rules.recipe(item).map_or(0, |r| r.cost);
    row.spawn((
        ItemButton { producer, item },
        Hovered::default(),
        Node {
            width: px(BUTTON_WIDTH),
            min_width: px(BUTTON_WIDTH),
            // At least: a long name ("Construction yard") wraps onto a second line, and the
            // button grows with it (its row with it) instead of pushing the status out.
            min_height: px(BUTTON_MIN_HEIGHT),
            flex_shrink: 0.0,
            flex_direction: FlexDirection::Column,
            padding: UiRect::axes(px(6.0), px(3.0)),
            ..default()
        },
        BackgroundColor(BUTTON_BG),
    ))
    .with_children(|button| {
        button
            .spawn((
                LabelLine,
                Node {
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    ..default()
                },
            ))
            .with_children(|line| {
                line.spawn((Label, style::text(item_name(rules, item), 13.0, TEXT)));
                // The cost keeps its width; the name wraps instead.
                line.spawn((
                    Label,
                    style::text(cost.to_string(), 13.0, DIM),
                    Node {
                        flex_shrink: 0.0,
                        margin: UiRect::left(px(COST_GAP)),
                        ..default()
                    },
                ));
            });
        button.spawn((StatusText, style::text("", 12.0, DIM)));
        button.spawn((
            ProgressBar,
            Node {
                position_type: PositionType::Absolute,
                left: px(0.0),
                bottom: px(0.0),
                height: px(4.0),
                width: percent(0.0),
                ..default()
            },
            BackgroundColor(BAR),
        ));
    });
}

/// Clicks on the panel: queue, place, cancel, rally. Consumes the mouse buttons while the
/// cursor is over the panel, so the map does not see them.
fn panel_input(
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    sim: Res<Sim>,
    root: Single<&Hovered, With<PanelRoot>>,
    items: Query<(&Hovered, &ItemButton)>,
    rallies: Query<(&Hovered, &RallyButton)>,
    mut mode: ResMut<CursorMode>,
    mut pending: ResMut<PendingCommands>,
) {
    // The root's hover covers everything in the panel.
    if !root.0 {
        return;
    }
    let left = buttons.clear_just_pressed(MouseButton::Left);
    let right = buttons.clear_just_pressed(MouseButton::Right);
    let world = sim.world();
    for (hovered, button) in &items {
        if !hovered.0 {
            continue;
        }
        if left {
            match left_click(world, button.producer, button.item) {
                Action::Place(kind) => *mode = CursorMode::Place(kind),
                Action::Send(command) => pending.0.push(command),
                Action::Nothing => {}
            }
        }
        if right && !is_wall(world.rules(), button.item) {
            pending.0.push(Command::Cancel {
                player: LOCAL_PLAYER,
                producer: button.producer,
                item: button.item,
            });
        }
    }
    for (hovered, button) in &rallies {
        if !hovered.0 {
            continue;
        }
        if left {
            *mode = CursorMode::Rally(button.0);
        }
        if right {
            if mode.rally().is_some() {
                *mode = CursorMode::Select;
            }
            pending.0.push(Command::SetRally {
                player: LOCAL_PLAYER,
                producer: button.0,
                rally: None,
            });
        }
    }
}

/// The parts inside an item button that [`refresh_buttons`] writes.
#[derive(SystemParam)]
struct ButtonParts<'w, 's> {
    statuses: Query<'w, 's, &'static mut Text, With<StatusText>>,
    bars: Query<'w, 's, &'static mut Node, With<ProgressBar>>,
    lines: Query<'w, 's, &'static Children, With<LabelLine>>,
    labels: Query<'w, 's, &'static mut TextColor, With<Label>>,
}

impl ButtonParts<'_, '_> {
    /// Writes one button's status line, progress bar and label colours.
    fn write(&mut self, children: &Children, status_line: String, fill: f32, locked: bool) {
        for child in children {
            if let Ok(mut text) = self.statuses.get_mut(*child) {
                style::set_text(&mut text, status_line.clone());
            }
            if let Ok(mut node) = self.bars.get_mut(*child) {
                let width = percent(fill * 100.0);
                if node.width != width {
                    node.width = width;
                }
            }
            if let Ok(line) = self.lines.get(*child) {
                for (i, label) in line.iter().enumerate() {
                    if let Ok(mut colour) = self.labels.get_mut(label) {
                        // The name first, then the cost.
                        let normal = if i == 0 { TEXT } else { DIM };
                        colour.set_if_neq(TextColor(if locked { LOCKED_TEXT } else { normal }));
                    }
                }
            }
        }
    }
}

/// Texts, bars and colours of the buttons, from the world each frame.
fn refresh_buttons(
    sim: Res<Sim>,
    mode: Res<CursorMode>,
    mut items: Query<
        (&ItemButton, &Hovered, &Children, &mut BackgroundColor),
        Without<RallyButton>,
    >,
    mut rallies: Query<(&RallyButton, &Hovered, &mut BackgroundColor), Without<ItemButton>>,
    mut parts: ButtonParts,
) {
    let world = sim.world();
    let rules = world.rules();
    let money = world.credits(LOCAL_PLAYER);
    let low_power = world.power(LOCAL_PLAYER).is_short();
    for (button, hovered, children, mut background) in &mut items {
        let Some(building) = world.building(button.producer) else {
            continue;
        };
        let state = status(rules, &building.production, button.item, money, low_power);
        let lock = shown_lock(world, LOCAL_PLAYER, button.producer, button.item);
        let colour = match state {
            _ if lock.is_some() => BUTTON_LOCKED,
            Status::Ready { .. } => BUTTON_READY,
            _ if hovered.0 => BUTTON_HOVER,
            _ => BUTTON_BG,
        };
        background.set_if_neq(BackgroundColor(colour));
        let line = match (lock, state) {
            (Some(lock), _) => lock_note(rules, lock),
            (None, Status::Idle) if is_wall(rules, button.item) => "drag a line".to_string(),
            (None, Status::Idle) => power_note(rules, button.item),
            (None, _) => state.text(),
        };
        parts.write(children, line, state.fill(), lock.is_some());
    }
    for (button, hovered, mut background) in &mut rallies {
        let colour = if mode.rally() == Some(button.0) {
            BUTTON_ACTIVE
        } else if hovered.0 {
            BUTTON_HOVER
        } else {
            BUTTON_BG
        };
        background.set_if_neq(BackgroundColor(colour));
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use game_core::{BaseLevel, Map, PlayerId, Terrain, World};

    use super::*;

    /// A rock map with a yard for the local player and one for player 1; the local player has
    /// credits to spare.
    pub(super) fn world() -> World {
        let rules = game_data::load_shipped_rules().expect("shipped data");
        let mut map = Map::new(16, 16);
        for y in 0..16 {
            for x in 0..16 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        let mut world = World::new(rules, map, 0);
        let yard = world.rules().building_kind("construction_yard").unwrap();
        world.spawn_building(LOCAL_PLAYER, yard, (2, 2)).unwrap();
        world.spawn_building(PlayerId(1), yard, (10, 10)).unwrap();
        world.set_credits(LOCAL_PLAYER, 5000);
        world
    }

    /// [`world`] with the buildings the base level upgrades need standing beside the yard.
    pub(super) fn yard_with_level_buildings() -> World {
        let mut world = world();
        for (name, at) in [("refinery", (6, 2)), ("factory", (2, 6))] {
            let kind = world.rules().building_kind(name).unwrap();
            world.spawn_building(LOCAL_PLAYER, kind, at).unwrap();
        }
        world
    }

    /// An app with the panel built for `world`: its sections synced and its buttons refreshed.
    fn app(world: World) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(Sim::new(world, 0))
            .init_resource::<CursorMode>()
            .init_resource::<PendingCommands>()
            .init_resource::<ButtonInput<MouseButton>>()
            .add_systems(Startup, spawn_panel)
            .add_systems(Update, (sync_sections, refresh_buttons).chain());
        app.update();
        // The first update spawns the buttons with its commands; the second refreshes them.
        app.update();
        app
    }

    /// The button of `item`: its entity.
    fn button(app: &mut App, item: Item) -> Entity {
        let mut buttons = app.world_mut().query::<(Entity, &ItemButton)>();
        buttons
            .iter(app.world())
            .find(|(_, b)| b.item == item)
            .map(|(e, _)| e)
            .expect("the item has a button")
    }

    /// The status line, name colour and background of `item`'s button.
    fn shown(app: &mut App, item: Item) -> (String, Color, Color) {
        let entity = button(app, item);
        let world = app.world();
        let children = world.get::<Children>(entity).unwrap();
        let mut status = None;
        let mut name = None;
        for child in children {
            if let Some(text) = world.get::<Text>(*child) {
                status = Some(text.0.clone());
            }
            if let Some(line) = world.get::<Children>(*child) {
                name = world.get::<TextColor>(line[0]).map(|c| c.0);
            }
        }
        let background = world.get::<BackgroundColor>(entity).unwrap().0;
        (status.unwrap(), name.unwrap(), background)
    }

    #[test]
    fn a_locked_item_is_greyed_out_with_its_reason() {
        let mut app = app(world());
        let (line, name, background) = shown(&mut app, Item::BaseLevel(BaseLevel(2)));
        assert_eq!(line, "needs a Refinery");
        assert_eq!(name, LOCKED_TEXT);
        assert_eq!(background, BUTTON_LOCKED);

        let rules = app.world().resource::<Sim>().world().rules().clone();
        let plant = Item::Building(rules.building_kind("power_plant").unwrap());
        let (line, name, background) = shown(&mut app, plant);
        assert_eq!(line, "+100 power");
        assert_eq!(name, TEXT);
        assert_eq!(background, BUTTON_BG);
    }

    #[test]
    fn a_unit_above_the_base_level_says_which_level_it_needs() {
        let mut app = app(yard_with_level_buildings());
        let rules = app.world().resource::<Sim>().world().rules().clone();
        let lancer = Item::Unit(rules.unit_kind("lancer").unwrap());
        let (line, name, _) = shown(&mut app, lancer);
        assert_eq!(line, "needs base level 2");
        assert_eq!(name, LOCKED_TEXT);
        let (line, _, background) = shown(&mut app, Item::BaseLevel(BaseLevel(2)));
        assert_eq!(line, "", "the upgrade is open: idle, no note");
        assert_eq!(background, BUTTON_BG);
    }

    /// Left-clicks `item`'s button with the cursor over it; returns the commands sent.
    fn click(app: &mut App, item: Item) -> Vec<Command> {
        let entity = button(app, item);
        app.world_mut().entity_mut(entity).insert(Hovered(true));
        let mut root = app.world_mut().query_filtered::<Entity, With<PanelRoot>>();
        let root = root.single(app.world()).unwrap();
        app.world_mut().entity_mut(root).insert(Hovered(true));
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        app.world_mut().run_system_once(panel_input).unwrap();
        app.world_mut().entity_mut(entity).insert(Hovered(false));
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .reset_all();
        std::mem::take(&mut app.world_mut().resource_mut::<PendingCommands>().0)
    }

    #[test]
    fn clicking_a_locked_item_queues_nothing() {
        let mut app = app(world());
        assert_eq!(click(&mut app, Item::BaseLevel(BaseLevel(2))), []);
        let rules = app.world().resource::<Sim>().world().rules().clone();
        let plant = Item::Building(rules.building_kind("power_plant").unwrap());
        assert_eq!(
            click(&mut app, plant),
            [Command::Queue {
                player: LOCAL_PLAYER,
                producer: BuildingId(0),
                item: plant,
            }]
        );
    }
}
