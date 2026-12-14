//! Base levels: a player's base grows through levels that unlock what needs them.
//!
//! The tables are [`BaseLevels`](crate::rules::BaseLevels) and
//! [`Recipe::needs_base`](crate::rules::Recipe::needs_base).
//!
//! # Rules
//! - Every player starts at [`BaseLevel::FIRST`].
//! - **Upgrade**: the upgrade to the next level is an [`Item::BaseLevel`], queued and made at
//!   the building type of [`BaseLevels::at`](crate::rules::BaseLevels::at) (the construction
//!   yard) like anything else. When it is finished the player is at that level.
//! - **Locks** ([`World::lock`]): an item can be queued only if its recipe's `needs_base` is
//!   at most the player's level. A level upgrade further needs: the level above the player's
//!   current one, no other level upgrade queued at any of the player's producers, and the
//!   upgrade's needed buildings standing. A queued upgrade whose needed buildings go missing
//!   waits in its queue, making no progress, until they are back or it is cancelled.
//! - **Losing the yard**: a player with none of the upgrades' building type left (after
//!   destroyed buildings are removed) drops to level 1. What they already have stays, but
//!   every queued item that needs a higher level leaves its queue and what was paid for it
//!   comes back, as with a cancel (so no queue waits on a level that may never come back). A
//!   new yard starts them over from level 1.

use alloc::vec::Vec;

use super::building::Building;
use super::production::Item;
use crate::rules::{BaseLevel, BuildingKind, PlayerId};
use crate::world::World;

/// Why a player cannot queue an item now ([`World::lock`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lock {
    /// It needs this base level, above the player's.
    NeedsBase(BaseLevel),
    /// It is a level upgrade that needs a building of this type standing.
    NeedsBuilding(BuildingKind),
    /// It is a level upgrade to a level the player already has.
    Reached,
    /// It is a level upgrade and one is already queued at one of the player's producers.
    Underway,
}

impl World {
    /// `player`'s base level.
    #[must_use]
    pub fn base_level(&self, player: PlayerId) -> BaseLevel {
        (self.base_levels.get(usize::from(player.0)).copied()).unwrap_or(BaseLevel::FIRST)
    }

    /// Why `player` cannot queue `item` now, if they cannot (see [`level`](self)); `None` when
    /// the level rules let them. Whether a producer of theirs makes it, and has room, is not
    /// asked here.
    #[must_use]
    pub fn lock(&self, player: PlayerId, item: Item) -> Option<Lock> {
        if let Item::BaseLevel(level) = item {
            if self.base_level(player) >= level {
                return Some(Lock::Reached);
            }
            if (self.buildings.iter())
                .filter(|b| b.owner == player)
                .flat_map(|b| &b.production.queue)
                .any(|i| matches!(i, Item::BaseLevel(_)))
            {
                return Some(Lock::Underway);
            }
        }
        self.missing(player, item)
    }

    /// What `player` lacks for `item` to be made: the base level its recipe needs, or for a
    /// level upgrade a needed building. `None` when nothing is lacking.
    pub(crate) fn missing(&self, player: PlayerId, item: Item) -> Option<Lock> {
        let needs_base = self.rules.recipe(item)?.needs_base;
        if needs_base > self.base_level(player) {
            return Some(Lock::NeedsBase(needs_base));
        }
        let Item::BaseLevel(level) = item else {
            return None;
        };
        let upgrade = self.rules.level_upgrade(level)?;
        let has = |kind: BuildingKind| {
            (self.buildings.iter()).any(|b| b.owner == player && b.kind == kind)
        };
        (upgrade.needs.iter().copied())
            .find(|&kind| !has(kind))
            .map(Lock::NeedsBuilding)
    }

    /// Raises `player` to `level` (a finished upgrade).
    pub(crate) fn reach_level(&mut self, player: PlayerId, level: BaseLevel) {
        let i = usize::from(player.0);
        if self.base_levels.len() <= i {
            self.base_levels.resize(i + 1, BaseLevel::FIRST);
        }
        self.base_levels[i] = self.base_levels[i].max(level);
    }

    /// Drops every player above level 1 who has no building of the upgrades' type left back to
    /// level 1, taking what needs a higher level out of their queues and paying it back.
    pub(crate) fn drop_lost_levels(&mut self) {
        let Some(at) = self.rules.base_levels.as_ref().map(|l| l.at) else {
            return;
        };
        for player in (0..=u8::MAX).take(self.base_levels.len()).map(PlayerId) {
            let yard = |b: &Building| b.owner == player && b.kind == at;
            if self.base_level(player) > BaseLevel::FIRST && !self.buildings.iter().any(yard) {
                self.base_levels[usize::from(player.0)] = BaseLevel::FIRST;
                self.unqueue_locked(player);
            }
        }
    }

    /// Takes every item `player` may no longer have out of their producers' queues, paying
    /// back what was spent on it.
    fn unqueue_locked(&mut self, player: PlayerId) {
        let mut refund: u32 = 0;
        for i in 0..self.buildings.len() {
            if self.buildings[i].owner != player {
                continue;
            }
            let locked: Vec<Item> = (self.buildings[i].production.queue.iter())
                .copied()
                .filter(|&item| self.missing(player, item).is_some())
                .collect();
            for item in locked {
                let back = self.buildings[i].production.cancel(item).unwrap_or(0);
                refund = refund.saturating_add(back);
            }
        }
        let credits = self.credits_mut(player);
        *credits = credits.saturating_add(refund);
    }
}

#[cfg(test)]
mod tests;
