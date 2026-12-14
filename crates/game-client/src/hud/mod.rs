//! Heads-up interface: everything drawn over the map.
//!
//! - Top bar ([`top_bar`]): credits, base level, power (a meter and the numbers), game speed
//!   and game time.
//! - Bottom left, the minimap ([`minimap`]): terrain, ore, buildings and units in their
//!   owners' colours, the camera's view and pings. Left click or drag moves the camera, right
//!   click orders the selected units there, Ctrl+click pings.
//! - Bottom centre, the selection panel ([`selection_panel`]): what is selected.
//! - Bottom right, the build and production panel ([`build_panel`]).
//! - Pings ([`pings`]): a marker on the map and the minimap for a few seconds. Ctrl+click on
//!   the ground or the minimap, or G with the cursor on the ground; Space jumps the camera to
//!   the latest.
//! - The end screen ([`end_screen`]): victory, defeat or draw, over the dimmed map.
//!
//! # The map does not see clicks on the interface
//! Every interface panel carries [`HudBlock`]. While the cursor is over one ([`HudHover`]), the
//! panels' own input runs (in [`HudInputSet`]) and then [`consume_clicks`] clears the mouse
//! buttons' presses, so placement and selection, which run after, never see them; and
//! [`consume_wheel`] clears the wheel before the camera reads it, so it does not zoom either.

pub mod build_panel;
pub mod end_screen;
pub mod minimap;
pub mod pings;
pub mod selection_panel;
pub mod style;
pub mod top_bar;

use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;

use crate::input::CursorInputSet;
use crate::picking::PickingSet;

/// The whole interface over the map: every panel, the minimap and the end screen.
pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<HudHover>()
            .configure_sets(Update, HudInputSet.after(PickingSet).before(CursorInputSet))
            .add_systems(
                Update,
                (
                    track_hover.before(HudInputSet),
                    consume_wheel
                        .after(track_hover)
                        .before(crate::camera::control),
                    consume_clicks.in_set(HudInputSet).after(HudPanelsSet),
                ),
            )
            .add_plugins((
                top_bar::TopBarPlugin,
                build_panel::BuildPanelPlugin,
                minimap::MinimapPlugin,
                selection_panel::SelectionPanelPlugin,
                pings::PingsPlugin,
                end_screen::EndScreenPlugin,
            ));
    }
}

/// The interface's input systems: after picking, before placement and selection.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct HudInputSet;

/// The panels' own input, inside [`HudInputSet`], before the clicks are consumed.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct HudPanelsSet;

/// Marks an interface panel: the map ignores the mouse while the cursor is over it. Needs
/// [`Hovered`] (added with it).
#[derive(Component, Default)]
#[require(Hovered)]
pub struct HudBlock;

/// Whether the cursor is over an interface panel.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HudHover(pub bool);

fn track_hover(panels: Query<(&Hovered, &Node), With<HudBlock>>, mut hover: ResMut<HudHover>) {
    let over = panels
        .iter()
        .any(|(hovered, node)| hovered.0 && node.display != Display::None);
    hover.set_if_neq(HudHover(over));
}

/// Clears the mouse buttons' presses while the cursor is over the interface, so the map's
/// input (placement, selection, orders) does not see them.
pub fn consume_clicks(hover: Res<HudHover>, mut buttons: ResMut<ButtonInput<MouseButton>>) {
    if hover.0 {
        for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
            buttons.clear_just_pressed(button);
        }
    }
}

/// A type name for people: `construction_yard` → `Construction yard`.
pub fn display_name(name: &str) -> String {
    let spaced = name.replace('_', " ");
    let mut chars = spaced.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// Clears the wheel while the cursor is over the interface, so it does not zoom the map's
/// camera. Runs before [`crate::camera::control`]; the editor adds it for its own panel too.
pub fn consume_wheel(hover: Res<HudHover>, mut scroll: ResMut<AccumulatedMouseScroll>) {
    if hover.0 {
        scroll.delta = Vec2::ZERO;
    }
}

/// `count` of a type: `Tank`, `Tank x3`.
pub fn counted(name: &str, count: usize) -> String {
    if count > 1 {
        format!("{name} x{count}")
    } else {
        name.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_read_like_words() {
        assert_eq!(display_name("construction_yard"), "Construction yard");
        assert_eq!(display_name("tank"), "Tank");
        assert_eq!(display_name(""), "");
    }

    #[test]
    fn counts_show_only_past_one() {
        assert_eq!(counted("Tank", 1), "Tank");
        assert_eq!(counted("Tank", 3), "Tank x3");
    }

    #[test]
    fn the_wheel_over_the_hud_does_not_reach_the_camera() {
        use bevy::ecs::system::RunSystemOnce;
        let mut app = App::new();
        app.insert_resource(AccumulatedMouseScroll {
            delta: Vec2::new(0.0, 2.0),
            ..default()
        });
        app.insert_resource(HudHover(false));
        app.world_mut().run_system_once(consume_wheel).unwrap();
        let scroll = app.world().resource::<AccumulatedMouseScroll>();
        assert_eq!(scroll.delta, Vec2::new(0.0, 2.0), "off the interface: kept");
        app.insert_resource(HudHover(true));
        app.world_mut().run_system_once(consume_wheel).unwrap();
        let scroll = app.world().resource::<AccumulatedMouseScroll>();
        assert_eq!(scroll.delta, Vec2::ZERO);
    }

    #[test]
    fn clicks_over_the_hud_are_consumed() {
        use bevy::ecs::system::RunSystemOnce;
        let mut app = App::new();
        app.insert_resource(HudHover(true));
        let mut buttons = ButtonInput::<MouseButton>::default();
        buttons.press(MouseButton::Left);
        app.insert_resource(buttons);
        app.world_mut().run_system_once(consume_clicks).unwrap();
        let buttons = app.world().resource::<ButtonInput<MouseButton>>();
        assert!(!buttons.just_pressed(MouseButton::Left));
        assert!(buttons.pressed(MouseButton::Left), "still held");

        let mut buttons = ButtonInput::<MouseButton>::default();
        buttons.press(MouseButton::Right);
        app.insert_resource(buttons)
            .insert_resource(HudHover(false));
        app.world_mut().run_system_once(consume_clicks).unwrap();
        let buttons = app.world().resource::<ButtonInput<MouseButton>>();
        assert!(buttons.just_pressed(MouseButton::Right));
    }
}
