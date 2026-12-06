//! Commands: the only way anything outside the simulation changes it.
//!
//! The client turns input into commands, AI players emit them through the same path, and the
//! network layer exchanges them between peers. A command is the shared truth once issued: it
//! carries only integers and fixed-point values, never floats.

use alloc::vec::Vec;

use crate::fx::FxVec;
use crate::world::UnitId;

/// One order for [`World::step`](crate::World::step).
///
/// Commands are validated during the step, not when built: they may refer to units that died
/// between issue and execution, which is normal in lockstep play.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    /// Order `units` to move to `target`, a world position in tile units. Unknown ids are
    /// ignored, and so is the whole order if `target` is on an impassable or off-map tile.
    Move {
        /// The units to order, in any order; duplicates are harmless.
        units: Vec<UnitId>,
        /// Destination in tile units.
        target: FxVec,
    },
}
