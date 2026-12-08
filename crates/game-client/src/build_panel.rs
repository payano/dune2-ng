//! Production panel (M2-07): the local player's queues, until the heads-up interface (M2-09)
//! replaces it.
//!
//! A column in the bottom-right corner: the credits and power, then one section per producer
//! building of the local player (construction yard, factory), each with a button per item it
//! makes. The power line shows supplied / used, in a warning colour with the production speed
//! when the player is short (M2-08). A button shows the item's name, cost and state: how many
//! are queued, the progress of the one in production (also as a bar), *waiting for money*,
//! *low power*, or *ready* for a building that waits to be placed; an idle building's button
//! shows the power it supplies or uses.
//!
//! - Left click on a button queues one more ([`Command::Queue`]); on a ready building it
//!   starts placing it (`placement.rs`).
//! - Right click on a button cancels the last one queued ([`Command::Cancel`]), with a refund.
//! - *Rally* in a section header: left click, then left click on the ground sets the
//!   producer's rally point ([`Command::SetRally`]); right click (or Esc) while choosing
//!   cancels, right click on the button clears the point. Rally points show as flags.
//!
//! Clicks on the panel never reach the map: the panel's input runs before placement and
//! selection and consumes the mouse buttons while the cursor is over it.

use bevy::light::NotShadowCaster;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use game_core::{BuildingId, Command, Item, PlayerId, Power, Production, Rules, World};

use crate::picking::{PickingSet, Pointer};
use crate::placement::{Placement, PlacementInput};
use crate::scenario::LOCAL_PLAYER;
use crate::sim::{self, PendingCommands, Sim};
use crate::terrain::STEP_HEIGHT;

const PANEL_BG: Color = Color::srgba(0.05, 0.05, 0.06, 0.78);
const BUTTON_BG: Color = Color::srgba(0.18, 0.18, 0.2, 0.95);
const BUTTON_HOVER: Color = Color::srgba(0.26, 0.26, 0.3, 0.95);
const BUTTON_READY: Color = Color::srgba(0.16, 0.42, 0.2, 0.95);
const BUTTON_ACTIVE: Color = Color::srgba(0.45, 0.38, 0.12, 0.95);
const BAR: Color = Color::srgb(0.4, 0.85, 1.0);
const TEXT: Color = Color::srgb(0.92, 0.92, 0.9);
const DIM: Color = Color::srgb(0.65, 0.65, 0.62);
const WARN: Color = Color::srgb(1.0, 0.62, 0.2);
const FLAG: Color = Color::srgb(0.95, 0.85, 0.2);
const BUTTON_WIDTH: f32 = 132.0;
/// Item buttons per row.
const COLUMNS: usize = 4;
/// Flag pole height above the ground, world units.
const POLE_HEIGHT: f32 = 1.4;

pub struct BuildPanelPlugin;

impl Plugin for BuildPanelPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RallyMode>()
            .add_systems(Startup, (spawn_panel, spawn_flag_assets))
            .add_systems(
                Update,
                (
                    (sync_sections, panel_input)
                        .chain()
                        .after(PickingSet)
                        .before(PlacementInput),
                    rally_input.in_set(PlacementInput).after(PickingSet),
                    (refresh_header, refresh_buttons, draw_flags).after(PlacementInput),
                ),
            );
    }
}

/// Choosing a rally point for this producer: the next left click on the ground sets it.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RallyMode(pub Option<BuildingId>);

/// Run condition: a rally point is being chosen.
pub fn is_choosing_rally(mode: Option<Res<RallyMode>>) -> bool {
    mode.is_some_and(|m| m.0.is_some())
}

/// The panel's root node.
#[derive(Component)]
struct PanelRoot;

/// The credits line.
#[derive(Component)]
struct CreditsText;

/// The power line.
#[derive(Component)]
struct PowerText;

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

/// The status line of an [`ItemButton`] (its second text).
#[derive(Component)]
struct StatusText;

/// The progress bar of an [`ItemButton`].
#[derive(Component)]
struct ProgressBar;

/// One section of the panel: a producer and the items it makes, in the rules' order.
pub type Layout = Vec<(BuildingId, Vec<Item>)>;

/// The local player's producers, by building id, with what each makes.
pub fn layout(world: &World, player: PlayerId) -> Layout {
    let rules = world.rules();
    world
        .buildings()
        .iter()
        .filter(|b| b.owner == player)
        .map(|b| (b.id, rules.made_at(b.kind)))
        .filter(|(_, items)| !items.is_empty())
        .collect()
}

/// A type name for people: `construction_yard` → `Construction yard`.
pub fn display_name(name: &str) -> String {
    let spaced = name.replace('_', " ");
    let mut chars = spaced.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// The name of `item`'s type.
pub fn item_name(rules: &Rules, item: Item) -> String {
    let name = match item {
        Item::Unit(kind) => rules.unit(kind).map(|t| t.name.as_str()),
        Item::Building(kind) => rules.building(kind).map(|t| t.name.as_str()),
    };
    display_name(name.unwrap_or("?"))
}

/// The power line for `power`, and whether it is a warning: production speed (in percent,
/// rounded down) is shown while short, with `min_speed` the rules' floor.
pub fn power_line(power: Power, min_speed: u32) -> (String, bool) {
    let base = format!("Power {} / {}", power.supplied, power.used);
    if !power.is_short() {
        return (base, false);
    }
    let (num, den) = power.speed(min_speed);
    (
        format!("{base}  LOW: production {}%", num * 100 / den),
        true,
    )
}

/// What an idle building's button says about its power: `+100 power`, `-30 power`, or nothing.
pub fn power_note(rules: &Rules, item: Item) -> String {
    match item {
        Item::Building(kind) => match rules.building(kind).map_or(0, |t| t.power) {
            0 => String::new(),
            p if p > 0 => format!("+{p} power"),
            p => format!("{p} power"),
        },
        Item::Unit(_) => String::new(),
    }
}

/// What a button shows about `item` in `production`, the queue of a producer of an owner
/// who has `credits` and is short of power when `low_power`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Not queued.
    Idle,
    /// `count` queued, none in production.
    Queued { count: usize },
    /// In production, `percent` done, with `count` queued in all (it included); `waiting`
    /// when the next tick cannot be paid for, `low_power` when its owner is short of power.
    Building {
        count: usize,
        percent: u32,
        waiting: bool,
        low_power: bool,
    },
    /// A finished building waiting to be placed; `count` queued in all (it included).
    Ready { count: usize },
}

pub fn status(
    rules: &Rules,
    production: &Production,
    item: Item,
    credits: u32,
    low_power: bool,
) -> Status {
    let count = production.queue.iter().filter(|&&i| i == item).count();
    match production.head(rules) {
        Some((head, recipe)) if head == item => {
            if production.progress >= recipe.ticks {
                if matches!(item, Item::Building(_)) {
                    return Status::Ready { count };
                }
                // A unit waiting for room to roll out.
                return Status::Building {
                    count,
                    percent: 100,
                    waiting: false,
                    low_power: false,
                };
            }
            let percent = production.progress * 100 / recipe.ticks;
            let due = game_core::production::due(recipe, production.progress, production.spent);
            Status::Building {
                count,
                percent,
                waiting: credits < due,
                low_power,
            }
        }
        _ if count > 0 => Status::Queued { count },
        _ => Status::Idle,
    }
}

impl Status {
    /// The button's status line.
    pub fn text(self) -> String {
        match self {
            Status::Idle => String::new(),
            Status::Queued { count } => format!("queued {count}"),
            Status::Building {
                count,
                percent,
                waiting,
                low_power,
            } => {
                let more = if count > 1 {
                    format!("  +{}", count - 1)
                } else {
                    String::new()
                };
                let note = if waiting {
                    " (no credits)"
                } else if low_power {
                    " (low power)"
                } else {
                    ""
                };
                format!("{percent}%{note}{more}")
            }
            Status::Ready { count } => {
                if count > 1 {
                    format!("READY  +{}", count - 1)
                } else {
                    "READY".into()
                }
            }
        }
    }

    /// Progress bar fill, 0 to 1.
    pub fn fill(self) -> f32 {
        match self {
            #[expect(clippy::cast_precision_loss, reason = "a percentage")]
            Status::Building { percent, .. } => percent as f32 / 100.0,
            Status::Ready { .. } => 1.0,
            _ => 0.0,
        }
    }
}

/// What a left click on `item`'s button at `producer` does.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Start placing this ready building.
    Place(game_core::BuildingKind),
    /// Send this command.
    Send(Command),
}

pub fn left_click(world: &World, producer: BuildingId, item: Item) -> Action {
    let ready = world
        .building(producer)
        .and_then(|b| b.production.ready_building(world.rules()));
    match item {
        Item::Building(kind) if ready == Some(kind) => Action::Place(kind),
        _ => Action::Send(Command::Queue {
            player: LOCAL_PLAYER,
            producer,
            item,
        }),
    }
}

fn spawn_panel(mut commands: Commands) {
    commands.spawn((
        Name::new("production panel"),
        PanelRoot,
        Hovered::default(),
        Node {
            position_type: PositionType::Absolute,
            right: px(10.0),
            bottom: px(10.0),
            flex_direction: FlexDirection::Column,
            row_gap: px(6.0),
            padding: UiRect::all(px(8.0)),
            ..default()
        },
        BackgroundColor(PANEL_BG),
        children![
            (
                CreditsText,
                Text::new("Credits"),
                TextFont {
                    font_size: FontSize::Px(17.0),
                    ..default()
                },
                TextColor(TEXT),
            ),
            (
                PowerText,
                Text::new("Power"),
                TextFont {
                    font_size: FontSize::Px(14.0),
                    ..default()
                },
                TextColor(TEXT),
            ),
            (
                Sections,
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(8.0),
                    ..default()
                },
            ),
        ],
    ));
}

/// Rebuilds the sections when the layout changes (a producer built, or a new world).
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
                        header.spawn((
                            Text::new(title),
                            TextFont {
                                font_size: FontSize::Px(15.0),
                                ..default()
                            },
                            TextColor(DIM),
                        ));
                        header.spawn((
                            RallyButton(*producer),
                            Hovered::default(),
                            Node {
                                padding: UiRect::axes(px(8.0), px(2.0)),
                                ..default()
                            },
                            BackgroundColor(BUTTON_BG),
                            children![(
                                Text::new("Rally"),
                                TextFont {
                                    font_size: FontSize::Px(13.0),
                                    ..default()
                                },
                                TextColor(TEXT),
                            )],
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
            height: px(42.0),
            flex_shrink: 0.0,
            flex_direction: FlexDirection::Column,
            padding: UiRect::axes(px(6.0), px(3.0)),
            ..default()
        },
        BackgroundColor(BUTTON_BG),
    ))
    .with_children(|button| {
        button
            .spawn(Node {
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            })
            .with_children(|line| {
                line.spawn((
                    Text::new(item_name(rules, item)),
                    TextFont {
                        font_size: FontSize::Px(13.0),
                        ..default()
                    },
                    TextColor(TEXT),
                ));
                line.spawn((
                    Text::new(cost.to_string()),
                    TextFont {
                        font_size: FontSize::Px(13.0),
                        ..default()
                    },
                    TextColor(DIM),
                ));
            });
        button.spawn((
            StatusText,
            Text::new(""),
            TextFont {
                font_size: FontSize::Px(12.0),
                ..default()
            },
            TextColor(DIM),
        ));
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
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: one parameter per resource it reads"
)]
fn panel_input(
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    sim: Res<Sim>,
    root: Single<&Hovered, With<PanelRoot>>,
    items: Query<(&Hovered, &ItemButton)>,
    rallies: Query<(&Hovered, &RallyButton)>,
    mut placement: ResMut<Placement>,
    mut rally_mode: ResMut<RallyMode>,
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
                Action::Place(kind) => {
                    rally_mode.0 = None;
                    placement.0 = Some(kind);
                }
                Action::Send(command) => pending.0.push(command),
            }
        }
        if right {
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
            placement.0 = None;
            rally_mode.0 = Some(button.0);
        }
        if right {
            rally_mode.0 = None;
            pending.0.push(Command::SetRally {
                player: LOCAL_PLAYER,
                producer: button.0,
                rally: None,
            });
        }
    }
}

/// Choosing a rally point: left click on the ground sets it, right click or Esc cancels; all
/// consumed. Also leaves placement mode when the building being placed is no longer ready
/// (cancelled, or placed by an earlier click).
fn rally_input(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    pointer: Res<Pointer>,
    sim: Res<Sim>,
    mut rally_mode: ResMut<RallyMode>,
    mut placement: ResMut<Placement>,
    mut pending: ResMut<PendingCommands>,
) {
    let world = sim.world();
    if let Some(kind) = placement.0
        && !world.buildings().iter().any(|b| {
            b.owner == LOCAL_PLAYER && b.production.ready_building(world.rules()) == Some(kind)
        })
    {
        placement.0 = None;
    }
    let Some(producer) = rally_mode.0 else {
        return;
    };
    if world.building(producer).is_none() {
        rally_mode.0 = None;
        return;
    }
    if keys.clear_just_pressed(KeyCode::Escape) || buttons.clear_just_pressed(MouseButton::Right) {
        rally_mode.0 = None;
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
        rally_mode.0 = None;
    }
}

/// The credits and power lines, from the world each frame.
fn refresh_header(
    sim: Res<Sim>,
    mut credits: Single<&mut Text, (With<CreditsText>, Without<PowerText>)>,
    mut power_text: Single<(&mut Text, &mut TextColor), With<PowerText>>,
) {
    let world = sim.world();
    let line = format!("Credits {}", world.credits(LOCAL_PLAYER));
    if credits.0 != line {
        credits.0 = line;
    }
    let power = world.power(LOCAL_PLAYER);
    let (line, warn) = power_line(power, world.rules().low_power_min_speed);
    let (text, colour) = &mut *power_text;
    if text.0 != line {
        text.0 = line;
    }
    colour.set_if_neq(TextColor(if warn { WARN } else { TEXT }));
}

/// Texts, bars and colours of the buttons, from the world each frame.
fn refresh_buttons(
    sim: Res<Sim>,
    rally_mode: Res<RallyMode>,
    mut items: Query<
        (&ItemButton, &Hovered, &Children, &mut BackgroundColor),
        Without<RallyButton>,
    >,
    mut rallies: Query<(&RallyButton, &Hovered, &mut BackgroundColor), Without<ItemButton>>,
    mut texts: Query<&mut Text, With<StatusText>>,
    mut bars: Query<&mut Node, With<ProgressBar>>,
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
        let colour = match state {
            Status::Ready { .. } => BUTTON_READY,
            _ if hovered.0 => BUTTON_HOVER,
            _ => BUTTON_BG,
        };
        background.set_if_neq(BackgroundColor(colour));
        for child in children {
            if let Ok(mut text) = texts.get_mut(*child) {
                let wanted = match state {
                    Status::Idle => power_note(rules, button.item),
                    _ => state.text(),
                };
                if text.0 != wanted {
                    text.0 = wanted;
                }
            }
            if let Ok(mut node) = bars.get_mut(*child) {
                let width = percent(state.fill() * 100.0);
                if node.width != width {
                    node.width = width;
                }
            }
        }
    }
    for (button, hovered, mut background) in &mut rallies {
        let colour = if rally_mode.0 == Some(button.0) {
            BUTTON_ACTIVE
        } else if hovered.0 {
            BUTTON_HOVER
        } else {
            BUTTON_BG
        };
        background.set_if_neq(BackgroundColor(colour));
    }
}

#[derive(Resource)]
struct FlagAssets {
    pole: Handle<Mesh>,
    flag: Handle<Mesh>,
    material: Handle<StandardMaterial>,
}

/// A rally point flag: which producer's.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct RallyFlag(BuildingId);

fn spawn_flag_assets(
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
fn draw_flags(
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
            let y = sim::ground_steps(world, p.x, p.y) * STEP_HEIGHT;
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
    use game_core::{BuildingKind, Map, Terrain, UnitKind};

    use super::*;

    fn world() -> World {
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

    #[test]
    fn names_read_like_words() {
        assert_eq!(display_name("construction_yard"), "Construction yard");
        assert_eq!(display_name("tank"), "Tank");
        assert_eq!(display_name(""), "");
    }

    #[test]
    fn the_layout_lists_the_local_producers_and_their_items() {
        let world = world();
        let rules = world.rules();
        let layout = layout(&world, LOCAL_PLAYER);
        assert_eq!(layout.len(), 1, "the yard; the other player's is not shown");
        assert_eq!(layout[0].0, BuildingId(0));
        let names: Vec<_> = layout[0].1.iter().map(|&i| item_name(rules, i)).collect();
        assert_eq!(names, ["Refinery", "Power plant", "Factory"]);
    }

    #[test]
    fn status_follows_the_queue() {
        let mut world = world();
        let rules = world.rules().clone();
        let plant = Item::Building(rules.building_kind("power_plant").unwrap());
        let refinery = Item::Building(rules.building_kind("refinery").unwrap());
        let yard = BuildingId(0);
        let production = |w: &World| w.building(yard).unwrap().production.clone();
        assert_eq!(
            status(&rules, &production(&world), plant, 5000, false),
            Status::Idle
        );
        let queue = |item| Command::Queue {
            player: LOCAL_PLAYER,
            producer: yard,
            item,
        };
        world.step(&[queue(plant), queue(refinery), queue(plant)]);
        let p = production(&world);
        let ticks = rules.recipe(plant).unwrap().ticks;
        let in_production = status(&rules, &p, plant, 5000, false);
        assert_eq!(
            in_production,
            Status::Building {
                count: 2,
                percent: 100 / ticks,
                waiting: false,
                low_power: false,
            }
        );
        assert_eq!(in_production.text(), format!("{}%  +1", 100 / ticks));
        let slowed = status(&rules, &p, plant, 5000, true);
        assert_eq!(slowed.text(), format!("{}% (low power)  +1", 100 / ticks));
        assert_eq!(
            status(&rules, &p, refinery, 5000, false),
            Status::Queued { count: 1 }
        );
        assert!(matches!(
            status(&rules, &p, plant, 0, false),
            Status::Building { waiting: true, .. }
        ));
        for _ in 0..ticks {
            world.step(&[]);
        }
        let ready = status(&rules, &production(&world), plant, 5000, false);
        assert_eq!(ready, Status::Ready { count: 2 });
        assert_eq!(ready.text(), "READY  +1");
        assert!((ready.fill() - 1.0).abs() < f32::EPSILON);

        // A left click on the ready building places it; on anything else it queues.
        let BuildingKind(_) = match left_click(&world, yard, plant) {
            Action::Place(kind) => kind,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            left_click(&world, yard, refinery),
            Action::Send(queue(refinery))
        );
        let tank = Item::Unit(UnitKind(0));
        assert_eq!(left_click(&world, yard, tank), Action::Send(queue(tank)));
    }

    #[test]
    fn the_power_line_warns_when_short() {
        let power = |supplied, used| Power { supplied, used };
        assert_eq!(
            power_line(power(20, 20), 25),
            ("Power 20 / 20".into(), false)
        );
        assert_eq!(
            power_line(power(20, 50), 25),
            ("Power 20 / 50  LOW: production 40%".into(), true)
        );
        assert_eq!(
            power_line(power(0, 50), 25),
            ("Power 0 / 50  LOW: production 25%".into(), true)
        );
        let world = world();
        let rules = world.rules();
        let kind = |name| Item::Building(rules.building_kind(name).unwrap());
        assert_eq!(power_note(rules, kind("power_plant")), "+100 power");
        assert_eq!(power_note(rules, kind("factory")), "-30 power");
        assert_eq!(power_note(rules, Item::Unit(UnitKind(0))), "");
        assert_eq!(world.power(LOCAL_PLAYER), power(20, 0));
    }
}
