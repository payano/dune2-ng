//! Commands: the only way anything outside the simulation changes it.
//!
//! The client turns input into commands, AI players emit them through the same path, and the
//! network layer exchanges them between peers. A command is the shared truth once issued: it
//! carries only integers and fixed-point values, never floats.

use alloc::vec::Vec;

use crate::fx::FxVec;
use crate::rules::{BuildingKind, PlayerId};
use crate::world::UnitId;

/// One order for [`World::step`](crate::World::step).
///
/// Commands are validated during the step, not when built: they may refer to units that died
/// between issue and execution, which is normal in lockstep play.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    /// `player` orders `units` to move to `target`, a world position in tile units. Unknown
    /// ids and units of other players are ignored, and so is the whole order if `target` is
    /// on an impassable or off-map tile.
    Move {
        /// Who gives the order.
        player: PlayerId,
        /// The units to order, in any order; duplicates are harmless.
        units: Vec<UnitId>,
        /// Destination in tile units.
        target: FxVec,
    },
    /// `owner` places a `kind` building with its north-west tile at `origin`. Ignored unless
    /// it passes the placement rules ([`World::can_place`](crate::World::can_place)) when it
    /// executes.
    PlaceBuilding {
        /// Who builds it.
        owner: PlayerId,
        /// The building type.
        kind: BuildingKind,
        /// North-west tile of the footprint.
        origin: (i32, i32),
    },
}
