//! Commands: the only way anything outside the simulation changes it.
//!
//! The client turns input into commands, AI players emit them through the same path, and the
//! network layer exchanges them between peers. A command is the shared truth once issued: it
//! carries only integers and fixed-point values, never floats.
//!
//! The world applies commands at the start of each step, then ends the units' orders that
//! are done and starts their queued ones (see [`World::step`]).

use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::base::building::BuildingId;
use crate::base::economy::Job;
use crate::base::production::Item;
use crate::fx::{Fx, FxVec};
use crate::rules::{BuildingKind, PlayerId, Rules};
use crate::units::combat::{self, Target};
use crate::units::crowd;
use crate::world::{Unit, UnitId, World};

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
    /// destroyed (see [`combat`]). Skipped if it is gone or the player's own
    /// when the order starts.
    Attack(Target),
    /// Armed units only: drive to this position, taking on enemies met on the way (see
    /// [`combat`]). Ends when the unit stops with nothing left to fight.
    /// Skipped like [`Order::Move`].
    AttackMove(FxVec),
    /// Armed units only: go to this position and defend it, chasing enemies that come near
    /// and returning afterwards (see [`combat`]). Lasts until another order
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

/// Applying commands and running units' orders: step 2 of [`World::step`].
impl World {
    /// Applies one command (see [`World::step`]).
    pub(crate) fn apply(&mut self, command: &Command) {
        match command {
            Command::Order {
                player,
                units,
                order,
                queue,
            } => self.apply_order(*player, units, *order, *queue),
            &Command::PlaceBuilding {
                owner,
                kind,
                origin,
            } => self.apply_placement(owner, kind, origin),
            &Command::Queue {
                player,
                producer,
                item,
            } => self.queue_item(player, producer, item),
            &Command::Cancel {
                player,
                producer,
                item,
            } => self.cancel_item(player, producer, item),
            &Command::SetRally {
                player,
                producer,
                rally,
            } => self.set_rally(player, producer, rally),
            Command::SetRules(rules) => {
                if self.rules.check_change(rules).is_ok() {
                    self.set_rules((**rules).clone());
                }
            }
        }
    }

    /// Applies [`Command::Order`]: `player`'s `units` that `order` applies to start it, or
    /// queue it if `queue` is set and they are under orders.
    fn apply_order(&mut self, player: PlayerId, units: &[UnitId], order: Order, queue: bool) {
        if !self.order_valid(player, order) {
            return;
        }
        let mut ids: Vec<UnitId> = units
            .iter()
            .copied()
            .filter(|&id| {
                self.unit(id)
                    .is_some_and(|u| u.owner == player && order_applies(&self.rules, u, order))
            })
            .collect();
        ids.sort_unstable();
        ids.dedup();
        // Units already under orders queue it; the rest start it now.
        let mut start = Vec::new();
        for id in ids {
            let Some(unit) = self.unit_mut(id) else {
                continue;
            };
            if queue && unit.order.is_some() {
                unit.queue.push(order);
            } else {
                unit.queue.clear();
                start.push(id);
            }
        }
        match order {
            Order::Move(_) | Order::AttackMove(_) => self.order_group(start, order),
            _ => {
                for id in start {
                    if let Some(i) = self.unit_index(id) {
                        self.begin(i, order);
                    }
                }
            }
        }
    }

    /// Orders `ids` (existing units, in any order, duplicates allowed) to `target`, as one
    /// group; ignored if `target` is on an impassable or off-map tile (see [`World::step`]).
    /// Their queued orders stay.
    pub(crate) fn order_move(&mut self, ids: Vec<UnitId>, target: FxVec) {
        self.order_group(ids, Order::Move(target));
    }

    /// Starts `order`, a [`Order::Move`] or [`Order::AttackMove`], for `ids` (units it applies
    /// to, in any order, duplicates allowed; ids of units gone are skipped) as one group, which
    /// shares an arrival radius; ignored if its point is on an impassable or off-map tile.
    fn order_group(&mut self, ids: Vec<UnitId>, order: Order) {
        let (Order::Move(target) | Order::AttackMove(target)) = order else {
            unreachable!("order_group takes moves and attack-moves");
        };
        let (tx, ty) = target.tile();
        if !self.map.is_passable(tx, ty) {
            return;
        }
        // Units are sorted by id, so sorted indices keep id order.
        let mut indices: Vec<usize> = ids
            .into_iter()
            .filter_map(|id| self.unit_index(id))
            .collect();
        indices.sort_unstable();
        indices.dedup();
        let arrive_radius = crowd::arrival_radius(indices.len());
        for i in indices {
            self.begin_move(i, target, arrive_radius);
            self.units[i].order = Some(order);
        }
    }

    /// Whether `order` from `owner` can start now: a passable tile to move to, harvest at,
    /// attack-move to or guard, a refinery of the owner's to unload at, an enemy to attack.
    fn order_valid(&self, owner: PlayerId, order: Order) -> bool {
        match order {
            Order::Attack(target) => self.is_enemy(owner, target) && self.sees(owner, target),
            Order::Move(target) | Order::AttackMove(target) | Order::Guard(target) => {
                let (x, y) = target.tile();
                self.map.is_passable(x, y)
            }
            Order::Harvest((x, y)) => self.map.is_passable(x, y),
            Order::Unload(b) => self.building(b).is_some_and(|b| {
                b.owner == owner && self.rules.building(b.kind).is_some_and(|t| t.refinery)
            }),
        }
    }

    /// Starts unit `i` moving to `target` under a move order.
    fn begin_move(&mut self, i: usize, target: FxVec, arrive_radius: Fx) {
        let unit = &mut self.units[i];
        unit.order = Some(Order::Move(target));
        unit.target = Some(target);
        unit.path.clear();
        unit.arrive_radius = arrive_radius;
        unit.stall = 0;
        if let Some(harvest) = &mut unit.harvest {
            harvest.job = Job::Manual;
        }
        let id = unit.id;
        self.request_path(id);
    }

    /// Starts `order` (valid, see [`World::order_valid`], and applying to the unit) for unit
    /// `i` on its own. Returns whether it started: an unload with no way to its refinery does
    /// not.
    fn begin(&mut self, i: usize, order: Order) -> bool {
        let unit = &self.units[i];
        let (id, owner, tile) = (unit.id, unit.owner, unit.pos.tile());
        let (job, target) = match order {
            Order::Move(target) => {
                self.begin_move(i, target, crowd::arrival_radius(1));
                return true;
            }
            Order::AttackMove(target) | Order::Guard(target) => {
                self.begin_move(i, target, crowd::arrival_radius(1));
                self.units[i].order = Some(order);
                return true;
            }
            Order::Attack(target) => {
                // The combat step chases it, this very tick.
                let unit = &mut self.units[i];
                unit.order = Some(order);
                unit.aim = Some(target);
                unit.target = None;
                unit.path.clear();
                unit.stall = 0;
                return true;
            }
            Order::Harvest((x, y)) => (Job::Gather, FxVec::tile_center(x, y)),
            Order::Unload(refinery) => match self.head_for_refinery(owner, tile, Some(refinery)) {
                (job @ Job::Return(_), Some(target)) => (job, target),
                _ => return false,
            },
        };
        let unit = &mut self.units[i];
        if matches!(order, Order::Harvest(_)) {
            // Harvesting has no end: it ends the queue too.
            unit.order = None;
            unit.queue.clear();
        } else {
            unit.order = Some(order);
        }
        // Harvest and unload orders apply only to harvesters (`order_applies`).
        if let Some(harvest) = &mut unit.harvest {
            harvest.job = job;
        }
        unit.target = Some(target);
        unit.path.clear();
        unit.arrive_radius = crowd::arrival_radius(1);
        unit.stall = 0;
        self.request_path(id);
        true
    }

    /// Ends the orders that are done, in unit id order, and starts each such unit's next
    /// queued order, skipping those that can no longer start. A move is done when the unit
    /// stops; an unload when the harvester is no longer returning to or unloading at that
    /// refinery; an attack when its target is gone; an attack-move when the unit stops with
    /// no aim; a guard when an order is queued after it. A unit whose attack or guard ends
    /// stops where it is.
    pub(crate) fn run_orders(&mut self) {
        for i in 0..self.units.len() {
            let unit = &self.units[i];
            let done = match unit.order {
                None => continue,
                Some(Order::Move(_)) => unit.target.is_none(),
                Some(Order::Unload(b)) => !matches!(
                    unit.harvest.map(|h| h.job),
                    Some(Job::Return(r) | Job::Unload(r)) if r == b
                ),
                Some(Order::Harvest(_)) => true,
                Some(Order::Attack(target)) => !self.is_enemy(unit.owner, target),
                Some(Order::AttackMove(_)) => unit.target.is_none() && unit.aim.is_none(),
                Some(Order::Guard(_)) => !unit.queue.is_empty(),
            };
            if !done {
                continue;
            }
            let unit = &mut self.units[i];
            if matches!(unit.order, Some(Order::Attack(_) | Order::Guard(_))) {
                unit.target = None;
                unit.path.clear();
                unit.stall = 0;
                unit.aim = None;
            }
            unit.order = None;
            let owner = self.units[i].owner;
            while !self.units[i].queue.is_empty() {
                let next = self.units[i].queue.remove(0);
                if self.order_valid(owner, next) && self.begin(i, next) {
                    break;
                }
            }
        }
    }
}

/// Whether `order` is one `unit` can carry out: anyone moves, only harvesters harvest and
/// unload, only armed units attack, attack-move and guard.
fn order_applies(rules: &Rules, unit: &Unit, order: Order) -> bool {
    match order {
        Order::Move(_) => true,
        Order::Harvest(_) | Order::Unload(_) => unit.harvest.is_some(),
        Order::Attack(_) | Order::AttackMove(_) | Order::Guard(_) => combat::armed(rules, unit),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Map;
    use crate::rules::tests::rules;
    use crate::world::tests::{TILE, centre, map_with_mountains, move_to, raw_vec, unit};
    use alloc::vec;

    fn queue_move(units: &[UnitId], target: FxVec) -> Command {
        Command::Order {
            player: PlayerId(0),
            units: units.to_vec(),
            order: Order::Move(target),
            queue: true,
        }
    }

    #[test]
    fn queued_moves_run_one_after_another() {
        let mut world = World::new(rules(), Map::new(12, 12), 1);
        let id = world.spawn_with_speed(centre(1, 1), Fx::from_ratio(1, 2));
        let (a, b, c) = (centre(6, 1), centre(6, 6), centre(1, 6));
        world.step(&[
            move_to(&[id], a),
            queue_move(&[id], b),
            queue_move(&[id], c),
        ]);
        assert_eq!(unit(&world, id).order, Some(Order::Move(a)));
        assert_eq!(unit(&world, id).queue, [Order::Move(b), Order::Move(c)]);
        // Each leg ends where it should before the next one starts.
        let mut visited = Vec::new();
        for _ in 0..200 {
            world.step(&[]);
            let u = unit(&world, id);
            if u.target.is_none() && visited.last() != Some(&u.pos) {
                visited.push(u.pos);
            }
        }
        assert_eq!(visited, [a, b, c]);
        assert_eq!(unit(&world, id).order, None);
        assert!(unit(&world, id).queue.is_empty());
    }

    #[test]
    fn queueing_on_an_idle_unit_starts_at_once_and_an_order_replaces_the_queue() {
        let mut world = World::new(rules(), Map::new(12, 12), 1);
        let id = world.spawn_with_speed(centre(1, 1), Fx::ZERO);
        world.step(&[queue_move(&[id], centre(5, 5))]);
        assert_eq!(unit(&world, id).target, Some(centre(5, 5)));
        assert!(unit(&world, id).queue.is_empty());
        world.step(&[
            queue_move(&[id], centre(6, 6)),
            queue_move(&[id], centre(7, 7)),
        ]);
        assert_eq!(unit(&world, id).queue.len(), 2);
        // A plain order drops the queue and goes at once.
        world.step(&[move_to(&[id], centre(2, 8))]);
        assert_eq!(unit(&world, id).target, Some(centre(2, 8)));
        assert!(unit(&world, id).queue.is_empty());
        // An order to an impassable tile is ignored whole: the queue stays too.
        world.step(&[queue_move(&[id], centre(6, 6))]);
        world.step(&[move_to(&[id], centre(-1, 3))]);
        assert_eq!(unit(&world, id).target, Some(centre(2, 8)));
        assert_eq!(unit(&world, id).queue, [Order::Move(centre(6, 6))]);
    }

    #[test]
    fn only_harvesters_take_harvest_and_unload_orders() {
        let mut world = World::new(rules(), Map::new(8, 8), 1);
        let id = world.spawn_with_speed(centre(1, 1), Fx::ZERO);
        let harvest = Command::Order {
            player: PlayerId(0),
            units: vec![id],
            order: Order::Harvest((5, 5)),
            queue: false,
        };
        world.step(&[harvest]);
        assert_eq!(unit(&world, id).target, None);
        assert_eq!(unit(&world, id).order, None);
    }

    // Zero-speed units below keep their targets, so the effect of each command stays visible.

    #[test]
    fn move_sets_the_target_of_listed_units_only() {
        let mut world = World::new(rules(), Map::new(8, 8), 1);
        let a = world.spawn_with_speed(centre(1, 1), Fx::ZERO);
        let b = world.spawn_with_speed(centre(2, 1), Fx::ZERO);
        let c = world.spawn_with_speed(centre(3, 1), Fx::ZERO);
        let target = centre(6, 6);
        world.step(&[move_to(&[c, a], target)]);
        assert_eq!(unit(&world, a).target, Some(target));
        assert_eq!(unit(&world, b).target, None);
        assert_eq!(unit(&world, c).target, Some(target));
    }

    #[test]
    fn later_moves_override_earlier_ones_in_the_same_step() {
        let mut world = World::new(rules(), Map::new(8, 8), 1);
        let a = world.spawn_with_speed(centre(1, 1), Fx::ZERO);
        let b = world.spawn_with_speed(centre(2, 1), Fx::ZERO);
        world.step(&[move_to(&[a, b], centre(5, 5)), move_to(&[a], centre(6, 2))]);
        assert_eq!(unit(&world, a).target, Some(centre(6, 2)));
        assert_eq!(unit(&world, b).target, Some(centre(5, 5)));

        world.step(&[move_to(&[b], centre(0, 7))]);
        assert_eq!(unit(&world, a).target, Some(centre(6, 2)));
        assert_eq!(unit(&world, b).target, Some(centre(0, 7)));
    }

    #[test]
    fn unknown_ids_and_duplicates_are_harmless() {
        let build = || {
            let mut world = World::new(rules(), Map::new(8, 8), 1);
            let a = world.spawn_with_speed(centre(1, 1), Fx::from_ratio(1, 4));
            let b = world.spawn_with_speed(centre(2, 1), Fx::from_ratio(1, 4));
            (world, a, b)
        };
        let (mut clean, a, _) = build();
        clean.step(&[move_to(&[a], centre(5, 5))]);

        let (mut noisy, a, b) = build();
        noisy.step(&[move_to(
            &[UnitId(7), a, a, UnitId(u32::MAX), a],
            centre(5, 5),
        )]);
        assert_eq!(noisy.units().len(), 2);
        assert_eq!(unit(&noisy, b).target, None);
        assert_eq!(noisy.units(), clean.units());
        assert_eq!(noisy.checksum(), clean.checksum());
    }

    #[test]
    fn moves_to_impassable_or_off_map_targets_are_ignored() {
        let mut world = World::new(rules(), map_with_mountains(4, 4, &[(2, 2)]), 1);
        let id = world.spawn_with_speed(centre(0, 0), Fx::ZERO);
        let order = centre(3, 3);
        world.step(&[move_to(&[id], order)]);

        let side = 4 * TILE;
        let rejected = [
            centre(2, 2),
            raw_vec(-1, 0),
            raw_vec(0, -1),
            raw_vec(side, 0),
            raw_vec(0, side),
            raw_vec(side - 1, side),
            raw_vec(i32::MIN, i32::MIN),
            raw_vec(i32::MAX, i32::MAX),
        ];
        for target in rejected {
            world.step(&[move_to(&[id], target)]);
            assert_eq!(unit(&world, id).target, Some(order), "{target:?}");
        }

        for target in [raw_vec(0, 0), raw_vec(side - 1, side - 1)] {
            world.step(&[move_to(&[id], target)]);
            assert_eq!(unit(&world, id).target, Some(target), "{target:?}");
        }
    }
}
