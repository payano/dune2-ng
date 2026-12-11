//! The harvester loop run on the world: one tick of every harvester per step (see [`economy`]).

mod threats;

use alloc::vec::Vec;

use crate::base::building::BuildingId;
use crate::base::economy::{self, Harvest, Job};
use crate::command::Order;
use crate::fx::FxVec;
use crate::rules::{HarvesterStats, PlayerId};
use crate::units::crowd;
use crate::units::path;
use crate::world::World;

/// What a harvester does about driving once its job has had its tick.
enum Drive {
    /// Carries on as it is, moving or not.
    Keep,
    /// Stops where it is.
    Stop,
    /// Drives to this point, along the route if given, else by the pathfinder.
    To(FxVec, Option<Route>),
}

impl Drive {
    /// Drives to `order` along `route`, if there is an order; else carries on.
    fn to(order: Option<FxVec>, route: Option<Route>) -> Drive {
        order.map_or(Drive::Keep, |target| Drive::To(target, route))
    }
}

impl World {
    /// Runs one tick of every harvester's loop, in id order (see [`economy`]), after
    /// forgetting threats not noted for [`Rules::threat_ticks`](crate::Rules::threat_ticks).
    pub(crate) fn run_economy(&mut self) {
        let (tick, memory) = (self.tick(), u64::from(self.rules.threat_ticks));
        self.threats.retain(|t| t.seen + memory >= tick);
        for i in 0..self.units.len() {
            if self.units[i]
                .harvest
                .is_some_and(|h| matches!(h.job, Job::Gather | Job::Return(_)))
            {
                self.spot_threats(i);
            }
            self.run_harvester(i);
        }
    }

    /// One tick of unit `i`'s harvester loop (see [`economy`]); other units are left alone.
    fn run_harvester(&mut self, i: usize) {
        let unit = &self.units[i];
        let Some(mut harvest) = unit.harvest else {
            return;
        };
        // Harvest state is only made for harvester types.
        let Some(stats) = self.rules.unit(unit.kind).and_then(|t| t.harvester) else {
            return;
        };
        let (owner, tile) = (unit.owner, unit.pos.tile());
        let idle = unit.target.is_none();
        let drive = match harvest.job {
            Job::Gather if self.in_fresh_threat(owner, unit.pos) => {
                self.flee(owner, tile, &mut harvest)
            }
            Job::Manual => {
                if idle {
                    harvest.job = Job::Gather;
                }
                Drive::Keep
            }
            Job::Rest(until) => {
                if self.tick() >= until {
                    harvest.job = Job::Gather;
                }
                Drive::Keep
            }
            Job::Gather if idle => self.gather(i, &mut harvest, stats),
            Job::Gather => Drive::Keep,
            Job::Return(refinery) => self.return_to(i, refinery, &mut harvest),
            Job::Unload(refinery) => {
                self.unload(owner, refinery, stats, &mut harvest);
                Drive::Keep
            }
        };
        self.units[i].harvest = Some(harvest);
        match drive {
            Drive::Keep => {}
            Drive::Stop => {
                let unit = &mut self.units[i];
                unit.target = None;
                unit.path.clear();
                unit.stall = 0;
            }
            Drive::To(target, route) => self.drive_harvester(i, target, route),
        }
    }

    /// A gathering harvester of `owner` at `tile` in a fresh threat heads for a refinery as
    /// if full; one already docked with nothing to unload, or with no refinery in reach,
    /// stops and rests.
    fn flee(&self, owner: PlayerId, tile: (i32, i32), harvest: &mut Harvest) -> Drive {
        match self.set_off_to_refinery(harvest, owner, tile, None, true) {
            Drive::To(target, _) if target.tile() == tile && harvest.cargo == 0 => {}
            drive @ Drive::To(..) => return drive,
            Drive::Keep | Drive::Stop => {}
        }
        harvest.job = Job::Rest(self.tick() + economy::REST_TICKS);
        Drive::Stop
    }

    /// One tick of harvester `i` returning to `refinery`: it unloads once it touches the
    /// refinery, plans its way there when it has stopped short, and plans again when its way
    /// leads into fire. With the refinery gone or lost it gathers again.
    fn return_to(&self, i: usize, refinery: BuildingId, harvest: &mut Harvest) -> Drive {
        let unit = &self.units[i];
        let (owner, tile) = (unit.owner, unit.pos.tile());
        let Some(building) = self.building(refinery).filter(|b| b.owner == owner) else {
            harvest.job = Job::Gather;
            return Drive::Keep;
        };
        if economy::touches(building, tile) {
            harvest.job = Job::Unload(refinery);
            Drive::Stop
        } else if unit.target.is_none() {
            // An unload order sticks to its refinery.
            let only = (unit.order == Some(Order::Unload(refinery))).then_some(refinery);
            let drive = self.set_off_to_refinery(harvest, owner, tile, only, only.is_none());
            if only.is_some() && matches!(drive, Drive::Keep) {
                harvest.job = Job::Gather;
            }
            drive
        } else if unit.order.is_none() && self.heading_into_fire(i) {
            self.set_off_to_refinery(harvest, owner, tile, None, true)
        } else {
            Drive::Keep
        }
    }

    /// One tick of a harvester of `owner` unloading at `refinery`: its unload rate's share
    /// of the tick moves from its hold to its owner's credits while the refinery stands and
    /// is its owner's. Empty, or with the refinery gone or lost, it gathers again.
    fn unload(
        &mut self,
        owner: PlayerId,
        refinery: BuildingId,
        stats: HarvesterStats,
        harvest: &mut Harvest,
    ) {
        if self.building(refinery).is_some_and(|b| b.owner == owner) {
            let amount = u32::from(per_tick_min(
                stats.unload_rate,
                self.tick(),
                harvest.cargo,
                u16::MAX,
            ));
            harvest.cargo -= amount;
            let credits = self.credits_mut(owner);
            *credits = credits.saturating_add(amount);
        }
        if harvest.cargo == 0 || self.building(refinery).is_none_or(|b| b.owner != owner) {
            harvest.job = Job::Gather;
        }
    }

    /// One tick of idle harvester `i` gathering on its tile (`harvest` is its state, `stats`
    /// its type's): it takes ore while there is room and ore, else looks for more ore, else
    /// heads for a refinery with what it carries, else rests.
    fn gather(&mut self, i: usize, harvest: &mut Harvest, stats: HarvesterStats) -> Drive {
        let (owner, tile) = (self.units[i].owner, self.units[i].pos.tile());
        let ore = self.map.get(tile.0, tile.1).map_or(0, |t| t.ore);
        if harvest.cargo < stats.capacity && ore > 0 {
            let room = stats.capacity - harvest.cargo;
            let take = per_tick_min(stats.gather_rate, self.tick(), room, ore);
            harvest.cargo += u32::from(take);
            self.map.set_ore(tile.0, tile.1, ore - take);
            return Drive::Keep;
        }
        let found = if harvest.cargo < stats.capacity {
            let claimed = economy::claimed_tiles(&self.units, i);
            let avoid = self.threats_to(owner);
            economy::ore_route(&self.map, tile, &claimed, &avoid)
                .map(|tiles| (tiles, !avoid.is_empty()))
        } else {
            None
        };
        if let Some((tiles, wary)) = found
            && let Some(&(x, y)) = tiles.last()
        {
            // Around threats, the pathfinder's way could lead through one.
            Drive::To(FxVec::tile_center(x, y), wary.then_some(tiles))
        } else if harvest.cargo > 0 {
            self.set_off_to_refinery(harvest, owner, tile, None, true)
        } else {
            harvest.job = Job::Rest(self.tick() + economy::REST_TICKS);
            Drive::Keep
        }
    }

    /// Sends harvester `i` to `target`, along `route` if given, else by the pathfinder.
    fn drive_harvester(&mut self, i: usize, target: FxVec, route: Option<Route>) {
        let unit = &mut self.units[i];
        let id = unit.id;
        unit.target = Some(target);
        unit.path.clear();
        unit.arrive_radius = crowd::arrival_radius(1);
        unit.stall = 0;
        match route {
            Some(tiles) => {
                unit.path = path::corners(&self.map, unit.pos, &tiles, target);
                self.drop_path_request(id);
            }
            None => self.request_path(id),
        }
    }

    /// Sets `harvest` off for a refinery as [`World::route_to_refinery`] finds one (its job
    /// becomes the return, or a rest if none is in reach), and says how it drives there.
    fn set_off_to_refinery(
        &self,
        harvest: &mut Harvest,
        owner: PlayerId,
        tile: (i32, i32),
        only: Option<BuildingId>,
        wary: bool,
    ) -> Drive {
        let (job, order, route) = self.route_to_refinery(owner, tile, only, wary);
        harvest.job = job;
        Drive::to(order, route)
    }

    /// The job and move order of a harvester of `owner` at `tile` that wants to unload: to
    /// the nearest reachable refinery dock (of `only`, if given), or a rest if there is none.
    pub(crate) fn head_for_refinery(
        &self,
        owner: PlayerId,
        tile: (i32, i32),
        only: Option<BuildingId>,
    ) -> (Job, Option<FxVec>) {
        let (job, order, _) = self.route_to_refinery(owner, tile, only, false);
        (job, order)
    }

    /// [`World::head_for_refinery`] with the route to drive, if the harvester should not
    /// leave it to the pathfinder: when `wary` and its owner has threats on record, the way
    /// keeps away from them if it can (see [`economy`]).
    fn route_to_refinery(
        &self,
        owner: PlayerId,
        tile: (i32, i32),
        only: Option<BuildingId>,
        wary: bool,
    ) -> (Job, Option<FxVec>, Option<Route>) {
        let avoid = if wary {
            self.threats_to(owner)
        } else {
            Vec::new()
        };
        let buildings = match only {
            Some(id) => match self.buildings.binary_search_by_key(&id, |b| b.id) {
                Ok(i) => core::slice::from_ref(&self.buildings[i]),
                Err(_) => &[],
            },
            None => &self.buildings[..],
        };
        match economy::nearest_dock(
            &self.rules,
            &self.map,
            &self.pathfinder,
            buildings,
            owner,
            tile,
            &avoid,
        ) {
            Some((refinery, tiles)) if let Some(&(x, y)) = tiles.last() => {
                let route = (!avoid.is_empty()).then_some(tiles);
                (Job::Return(refinery), Some(FxVec::tile_center(x, y)), route)
            }
            _ => (Job::Rest(self.tick() + economy::REST_TICKS), None, None),
        }
    }
}

/// Tiles to drive along, from the unit's tile to its destination's.
type Route = Vec<(i32, i32)>;

/// The share of `rate` in tick `tick` ([`economy::per_tick`]), but at most `a` and `b`.
fn per_tick_min(rate: u32, tick: u64, a: u32, b: u16) -> u16 {
    let share = economy::per_tick(rate, tick).min(a);
    // Past `u16::MAX` the share is above `b` too.
    u16::try_from(share).map_or(b, |share| share.min(b))
}

#[cfg(test)]
mod tests;
