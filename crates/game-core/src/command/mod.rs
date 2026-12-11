//! Commands: the only way anything outside the simulation changes it.
//!
//! The client turns input into commands, AI players emit them through the same path, and the
//! network layer exchanges them between peers. A command is the shared truth once issued: it
//! carries only integers and fixed-point values, never floats.
//!
//! The world applies commands at the start of each step, then ends the units' orders that
//! are done and starts their queued ones (see [`World::step`]).

mod orders;

use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::base::building::BuildingId;
use crate::base::production::Item;
use crate::fx::{Fx, FxVec};
use crate::rules::{BuildingKind, PlayerId, Rules};
use crate::units::combat::Target;
use crate::world::{UnitId, World};

/// What a player orders a unit to do ([`Command::Order`]). A unit carries out one order at
/// a time ([`Unit::order`](crate::Unit::order)) and keeps the rest queued
/// ([`Unit::queue`](crate::Unit::queue)), next first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Order {
    /// Drive to this position (tile units). Ends when the unit stops (it may stop short in a
    /// crowd, or at the nearest reachable tile). Skipped if the tile is impassable or off the
    /// map when the order starts.
    Move(FxVec),
    /// Harvesters only: drive to this ore tile and gather there, then carry on harvesting on
    /// their own (see [`economy`](crate::base::economy)). Harvesting has no end, so it ends the
    /// queue: orders queued after it are dropped when it starts.
    Harvest((i32, i32)),
    /// Harvesters only: drive to this refinery of the owner's and unload there, then take the
    /// next order (or carry on harvesting). Skipped if the building is no refinery of the
    /// owner's when the order starts; ends if it goes away on the way.
    Unload(BuildingId),
    /// Armed units only: chase this enemy unit or building and fire at it until it is
    /// destroyed (see [`combat`](crate::units::combat)). Skipped if it is gone or the player's own
    /// when the order starts.
    Attack(Target),
    /// Armed units only: drive to this position, taking on enemies met on the way (see
    /// [`combat`](crate::units::combat)). Ends when the unit stops with nothing left to fight.
    /// Skipped like [`Order::Move`].
    AttackMove(FxVec),
    /// Armed units only: go to this position and defend it, chasing enemies that come near
    /// and returning afterwards (see [`combat`](crate::units::combat)). Lasts until another order
    /// is queued after it. Skipped like [`Order::Move`].
    Guard(FxVec),
}

impl Order {
    /// Where the order leads, as a point in tile units: the target point, the ore tile's
    /// centre, the refinery footprint's centre, or the attacked unit's position or
    /// building's centre (`None` if it is gone).
    #[must_use]
    pub fn point(&self, world: &World) -> Option<FxVec> {
        let centre = |b: &crate::Building| {
            let half = |o: i32, s: i32| Fx::from_ratio(2 * o + s, 2);
            FxVec::new(half(b.origin.0, b.size.0), half(b.origin.1, b.size.1))
        };
        match *self {
            Order::Move(p) | Order::AttackMove(p) | Order::Guard(p) => Some(p),
            Order::Harvest((x, y)) => Some(FxVec::tile_center(x, y)),
            Order::Unload(b) | Order::Attack(Target::Building(b)) => world.building(b).map(centre),
            Order::Attack(Target::Unit(u)) => world.unit(u).map(|u| u.pos),
        }
    }
}

/// One order for [`World::step`](crate::World::step).
///
/// Commands are validated during the step, not when built: they may refer to units that died
/// between issue and execution, which is normal in lockstep play.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    /// `player` gives `units` an [`Order`]: at once (`queue` false: it replaces whatever they
    /// were doing and had queued), or after the orders they already have (`queue` true; a
    /// unit with none starts it at once). Unknown ids and units of other players are ignored;
    /// so are units the order does not apply to (only harvesters harvest and unload, only
    /// armed units attack, attack-move and guard). See
    /// [`Order`] for when an order is ignored or ends.
    Order {
        /// Who gives the order.
        player: PlayerId,
        /// The units to order, in any order; duplicates are harmless.
        units: Vec<UnitId>,
        /// What to do.
        order: Order,
        /// Whether to do it after the orders already given.
        queue: bool,
    },
    /// `owner` places a ready `kind` building with its north-west tile at `origin`, taking it
    /// from the queue of the owner's producer with the lowest id that holds one (see
    /// [`production`](crate::base::production)). Ignored unless such a building is ready and the
    /// placement passes the rules ([`World::can_place`](crate::World::can_place)) when it
    /// executes; the ready building then keeps waiting. A wall
    /// ([`BuildingType::wall`](crate::BuildingType::wall)) is not taken from a queue: it needs
    /// a building of the owner's that makes it and the credits, paid when it is placed.
    PlaceBuilding {
        /// Who builds it.
        owner: PlayerId,
        /// The building type.
        kind: BuildingKind,
        /// North-west tile of the footprint.
        origin: (i32, i32),
    },
    /// `player` appends `item` to the queue of `producer`. Ignored unless the producer is the
    /// player's, makes that item (walls are never queued), and has fewer than
    /// [`QUEUE_LIMIT`](crate::base::production::QUEUE_LIMIT) items queued.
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
    /// The game's rules are replaced by these, from the start of this step: edited data files
    /// loaded into a running game. Ignored unless they pass
    /// [`Rules::check_change`](crate::Rules::check_change) against the rules in force.
    /// Existing units take their type's new speed; units and buildings keep their share of
    /// full health; harvesters' loads are cut to a smaller hold. Everything else follows
    /// the new tables as it is next used (in `World::set_rules`).
    /// Every peer must receive it like any command.
    SetRules(Box<Rules>),
}

impl Command {
    /// A [`Command::Order`] that moves `units` of `player` to `target` at once.
    #[must_use]
    pub fn move_to(player: PlayerId, units: Vec<UnitId>, target: FxVec) -> Command {
        Command::Order {
            player,
            units,
            order: Order::Move(target),
            queue: false,
        }
    }
}
