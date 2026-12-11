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
//!   ([`path::corners`](crate::units::path::corners)), instead of asking the pathfinder, whose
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

mod harvesters;

use alloc::collections::BinaryHeap;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use crate::base::building::{Building, BuildingId, Footprint};
use crate::fx::{Fx, FxVec};
use crate::map::Map;
use crate::map::grid;
use crate::rules::{PlayerId, Rules};
use crate::units::combat::in_range;
use crate::units::path::{DIAGONAL_COST, NEIGHBOURS, Pathfinder, STRAIGHT_COST, tile_weight};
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
    let limit = grid::len(map.width(), map.height());
    let goal = |x, y| dock_of(x, y).map(|_| true);
    let route = match avoid {
        [] => None,
        _ => flood(map, from, limit, away_from(avoid, from), goal),
    }
    .or_else(|| flood(map, from, limit, |_, _| true, goal))?;
    let &(x, y) = route.last()?;
    dock_of(x, y).map(|id| (id, route))
}

/// Whether tile `(x, y)` touches `building`'s footprint at an edge or corner (or lies on it).
pub(crate) fn touches(building: &Building, (x, y): (i32, i32)) -> bool {
    Footprint::new((x, y), (1, 1)).gap(Footprint::new(building.origin, building.size)) == 0
}

/// Dijkstra over the passable tiles from `from` (included), with the pathfinder's step costs
/// and its no-corner-cutting rule ([`path`](crate::units::path)), settling at most `limit` tiles in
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
    let (width, height) = (map.width(), map.height());
    if !map.is_passable(from.0, from.1) {
        return None;
    }
    let start = grid::index(width, height, from.0, from.1)?;
    let mut cost = vec![u32::MAX; map.terrain_layer().len()];
    // The tile each was reached from, by index; final once a tile is settled.
    let mut came_from = vec![usize::MAX; cost.len()];
    let tile_of = |i: usize| grid::tile_at(width, i);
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
    cost[start] = 0;
    open.push(Reverse((0_u32, start)));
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
            // Passable tiles are on the map, so they have an index.
            let Some(n) = grid::index(width, height, nx, ny) else {
                continue;
            };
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
    use crate::map::Terrain;
    use crate::rules::BuildingKind;
    use crate::rules::tests::rules;
    use crate::world::World;

    const P0: PlayerId = PlayerId(0);
    const REFINERY: BuildingKind = BuildingKind(1);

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
