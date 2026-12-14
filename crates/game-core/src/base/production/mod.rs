//! Production: queues on producer buildings that turn credits into units, buildings and base
//! levels.
//!
//! A unit or building type with a [`Recipe`] is made at a building of the recipe's
//! `made_at` kind, a *producer*. Every building carries a [`Production`] state; only
//! producers ever have anything in it.
//!
//! # Rules
//! - **Queue** ([`Command::Queue`](crate::Command::Queue)): a player appends an item to one of
//!   their producers that makes it, up to [`QUEUE_LIMIT`] items. Queuing costs nothing yet.
//! - **Progress**: only the first item of a queue is in production. Each tick (each tick its
//!   owner's power allows, see [`power`](crate::base::power)) it advances by
//!   one tick of its recipe and pays what that tick costs ([`due`]): the cost spread evenly
//!   over the production time, rounded so the ticks add up to exactly the cost. A player who
//!   cannot pay a tick's share keeps the item where it is (it waits for money); producers are
//!   served in building id order, so a lower id gets the money first.
//! - **Finished unit**: it rolls out on the free tile around the producer nearest to the
//!   rally point, or to the middle of the producer's south side without one ([`exit_tile`]).
//!   Tiles without a unit on them come first; if no passable tile touches the producer, the
//!   unit waits inside and the queue with it. A rolled-out unit drives to the rally point,
//!   except harvesters, which start harvesting.
//! - **Locks**: an item is queued, and advances, only while its owner has the base level and
//!   buildings it needs ([`level`](crate::base::level)).
//! - **Finished level upgrade**: its owner's base reaches that level.
//! - **Finished building**: it is *ready* and waits at the head of the queue, holding the
//!   queue up, until its owner places it
//!   ([`Command::PlaceBuilding`](crate::Command::PlaceBuilding)), which takes the ready building
//!   from the owner's producer with the lowest id holding one.
//! - **Cancel** ([`Command::Cancel`](crate::Command::Cancel)): removes the last queued copy of
//!   an item; if that is the one in production (or ready), everything paid for it comes back.
//! - **Rally point** ([`Command::SetRally`](crate::Command::SetRally)): per producer, on a
//!   passable tile, or cleared.
//!
//! A player short of power produces more slowly: see [`power`](crate::base::power).

mod exit;
mod world;

use alloc::vec::Vec;

use crate::fx::FxVec;
use crate::rules::{BaseLevel, BuildingKind, Recipe, Rules, UnitKind};

pub use exit::exit_tile;

/// Most items in one producer's queue, the one in production included.
pub const QUEUE_LIMIT: usize = 5;

/// Something a producer makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Item {
    /// A unit of this type.
    Unit(UnitKind),
    /// A building of this type, placed by its owner once ready.
    Building(BuildingKind),
    /// The upgrade of its owner's base to this level (see [`level`](crate::base::level)).
    BaseLevel(BaseLevel),
}

/// A building's production queue and rally point. Empty for buildings that make nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Production {
    /// Queued items, the one in production first. At most [`QUEUE_LIMIT`].
    pub queue: Vec<Item>,
    /// Ticks of production done on the first item, up to its recipe's `ticks`; equal to it
    /// when the item is finished (a ready building, or a unit waiting to roll out).
    pub progress: u32,
    /// Credits paid for the first item so far.
    pub spent: u32,
    /// Where finished units drive to, if set.
    pub rally: Option<FxVec>,
}

impl Production {
    /// The first item and its recipe, if the queue is not empty.
    #[must_use]
    pub fn head(&self, rules: &Rules) -> Option<(Item, Recipe)> {
        let item = *self.queue.first()?;
        Some((item, rules.recipe(item)?))
    }

    /// Whether the first item is finished.
    #[must_use]
    pub fn is_done(&self, rules: &Rules) -> bool {
        self.head(rules)
            .is_some_and(|(_, r)| self.progress >= r.ticks)
    }

    /// The building type waiting to be placed, if the first item is a finished building.
    #[must_use]
    pub fn ready_building(&self, rules: &Rules) -> Option<BuildingKind> {
        match self.queue.first() {
            Some(&Item::Building(kind)) if self.is_done(rules) => Some(kind),
            _ => None,
        }
    }

    /// Removes the first item and starts on the next.
    pub(crate) fn pop(&mut self) {
        self.queue.remove(0);
        self.progress = 0;
        self.spent = 0;
    }

    /// Removes the last copy of `item` and returns the credits to give back: what was paid
    /// if it was the first item, else nothing. `None` if `item` is not queued.
    pub(crate) fn cancel(&mut self, item: Item) -> Option<u32> {
        let i = self.queue.iter().rposition(|&queued| queued == item)?;
        if i == 0 {
            let refund = self.spent;
            self.pop();
            Some(refund)
        } else {
            self.queue.remove(i);
            Some(0)
        }
    }
}

/// The credits the next tick of production costs, after `progress` ticks with `spent` paid:
/// `cost × (progress + 1) / ticks − spent`, rounded down, so the shares add up to exactly
/// `cost` by the last tick. Zero once finished.
#[must_use]
pub fn due(recipe: Recipe, progress: u32, spent: u32) -> u32 {
    if progress >= recipe.ticks {
        return 0;
    }
    let paid_after = u64::from(recipe.cost) * u64::from(progress + 1) / u64::from(recipe.ticks);
    // At most the cost, so it fits; `spent` is what earlier ticks paid, so at most this.
    u32::try_from(paid_after)
        .unwrap_or(recipe.cost)
        .saturating_sub(spent)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recipe(cost: u32, ticks: u32) -> Recipe {
        Recipe {
            made_at: BuildingKind(0),
            cost,
            ticks,
            needs_base: BaseLevel::FIRST,
        }
    }

    #[test]
    fn the_shares_add_up_to_the_cost() {
        for (cost, ticks) in [(0, 1), (100, 4), (7, 3), (1000, 7), (5, 20), (u32::MAX, 3)] {
            let r = recipe(cost, ticks);
            let (mut progress, mut spent) = (0, 0);
            let mut shares = Vec::new();
            while progress < ticks {
                let share = due(r, progress, spent);
                spent += share;
                progress += 1;
                shares.push(share);
            }
            assert_eq!(spent, cost, "{cost} over {ticks}");
            let (lo, hi) = (shares.iter().min().unwrap(), shares.iter().max().unwrap());
            assert!(hi - lo <= 1, "even shares: {shares:?}");
            assert_eq!(due(r, progress, spent), 0);
        }
    }

    #[test]
    fn cancel_takes_the_last_copy_and_refunds_only_the_first() {
        let unit = Item::Unit(UnitKind(0));
        let post = Item::Building(BuildingKind(2));
        let mut p = Production {
            queue: alloc::vec![unit, post, unit],
            progress: 3,
            spent: 75,
            rally: None,
        };
        assert_eq!(p.cancel(unit), Some(0));
        assert_eq!(p.queue, [unit, post]);
        assert_eq!((p.progress, p.spent), (3, 75));
        assert_eq!(p.cancel(Item::Unit(UnitKind(1))), None);
        assert_eq!(p.cancel(unit), Some(75));
        assert_eq!(p.queue, [post]);
        assert_eq!((p.progress, p.spent), (0, 0));
    }
}

#[cfg(test)]
mod world_tests;
