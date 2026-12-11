//! Production: queues on producer buildings that turn credits into units and buildings.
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
//! - **Finished building**: it is *ready* and waits at the head of the queue, holding the
//!   queue up, until its owner places it ([`Command::PlaceBuilding`](crate::Command::PlaceBuilding)),
//!   which takes the ready building from the owner's producer with the lowest id holding one.
//! - **Cancel** ([`Command::Cancel`](crate::Command::Cancel)): removes the last queued copy of
//!   an item; if that is the one in production (or ready), everything paid for it comes back.
//! - **Rally point** ([`Command::SetRally`](crate::Command::SetRally)): per producer, on a
//!   passable tile, or cleared.
//!
//! A player short of power produces more slowly: see [`power`](crate::base::power).

use alloc::vec::Vec;

use crate::base::building::{Building, BuildingId};
use crate::fx::FxVec;
use crate::map::Map;
use crate::rules::{BuildingKind, PlayerId, Recipe, Rules, UnitKind};
use crate::world::{Unit, World};

/// Most items in one producer's queue, the one in production included.
pub const QUEUE_LIMIT: usize = 5;

/// Something a producer makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Item {
    /// A unit of this type.
    Unit(UnitKind),
    /// A building of this type, placed by its owner once ready.
    Building(BuildingKind),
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

/// Where a unit finished at `producer` rolls out: among the passable tiles touching the
/// footprint (edge or corner), the one whose centre is nearest to `rally`, or without one to
/// the middle of the footprint's south edge; tiles with no unit on them first, ties to the
/// lower row, then column. `None` if no passable tile touches the footprint.
#[must_use]
pub fn exit_tile(
    map: &Map,
    units: &[Unit],
    producer: &Building,
    rally: Option<FxVec>,
) -> Option<(i32, i32)> {
    let (x0, y0) = producer.origin;
    let (w, h) = producer.size;
    let one = i64::from(crate::fx::Fx::ONE.raw());
    // Target in raw fixed-point units, as i64 so squared distances cannot overflow.
    let (gx, gy) = match rally {
        Some(p) => (i64::from(p.x.raw()), i64::from(p.y.raw())),
        None => (
            i64::from(x0) * one + i64::from(w) * one / 2,
            i64::from(y0 + h) * one,
        ),
    };
    let mut best: Option<((bool, i64), (i32, i32))> = None;
    for y in (y0 - 1)..=(y0 + h) {
        for x in (x0 - 1)..=(x0 + w) {
            let on_ring = x == x0 - 1 || x == x0 + w || y == y0 - 1 || y == y0 + h;
            if !on_ring || !map.is_passable(x, y) {
                continue;
            }
            let occupied = units.iter().any(|u| u.pos.tile() == (x, y));
            let dx = i64::from(x) * one + one / 2 - gx;
            let dy = i64::from(y) * one + one / 2 - gy;
            let key = (occupied, dx * dx + dy * dy);
            if best.is_none_or(|(k, _)| key < k) {
                best = Some((key, (x, y)));
            }
        }
    }
    best.map(|(_, tile)| tile)
}

/// The production commands and step 3 of [`World::step`].
impl World {
    /// Applies [`Command::Queue`](crate::Command::Queue): appends `item` to `player`'s
    /// `producer` if it makes the item and its queue has room. Walls (no production time) are
    /// placed, never queued.
    pub(crate) fn queue_item(&mut self, player: PlayerId, producer: BuildingId, item: Item) {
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

    /// Runs one tick of every producer's queue, in building id order (see the module docs).
    pub(crate) fn run_production(&mut self) {
        // Whether each player's production advances this tick, by player id, filled as met.
        let mut powered: Vec<Option<bool>> = Vec::new();
        for i in 0..self.buildings.len() {
            let building = &self.buildings[i];
            let Some((item, recipe)) = building.production.head(&self.rules) else {
                continue;
            };
            let owner = building.owner;
            let (progress, spent) = (building.production.progress, building.production.spent);
            if progress < recipe.ticks {
                let slot = usize::from(owner.0);
                if powered.len() <= slot {
                    powered.resize(slot + 1, None);
                }
                let advances = *powered[slot].get_or_insert_with(|| {
                    self.power(owner)
                        .advances(self.rules.low_power_min_speed, self.tick())
                });
                if !advances {
                    continue;
                }
                let share = due(recipe, progress, spent);
                let credits = self.credits_mut(owner);
                if *credits < share {
                    continue;
                }
                *credits -= share;
                let p = &mut self.buildings[i].production;
                p.spent += share;
                p.progress += 1;
                if p.progress < recipe.ticks {
                    continue;
                }
            }
            let Item::Unit(kind) = item else {
                // A finished building waits for its owner to place it.
                continue;
            };
            let building = &self.buildings[i];
            let rally = building.production.rally;
            let Some((x, y)) = exit_tile(&self.map, &self.units, building, rally) else {
                continue;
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
    }

    /// Makes `kind` a finished building at the head of `producer`'s queue, ready for a
    /// [`Command::PlaceBuilding`](crate::Command::PlaceBuilding), whatever the producer's type: for tests of placement.
    #[cfg(test)]
    pub(crate) fn stock(&mut self, producer: BuildingId, kind: BuildingKind) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::building::BuildingId;
    use crate::fx::Fx;
    use crate::map::Terrain;
    use crate::rules::PlayerId;

    fn recipe(cost: u32, ticks: u32) -> Recipe {
        Recipe {
            made_at: BuildingKind(0),
            cost,
            ticks,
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

    fn producer() -> Building {
        Building {
            id: BuildingId(0),
            owner: PlayerId(0),
            kind: BuildingKind(0),
            origin: (3, 3),
            size: (3, 2),
            production: Production::default(),
            health: 1,
            aim: None,
            cooldown: 0,
        }
    }

    #[test]
    fn units_roll_out_south_or_toward_the_rally_point() {
        let mut map = Map::new(10, 10);
        let b = producer();
        // South side, middle: the footprint spans x 3..6, so x = 4.5 is the middle column.
        assert_eq!(exit_tile(&map, &[], &b, None), Some((4, 5)));
        let rally = |x, y| Some(FxVec::tile_center(x, y));
        assert_eq!(exit_tile(&map, &[], &b, rally(9, 0)), Some((6, 2)));
        assert_eq!(exit_tile(&map, &[], &b, rally(0, 4)), Some((2, 4)));
        // A mountain on the best tile: the next best.
        map.set_terrain(4, 5, Terrain::Mountain);
        let next = exit_tile(&map, &[], &b, None);
        assert!(next == Some((3, 5)) || next == Some((5, 5)), "{next:?}");
        assert_eq!(next, Some((3, 5)), "ties to the lower column");
        // An occupied tile is passed over while a free one exists.
        let unit = Unit {
            id: crate::world::UnitId(0),
            owner: PlayerId(0),
            kind: UnitKind(0),
            pos: FxVec::new(Fx::from_ratio(7, 2), Fx::from_ratio(11, 2)),
            prev_pos: FxVec::ZERO,
            target: None,
            path: Vec::new(),
            speed: Fx::ZERO,
            arrive_radius: Fx::ZERO,
            stall: 0,
            harvest: None,
            order: None,
            queue: Vec::new(),
            health: 1,
            cooldown: 0,
            aim: None,
        };
        assert_eq!(exit_tile(&map, &[unit], &b, None), Some((5, 5)));
        // Walled in: nowhere to go.
        let mut closed = Map::new(10, 10);
        for y in 2..=5 {
            for x in 2..=6 {
                if !b.covers(x, y) {
                    closed.set_terrain(x, y, Terrain::Mountain);
                }
            }
        }
        assert_eq!(exit_tile(&closed, &[], &b, None), None);
    }
}

/// Production through the world: commands, payment, roll-out, rally points, placement.
#[cfg(test)]
mod world_tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::base::building::BuildingId;
    use crate::command::Command;
    use crate::map::Terrain;
    use crate::rules::PlayerId;
    use crate::rules::tests::rules;
    use crate::world::World;

    const P0: PlayerId = PlayerId(0);
    const P1: PlayerId = PlayerId(1);
    const YARD: BuildingId = BuildingId(0);
    /// Test rules: the unit costs 100 over 4 ticks, the harvester 200 over 6, the 2×2
    /// refinery 300 over 5, the 1×1 post 50 over 2; all made at the yard.
    const UNIT: Item = Item::Unit(UnitKind(0));
    const HARVESTER: Item = Item::Unit(UnitKind(1));
    const PLANT: Item = Item::Building(BuildingKind(1));
    const POST: Item = Item::Building(BuildingKind(2));

    /// A 16×12 rock world with player 0's yard at (2, 2) (covering 2..5) and `credits`.
    fn world(credits: u32) -> World {
        let mut map = Map::new(16, 12);
        for y in 0..12 {
            for x in 0..16 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        let mut world = World::new(rules(), map, 3);
        world
            .spawn_building(P0, BuildingKind(0), (2, 2))
            .expect("rock");
        world.set_credits(P0, credits);
        world
    }

    fn queue(item: Item) -> Command {
        Command::Queue {
            player: P0,
            producer: YARD,
            item,
        }
    }

    fn cancel(item: Item) -> Command {
        Command::Cancel {
            player: P0,
            producer: YARD,
            item,
        }
    }

    fn rally(at: Option<FxVec>) -> Command {
        Command::SetRally {
            player: P0,
            producer: YARD,
            rally: at,
        }
    }

    fn production(world: &World) -> &Production {
        &world.building(YARD).expect("the yard").production
    }

    fn run(world: &mut World, ticks: u32) {
        for _ in 0..ticks {
            world.step(&[]);
        }
    }

    #[test]
    fn a_unit_is_paid_for_tick_by_tick_and_rolls_out_south() {
        let mut world = world(1000);
        world.step(&[queue(UNIT), queue(UNIT)]);
        // Production starts in the tick it is queued.
        assert_eq!(
            (production(&world).progress, production(&world).spent),
            (1, 25)
        );
        assert_eq!(world.credits(P0), 975);
        run(&mut world, 2);
        assert_eq!(world.credits(P0), 925);
        assert!(world.units().is_empty());
        world.step(&[]);
        // Finished on the fourth tick: out on the middle tile below the yard.
        assert_eq!(world.credits(P0), 900);
        let unit = &world.units()[0];
        assert_eq!((unit.owner, unit.kind), (P0, UnitKind(0)));
        assert_eq!(unit.pos, FxVec::tile_center(3, 5));
        assert_eq!(unit.target, None);
        assert_eq!(production(&world).queue, [UNIT]);
        assert_eq!(
            (production(&world).progress, production(&world).spent),
            (0, 0)
        );
        // The second one comes out beside the first, which still stands at the door.
        run(&mut world, 4);
        assert_eq!(world.units().len(), 2);
        assert_ne!(world.units()[1].pos.tile(), (3, 5));
        assert!(production(&world).queue.is_empty());
        assert_eq!(world.credits(P0), 800);
    }

    #[test]
    fn production_waits_for_money_and_a_cancel_refunds_it() {
        let mut world = world(60);
        world.step(&[queue(UNIT)]);
        run(&mut world, 5);
        // 25 a tick: two ticks paid, the third waits.
        assert_eq!(
            (production(&world).progress, production(&world).spent),
            (2, 50)
        );
        assert_eq!(world.credits(P0), 10);
        world.step(&[cancel(UNIT)]);
        assert!(production(&world).queue.is_empty());
        assert_eq!(world.credits(P0), 60);
        assert!(world.units().is_empty());
    }

    #[test]
    fn the_lower_producer_id_is_paid_first() {
        let mut world = world(30);
        let second = world
            .spawn_building(P0, BuildingKind(0), (8, 2))
            .expect("rock");
        let queue_at = |producer| Command::Queue {
            player: P0,
            producer,
            item: UNIT,
        };
        world.step(&[queue_at(second), queue_at(YARD)]);
        assert_eq!(production(&world).spent, 25);
        assert_eq!(world.building(second).unwrap().production.spent, 0);
    }

    #[test]
    fn only_the_owner_queues_what_the_producer_makes_up_to_the_limit() {
        let mut world = world(0);
        let plant = world
            .spawn_building(P0, BuildingKind(1), (8, 2))
            .expect("rock");
        let before = world.clone();
        world.step(&[
            Command::Queue {
                player: P1,
                producer: YARD,
                item: UNIT,
            },
            Command::Queue {
                player: P0,
                producer: plant,
                item: UNIT,
            },
            Command::Queue {
                player: P0,
                producer: BuildingId(9),
                item: UNIT,
            },
            queue(Item::Unit(UnitKind(5))),
            queue(Item::Building(BuildingKind(0))),
            cancel(UNIT),
            Command::Cancel {
                player: P1,
                producer: YARD,
                item: UNIT,
            },
        ]);
        let mut idle = before;
        idle.step(&[]);
        assert_eq!(world.checksum(), idle.checksum(), "all ignored");

        let six: Vec<_> = [UNIT, POST, UNIT, HARVESTER, PLANT, UNIT]
            .into_iter()
            .map(queue)
            .collect();
        world.step(&six);
        assert_eq!(
            production(&world).queue,
            [UNIT, POST, UNIT, HARVESTER, PLANT]
        );
        // Cancel takes the last copy; a P1 cancel of P0's queue does nothing.
        world.step(&[
            cancel(UNIT),
            Command::Cancel {
                player: P1,
                producer: YARD,
                item: POST,
            },
        ]);
        assert_eq!(production(&world).queue, [UNIT, POST, HARVESTER, PLANT]);
    }

    #[test]
    fn a_ready_building_waits_for_placement_and_holds_up_the_queue() {
        let mut world = world(1000);
        world.step(&[queue(POST), queue(UNIT)]);
        run(&mut world, 10);
        let rules = world.rules().clone();
        assert_eq!(
            production(&world).ready_building(&rules),
            Some(BuildingKind(2))
        );
        assert_eq!(world.credits(P0), 950, "the unit behind it has not started");
        assert!(world.units().is_empty());
        // A bad site is refused and the post stays ready; a good one takes it.
        let place = |origin| Command::PlaceBuilding {
            owner: P0,
            kind: BuildingKind(2),
            origin,
        };
        world.step(&[place((14, 10))]);
        assert_eq!(world.buildings().len(), 1);
        assert!(production(&world).ready_building(&rules).is_some());
        world.step(&[place((6, 2))]);
        assert_eq!(world.buildings().len(), 2);
        assert_eq!(production(&world).queue, [UNIT]);
        // Placing comes before production in a step: the unit starts in the same tick.
        assert_eq!(production(&world).progress, 1);
        // Cancelling a ready building gives back all it cost.
        world.step(&[cancel(UNIT), queue(POST)]);
        run(&mut world, 3);
        assert!(production(&world).ready_building(&rules).is_some());
        let credits = world.credits(P0);
        world.step(&[cancel(POST)]);
        assert_eq!(world.credits(P0), credits + 50);
    }

    #[test]
    fn units_drive_to_the_rally_point_but_harvesters_go_harvesting() {
        let mut world = world(1000);
        let point = FxVec::tile_center(12, 9);
        world.step(&[rally(Some(point)), queue(UNIT), queue(HARVESTER)]);
        assert_eq!(production(&world).rally, Some(point));
        run(&mut world, 3);
        // Out on the side toward the rally point, and on its way there.
        let unit = world.units()[0].clone();
        assert_eq!(unit.pos.tile(), (5, 5));
        assert_eq!(unit.target, Some(point));
        run(&mut world, 6);
        let harvester = &world.units()[1];
        assert!(harvester.harvest.is_some());
        assert_eq!(harvester.target, None, "no ore on this map: it rests");
        run(&mut world, 200);
        assert_eq!(world.units()[0].pos, point);

        // A rally point on a blocked tile, or for another player's producer, is refused.
        world.step(&[rally(Some(FxVec::tile_center(3, 3)))]);
        assert_eq!(production(&world).rally, Some(point));
        world.step(&[Command::SetRally {
            player: P1,
            producer: YARD,
            rally: None,
        }]);
        assert_eq!(production(&world).rally, Some(point));
        world.step(&[rally(None)]);
        assert_eq!(production(&world).rally, None);
    }

    /// Ticks from queuing a unit until it rolls out.
    fn ticks_to_make_a_unit(world: &mut World) -> u32 {
        let units = world.units().len();
        world.step(&[queue(UNIT)]);
        let mut ticks = 1;
        while world.units().len() == units {
            world.step(&[]);
            ticks += 1;
            assert!(ticks < 100, "never finished");
        }
        ticks
    }

    /// [`world`] with 10 000 credits and a 2×2 building (using 10 power each) at `sites`.
    fn world_using_power(sites: &[(i32, i32)]) -> World {
        let mut world = world(10_000);
        for &site in sites {
            world
                .spawn_building(P0, BuildingKind(1), site)
                .expect("rock");
        }
        world
    }

    const THREE: [(i32, i32); 3] = [(6, 2), (9, 2), (12, 2)];

    #[test]
    fn short_power_slows_production_but_not_its_cost() {
        assert_eq!(ticks_to_make_a_unit(&mut world_using_power(&[])), 4);
        // Three use 30; the yard supplies 20: two thirds speed.
        let mut world = world_using_power(&THREE);
        let power = world.power(P0);
        assert_eq!((power.supplied, power.used), (20, 30));
        assert!(power.is_short());
        assert_eq!(ticks_to_make_a_unit(&mut world), 6);
        assert_eq!(world.credits(P0), 10_000 - 100, "the same price");
        // Ten use 100: 20% supplied, but the floor keeps it at 25%.
        let ten = [
            (6, 2),
            (9, 2),
            (12, 2),
            (6, 5),
            (9, 5),
            (12, 5),
            (6, 8),
            (9, 8),
            (12, 8),
            (2, 8),
        ];
        let mut world = world_using_power(&ten);
        assert_eq!(world.power(P0).used, 100);
        assert_eq!(ticks_to_make_a_unit(&mut world), 16);
        // Another player's power is their own.
        assert!(!world.power(P1).is_short());
    }

    #[test]
    fn a_placed_plant_restores_full_speed() {
        let mut world = world_using_power(&THREE);
        // The post supplies 30, but only once placed: while ready in the queue it counts for
        // nothing.
        world.step(&[queue(POST)]);
        let rules = world.rules().clone();
        while production(&world).ready_building(&rules).is_none() {
            world.step(&[]);
        }
        assert!(world.power(P0).is_short());
        world.step(&[Command::PlaceBuilding {
            owner: P0,
            kind: BuildingKind(2),
            origin: (6, 5),
        }]);
        let power = world.power(P0);
        assert_eq!((power.supplied, power.used), (50, 30));
        assert_eq!(ticks_to_make_a_unit(&mut world), 4);
    }

    #[test]
    fn a_walled_in_producer_keeps_its_unit_inside() {
        let mut map = Map::new(9, 9);
        for y in 0..9 {
            for x in 0..9 {
                let ring = (1..=5).contains(&x) && (1..=5).contains(&y);
                map.set_terrain(x, y, if ring { Terrain::Rock } else { Terrain::Sand });
            }
        }
        for i in 1..=5 {
            for (x, y) in [(i, 1), (i, 5), (1, i), (5, i)] {
                map.set_terrain(x, y, Terrain::Mountain);
            }
        }
        let mut world = World::new(rules(), map, 3);
        world
            .spawn_building(P0, BuildingKind(0), (2, 2))
            .expect("rock");
        world.set_credits(P0, 1000);
        world.step(&[queue(UNIT), queue(UNIT)]);
        run(&mut world, 20);
        assert!(world.units().is_empty());
        assert_eq!(production(&world).queue, [UNIT, UNIT]);
        assert_eq!(world.credits(P0), 900, "only the first is paid for");
    }
}
