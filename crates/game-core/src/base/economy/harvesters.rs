//! The harvester loop run on the world: one tick of every harvester per step (see [`economy`]).

use alloc::vec::Vec;

use crate::base::building::BuildingId;
use crate::base::economy::{self, Harvest, Job, Threat};
use crate::command::Order;
use crate::fx::FxVec;
use crate::rules::{HarvesterStats, PlayerId};
use crate::units::combat::{self, Target};
use crate::units::crowd;
use crate::units::path;
use crate::world::World;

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
            let unit = &self.units[i];
            let Some(mut harvest) = unit.harvest else {
                continue;
            };
            // Harvest state is only made for harvester types.
            let Some(stats) = self.rules.unit(unit.kind).and_then(|t| t.harvester) else {
                continue;
            };
            let (owner, tile) = (unit.owner, unit.pos.tile());
            let idle = unit.target.is_none();
            let pos = unit.pos;
            // A move order the harvester gives itself, if any, and its route if not left to
            // the pathfinder.
            let mut order = None;
            let mut route = None;
            let mut stop = false;
            match harvest.job {
                Job::Gather if self.in_fresh_threat(owner, pos) => {
                    (harvest.job, order, route) = self.route_to_refinery(owner, tile, None, true);
                    let docked = order.is_some_and(|t| t.tile() == tile);
                    if order.is_none() || (docked && harvest.cargo == 0) {
                        harvest.job = Job::Rest(self.tick() + economy::REST_TICKS);
                        (order, stop) = (None, true);
                    }
                }
                Job::Manual => {
                    if idle {
                        harvest.job = Job::Gather;
                    }
                }
                Job::Rest(until) => {
                    if self.tick() >= until {
                        harvest.job = Job::Gather;
                    }
                }
                Job::Gather if idle => {
                    (order, route) = self.gather(i, &mut harvest, stats);
                }
                Job::Gather => {}
                Job::Return(refinery) => match self.building(refinery) {
                    Some(b) if b.owner == owner => {
                        if economy::touches(b, tile) {
                            harvest.job = Job::Unload(refinery);
                            let unit = &mut self.units[i];
                            unit.target = None;
                            unit.path.clear();
                            unit.stall = 0;
                        } else if idle {
                            // An unload order sticks to its refinery.
                            let only =
                                (unit.order == Some(Order::Unload(refinery))).then_some(refinery);
                            (harvest.job, order, route) =
                                self.route_to_refinery(owner, tile, only, only.is_none());
                            if only.is_some() && order.is_none() {
                                harvest.job = Job::Gather;
                            }
                        } else if unit.order.is_none() && self.heading_into_fire(i) {
                            (harvest.job, order, route) =
                                self.route_to_refinery(owner, tile, None, true);
                        }
                    }
                    _ => harvest.job = Job::Gather,
                },
                Job::Unload(refinery) => {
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
                    if harvest.cargo == 0
                        || self.building(refinery).is_none_or(|b| b.owner != owner)
                    {
                        harvest.job = Job::Gather;
                    }
                }
            }
            self.units[i].harvest = Some(harvest);
            if stop {
                let unit = &mut self.units[i];
                unit.target = None;
                unit.path.clear();
                unit.stall = 0;
            }
            if let Some(target) = order {
                self.drive_harvester(i, target, route);
            }
        }
    }

    /// One tick of idle harvester `i` gathering on its tile (`harvest` is its state, `stats`
    /// its type's): it takes ore while there is room and ore, else looks for more ore, else
    /// heads for a refinery with what it carries, else rests. Returns where it drives, if
    /// anywhere, and the route if it is not left to the pathfinder.
    fn gather(
        &mut self,
        i: usize,
        harvest: &mut Harvest,
        stats: HarvesterStats,
    ) -> (Option<FxVec>, Option<Route>) {
        let (owner, tile) = (self.units[i].owner, self.units[i].pos.tile());
        let ore = self.map.get(tile.0, tile.1).map_or(0, |t| t.ore);
        if harvest.cargo < stats.capacity && ore > 0 {
            let room = stats.capacity - harvest.cargo;
            let take = per_tick_min(stats.gather_rate, self.tick(), room, ore);
            harvest.cargo += u32::from(take);
            self.map.set_ore(tile.0, tile.1, ore - take);
            return (None, None);
        }
        let found = if harvest.cargo < stats.capacity {
            let claimed = economy::claimed_tiles(&self.units, i);
            let avoid: Vec<Threat> = self
                .threats
                .iter()
                .filter(|t| t.owner == owner)
                .copied()
                .collect();
            economy::ore_route(&self.map, tile, &claimed, &avoid)
                .map(|tiles| (tiles, !avoid.is_empty()))
        } else {
            None
        };
        if let Some((tiles, wary)) = found
            && let Some(&(x, y)) = tiles.last()
        {
            // Around threats, the pathfinder's way could lead through one.
            (Some(FxVec::tile_center(x, y)), wary.then_some(tiles))
        } else if harvest.cargo > 0 {
            let (job, order, route) = self.route_to_refinery(owner, tile, None, true);
            harvest.job = job;
            (order, route)
        } else {
            harvest.job = Job::Rest(self.tick() + economy::REST_TICKS);
            (None, None)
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

    /// Notes a threat for the owner of harvester `i` around every armed enemy unit, then
    /// every armed enemy building (around its [`muzzle`](combat::muzzle)), that they see
    /// and whose weapon range plus the threat margin covers the harvester, in id order (see
    /// [`economy`]).
    fn spot_threats(&mut self, i: usize) {
        let (owner, pos) = (self.units[i].owner, self.units[i].pos);
        let margin = self.rules.threat_margin;
        let threat = |centre, range, seen: bool| {
            let threat = Threat {
                owner,
                centre,
                reach: range + margin,
                seen: self.tick(),
            };
            (threat.covers(pos) && seen).then_some(threat)
        };
        let units = (self.units.iter())
            .filter(|u| u.owner != owner)
            .filter_map(|u| {
                let range = self.rules.unit_weapon(u.kind)?.range;
                threat(u.pos, range, self.sees(owner, Target::Unit(u.id)))
            });
        let buildings = (self.buildings.iter())
            .filter(|b| b.owner != owner)
            .filter_map(|b| {
                let range = self.rules.building_weapon(b.kind)?.range;
                let seen = self.sees(owner, Target::Building(b.id));
                threat(combat::muzzle(b), range, seen)
            });
        let spotted: Vec<Threat> = units.chain(buildings).collect();
        for threat in spotted {
            economy::note_threat(&mut self.threats, threat);
        }
    }

    /// Whether harvester `i` stands in a fresh threat ([`World::in_fresh_threat`]) and its way
    /// leads deeper in: the neighbouring tile in the direction of its next waypoint is nearer
    /// that threat's centre than its own tile is (the rule its route search follows).
    fn heading_into_fire(&self, i: usize) -> bool {
        let unit = &self.units[i];
        let Some(&next) = unit.path.first() else {
            return false;
        };
        let (x, y) = unit.pos.tile();
        let (nx, ny) = next.tile();
        let step = (x + (nx - x).signum(), y + (ny - y).signum());
        let (here, ahead) = (FxVec::tile_center(x, y), FxVec::tile_center(step.0, step.1));
        self.threats.iter().any(|t| {
            t.owner == unit.owner
                && t.seen + 1 >= self.tick()
                && t.covers(unit.pos)
                && economy::distance_sq(t.centre, ahead) < economy::distance_sq(t.centre, here)
        })
    }

    /// Whether `point` lies in a threat to `owner`'s harvesters noted this tick or the last.
    fn in_fresh_threat(&self, owner: PlayerId, point: FxVec) -> bool {
        self.threats
            .iter()
            .any(|t| t.owner == owner && t.seen + 1 >= self.tick() && t.covers(point))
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
        let avoid: Vec<Threat> = if wary {
            self.threats
                .iter()
                .filter(|t| t.owner == owner)
                .copied()
                .collect()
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
mod tests {
    use super::*;
    use crate::base::economy::{REST_TICKS, touches};
    use crate::command::Command;
    use crate::fx::Fx;
    use crate::map::{Map, Terrain};
    use crate::rules::tests::rules;
    use crate::rules::{BuildingKind, Rules, UnitKind};
    use crate::world::UnitId;

    const P0: PlayerId = PlayerId(0);
    const HARVESTER: UnitKind = UnitKind(1);
    const REFINERY: BuildingKind = BuildingKind(1);

    /// A 20×8 sand map with a rock pad at x 0..4, ore on the listed tiles, and for player 0 a
    /// 1×1 building at (0, 0) (a base to build from), a harvester at tile (6, 4) and, if
    /// `refinery`, a 2×2 refinery at (1, 3).
    fn field(ore: &[((i32, i32), u16)], refinery: bool) -> (World, UnitId) {
        let mut map = Map::new(20, 8);
        for y in 0..8 {
            for x in 0..4 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        for &((x, y), amount) in ore {
            map.set_ore(x, y, amount);
        }
        let mut world = World::new(rules(), map, 7);
        world
            .spawn_building(P0, BuildingKind(2), (0, 0))
            .expect("rock pad");
        if refinery {
            world
                .spawn_building(P0, REFINERY, (1, 3))
                .expect("rock pad");
        }
        let id = world.spawn_unit(P0, HARVESTER, FxVec::tile_center(6, 4));
        (world, id)
    }

    fn harvest(world: &World, id: UnitId) -> Harvest {
        world.unit(id).and_then(|u| u.harvest).expect("a harvester")
    }

    fn ore(world: &World) -> u32 {
        world.map().ore_layer().iter().map(|&o| u32::from(o)).sum()
    }

    #[test]
    fn harvesters_carry_ore_to_the_refinery_until_the_field_is_empty() {
        let (mut world, id) = field(&[((14, 4), 150), ((15, 4), 120)], true);
        let start = ore(&world);
        let mut unloads = 0;
        for _ in 0..3000 {
            let before = harvest(&world, id).job;
            world.step(&[]);
            let after = harvest(&world, id);
            if let Job::Unload(refinery) = after.job
                && !matches!(before, Job::Unload(_))
            {
                unloads += 1;
                // Unloading starts beside the refinery.
                let unit = world.unit(id).unwrap();
                let refinery = world.building(refinery).unwrap();
                assert!(rules().building(refinery.kind).unwrap().refinery);
                assert!(touches(refinery, unit.pos.tile()), "{unit:?}");
            }
            // Ore is never lost or made: what left the map is in the hold or the bank.
            assert_eq!(start - ore(&world), after.cargo + world.credits(P0));
            assert!(after.cargo <= 100);
        }
        // 270 ore in loads of at most 100: three trips, the last one partial.
        assert_eq!(unloads, 3);
        assert_eq!(ore(&world), 0);
        assert_eq!(world.credits(P0), 270);
        assert_eq!(harvest(&world, id).cargo, 0);
        assert!(matches!(harvest(&world, id).job, Job::Rest(_)));
    }

    #[test]
    fn gathering_and_unloading_follow_the_rates() {
        // The harvester stands on ore: 40 ore/s fills its hold of 100 in 2.5 s (50 ticks).
        let (mut world, id) = field(&[((6, 4), 500)], true);
        for tick in 1..=50 {
            world.step(&[]);
            assert_eq!(harvest(&world, id).cargo, 40 * tick / 20, "tick {tick}");
        }
        assert_eq!(world.map().get(6, 4).unwrap().ore, 400);
        // Then it drives to the refinery and unloads 100 ore/s: a second.
        while !matches!(harvest(&world, id).job, Job::Unload(_)) {
            world.step(&[]);
        }
        for _ in 0..20 {
            world.step(&[]);
        }
        assert_eq!(world.credits(P0), 100);
        assert_eq!(harvest(&world, id).cargo, 0);
        assert_eq!(harvest(&world, id).job, Job::Gather);
    }

    #[test]
    fn a_move_order_interrupts_the_loop_until_the_harvester_stops() {
        let (mut world, id) = field(&[((14, 4), 500), ((17, 1), 500)], true);
        for _ in 0..5 {
            world.step(&[]);
        }
        assert_eq!(
            world.unit(id).unwrap().target,
            Some(FxVec::tile_center(14, 4))
        );
        // Sent to the other ore tile, it obeys, then gathers there.
        let order = Command::move_to(P0, alloc::vec![id], FxVec::tile_center(17, 1));
        world.step(&[order]);
        assert_eq!(harvest(&world, id).job, Job::Manual);
        let mut steps = 0;
        while harvest(&world, id).job == Job::Manual {
            world.step(&[]);
            steps += 1;
            assert!(steps < 200);
        }
        assert_eq!(world.unit(id).unwrap().pos.tile(), (17, 1));
        for _ in 0..20 {
            world.step(&[]);
        }
        assert_eq!(world.map().get(14, 4).unwrap().ore, 500);
        assert!(world.map().get(17, 1).unwrap().ore < 500);
    }

    fn order(id: UnitId, order: Order, queue: bool) -> Command {
        Command::Order {
            player: P0,
            units: alloc::vec![id],
            order,
            queue,
        }
    }

    #[test]
    fn a_harvest_order_sends_the_harvester_to_that_ore_and_ends_the_queue() {
        use crate::command::Order;
        let (mut world, id) = field(&[((10, 4), 500), ((17, 1), 500)], true);
        world.step(&[
            order(id, Order::Move(FxVec::tile_center(12, 6)), false),
            order(id, Order::Harvest((17, 1)), true),
            order(id, Order::Move(FxVec::tile_center(2, 7)), true),
        ]);
        assert_eq!(world.unit(id).unwrap().queue.len(), 2);
        let mut steps = 0;
        while world.unit(id).unwrap().pos.tile() != (17, 1) {
            world.step(&[]);
            steps += 1;
            assert!(steps < 300);
        }
        // The move queued after the harvest was dropped; it gathers the ordered tile, not
        // the nearer one.
        let unit = world.unit(id).unwrap();
        assert!(unit.queue.is_empty() && unit.order.is_none());
        for _ in 0..20 {
            world.step(&[]);
        }
        assert!(world.map().get(17, 1).unwrap().ore < 500);
        assert_eq!(world.map().get(10, 4).unwrap().ore, 500);
    }

    #[test]
    fn an_unload_order_goes_to_that_refinery_then_takes_the_next_order() {
        use crate::command::Order;
        let mut map = Map::new(24, 8);
        for y in 0..8 {
            for x in (0..4).chain(20..24) {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        map.set_ore(8, 4, 500);
        let mut world = World::new(rules(), map, 7);
        world.spawn_building(P0, BuildingKind(2), (0, 0)).unwrap();
        world.spawn_building(P0, REFINERY, (1, 3)).unwrap();
        world.spawn_building(P0, BuildingKind(2), (21, 0)).unwrap();
        let far = world.spawn_building(P0, REFINERY, (21, 3)).unwrap();
        // On ore, nearer the west refinery.
        let id = world.spawn_unit(P0, HARVESTER, FxVec::tile_center(8, 4));
        for _ in 0..20 {
            world.step(&[]);
        }
        let cargo = harvest(&world, id).cargo;
        assert!(cargo > 0);
        let back = FxVec::tile_center(15, 6);
        world.step(&[
            order(id, Order::Unload(far), false),
            order(id, Order::Move(back), true),
        ]);
        assert_eq!(harvest(&world, id).job, Job::Return(far));
        let mut steps = 0;
        while world.unit(id).unwrap().order != Some(Order::Move(back)) {
            world.step(&[]);
            steps += 1;
            assert!(steps < 400);
        }
        // It unloaded everything at the far refinery, then drove on.
        assert!(world.credits(P0) >= cargo);
        assert_eq!(harvest(&world, id).job, Job::Manual);
        assert!(world.unit(id).unwrap().pos.x > Fx::from_int(18));
        // Unloading at a building that is no refinery is ignored.
        world.step(&[order(id, Order::Unload(BuildingId(0)), false)]);
        assert_eq!(world.unit(id).unwrap().order, Some(Order::Move(back)));
    }

    #[test]
    fn without_a_refinery_a_full_harvester_waits_for_one() {
        let (mut world, id) = field(&[((6, 4), 500)], false);
        for _ in 0..200 {
            world.step(&[]);
        }
        assert_eq!(harvest(&world, id).cargo, 100);
        assert!(matches!(harvest(&world, id).job, Job::Rest(_)));
        // A refinery: the harvester finds it after its rest.
        world.stock(BuildingId(0), REFINERY);
        let place = |kind, origin| Command::PlaceBuilding {
            owner: P0,
            kind,
            origin,
        };
        world.step(&[place(REFINERY, (1, 3))]);
        for _ in 0..REST_TICKS + 200 {
            world.step(&[]);
        }
        assert!(world.credits(P0) >= 100);
    }

    #[test]
    fn harvesters_spread_over_a_field() {
        let tiles = [(12, 3), (12, 4), (12, 5), (13, 3), (13, 4), (13, 5)];
        let field_ore: Vec<_> = tiles.iter().map(|&t| (t, 900)).collect();
        let (mut world, _) = field(&field_ore, true);
        // Three more harvesters, four in all.
        for k in 0..3 {
            world.spawn_unit(P0, HARVESTER, FxVec::tile_center(6, 2 + 2 * k));
        }
        // Long enough to start gathering, too short to fill up and leave.
        for _ in 0..70 {
            world.step(&[]);
        }
        let mut gathered_on: Vec<_> = world
            .units()
            .iter()
            .filter(|u| harvest(&world, u.id).cargo > 0)
            .map(|u| u.pos.tile())
            .collect();
        assert_eq!(gathered_on.len(), 4);
        gathered_on.sort_unstable();
        gathered_on.dedup();
        assert_eq!(gathered_on.len(), 4, "two share a tile");
    }

    #[test]
    fn economies_run_in_lockstep() {
        let build = || field(&[((14, 4), 150), ((15, 4), 120), ((12, 1), 300)], true).0;
        let (mut a, mut b) = (build(), build());
        for _ in 0..1500 {
            a.step(&[]);
            b.step(&[]);
            assert_eq!(a.checksum(), b.checksum());
        }
        assert!(a.credits(P0) > 0);
    }

    const GUN: UnitKind = UnitKind(0);
    const P1: PlayerId = PlayerId(1);

    /// A 40×8 sand map with a rock pad at x 10..14 holding player 0's base and a 2×2 refinery
    /// at (11, 3); harvesters of player 0 at the listed tiles; ore on the listed tiles.
    fn outpost(ore: &[((i32, i32), u16)], harvesters: &[(i32, i32)]) -> (World, Vec<UnitId>) {
        outpost_with(rules(), &[], ore, harvesters)
    }

    /// [`outpost`] with `rules` and rock on the tiles `rock` too.
    fn outpost_with(
        rules: Rules,
        rock: &[(i32, i32)],
        ore: &[((i32, i32), u16)],
        harvesters: &[(i32, i32)],
    ) -> (World, Vec<UnitId>) {
        let mut map = Map::new(40, 8);
        for y in 0..8 {
            for x in 10..14 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        for &(x, y) in rock {
            map.set_terrain(x, y, Terrain::Rock);
        }
        for &((x, y), amount) in ore {
            map.set_ore(x, y, amount);
        }
        let mut world = World::new(rules, map, 7);
        world
            .spawn_building(P0, BuildingKind(2), (10, 0))
            .expect("rock pad");
        world
            .spawn_building(P0, REFINERY, (11, 3))
            .expect("rock pad");
        let ids = harvesters
            .iter()
            .map(|&(x, y)| world.spawn_unit(P0, HARVESTER, FxVec::tile_center(x, y)))
            .collect();
        (world, ids)
    }

    #[test]
    fn a_harvester_hit_flees_to_the_refinery_then_gathers_away_from_the_shot() {
        // Gathering at (24, 4), nearer than the field at (2, 4).
        let (mut world, ids) = outpost(&[((24, 4), 500), ((2, 4), 500)], &[(24, 4)]);
        let id = ids[0];
        for _ in 0..20 {
            world.step(&[]);
        }
        assert_eq!(
            harvest(&world, id),
            Harvest {
                cargo: 40,
                job: Job::Gather
            }
        );
        // A shell from an unseen gun at (27, 4) lands on it.
        let from = FxVec::tile_center(27, 4);
        world.projectiles.push(combat::Projectile {
            id: combat::ProjectileId(world.next_projectile_id),
            owner: P1,
            weapon: crate::rules::WeaponKind(0),
            from,
            pos: world.unit(id).unwrap().pos,
            prev_pos: from,
            target: Target::Unit(id),
            aim: world.unit(id).unwrap().pos,
        });
        world.next_projectile_id += 1;
        world.step(&[]);
        assert_eq!(world.unit(id).unwrap().health, 195);
        // The gun's range (3) and the margin (1) from where it fired.
        let threat = Threat {
            owner: P0,
            centre: from,
            reach: Fx::from_int(4),
            seen: 20,
        };
        assert_eq!(world.threats(), [threat]);
        // Next tick it heads home with its part load, and unloads it.
        world.step(&[]);
        assert!(
            matches!(harvest(&world, id).job, Job::Return(_)),
            "{:?}",
            harvest(&world, id)
        );
        assert_eq!(harvest(&world, id).cargo, 42);
        while world.credits(P0) < 42 {
            world.step(&[]);
        }
        // Then it fetches ore from the far field while it remembers the threat (100 ticks).
        for _ in 0..3 {
            world.step(&[]);
        }
        assert_eq!(
            world.unit(id).unwrap().target,
            Some(FxVec::tile_center(2, 4))
        );
        assert!(world.tick() < 20 + 100, "{}", world.tick());
        // Forgotten 100 ticks after it was noted (in the step of tick 20).
        while world.tick() <= 20 + 101 {
            assert_eq!(world.threats(), [threat]);
            world.step(&[]);
        }
        assert_eq!(world.threats(), []);
    }

    #[test]
    fn harvesters_drive_around_threats_both_ways() {
        // Ore at (30, 4) straight east of the refinery's dock, and a threat in the way that
        // stays on record (as if seen every tick).
        let (mut world, ids) = outpost(&[((30, 4), 300)], &[(15, 4)]);
        let id = ids[0];
        let threat = Threat {
            owner: P0,
            centre: FxVec::tile_center(22, 4),
            reach: Fx::from_int(2),
            seen: 0,
        };
        world.threats.push(threat);
        let mut trips = 0;
        for _ in 0..1500 {
            let was = harvest(&world, id).job;
            world.threats[0].seen = world.tick();
            world.step(&[]);
            let unit = world.unit(id).unwrap();
            assert!(
                !threat.covers(unit.pos),
                "{:?} at tick {}",
                unit.pos,
                world.tick()
            );
            if matches!(unit.harvest.unwrap().job, Job::Unload(_)) && !matches!(was, Job::Unload(_))
            {
                trips += 1;
            }
        }
        assert!(trips >= 2, "{trips} loads delivered");
    }

    #[test]
    fn a_returning_harvester_turns_away_from_a_gun_in_its_way() {
        // A 40×20 map: the base and a refinery on a rock pad in the west, a full harvester
        // in the east, and an enemy gun (3 tiles' range) on the straight way between.
        let mut map = Map::new(40, 20);
        for y in 0..20 {
            for x in 10..14 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        let mut world = World::new(rules(), map, 7);
        world
            .spawn_building(P0, BuildingKind(2), (10, 0))
            .expect("rock pad");
        world
            .spawn_building(P0, REFINERY, (11, 9))
            .expect("rock pad");
        let id = world.spawn_unit(P0, HARVESTER, FxVec::tile_center(34, 10));
        world.unit_mut(id).unwrap().harvest = Some(Harvest {
            cargo: 100,
            job: Job::Gather,
        });
        let gun = world.spawn_unit(P1, GUN, FxVec::tile_center(23, 10));
        let mut turned = false;
        while world.credits(P0) < 100 {
            assert!(world.tick() < 1000, "never got home");
            let next = world.unit(id).unwrap().path.first().copied();
            world.step(&[]);
            let unit = world.unit(id).unwrap();
            turned |= next.is_some()
                && unit.path.first().copied() != next
                && matches!(unit.harvest.unwrap().job, Job::Return(_));
        }
        // It saw the gun before it was in range, went round, and was never hit.
        assert!(turned);
        assert!(world.unit(gun).is_some());
        assert_eq!(world.unit(id).unwrap().health, 200);
    }

    #[test]
    fn harvesters_keep_earning_when_the_nearest_ore_is_guarded() {
        // The nearest field lies beside an enemy gun (3 tiles' range; with the margin, the
        // threat covers all four tiles), the other one far behind the refinery. Two harvesters start between the refinery and the guarded
        // field.
        let guarded: Vec<_> = (23..27).map(|x| ((x, 4), 500)).collect();
        let safe: Vec<_> = (0..4).map(|x| ((x, 4), 500)).collect();
        let ore_tiles: Vec<_> = guarded.iter().chain(&safe).copied().collect();
        let (mut world, ids) = outpost(&ore_tiles, &[(16, 3), (16, 5)]);
        let gun = world.spawn_unit(P1, GUN, FxVec::tile_center(27, 4));
        let guarded_ore = |w: &World| -> u32 {
            guarded
                .iter()
                .map(|&((x, y), _)| u32::from(w.map().get(x, y).unwrap().ore))
                .sum()
        };
        let mut fled = 0;
        for _ in 0..3000 {
            let before: Vec<Job> = ids.iter().map(|&id| harvest(&world, id).job).collect();
            world.step(&[]);
            for (&id, was) in ids.iter().zip(before) {
                let now = harvest(&world, id);
                if was == Job::Gather && matches!(now.job, Job::Return(_)) && now.cargo < 100 {
                    fled += 1;
                }
            }
        }
        // Both harvesters live and bring ore home, from the far field: they turn back from
        // the gun each time they forget it, before or as soon as it opens fire.
        assert!(world.unit(gun).is_some());
        for &id in &ids {
            let health = world.unit(id).map(|u| u.health);
            assert!(health.is_some_and(|h| h >= 150), "{id:?}: {health:?}");
        }
        assert!(fled >= 2, "{fled}");
        assert!(world.credits(P0) >= 1000, "{} credits", world.credits(P0));
        assert!(
            2000 - guarded_ore(&world) <= 200,
            "{} ore taken by the gun",
            2000 - guarded_ore(&world)
        );
    }

    #[test]
    fn harvesters_keep_away_from_an_armed_building_they_see() {
        // M3-16: as above, but an enemy turret on a rock tile guards the nearest field. Its
        // gun reaches 3 tiles, its threat 4, and harvesters see 4: they spot it before it
        // can fire, so none is ever hit.
        let guarded: Vec<_> = (23..27).map(|x| ((x, 4), 500)).collect();
        let safe: Vec<_> = (0..4).map(|x| ((x, 4), 500)).collect();
        let ore_tiles: Vec<_> = guarded.iter().chain(&safe).copied().collect();
        let rules = crate::rules::tests::with_turret();
        let rock = [(27, 4), (30, 4)];
        let (mut world, ids) = outpost_with(rules, &rock, &ore_tiles, &[(16, 3), (16, 5)]);
        // A turret, and a post to power it.
        let turret =
            (world.spawn_building(PlayerId(1), crate::rules::tests::TURRET, (27, 4))).unwrap();
        world
            .spawn_building(PlayerId(1), BuildingKind(2), (30, 4))
            .unwrap();
        let mut spotted = 0;
        for _ in 0..3000 {
            world.step(&[]);
            spotted += usize::from(world.threats().iter().any(|t| {
                t.owner == P0 && t.centre == FxVec::tile_center(27, 4) && t.seen == world.tick() - 1
            }));
            for &id in &ids {
                let health = world.unit(id).map(|u| u.health);
                assert_eq!(health, Some(200), "{id:?} hit at tick {}", world.tick());
            }
        }
        assert!(world.building(turret).is_some());
        assert!(spotted > 0, "never spotted");
        assert!(world.credits(P0) >= 1000, "{} credits", world.credits(P0));
    }
}
