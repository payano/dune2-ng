//! The player's input on the map: selecting units ([`selection`]), giving them orders
//! ([`orders`]), control groups ([`groups`]), placing buildings ([`placement`]) and the game
//! speed ([`speed`]). Input becomes [`game_core::Command`]s; it never changes the world itself.

pub mod formation;
pub mod groups;
pub mod orders;
pub mod placement;
pub mod selection;
pub mod speed;

use bevy::prelude::*;
use game_core::{BuildingId, BuildingKind};

/// All of the player's input on the map, and the [`CursorMode`] it shares with the interface.
pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CursorMode>().add_plugins((
            speed::SpeedPlugin,
            selection::SelectionPlugin,
            placement::PlacementPlugin,
            orders::OrdersPlugin,
            groups::GroupsPlugin,
        ));
    }
}

/// What a left click on the map does. One mode at a time: starting one replaces whatever
/// mode was on, and each mode returns the cursor to [`CursorMode::Select`] when it ends.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CursorMode {
    /// Selects units, and right click orders them ([`selection`], [`orders`]).
    #[default]
    Select,
    /// Places a building of this type ([`placement`]).
    Place(BuildingKind),
    /// Sets this producer's rally point ([`crate::hud::build_panel`]).
    Rally(BuildingId),
    /// Gives the selected armed units an attack-move ([`orders`]).
    AttackMove,
}

impl CursorMode {
    /// The building type being placed, if placing.
    pub fn placing(self) -> Option<BuildingKind> {
        match self {
            CursorMode::Place(kind) => Some(kind),
            _ => None,
        }
    }

    /// The producer whose rally point is being chosen, if choosing one.
    pub fn rally(self) -> Option<BuildingId> {
        match self {
            CursorMode::Rally(producer) => Some(producer),
            _ => None,
        }
    }
}

/// Run condition: no mode holds the cursor, so selection and right-click orders may use it.
pub fn cursor_free(mode: Option<Res<CursorMode>>) -> bool {
    mode.is_none_or(|m| *m == CursorMode::Select)
}

/// The cursor modes' input systems (placing, choosing a rally point, attack-move). They run
/// after the interface's input and before selection, orders and Esc-quits, and *consume* the
/// buttons and keys they use, so a click that places does not also select.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct CursorInputSet;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mode_names_the_building_or_producer_it_works_for() {
        let place = CursorMode::Place(BuildingKind(3));
        let rally = CursorMode::Rally(BuildingId(7));
        assert_eq!(place.placing(), Some(BuildingKind(3)));
        assert_eq!(rally.rally(), Some(BuildingId(7)));
        for other in [CursorMode::Select, CursorMode::AttackMove, rally] {
            assert_eq!(other.placing(), None, "{other:?}");
        }
        for other in [CursorMode::Select, CursorMode::AttackMove, place] {
            assert_eq!(other.rally(), None, "{other:?}");
        }
    }

    /// Updates that let a system gated by [`cursor_free`] run.
    #[derive(Resource, Default)]
    struct Runs(u32);

    fn count(mut runs: ResMut<Runs>) {
        runs.0 += 1;
    }

    /// An app with `count` gated by [`cursor_free`], and `mode` if one is given.
    fn app(mode: Option<CursorMode>) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Runs>()
            .add_systems(Update, count.run_if(cursor_free));
        if let Some(mode) = mode {
            app.insert_resource(mode);
        }
        app
    }

    fn runs(app: &mut App) -> u32 {
        app.update();
        app.world().resource::<Runs>().0
    }

    #[test]
    fn the_cursor_is_free_only_when_no_mode_holds_it() {
        assert_eq!(runs(&mut app(None)), 1, "no mode resource at all");
        assert_eq!(runs(&mut app(Some(CursorMode::Select))), 1);
        for held in [
            CursorMode::Place(BuildingKind(0)),
            CursorMode::Rally(BuildingId(0)),
            CursorMode::AttackMove,
        ] {
            assert_eq!(runs(&mut app(Some(held))), 0, "{held:?}");
        }
        // Ending the mode frees the cursor again.
        let mut placing = app(Some(CursorMode::Place(BuildingKind(0))));
        assert_eq!(runs(&mut placing), 0);
        placing.insert_resource(CursorMode::Select);
        assert_eq!(runs(&mut placing), 1);
    }
}
