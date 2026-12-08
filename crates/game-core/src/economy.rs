//! The economy: credits and the harvester loop.
//!
//! Every player has a credit balance ([`World::credits`](crate::World::credits)). Credits come
//! from ore: harvesters (units whose type has [`HarvesterStats`]) gather it from the map's ore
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
//!   refineries ([`nearest_dock`]). As soon as it touches the footprint it stops
//!   and unloads. If the refinery is gone it goes back to gathering, which sends it to another.
//! - **Unload**: moves [`per_tick`] of its unload rate from its hold to its owner's credits,
//!   then gathers again.
//! - **Rest**: nothing to do (no ore or refinery in reach); tries again after
//!   [`REST_TICKS`].
//! - **Manual**: a player's move order takes it out of the loop; it goes back to gathering,
//!   from wherever it stopped, when it stops.
//!
//! "Nearest" is by path cost, the pathfinder's, found by a bounded Dijkstra flood
//! ([`flood`]), so a field just below a cliff counts as far if the ramp is far. Everything
//! here is integer maths on the tile grid with explicit tie-breaks, so it is deterministic.

use alloc::collections::BinaryHeap;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use crate::building::{Building, BuildingId, Footprint};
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

/// The ore tile a harvester at `from` should drive to, if any: the nearest tile with ore by
/// path cost ([`flood`]), among the first [`ORE_SEARCH_TILES`] tiles reached. Tiles in
/// `claimed` (where other harvesters gather or are heading) are passed over while a free one
/// is in reach; otherwise the nearest claimed one is used.
#[must_use]
pub fn nearest_ore(map: &Map, from: (i32, i32), claimed: &[(i32, i32)]) -> Option<(i32, i32)> {
    flood(map, from, ORE_SEARCH_TILES, |x, y| {
        let has_ore = map.get(x, y).is_some_and(|t| t.ore > 0);
        has_ore.then(|| !claimed.contains(&(x, y)))
    })
}

/// The refinery of `owner` a harvester at `from` should unload at, and the tile to drive to:
/// the passable tile touching one of `owner`'s refineries (edge or corner) that is nearest by
/// path cost ([`flood`]); ties to the lower building id. A harvester already touching a
/// refinery gets its own tile. `None` if no such tile is in `from`'s region, which is checked
/// first, so a harvester cut off from every refinery does not search the whole map.
pub(crate) fn nearest_dock(
    rules: &Rules,
    map: &Map,
    pathfinder: &Pathfinder,
    buildings: &[Building],
    owner: PlayerId,
    from: (i32, i32),
) -> Option<(BuildingId, (i32, i32))> {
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
    let tile = flood(map, from, limit, |x, y| dock_of(x, y).map(|_| true))?;
    dock_of(tile.0, tile.1).map(|id| (id, tile))
}

/// Whether tile `(x, y)` touches `building`'s footprint at an edge or corner (or lies on it).
pub(crate) fn touches(building: &Building, (x, y): (i32, i32)) -> bool {
    Footprint::new((x, y), (1, 1)).gap(Footprint::new(building.origin, building.size)) == 0
}

/// Dijkstra over the passable tiles from `from` (included), with the pathfinder's step costs
/// and its no-corner-cutting rule ([`path`](crate::path)), settling at most `limit` tiles in
/// order of cost, ties to the lower tile index (row-major). `goal(x, y)` classifies each
/// settled tile: `None` is no goal, `Some(true)` a goal that ends the search, `Some(false)` a
/// fallback goal. Returns the first goal, else the first fallback goal, else `None`.
fn flood(
    map: &Map,
    from: (i32, i32),
    limit: usize,
    mut goal: impl FnMut(i32, i32) -> Option<bool>,
) -> Option<(i32, i32)> {
    let width = map.width();
    let index = |x: i32, y: i32| usize::try_from(y * width + x).expect("on the map");
    if !map.is_passable(from.0, from.1) {
        return None;
    }
    let mut cost = vec![u32::MAX; map.terrain_layer().len()];
    let mut open = BinaryHeap::new();
    cost[index(from.0, from.1)] = 0;
    open.push(Reverse((0_u32, index(from.0, from.1))));
    let mut fallback = None;
    let mut settled = 0;
    while let Some(Reverse((c, i))) = open.pop() {
        if c > cost[i] {
            continue;
        }
        let i32_index = i32::try_from(i).expect("maps are at most 1024² tiles");
        let (x, y) = (i32_index % width, i32_index / width);
        match goal(x, y) {
            Some(true) => return Some((x, y)),
            Some(false) if fallback.is_none() => fallback = Some((x, y)),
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
            if !map.is_passable(nx, ny) {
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
                open.push(Reverse((next, n)));
            }
        }
    }
    fallback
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
    use crate::command::Command;
    use crate::fx::FxVec;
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
        assert!(world.unit(id).unwrap().pos.x > crate::fx::Fx::from_int(18));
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
        assert_eq!(nearest_ore(&map, (5, 5), &[]), Some((3, 5)));
        assert_eq!(nearest_ore(&map, (5, 5), &[(3, 5)]), Some((7, 5)));
        assert_eq!(nearest_ore(&map, (5, 5), &[(3, 5), (7, 5)]), Some((5, 2)));
        // All claimed: the nearest claimed one.
        let all = [(3, 5), (7, 5), (5, 2)];
        assert_eq!(nearest_ore(&map, (5, 5), &all), Some((3, 5)));
        // From the other side, only the tile behind the wall is reachable.
        assert_eq!(nearest_ore(&map, (15, 5), &[]), Some((11, 5)));
        map.set_ore(11, 5, 0);
        assert_eq!(nearest_ore(&map, (15, 5), &[]), None);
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
        assert_eq!(nearest_ore(&map, (8, 8), &[]), Some((2, 8)));
        // Dunes cost more than sand: a field across dunes loses to one as far on sand.
        let mut map = Map::new(21, 3);
        for x in 11..20 {
            map.set_terrain(x, 1, Terrain::Dunes);
        }
        map.set_ore(1, 1, 50);
        map.set_ore(19, 1, 50);
        assert_eq!(nearest_ore(&map, (10, 1), &[]), Some((1, 1)));
    }

    #[test]
    fn nearest_ore_searches_a_bounded_area() {
        // 1024×80 tiles; end to end is past ORE_SEARCH_TILES.
        let mut map = Map::new(1024, 80);
        map.set_ore(1023, 40, 10);
        assert_eq!(nearest_ore(&map, (0, 40), &[]), None);
        assert_eq!(nearest_ore(&map, (900, 40), &[]), Some((1023, 40)));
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
            )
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
                (10, 5)
            ),
            None
        );
    }
}
