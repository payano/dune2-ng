//! End screen: victory, defeat or draw over the map once the game is decided for the
//! local player (see `game_core::outcome`).
//!
//! The game goes on behind it: the map dims and the panel offers a new map (as R), to keep
//! watching (hides the panel until the next map) or to quit (as Esc). Clicks on it never reach
//! the map ([`HudBlock`]).

use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use game_core::{Outcome, PlayerId, Standing, World};

use super::style::{self, BAD, BUTTON_BG, BUTTON_HOVER, DIM, GOOD, PANEL_BG, TEXT};
use super::{HudBlock, HudInputSet, HudPanelsSet};
use crate::app::ai::AiPlayers;
use crate::app::scenario;
use crate::sim::{LOCAL_PLAYER, PendingCommands, Sim, clock};

/// Dims the map behind the panel.
const BACKDROP: Color = Color::srgba(0.0, 0.0, 0.0, 0.45);
const BUTTON_WIDTH: f32 = 150.0;

/// Shows how the game ended once it has.
pub(super) struct EndScreenPlugin;

impl Plugin for EndScreenPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Dismissed>()
            .add_systems(Startup, spawn)
            .add_systems(
                Update,
                (
                    input.in_set(HudInputSet).in_set(HudPanelsSet),
                    refresh.after(HudInputSet),
                ),
            );
    }
}

/// How the game ended for one player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Victory,
    Defeat,
    Draw,
}

impl Verdict {
    fn title(self) -> &'static str {
        match self {
            Verdict::Victory => "Victory",
            Verdict::Defeat => "Defeat",
            Verdict::Draw => "Draw",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Verdict::Victory => "Every enemy base and army has been destroyed.",
            Verdict::Defeat => "Your base and army have been destroyed.",
            Verdict::Draw => "The last forces fell together.",
        }
    }

    fn colour(self) -> Color {
        match self {
            Verdict::Victory => GOOD,
            Verdict::Defeat => BAD,
            Verdict::Draw => TEXT,
        }
    }
}

/// How the game ended for `player`, and the tick it was decided; `None` while they play on
/// undecided. A player who lost is told so at once, even while others still fight.
pub fn verdict(world: &World, player: PlayerId) -> Option<(Verdict, u64)> {
    let lost_at = |standing: &Standing| match *standing {
        Standing::Defeated { tick } => Some(tick),
        _ => None,
    };
    let last_defeat = world.standings().iter().filter_map(lost_at).max();
    match world.outcome() {
        Some(Outcome::Won(winner)) if winner == player => Some((Verdict::Victory, last_defeat?)),
        Some(Outcome::Draw) => Some((Verdict::Draw, last_defeat?)),
        _ => lost_at(&world.standing(player)).map(|tick| (Verdict::Defeat, tick)),
    }
}

/// "Keep watching" was chosen in this world ([`Sim::generation`]).
#[derive(Resource, Default)]
struct Dismissed(Option<u32>);

#[derive(Component)]
struct Root;

#[derive(Component)]
struct Title;

/// The title's text and colour.
type TitleText = (&'static mut Text, &'static mut TextColor);

#[derive(Component)]
struct Subtitle;

#[derive(Component, Clone, Copy)]
enum Action {
    NewMap,
    Watch,
    Quit,
}

fn spawn(mut commands: Commands) {
    let button = |action: Action, label: &'static str| {
        (
            action,
            Hovered::default(),
            Node {
                width: px(BUTTON_WIDTH),
                height: px(34.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(BUTTON_BG),
            children![style::text(label, 15.0, TEXT)],
        )
    };
    commands.spawn((
        Name::new("end screen"),
        Root,
        HudBlock,
        Node {
            display: Display::None,
            position_type: PositionType::Absolute,
            left: px(0.0),
            right: px(0.0),
            top: px(0.0),
            bottom: px(0.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        // Above the other panels.
        GlobalZIndex(10),
        BackgroundColor(BACKDROP),
        children![(
            Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: px(14.0),
                padding: UiRect::axes(px(48.0), px(28.0)),
                ..default()
            },
            BackgroundColor(PANEL_BG),
            children![
                (Title, style::text("", 56.0, TEXT)),
                (Subtitle, style::text("", 17.0, DIM)),
                (
                    Node {
                        flex_direction: FlexDirection::Row,
                        column_gap: px(10.0),
                        margin: UiRect::top(px(10.0)),
                        ..default()
                    },
                    children![
                        button(Action::NewMap, "New map (R)"),
                        button(Action::Watch, "Keep watching"),
                        button(Action::Quit, "Quit (Esc)"),
                    ],
                ),
            ],
        )],
    ));
}

/// Shows the panel once the game is decided for the local player, with its texts; hides it
/// otherwise or once dismissed. Colours the buttons under the cursor.
fn refresh(
    sim: Res<Sim>,
    dismissed: Res<Dismissed>,
    mut root: Single<&mut Node, With<Root>>,
    mut title: Single<TitleText, (With<Title>, Without<Subtitle>)>,
    mut subtitle: Single<&mut Text, (With<Subtitle>, Without<Title>)>,
    mut buttons: Query<(&Hovered, &mut BackgroundColor), With<Action>>,
) {
    let shown =
        verdict(sim.world(), LOCAL_PLAYER).filter(|_| dismissed.0 != Some(sim.generation()));
    let display = if shown.is_some() {
        Display::Flex
    } else {
        Display::None
    };
    if root.display != display {
        root.display = display;
    }
    if let Some((verdict, tick)) = shown {
        style::set_text(&mut title.0, verdict.title());
        title.1.set_if_neq(TextColor(verdict.colour()));
        let line = format!("{} Game time {}.", verdict.subtitle(), clock(tick + 1));
        style::set_text(&mut subtitle, line);
    }
    for (hovered, mut background) in &mut buttons {
        let colour = if hovered.0 { BUTTON_HOVER } else { BUTTON_BG };
        background.set_if_neq(BackgroundColor(colour));
    }
}

/// Left clicks on the buttons.
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: one parameter per resource it reads"
)]
fn input(
    mouse: Res<ButtonInput<MouseButton>>,
    root: Single<(&Hovered, &Node), With<Root>>,
    buttons: Query<(&Hovered, &Action)>,
    mut sim: ResMut<Sim>,
    mut pending: ResMut<PendingCommands>,
    ais: Option<ResMut<AiPlayers>>,
    mut dismissed: ResMut<Dismissed>,
    mut exit: MessageWriter<AppExit>,
) {
    let (hovered, node) = *root;
    if !hovered.0 || node.display == Display::None || !mouse.just_pressed(MouseButton::Left) {
        return;
    }
    let Some(action) = buttons.iter().find(|(h, _)| h.0).map(|(_, a)| *a) else {
        return;
    };
    match action {
        Action::NewMap => {
            scenario::restart_on_new_map(&mut sim, &mut pending, ais.map(ResMut::into_inner))
        }
        Action::Watch => dismissed.0 = Some(sim.generation()),
        Action::Quit => {
            exit.write(AppExit::Success);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::{FxVec, Map, Terrain};

    const ENEMY: PlayerId = PlayerId(1);

    /// A world where the local player and the enemy each have one unit of the given kinds.
    fn duel(local: &str, enemy: &str) -> World {
        let rules = game_data::load_shipped_rules().expect("shipped data");
        let mut map = Map::new(8, 8);
        for y in 0..8 {
            for x in 0..8 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        let (local, enemy) = (
            rules.unit_kind(local).unwrap(),
            rules.unit_kind(enemy).unwrap(),
        );
        let mut world = World::new(rules, map, 1);
        world.spawn_unit(LOCAL_PLAYER, local, FxVec::tile_center(1, 1));
        world.spawn_unit(ENEMY, enemy, FxVec::tile_center(6, 6));
        world
    }

    #[test]
    fn undecided_while_both_can_fight() {
        let mut world = duel("tank", "tank");
        world.step(&[]);
        assert_eq!(verdict(&world, LOCAL_PLAYER), None);
    }

    #[test]
    fn victory_and_defeat_when_one_side_has_nothing_to_fight_with() {
        // A harvester alone keeps no one in the game.
        let mut world = duel("tank", "harvester");
        world.step(&[]);
        assert_eq!(verdict(&world, LOCAL_PLAYER), Some((Verdict::Victory, 0)));
        assert_eq!(verdict(&world, ENEMY), Some((Verdict::Defeat, 0)));
    }

    #[test]
    fn draw_when_both_fall_together() {
        let mut world = duel("harvester", "harvester");
        world.step(&[]);
        assert_eq!(verdict(&world, LOCAL_PLAYER), Some((Verdict::Draw, 0)));
        assert_eq!(verdict(&world, ENEMY), Some((Verdict::Draw, 0)));
    }

    #[test]
    fn the_panel_shows_the_verdict() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = duel("harvester", "tank");
        world.step(&[]);
        let mut app = App::new();
        app.insert_resource(Sim::new(world, 0))
            .init_resource::<Dismissed>();
        app.world_mut().run_system_once(spawn).unwrap();
        app.world_mut().run_system_once(refresh).unwrap();
        let mut roots = app.world_mut().query_filtered::<&Node, With<Root>>();
        assert_eq!(roots.single(app.world()).unwrap().display, Display::Flex);
        let mut titles = app.world_mut().query_filtered::<&Text, With<Title>>();
        assert_eq!(titles.single(app.world()).unwrap().0, "Defeat");

        let generation = app.world().resource::<Sim>().generation();
        app.world_mut().resource_mut::<Dismissed>().0 = Some(generation);
        app.world_mut().run_system_once(refresh).unwrap();
        let mut roots = app.world_mut().query_filtered::<&Node, With<Root>>();
        assert_eq!(roots.single(app.world()).unwrap().display, Display::None);
    }
}
