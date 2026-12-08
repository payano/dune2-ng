//! Commands: the only way anything outside the simulation changes it.
//!
//! The client turns input into commands, AI players emit them through the same path, and the
//! network layer exchanges them between peers. A command is the shared truth once issued: it
//! carries only integers and fixed-point values, never floats.

use alloc::vec::Vec;

use crate::building::BuildingId;
use crate::fx::FxVec;
use crate::production::Item;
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
    /// `owner` places a ready `kind` building with its north-west tile at `origin`, taking it
    /// from the queue of the owner's producer with the lowest id that holds one (see
    /// [`production`](crate::production)). Ignored unless such a building is ready and the
    /// placement passes the rules ([`World::can_place`](crate::World::can_place)) when it
    /// executes; the ready building then keeps waiting.
    PlaceBuilding {
        /// Who builds it.
        owner: PlayerId,
        /// The building type.
        kind: BuildingKind,
        /// North-west tile of the footprint.
        origin: (i32, i32),
    },
    /// `player` appends `item` to the queue of `producer`. Ignored unless the producer is the
    /// player's, makes that item, and has fewer than
    /// [`QUEUE_LIMIT`](crate::production::QUEUE_LIMIT) items queued.
    Queue {
        /// Who orders it.
        player: PlayerId,
        /// The building whose queue gets the item.
        producer: BuildingId,
        /// What to make.
        item: Item,
    },
    /// `player` removes the last queued copy of `item` from `producer`'s queue; what was
    /// paid for it comes back. Ignored if there is none, or the producer is not the player's.
    Cancel {
        /// Who cancels.
        player: PlayerId,
        /// The building whose queue holds the item.
        producer: BuildingId,
        /// What to cancel.
        item: Item,
    },
    /// `player` sets or clears the rally point of `producer`. Ignored unless the producer is
    /// the player's and makes something, and the point is on a passable tile.
    SetRally {
        /// Who sets it.
        player: PlayerId,
        /// The producer.
        producer: BuildingId,
        /// Where its finished units go, in tile units; `None` clears it.
        rally: Option<FxVec>,
    },
}
