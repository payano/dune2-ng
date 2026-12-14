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
