//! The top bar: credits, base level, power, game speed and game time.
//!
//! Power shows as a meter of use against supply: green with room to spare, amber when the
//! buildings use more than [`TIGHT`] of the supply, red when short, with the production speed
//! that leaves (M2-08), naming the turrets when the player has some (they reload at that
//! speed too, M3-20).

use bevy::prelude::*;
use game_core::{BaseLevel, PlayerId, Power, TICKS_PER_SECOND, World};

use super::HudBlock;
use super::style::{BAD, DIM, GOOD, PANEL_BG, TEXT, TOP_BAR_HEIGHT, TRACK, WARN, set_text, text};
use crate::input::speed::GameSpeed;
use crate::sim::LOCAL_PLAYER;
use crate::sim::Sim;
use crate::view::combat::armed_buildings;

/// Use above this share of the supply turns the meter amber.
pub const TIGHT: f32 = 0.8;
const METER_WIDTH: f32 = 120.0;

pub struct TopBarPlugin;

impl Plugin for TopBarPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn).add_systems(Update, refresh);
    }
}

#[derive(Component)]
struct CreditsText;
#[derive(Component)]
struct LevelText;
#[derive(Component)]
struct PowerText;
#[derive(Component)]
struct PowerWarning;
#[derive(Component)]
struct PowerFill;
#[derive(Component)]
struct ClockText;

/// How full the power meter is (use over supply, at most 1) and its colour.
pub fn meter(power: Power) -> (f32, Color) {
    if power.is_short() {
        return (1.0, BAD);
    }
    if power.supplied == 0 {
        return (0.0, GOOD);
    }
    #[expect(clippy::cast_precision_loss, reason = "a meter")]
    let fill = power.used as f32 / power.supplied as f32;
    (fill, if fill > TIGHT { WARN } else { GOOD })
}

/// The warning after the power numbers: the production speed while short, else nothing.
/// `min_speed` is the rules' floor in percent; with `guns` (the player has armed buildings)
/// it names the turrets too, which reload at the same speed (M3-20).
pub fn power_warning(power: Power, min_speed: u32, guns: bool) -> String {
    if !power.is_short() {
        return String::new();
    }
    let (num, den) = power.speed(min_speed);
    let what = if guns {
        "production and turrets"
    } else {
        "production"
    };
    format!("LOW POWER: {what} {}%", num * 100 / den)
}

/// `player`'s base level as the bar shows it: `Base level 2 of 3`; nothing when the rules
/// have no levels past the first.
pub fn base_level_text(world: &World, player: PlayerId) -> String {
    let top = world.rules().top_base_level();
    if top == BaseLevel::FIRST {
        return String::new();
    }
    format!("Base level {} of {}", world.base_level(player).0, top.0)
}

/// Game time at `tick` as `m:ss`, or `h:mm:ss` past the hour.
pub fn clock(tick: u64) -> String {
    let seconds = tick / u64::from(TICKS_PER_SECOND);
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn spawn(mut commands: Commands) {
    commands.spawn((
        Name::new("top bar"),
        HudBlock,
        Node {
            position_type: PositionType::Absolute,
            top: px(0.0),
            left: px(0.0),
            right: px(0.0),
            height: px(TOP_BAR_HEIGHT),
            padding: UiRect::axes(px(14.0), px(0.0)),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            ..default()
        },
        BackgroundColor(PANEL_BG),
        children![
            (
                Node {
                    align_items: AlignItems::Center,
                    column_gap: px(10.0),
                    ..default()
                },
                children![
                    (CreditsText, text("Credits", 17.0, TEXT)),
                    (Node {
                        width: px(24.0),
                        ..default()
                    }),
                    (LevelText, text("", 15.0, TEXT)),
                    (Node {
                        width: px(24.0),
                        ..default()
                    }),
                    text("Power", 15.0, DIM),
                    (
                        Node {
                            width: px(METER_WIDTH),
                            height: px(10.0),
                            ..default()
                        },
                        BackgroundColor(TRACK),
                        children![(
                            PowerFill,
                            Node {
                                width: percent(0.0),
                                height: percent(100.0),
                                ..default()
                            },
                            BackgroundColor(GOOD),
                        )],
                    ),
                    (PowerText, text("0 / 0", 15.0, TEXT)),
                    (PowerWarning, text("", 15.0, WARN)),
                ],
            ),
            (ClockText, text("", 15.0, DIM)),
        ],
    ));
}

#[expect(
    clippy::type_complexity,
    reason = "one disjoint text query per line of the bar"
)]
fn refresh(
    sim: Res<Sim>,
    speed: Option<Res<GameSpeed>>,
    mut texts: ParamSet<(
        Single<&mut Text, With<CreditsText>>,
        Single<&mut Text, With<PowerText>>,
        Single<&mut Text, With<PowerWarning>>,
        Single<&mut Text, With<ClockText>>,
        Single<&mut Text, With<LevelText>>,
    )>,
    mut fill: Single<(&mut Node, &mut BackgroundColor), With<PowerFill>>,
) {
    let world = sim.world();
    let power = world.power(LOCAL_PLAYER);
    set_text(
        &mut texts.p0(),
        format!("Credits {}", world.credits(LOCAL_PLAYER)),
    );
    set_text(
        &mut texts.p1(),
        format!("{} / {}", power.used, power.supplied),
    );
    set_text(
        &mut texts.p2(),
        power_warning(
            power,
            world.rules().low_power_min_speed,
            armed_buildings(world, LOCAL_PLAYER).next().is_some(),
        ),
    );
    set_text(&mut texts.p4(), base_level_text(world, LOCAL_PLAYER));
    let speed = speed.map_or_else(String::new, |s| s.label());
    set_text(
        &mut texts.p3(),
        format!("{speed}   {}", clock(world.tick())),
    );
    let (share, colour) = meter(power);
    let (node, background) = &mut *fill;
    let width = percent(share.clamp(0.0, 1.0) * 100.0);
    if node.width != width {
        node.width = width;
    }
    background.set_if_neq(BackgroundColor(colour));
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use game_core::{Command, Item, Map, Terrain};

    use super::*;

    fn power(supplied: u32, used: u32) -> Power {
        Power { supplied, used }
    }

    #[test]
    fn the_meter_fills_with_use_and_warns_near_and_past_the_supply() {
        assert_eq!(meter(power(0, 0)), (0.0, GOOD));
        assert_eq!(meter(power(100, 50)), (0.5, GOOD));
        assert_eq!(meter(power(100, 90)), (0.9, WARN));
        assert_eq!(meter(power(20, 20)), (1.0, WARN));
        assert_eq!(meter(power(20, 50)), (1.0, BAD));
    }

    #[test]
    fn the_warning_gives_the_production_speed() {
        assert_eq!(power_warning(power(20, 20), 25, true), "");
        assert_eq!(
            power_warning(power(20, 50), 25, false),
            "LOW POWER: production 40%"
        );
        assert_eq!(
            power_warning(power(0, 50), 25, false),
            "LOW POWER: production 25%"
        );
        assert_eq!(
            power_warning(power(20, 50), 25, true),
            "LOW POWER: production and turrets 40%"
        );
    }

    #[test]
    fn the_clock_counts_game_seconds() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(19), "0:00");
        assert_eq!(clock(20 * 75), "1:15");
        assert_eq!(clock(20 * 3725), "1:02:05");
    }

    /// A rock map with the local player's yard, refinery and factory, credits to spare.
    fn world() -> World {
        let rules = game_data::load_shipped_rules().expect("shipped data");
        let mut map = Map::new(16, 16);
        for y in 0..16 {
            for x in 0..16 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        let mut world = World::new(rules, map, 0);
        for (name, at) in [
            ("construction_yard", (2, 2)),
            ("refinery", (6, 2)),
            ("factory", (2, 6)),
        ] {
            let kind = world.rules().building_kind(name).unwrap();
            world.spawn_building(LOCAL_PLAYER, kind, at).unwrap();
        }
        world.set_credits(LOCAL_PLAYER, 5000);
        world
    }

    /// The bar's base level text after [`refresh`] runs on `world`.
    fn shown_level(world: World) -> String {
        let mut app = App::new();
        app.insert_resource(Sim::new(world, 0));
        app.world_mut().run_system_once(spawn).unwrap();
        app.world_mut().run_system_once(refresh).unwrap();
        let mut texts = app.world_mut().query_filtered::<&Text, With<LevelText>>();
        texts.single(app.world()).unwrap().0.clone()
    }

    #[test]
    fn the_bar_shows_the_base_level() {
        let mut world = world();
        assert_eq!(shown_level(world.clone()), "Base level 1 of 3");
        let upgrade = Item::BaseLevel(BaseLevel(2));
        world.step(&[Command::Queue {
            player: LOCAL_PLAYER,
            producer: world.buildings()[0].id,
            item: upgrade,
        }]);
        while world.base_level(LOCAL_PLAYER) == BaseLevel::FIRST {
            world.step(&[]);
        }
        assert_eq!(shown_level(world), "Base level 2 of 3");
    }

    #[test]
    fn no_levels_no_text() {
        let world = World::new(game_core::Rules::default(), Map::new(8, 8), 0);
        assert_eq!(base_level_text(&world, LOCAL_PLAYER), "");
    }
}
