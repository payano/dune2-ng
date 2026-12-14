//! The production commands and the production step on the world (see [`production`](super)).

use alloc::vec::Vec;

use super::{Item, QUEUE_LIMIT, due, exit_tile};
use crate::base::building::{Building, BuildingId};
use crate::fx::FxVec;
use crate::rules::{PlayerId, Recipe, UnitKind};
use crate::world::World;

/// The production commands and step 3 of [`World::step`].
impl World {
    /// Applies [`Command::Queue`](crate::Command::Queue): appends `item` to `player`'s
    /// `producer` if it makes the item, its queue has room and nothing locks it
    /// ([`World::lock`]). Walls (no production time) are placed, never queued.
    pub(crate) fn queue_item(&mut self, player: PlayerId, producer: BuildingId, item: Item) {
        if self.lock(player, item).is_some() {
            return;
        }
        let rules = &self.rules;
        let made_here = |b: &Building| {
            rules
                .recipe(item)
                .is_some_and(|r| r.made_at == b.kind && r.ticks > 0)
        };
        if let Some(b) = own_building_mut(&mut self.buildings, player, producer)
            && made_here(b)
            && b.production.queue.len() < QUEUE_LIMIT
        {
            b.production.queue.push(item);
        }
    }

    /// Applies [`Command::Cancel`](crate::Command::Cancel): takes `item` out of `player`'s
    /// `producer`'s queue and pays back what was spent on it.
    pub(crate) fn cancel_item(&mut self, player: PlayerId, producer: BuildingId, item: Item) {
        let refund = own_building_mut(&mut self.buildings, player, producer)
            .and_then(|b| b.production.cancel(item));
        if let Some(refund) = refund {
            let credits = self.credits_mut(player);
            *credits = credits.saturating_add(refund);
        }
    }

    /// Applies [`Command::SetRally`](crate::Command::SetRally): sets or clears the rally point
    /// of `player`'s `producer`, unless the point is on an impassable or off-map tile.
    pub(crate) fn set_rally(
        &mut self,
        player: PlayerId,
        producer: BuildingId,
        rally: Option<FxVec>,
    ) {
        if rally.is_some_and(|p| {
            let (x, y) = p.tile();
            !self.map.is_passable(x, y)
        }) {
            return;
        }
        let rules = &self.rules;
        if let Some(b) = own_building_mut(&mut self.buildings, player, producer)
            && rules.is_producer(b.kind)
        {
            b.production.rally = rally;
        }
    }

    /// Runs one tick of every producer's queue, in building id order (see [`production`](super)).
    pub(crate) fn run_production(&mut self) {
        // Whether each player's production advances this tick, by player id, filled as met.
        let mut powered: Vec<Option<bool>> = Vec::new();
        for i in 0..self.buildings.len() {
            let Some((item, recipe)) = self.buildings[i].production.head(&self.rules) else {
                continue;
            };
            if !self.advance(i, item, recipe, &mut powered) {
                continue;
            }
            match item {
                Item::Unit(kind) => self.roll_out(i, kind),
                // A finished building waits for its owner to place it.
                Item::Building(_) => {}
                Item::BaseLevel(level) => {
                    let owner = self.buildings[i].owner;
                    self.buildings[i].production.pop();
                    self.reach_level(owner, level);
                }
            }
        }
    }

    /// One tick of producer `i`'s first item, `item` made by `recipe`: it advances if its
    /// owner lacks nothing it needs ([`level`](crate::base::level)), their power allows
    /// (`powered` keeps that per player id for the tick) and they can pay the tick's share.
    /// Returns whether the item is finished.
    fn advance(
        &mut self,
        i: usize,
        item: Item,
        recipe: Recipe,
        powered: &mut Vec<Option<bool>>,
    ) -> bool {
        let building = &self.buildings[i];
        let owner = building.owner;
        let (progress, spent) = (building.production.progress, building.production.spent);
        if progress >= recipe.ticks {
            return true;
        }
        if self.missing(owner, item).is_some() {
            return false;
        }
        let slot = usize::from(owner.0);
        if powered.len() <= slot {
            powered.resize(slot + 1, None);
        }
        let advances = *powered[slot].get_or_insert_with(|| {
            self.power(owner)
                .advances(self.rules.low_power_min_speed, self.tick())
        });
        if !advances {
            return false;
        }
        let share = due(recipe, progress, spent);
        let credits = self.credits_mut(owner);
        if *credits < share {
            return false;
        }
        *credits -= share;
        let p = &mut self.buildings[i].production;
        p.spent += share;
        p.progress += 1;
        p.progress >= recipe.ticks
    }

    /// Rolls the finished `kind` unit at the head of producer `i`'s queue out onto its exit
    /// tile and sends it to the rally point (harvesters start harvesting instead); it waits
    /// inside while no tile is free.
    fn roll_out(&mut self, i: usize, kind: UnitKind) {
        let building = &self.buildings[i];
        let (owner, rally) = (building.owner, building.production.rally);
        let Some((x, y)) = exit_tile(&self.map, &self.units, building, rally) else {
            return;
        };
        self.buildings[i].production.pop();
        let id = self.add_unit(owner, kind, FxVec::tile_center(x, y));
        let harvester = self.unit(id).is_some_and(|u| u.harvest.is_some());
        if let Some(rally) = rally
            && !harvester
        {
            self.order_move(alloc::vec![id], rally);
        }
    }

    /// Makes `kind` a finished building at the head of `producer`'s queue, ready for a
    /// [`Command::PlaceBuilding`](crate::Command::PlaceBuilding), whatever the producer's type: for
    /// tests of placement.
    #[cfg(test)]
    pub(crate) fn stock(&mut self, producer: BuildingId, kind: crate::rules::BuildingKind) {
        let recipe = self
            .rules
            .recipe(Item::Building(kind))
            .expect("a producible kind");
        let i = self
            .buildings
            .binary_search_by_key(&producer, |b| b.id)
            .expect("an existing producer");
        let p = &mut self.buildings[i].production;
        p.queue = alloc::vec![Item::Building(kind)];
        (p.progress, p.spent) = (recipe.ticks, recipe.cost);
    }
}

/// The building with `id` in `buildings` (sorted by id) if `player` owns it.
fn own_building_mut(
    buildings: &mut [Building],
    player: PlayerId,
    id: BuildingId,
) -> Option<&mut Building> {
    let i = buildings.binary_search_by_key(&id, |b| b.id).ok()?;
    let building = &mut buildings[i];
    (building.owner == player).then_some(building)
}
