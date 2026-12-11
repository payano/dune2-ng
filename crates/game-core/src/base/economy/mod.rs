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
//! range plus [`Rules::threat_margin`](crate::Rules::threat_margin) wide. Threats are noted when
//! - a harvester is hit: around the point the shot was fired from, seen or not;
//! - the owner of a harvester gathering or returning sees an armed enemy whose circle covers
//!   that harvester: a unit, or an armed building (around the middle of its footprint).
//!
//! A threat noted within a tile of an older one of the same player replaces it. It is
//! forgotten [`Rules::threat_ticks`](crate::Rules::threat_ticks) after it was last noted.
//! Threats act in two ways:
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
mod search;

use alloc::vec::Vec;

use crate::base::building::BuildingId;
use crate::fx::{Fx, FxVec};
use crate::rules::PlayerId;
use crate::units::combat::in_range;
use crate::world::TICKS_PER_SECOND;

pub use search::{THREAT_CLEARANCE, nearest_ore, ore_route};
pub(crate) use search::{claimed_tiles, distance_sq, nearest_dock, touches};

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

#[cfg(test)]
mod tests {
    use super::*;

    const P0: PlayerId = PlayerId(0);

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
}
