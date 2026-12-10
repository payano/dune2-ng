//! The economy: credits and the harvester loop.
//!
//! Every player has a credit balance ([`World::credits`](crate::World::credits)). Credits come
//! from ore: harvesters (units whose type has [`HarvesterStats`](crate::HarvesterStats)) gather it from the map's ore
//! layer and unload it at their owner's refineries (building types with
//! [`BuildingType::refinery`](crate::BuildingType::refinery)), one credit per ore unit.
//!
//! # The loop ([`Job`])
//! A harvester runs on its own, once per tick before paths are served (see
//! [`World::step`](crate::World::step)):
//! - **Gather**: while moving it carries on. Once stopped it gathers if it stands on ore and has
//!   room, taking [`per_tick`] of its gather rate (less if the tile or its hold runs out; a
//!   tile at zero ore is depleted for good). Full, it heads for a refinery. Not on ore, it
//!   drives to the nearest ore tile by path ([`nearest_ore`]); with no ore in reach it brings
//!   what it carries to a refinery, or rests if empty.
//! - **Return** to a refinery: drives to the nearest tile, by path, beside one of its owner's
//!   refineries (`nearest_dock`). As soon as it touches the footprint it stops
//!   and unloads. If the refinery is gone it goes back to gathering, which sends it to another.
//! - **Unload**: moves [`per_tick`] of its unload rate from its hold to its owner's credits,
//!   then gathers again.
//! - **Rest**: nothing to do (no ore or refinery in reach); tries again after
//!   [`REST_TICKS`].
//! - **Manual**: a player's move order takes it out of the loop; it goes back to gathering,
//!   from wherever it stopped, when it stops.
//!
//! # Keeping out of harm's way ([`Threat`])
//! Harvesters are unarmed, so they keep away from armed enemies. A player's harvesters
//! remember a *threat* where they met one: a circle around the enemy's position, its weapon
//! range plus [`Rules::threat_margin`] wide. Threats are noted when
//! - a harvester is hit: around the point the shot was fired from, seen or not;
//! - the owner of a harvester gathering or returning sees an armed enemy whose circle covers
//!   that harvester: a unit, or an armed building (around the middle of its footprint).
//!
//! A threat noted within a tile of an older one of the same player replaces it. It is
//! forgotten [`Rules::threat_ticks`] after it was last noted. Threats act in two ways:
//! - **Choosing ore**: [`ore_route`] passes over ore inside any of the owner's threats, and
//!   ore that can only be reached through one (out of one it stands in, the way leads
//!   outward), keeping [`THREAT_CLEARANCE`] away from them. With no other ore in reach,
//!   a harvester unloads what it carries or rests.
//! - **Driving**: while its owner has threats on record, a harvester that sets off on its own
//!   for ore or a refinery drives the way the search found, corner to corner
//!   ([`path::corners`](crate::path::corners)), instead of asking the pathfinder, whose
//!   cheapest way might cross a threat. The way to a refinery keeps away from threats like
//!   the way to ore if it can, and goes straight through them if it cannot. A harvester
//!   pushed off its way and blocked asks the pathfinder as usual, and a player's orders are
//!   always left to the pathfinder.
//! - **Fleeing**: a gathering harvester (driving to ore or gathering, its own choice or a
//!   harvest order) inside a threat noted this tick or the last, so on fresh evidence only,
//!   heads for a refinery as if full. One already beside a refinery with nothing to unload
//!   rests there instead; one with no refinery in reach stops and rests.
//! - **Turning away**: a harvester returning on its own (not under a player's unload order)
//!   that stands in a fresh threat and whose next waypoint lies nearer its centre than its
//!   own tile does plans its way home again, which leads out of the threat first (see
//!   [`ore_route`]). Harvesters unloading or under a player's order carry on.
//!
//! "Nearest" is by path cost, the pathfinder's, found by a bounded Dijkstra flood
//! (`flood`), so a field just below a cliff counts as far if the ramp is far. Everything
//! here is integer maths on the tile grid with explicit tie-breaks, so it is deterministic.

use alloc::collections::BinaryHeap;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use crate::building::{Building, BuildingId, Footprint};
use crate::combat::in_range;
use crate::fx::{Fx, FxVec};
use crate::map::Map;
use crate::path::{DIAGONAL_COST, NEIGHBOURS, Pathfinder, STRAIGHT_COST, tile_weight};
use crate::rules::{PlayerId, Rules};
use crate::world::TICKS_PER_SECOND;

/// How many tiles a harvester's search for ore may reach (the nearest first, by path cost):
/// a whole 256×256 map, so a harvester finds ore wherever its region has some, however far
/// round a plateau the way goes. The search runs only when a harvester needs a new tile.
pub const ORE_SEARCH_TILES: usize = 65_536;

/// How long a harvester with nothing to do waits before it looks again, in ticks.
pub const REST_TICKS: u64 = 2 * TICKS_PER_SECOND as u64;

/// What a harvester is doing (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    /// Looking for ore, driving to it or gathering.
    Gather,
    /// Driving to this refinery to unload.
    Return(BuildingId),
    /// Unloading at this refinery.
    Unload(BuildingId),
    /// Nothing to do; looks again at this tick.
    Rest(u64),
    /// Following a player's order; gathers again when it stops.
    Manual,
}

/// A harvester's hold and job. Units of other types have none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Harvest {
    /// Ore units carried, at most the type's capacity.
    pub cargo: u32,
    /// The current job.
    pub job: Job,
}

impl Harvest {
    /// An empty harvester about to look for ore.
    pub(crate) const NEW: Harvest = Harvest {
        cargo: 0,
        job: Job::Gather,
    };
}

/// Where a player's harvesters met an armed enemy, kept away from for a while (see the module
/// docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Threat {
    /// The player whose harvesters keep away.
    pub owner: PlayerId,
    /// The enemy's position when last noted (for a hit, where the shot came from).
    pub centre: FxVec,
    /// How far from `centre` is unsafe: the enemy's weapon range plus the threat margin.
    pub reach: Fx,
    /// The tick it was last noted.
    pub seen: u64,
}

impl Threat {
    /// Whether `point` lies inside the threat (edge included).
    #[must_use]
    pub fn covers(&self, point: FxVec) -> bool {
        in_range(self.centre, point, self.reach)
    }
}

/// Notes `threat` in `threats`: it replaces the first threat of the same owner whose centre
/// is within a tile of its own, or else is added at the end.
pub(crate) fn note_threat(threats: &mut Vec<Threat>, threat: Threat) {
    match threats
        .iter_mut()
        .find(|t| t.owner == threat.owner && in_range(t.centre, threat.centre, Fx::ONE))
    {
        Some(old) => *old = threat,
        None => threats.push(threat),
    }
}

/// The share of `rate` (per second) that falls in tick `tick`: `⌊rate·(t+1)/20⌋ − ⌊rate·t/20⌋`.
/// Over any 20 consecutive ticks the shares add up to exactly `rate`, and each is within one of
/// `rate / 20`.
#[must_use]
pub fn per_tick(rate: u32, tick: u64) -> u32 {
    let (rate, tick, ticks) = (
        u128::from(rate),
        u128::from(tick),
        u128::from(TICKS_PER_SECOND),
    );
    let share = rate * (tick + 1) / ticks - rate * tick / ticks;
    // A share is at most the rate, so it always fits.
    u32::try_from(share).unwrap_or(u32::MAX)
}

/// How far beyond a threat's reach the ore search keeps (see [`ore_route`]): room for
/// crowds pushing a harvester off its way.
pub const THREAT_CLEARANCE: Fx = Fx::ONE;

/// The ore tile a harvester at `from` should drive to, if any: the last tile of
/// [`ore_route`].
#[must_use]
pub fn nearest_ore(
    map: &Map,
    from: (i32, i32),
    claimed: &[(i32, i32)],
    avoid: &[Threat],
) -> Option<(i32, i32)> {
    ore_route(map, from, claimed, avoid).and_then(|route| route.last().copied())
}

/// The way to the ore tile a harvester at `from` should drive to, if any, from `from` to that
/// tile: the nearest tile with ore by path cost (`flood`), among the first
/// [`ORE_SEARCH_TILES`] tiles reached, that can be reached without coming near a threat in
/// `avoid`. The search enters no tile whose centre lies within a threat's reach plus
/// [`THREAT_CLEARANCE`], except inside threats that come that near `from` itself, where it
/// only steps outward (to tiles no nearer the centre), so a harvester inside one leaves it
/// without going deeper. Ore near any threat is out of bounds. Tiles in
/// `claimed` (where other harvesters gather or are heading) are passed over while a free one
/// is in reach; otherwise the nearest claimed one is used.
#[must_use]
pub fn ore_route(
    map: &Map,
    from: (i32, i32),
    claimed: &[(i32, i32)],
    avoid: &[Threat],
) -> Option<Vec<(i32, i32)>> {
    let open = away_from(avoid, from);
    let goal = |x, y| {
        let has_ore = map.get(x, y).is_some_and(|t| t.ore > 0);
        let centre = FxVec::tile_center(x, y);
        let safe = !avoid.iter().any(|t| near(t, centre));
        (has_ore && safe).then(|| !claimed.contains(&(x, y)))
    };
    flood(map, from, ORE_SEARCH_TILES, open, goal)
}

/// Whether `point` lies within `threat`'s reach plus [`THREAT_CLEARANCE`].
fn near(threat: &Threat, point: FxVec) -> bool {
    in_range(threat.centre, point, threat.reach + THREAT_CLEARANCE)
}

/// Which steps a search from `from` that keeps away from `avoid` may take, from one tile to
/// a neighbour: onto tiles no threat comes near ([`near`]); and, within a threat that comes
/// near `from` itself, outward only: onto tiles no nearer its centre than the one stepped
/// from. So a harvester inside a threat can leave it, but not by going deeper.
fn away_from(avoid: &[Threat], from: (i32, i32)) -> impl Fn((i32, i32), (i32, i32)) -> bool {
    let start = FxVec::tile_center(from.0, from.1);
    let around: Vec<bool> = avoid.iter().map(|t| near(t, start)).collect();
    let avoid = avoid.to_vec();
    move |(fx, fy), (x, y)| {
        let (here, there) = (FxVec::tile_center(fx, fy), FxVec::tile_center(x, y));
        avoid.iter().zip(&around).all(|(t, &around)| {
            !near(t, there)
                || (around && distance_sq(t.centre, there) >= distance_sq(t.centre, here))
        })
    }
}

/// The squared distance between `a` and `b`, in raw units squared. Exact on any map.
pub(crate) fn distance_sq(a: FxVec, b: FxVec) -> i64 {
    let dx = i64::from(b.x.raw()) - i64::from(a.x.raw());
    let dy = i64::from(b.y.raw()) - i64::from(a.y.raw());
    dx * dx + dy * dy
}

/// The refinery of `owner` a harvester at `from` should unload at, and the way to the tile to
/// drive to (from `from` to that tile): the passable tile touching one of `owner`'s
/// refineries (edge or corner) that is nearest by path cost (`flood`); ties to the lower
/// building id. A harvester already touching a refinery gets its own tile. The search keeps
/// away from the threats in `avoid` as [`ore_route`] does, if it can; if no dock can be
/// reached that way, it ignores them. `None` if no dock is in `from`'s region, which is
/// checked first, so a harvester cut off from every refinery does not search the whole map.
pub(crate) fn nearest_dock(
    rules: &Rules,
    map: &Map,
    pathfinder: &Pathfinder,
    buildings: &[Building],
    owner: PlayerId,
    from: (i32, i32),
    avoid: &[Threat],
) -> Option<(BuildingId, Vec<(i32, i32)>)> {
    let region = pathfinder.region(from.0, from.1)?;
    let refineries: Vec<&Building> = buildings
        .iter()
        .filter(|b| b.owner == owner && rules.building(b.kind).is_some_and(|t| t.refinery))
        .collect();
    let dock_of = |x: i32, y: i32| refineries.iter().find(|b| touches(b, (x, y))).map(|b| b.id);
    let reachable = refineries.iter().any(|b| {
        let (x0, y0) = b.origin;
        let (w, h) = b.size;
        ((y0 - 1)..=(y0 + h))
            .any(|y| ((x0 - 1)..=(x0 + w)).any(|x| pathfinder.region(x, y) == Some(region)))
    });
    if !reachable {
        return None;
    }
    let limit = usize::try_from(map.width() * map.height()).unwrap_or(usize::MAX);
    let goal = |x, y| dock_of(x, y).map(|_| true);
    let route = match avoid {
        [] => None,
        _ => flood(map, from, limit, away_from(avoid, from), goal),
    }
    .or_else(|| flood(map, from, limit, |_, _| true, goal))?;
    let &(x, y) = route.last().expect("routes are never empty");
    dock_of(x, y).map(|id| (id, route))
}

/// Whether tile `(x, y)` touches `building`'s footprint at an edge or corner (or lies on it).
pub(crate) fn touches(building: &Building, (x, y): (i32, i32)) -> bool {
    Footprint::new((x, y), (1, 1)).gap(Footprint::new(building.origin, building.size)) == 0
}

/// Dijkstra over the passable tiles from `from` (included), with the pathfinder's step costs
/// and its no-corner-cutting rule ([`path`](crate::path)), settling at most `limit` tiles in
/// order of cost, ties to the lower tile index (row-major). `goal(x, y)` classifies each
/// settled tile: `None` is no goal, `Some(true)` a goal that ends the search, `Some(false)` a
/// fallback goal. Returns the way to the first goal, else to the first fallback goal (from
/// `from` to that tile, a cheapest one; ties to the neighbour reached first), else `None`. The
/// search takes no step from a tile to a neighbour for which `step_ok(tile, neighbour)` is
/// false; such tiles still count as passable for the corner-cutting rule.
fn flood(
    map: &Map,
    from: (i32, i32),
    limit: usize,
    step_ok: impl Fn((i32, i32), (i32, i32)) -> bool,
    mut goal: impl FnMut(i32, i32) -> Option<bool>,
) -> Option<Vec<(i32, i32)>> {
    let width = map.width();
    let index = |x: i32, y: i32| usize::try_from(y * width + x).expect("on the map");
    if !map.is_passable(from.0, from.1) {
        return None;
    }
    let mut cost = vec![u32::MAX; map.terrain_layer().len()];
    // The tile each was reached from, by index; final once a tile is settled.
    let mut came_from = vec![usize::MAX; cost.len()];
    let tile_of = |i: usize| {
        let i = i32::try_from(i).expect("maps are at most 1024² tiles");
        (i % width, i / width)
    };
    let route_to = |came_from: &[usize], mut i: usize| {
        let mut route = vec![tile_of(i)];
        while came_from[i] != usize::MAX {
            i = came_from[i];
            route.push(tile_of(i));
        }
        route.reverse();
        route
    };
    let mut open = BinaryHeap::new();
    cost[index(from.0, from.1)] = 0;
    open.push(Reverse((0_u32, index(from.0, from.1))));
    let mut fallback = None;
    let mut settled = 0;
    while let Some(Reverse((c, i))) = open.pop() {
        if c > cost[i] {
            continue;
        }
        let (x, y) = tile_of(i);
        match goal(x, y) {
            Some(true) => return Some(route_to(&came_from, i)),
            Some(false) if fallback.is_none() => fallback = Some(i),
            _ => {}
        }
        settled += 1;
        if settled >= limit {
            break;
        }
        // Settled tiles are marked by making their cost unbeatable from here on.
        let weight = tile_weight(map, x, y);
        for (dx, dy) in NEIGHBOURS {
            let (nx, ny) = (x + dx, y + dy);
            if !map.is_passable(nx, ny) || !step_ok((x, y), (nx, ny)) {
                continue;
            }
            let base = if dx != 0 && dy != 0 {
                if !map.is_passable(nx, y) || !map.is_passable(x, ny) {
                    continue;
                }
                DIAGONAL_COST
            } else {
                STRAIGHT_COST
            };
            let next = c + base * (weight + tile_weight(map, nx, ny));
            let n = index(nx, ny);
            if next < cost[n] {
                cost[n] = next;
                came_from[n] = i;
                open.push(Reverse((next, n)));
            }
        }
    }
    fallback.map(|i| route_to(&came_from, i))
}

/// Claimed ore tiles for [`nearest_ore`]: per harvester other than `except` still in the
/// gather loop, the tile it is heading for, or the tile it stands on if it is not moving.
pub(crate) fn claimed_tiles(units: &[crate::world::Unit], except: usize) -> Vec<(i32, i32)> {
    units
        .iter()
        .enumerate()
        .filter(|&(i, unit)| i != except && unit.harvest.is_some_and(|h| h.job == Job::Gather))
        .map(|(_, unit)| unit.target.unwrap_or(unit.pos).tile())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::Target;
    use crate::command::Command;
    use crate::map::Terrain;
    use crate::rules::tests::rules;
    use crate::rules::{BuildingKind, UnitKind};
    use crate::world::{UnitId, World};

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

    fn order(id: UnitId, order: crate::command::Order, queue: bool) -> Command {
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

    #[test]
    fn per_tick_spreads_a_rate_exactly() {
        for rate in [0, 1, 7, 19, 20, 21, 50, 333, 1000, u32::MAX] {
            for start in [0_u64, 5, 1234, u64::from(u32::MAX)] {
                let shares: Vec<u32> = (start..start + 20).map(|t| per_tick(rate, t)).collect();
                let total: u64 = shares.iter().map(|&s| u64::from(s)).sum();
                assert_eq!(total, u64::from(rate), "rate {rate} from {start}");
                let low = rate / 20;
                assert!(shares.iter().all(|&s| s == low || s == low + 1), "{rate}");
            }
        }
    }

    #[test]
    fn nearest_ore_prefers_free_reachable_tiles() {
        let mut map = Map::new(20, 10);
        // A wall of mountains at x = 10 splits the map.
        for y in 0..10 {
            map.set_terrain(10, y, Terrain::Mountain);
        }
        map.set_ore(11, 5, 50); // nearest, but behind the wall
        map.set_ore(5, 2, 50);
        map.set_ore(3, 5, 50);
        map.set_ore(7, 5, 50); // same distance as (3, 5) from (5, 5)
        // (3, 5) and (7, 5) are 2 steps away, (5, 2) is 3: ties go to the lower index.
        assert_eq!(nearest_ore(&map, (5, 5), &[], &[]), Some((3, 5)));
        assert_eq!(nearest_ore(&map, (5, 5), &[(3, 5)], &[]), Some((7, 5)));
        assert_eq!(
            nearest_ore(&map, (5, 5), &[(3, 5), (7, 5)], &[]),
            Some((5, 2))
        );
        // All claimed: the nearest claimed one.
        let all = [(3, 5), (7, 5), (5, 2)];
        assert_eq!(nearest_ore(&map, (5, 5), &all, &[]), Some((3, 5)));
        // From the other side, only the tile behind the wall is reachable.
        assert_eq!(nearest_ore(&map, (15, 5), &[], &[]), Some((11, 5)));
        map.set_ore(11, 5, 0);
        assert_eq!(nearest_ore(&map, (15, 5), &[], &[]), None);
    }

    #[test]
    fn nearest_means_by_path_not_in_a_straight_line() {
        // A wall at x = 10 with a gap at the top: (11, 8) is 3 tiles away in a straight line
        // but about 16 steps by path; (2, 8) is 6 steps.
        let mut map = Map::new(20, 10);
        for y in 1..10 {
            map.set_terrain(10, y, Terrain::Mountain);
        }
        map.set_ore(11, 8, 50);
        map.set_ore(2, 8, 50);
        assert_eq!(nearest_ore(&map, (8, 8), &[], &[]), Some((2, 8)));
        // Dunes cost more than sand: a field across dunes loses to one as far on sand.
        let mut map = Map::new(21, 3);
        for x in 11..20 {
            map.set_terrain(x, 1, Terrain::Dunes);
        }
        map.set_ore(1, 1, 50);
        map.set_ore(19, 1, 50);
        assert_eq!(nearest_ore(&map, (10, 1), &[], &[]), Some((1, 1)));
    }

    #[test]
    fn nearest_ore_searches_a_bounded_area() {
        // 1024×80 tiles; end to end is past ORE_SEARCH_TILES.
        let mut map = Map::new(1024, 80);
        map.set_ore(1023, 40, 10);
        assert_eq!(nearest_ore(&map, (0, 40), &[], &[]), None);
        assert_eq!(nearest_ore(&map, (900, 40), &[], &[]), Some((1023, 40)));
    }

    #[test]
    fn nearest_ore_passes_over_ore_in_or_behind_a_threat() {
        // Ore at (1, 5) and (12, 5); a wall at x = 7 with a gap at y = 5.
        let mut map = Map::new(20, 8);
        map.set_ore(1, 5, 10);
        map.set_ore(12, 5, 10);
        for y in (0..8).filter(|&y| y != 5) {
            map.set_terrain(7, y, Terrain::Mountain);
        }
        let threat = |x, y, reach| Threat {
            owner: P0,
            centre: FxVec::tile_center(x, y),
            reach: Fx::from_int(reach),
            seen: 0,
        };
        let (west, gap, east) = (threat(1, 5, 1), threat(7, 5, 1), threat(12, 5, 3));
        assert_eq!(nearest_ore(&map, (4, 5), &[], &[]), Some((1, 5)));
        assert_eq!(nearest_ore(&map, (4, 5), &[], &[west]), Some((12, 5)));
        // Claims do not make threatened ore usable.
        assert_eq!(
            nearest_ore(&map, (4, 5), &[(12, 5)], &[west]),
            Some((12, 5))
        );
        assert_eq!(nearest_ore(&map, (4, 5), &[], &[west, east]), None);
        // Ore reachable only through a threat is passed over too.
        assert_eq!(nearest_ore(&map, (4, 5), &[], &[west, gap]), None);
        // A tile beyond the reach but within the clearance is out of bounds.
        assert_eq!(
            nearest_ore(&map, (4, 5), &[], &[threat(1, 5, 2)]),
            Some((12, 5))
        );
        assert_eq!(
            nearest_ore(&map, (4, 5), &[], &[threat(-2, 5, 1)]),
            Some((1, 5))
        );
        // A harvester already inside a threat can still leave through it.
        assert_eq!(nearest_ore(&map, (7, 5), &[], &[west, gap]), Some((12, 5)));
        // The route runs from the start to the ore, step by step.
        let route = ore_route(&map, (4, 5), &[], &[]).unwrap();
        assert_eq!(route, [(4, 5), (3, 5), (2, 5), (1, 5)]);
    }

    #[test]
    fn ore_routes_go_around_threats() {
        // Open ground; the straight way from (2, 4) to the ore at (18, 4) crosses a threat.
        let mut map = Map::new(21, 15);
        map.set_ore(18, 4, 10);
        let threat = Threat {
            owner: P0,
            centre: FxVec::tile_center(10, 4),
            reach: Fx::from_int(3),
            seen: 0,
        };
        let route = ore_route(&map, (2, 4), &[], &[threat]).unwrap();
        assert_eq!(route.last(), Some(&(18, 4)));
        for &(x, y) in &route {
            let centre = FxVec::tile_center(x, y);
            assert!(
                !in_range(threat.centre, centre, threat.reach + THREAT_CLEARANCE),
                "{route:?}"
            );
        }
    }

    #[test]
    fn threats_close_together_merge() {
        let threat = |x: i32, seen| Threat {
            owner: P0,
            centre: FxVec::new(Fx::from_int(x), Fx::ZERO),
            reach: Fx::from_int(4),
            seen,
        };
        let mut threats = Vec::new();
        note_threat(&mut threats, threat(0, 0));
        note_threat(&mut threats, threat(5, 1));
        // Within a tile of the first: replaces it, keeping its place.
        note_threat(&mut threats, threat(1, 2));
        // Another player's threat at the same spot is its own.
        note_threat(
            &mut threats,
            Threat {
                owner: PlayerId(1),
                ..threat(1, 3)
            },
        );
        assert_eq!(
            threats,
            [
                threat(1, 2),
                threat(5, 1),
                Threat {
                    owner: PlayerId(1),
                    ..threat(1, 3)
                }
            ]
        );
    }

    #[test]
    fn routes_from_inside_a_threat_lead_outward_first() {
        // Inside a threat on open ground, with ore straight through its centre: the way
        // never steps nearer the centre, and once out keeps the clearance.
        let mut map = Map::new(25, 21);
        map.set_ore(2, 10, 10);
        let threat = Threat {
            owner: P0,
            centre: FxVec::tile_center(10, 10),
            reach: Fx::from_int(4),
            seen: 0,
        };
        let route = ore_route(&map, (13, 10), &[], &[threat]).unwrap();
        assert_eq!(route.last(), Some(&(2, 10)));
        let d = |(x, y): (i32, i32)| distance_sq(threat.centre, FxVec::tile_center(x, y));
        let mut left = false;
        for pair in route.windows(2) {
            let inside = near(&threat, FxVec::tile_center(pair[1].0, pair[1].1));
            left |= !inside;
            assert!(!inside || (!left && d(pair[1]) >= d(pair[0])), "{route:?}");
        }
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
        world.projectiles.push(crate::combat::Projectile {
            id: crate::combat::ProjectileId(world.next_projectile_id),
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

    #[test]
    fn docks_are_the_nearest_tiles_beside_a_refinery_by_path() {
        // Two refineries of player 0 and one of player 1 on an open map; a wall cuts the
        // straight line to the nearest one.
        let mut map = Map::new(30, 12);
        for y in 0..12 {
            for x in 0..30 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        for y in 0..10 {
            map.set_terrain(8, y, Terrain::Mountain);
        }
        let mut world = World::new(rules(), map, 1);
        let west = world.spawn_building(P0, REFINERY, (4, 4)).unwrap();
        let east = world.spawn_building(P0, REFINERY, (20, 4)).unwrap();
        world
            .spawn_building(PlayerId(1), REFINERY, (11, 0))
            .unwrap();
        let dock = |from| {
            nearest_dock(
                world.rules(),
                world.map(),
                &world.pathfinder,
                world.buildings(),
                P0,
                from,
                &[],
            )
            .map(|(id, route)| (id, *route.last().unwrap()))
        };
        // From (10, 5): the west refinery is 4 tiles away but behind the wall; the way round
        // is about 14 steps, the east one's dock (19, 5) is 9 steps.
        assert_eq!(dock((10, 5)), Some((east, (19, 5))));
        assert_eq!(dock((9, 11)), Some((west, (6, 6))));
        // Beside a refinery already: its own tile.
        assert_eq!(dock((3, 3)), Some((west, (3, 3))));
        assert_eq!(
            nearest_dock(
                world.rules(),
                world.map(),
                &world.pathfinder,
                world.buildings(),
                PlayerId(2),
                (10, 5),
                &[],
            ),
            None
        );
    }
}
