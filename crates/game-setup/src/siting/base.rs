//! Choosing a base's sites: the yard where its own ore is a short drive away and there is room
//! to grow ([`place_base`]), and the refinery beside it toward that ore ([`place_refinery`]).

use std::cmp::Reverse;

use game_core::units::path;
use game_core::{BuildingId, BuildingKind, Map, PlaceError, PlayerId, World};

use super::ore::{OwnOreGuess, drive_to_ore, reaches_ore, to_ore, without_own_ore};
use super::room::{ROOM_COPIES, full_room, room};
use super::tiles::{distance_sq, footprint, sites_by_distance};

/// The path cost of one straight step on sand ([`path`]): a base moved one tile further from
/// its side point must bring ore at least this much closer.
pub(crate) const STEP_COST: u32 = 4 * path::STRAIGHT_COST;

/// How many yard sites that count [`place_base`] compares, once one of them gives every base
/// ore of its own.
const BASE_TRIES: usize = 24;

/// How many yard sites [`place_base`] tries at most, looking for one that gives every base ore
/// of its own and room to grow, before it settles for the best of the rest (or the nearest).
/// Past the first [`BASE_TRIES`] that count, it tries only sites that [`OwnOreGuess`] expects
/// to give every base ore of its own.
const MAX_BASE_TRIES: usize = 240;

/// What [`place_base`] built.
#[derive(Clone, Copy, Debug)]
pub(super) struct Base {
    /// The yard's centre tile.
    pub(super) centre: (i32, i32),
    pub(super) yard: BuildingId,
    /// `None` if the rules have no refinery, or no site was found for it.
    pub(super) refinery: Option<BuildingId>,
}

impl Base {
    /// The building harvesters unload at and units gather by: the refinery, or else the yard.
    pub(super) fn last(&self) -> BuildingId {
        self.refinery.unwrap_or(self.yard)
    }
}

/// How a trial base ranks in [`place_base`]: lower is better, field by field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    /// No room even for one of each building the yard makes.
    cramped: bool,
    /// Some base's nearest ore field is not its own ([`without_own_ore`]).
    short: bool,
    /// The room to build on ([`room`]), most first.
    room: Reverse<usize>,
    /// The drive to own ore from the refinery plus [`STEP_COST`] per tile from the nearest site.
    score: u32,
    /// The try it came from: earlier wins.
    attempt: usize,
}

/// Places `owner`'s yard (`kind`) and refinery (`refinery`, if the rules have one) near `home`
/// where its own ore is close by path.
///
/// Its own ore is the ore on tiles passing `own_ore` (all ore, if none does): ore on the
/// far side of the map, even when a short drive away, is the enemy's to take, and harvesters
/// sent there drive into its guns. Every valid yard site whose centre column passes `own_half`
/// (or every valid site, if none does) is scored by its drive to own ore ([`drive_to_ore`])
/// plus [`STEP_COST`] per tile it lies from the valid site nearest `home`. The best
/// [`BASE_TRIES`] are tried on a copy of the world, with the refinery beside the yard
/// ([`place_refinery`]); a trial counts if the refinery fits and every base still touches the
/// region richest in ore once both stand ([`reaches_ore`]), since buildings can wall in the
/// ground a site was scored from. The trials that count are ranked by [`Rank`]; [`pave_cramped_bases`]
/// makes room where no site has it.
///
/// Once [`BASE_TRIES`] trials have counted, the search turns strict: until a trial has both room
/// for one of each building and ore of its own for every base, it goes on, but only with sites
/// [`OwnOreGuess`] expects to give every base ore of its own and only counting trials that have
/// both, up to [`MAX_BASE_TRIES`] sites. With no trial that counts, or no ore in reach, the yard
/// (and, where it fits, the refinery) goes on the site nearest `home`.
pub(super) fn place_base(
    world: &mut World,
    owner: PlayerId,
    kind: BuildingKind,
    refinery: Option<BuildingKind>,
    home: (i32, i32),
    own_half: impl Fn(i32) -> bool,
    own_ore: &dyn Fn(i32, i32) -> bool,
) -> Option<Base> {
    let size = footprint(world, kind)?;
    let centre_of = |(x, y): (i32, i32)| (x + size.0 / 2, y + size.1 / 2);
    // Valid but for nearness to a base, which a first building cannot have.
    let mut valid: Vec<(i32, i32)> = sites_by_distance(world, size, home)
        .filter(|&site| {
            matches!(
                world.can_place(owner, kind, site),
                Ok(()) | Err(PlaceError::TooFar)
            )
        })
        .collect();
    if valid.iter().any(|&site| own_half(centre_of(site).0)) {
        valid.retain(|&site| own_half(centre_of(site).0));
    }
    let plan = Plan {
        owner,
        kind,
        refinery,
        size,
        nearest: *valid.first()?,
        own_ore,
    };
    if let Some((_, trial, base)) = plan.best_trial(world, &valid) {
        *world = trial;
        return Some(base);
    }
    // The yard on the nearest site, and the refinery beside it if it fits.
    let yard = world.spawn_building(owner, kind, plan.nearest).ok()?;
    let refinery =
        refinery.and_then(|refinery| place_refinery(world, owner, refinery, plan.nearest, own_ore));
    Some(Base {
        centre: plan.centre_of(plan.nearest),
        yard,
        refinery,
    })
}

/// The base [`place_base`] is placing, and how it judges a site.
struct Plan<'a> {
    owner: PlayerId,
    /// The yard.
    kind: BuildingKind,
    /// The refinery, if the rules have one.
    refinery: Option<BuildingKind>,
    /// The yard's footprint.
    size: (i32, i32),
    /// The valid yard site nearest the base's side point.
    nearest: (i32, i32),
    /// Whether ore on a tile is the player's own.
    own_ore: &'a dyn Fn(i32, i32) -> bool,
}

/// A base built on a copy of the world, that counts in [`place_base`]'s search.
struct Trial {
    world: World,
    base: Base,
    /// Some base's nearest ore field is not its own.
    short: bool,
    /// [`room`] around the yard.
    room: usize,
}

impl Plan<'_> {
    /// The centre tile of the yard at `site`.
    fn centre_of(&self, (x, y): (i32, i32)) -> (i32, i32) {
        (x + self.size.0 / 2, y + self.size.1 / 2)
    }

    /// [`STEP_COST`] per tile `site` lies from the nearest site.
    fn away_cost(&self, site: (i32, i32)) -> u32 {
        STEP_COST
            * distance_sq(self.centre_of(site), self.centre_of(self.nearest))
                .isqrt()
                .unsigned_abs()
    }

    /// The sites of `valid` with own ore in reach, best score (drive plus [`Plan::away_cost`])
    /// first.
    fn scored(&self, world: &World, valid: &[(i32, i32)]) -> Vec<(i32, i32)> {
        let to_ore = to_ore(world.map(), self.own_ore);
        let mut scored: Vec<(u32, usize)> = (valid.iter().enumerate())
            .filter_map(|(rank, &site)| {
                let drive = drive_to_ore(world.map(), site, self.size, &to_ore)?;
                Some((drive + self.away_cost(site), rank))
            })
            .collect();
        scored.sort_unstable();
        scored.into_iter().map(|(_, rank)| valid[rank]).collect()
    }

    /// The best trial base of [`place_base`]'s search over `valid`, if any counts.
    fn best_trial(&self, world: &World, valid: &[(i32, i32)]) -> Option<(Rank, World, Base)> {
        // Room for one of each building: enough to grow (a proper base is more, see `room`).
        let some = full_room(world, self.kind) / ROOM_COPIES;
        let mut best: Option<(Rank, World, Base)> = None;
        let (mut counted, mut tries) = (0, 0);
        // Drives from every ore field, for a quick guess whether a site leaves every base ore of
        // its own, made only once the search turns strict.
        let mut guess: Option<OwnOreGuess> = None;
        for (attempt, site) in self.scored(world, valid).into_iter().enumerate() {
            let strict = counted >= BASE_TRIES;
            let good_found = (best.as_ref()).is_some_and(|(rank, ..)| !rank.short && !rank.cramped);
            if (strict && good_found) || tries >= MAX_BASE_TRIES {
                break;
            }
            if strict
                && !guess
                    .get_or_insert_with(|| OwnOreGuess::new(world, self.owner))
                    .own(world.map(), site, self.size)
            {
                continue;
            }
            tries += 1;
            let Some(trial) = self.trial(world, site) else {
                continue;
            };
            if strict && (trial.short || trial.room < some) {
                continue;
            }
            counted += 1;
            let Some(score) = self.score(&trial, site) else {
                continue;
            };
            let rank = Rank {
                cramped: trial.room < some,
                short: trial.short,
                room: Reverse(trial.room),
                score,
                attempt,
            };
            if best.as_ref().is_none_or(|(best, ..)| rank < *best) {
                best = Some((rank, trial.world, trial.base));
            }
        }
        best
    }

    /// The base built at `site` on a copy of `world`, if it went up and every base still
    /// reaches ore ([`reaches_ore`]).
    fn trial(&self, world: &World, site: (i32, i32)) -> Option<Trial> {
        let mut trial = world.clone();
        let base = self.build(&mut trial, site)?;
        if !reaches_ore(&trial, self.owner) {
            return None;
        }
        let short = !without_own_ore(&trial).is_empty();
        let room = room(&trial, self.owner, self.kind, base.centre);
        Some(Trial {
            world: trial,
            base,
            short,
            room,
        })
    }

    /// The yard at `site` and, if the rules have one, the refinery, if both went up.
    fn build(&self, world: &mut World, site: (i32, i32)) -> Option<Base> {
        let yard = world.spawn_building(self.owner, self.kind, site).ok()?;
        let refinery = match self.refinery {
            Some(kind) => Some(place_refinery(world, self.owner, kind, site, self.own_ore)?),
            None => None,
        };
        Some(Base {
            centre: self.centre_of(site),
            yard,
            refinery,
        })
    }

    /// The trial's drive to own ore from its last building (the refinery, where harvesters
    /// unload) plus [`Plan::away_cost`]; `None` if no own ore is in reach.
    fn score(&self, trial: &Trial, site: (i32, i32)) -> Option<u32> {
        let last = trial.world.building(trial.base.last()).expect("just built");
        let to_ore = to_ore(trial.world.map(), self.own_ore);
        let drive = drive_to_ore(trial.world.map(), last.origin, last.size, &to_ore)?;
        Some(drive + self.away_cost(site))
    }
}

/// Places `owner`'s refinery where the rules allow, preferring the site with the shortest drive
/// to its own ore (on a tile passing `own_ore`, see [`to_ore`]; [`drive_to_ore`]), then the one nearest the yard at `yard_site`.
pub(crate) fn place_refinery(
    world: &mut World,
    owner: PlayerId,
    kind: BuildingKind,
    yard_site: (i32, i32),
    own_ore: &dyn Fn(i32, i32) -> bool,
) -> Option<BuildingId> {
    let size = footprint(world, kind)?;
    let candidates: Vec<(i32, i32)> = sites_by_distance(world, size, yard_site)
        .filter(|&site| world.can_place(owner, kind, site).is_ok())
        .collect();
    let to_ore = to_ore(world.map(), own_ore);
    let site = best_site(world.map(), size, &candidates, &to_ore, |_| 0)
        .or_else(|| candidates.first().copied())?;
    world.spawn_building(owner, kind, site).ok()
}

/// Of `candidates` (sites for a `size` footprint, best first on ties), the one with the lowest
/// drive to ore ([`drive_to_ore`]) plus `penalty(site)`. `None` if no ore is in reach of any.
fn best_site(
    map: &Map,
    size: (i32, i32),
    candidates: &[(i32, i32)],
    to_ore: &[u32],
    penalty: impl Fn((i32, i32)) -> u32,
) -> Option<(i32, i32)> {
    candidates
        .iter()
        .enumerate()
        .filter_map(|(rank, &site)| {
            let drive = drive_to_ore(map, site, size, to_ore)?;
            Some((drive.saturating_add(penalty(site)), rank))
        })
        .min()
        .map(|(_, rank)| candidates[rank])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{rock_map, rules};

    #[test]
    fn the_refinery_goes_toward_the_ore() {
        // Rock, with ore on a sand strip along the west edge.
        let mut map = rock_map(40, 20);
        for y in 0..20 {
            for x in 0..3 {
                map.set_terrain(x, y, game_core::Terrain::Sand);
            }
            map.set_ore(1, y, 100);
        }
        let mut world = World::new(rules(), map, 0);
        let rules = world.rules();
        let (yard, refinery) = (
            rules.building_kind("construction_yard").unwrap(),
            rules.building_kind("refinery").unwrap(),
        );
        let base = place_base(
            &mut world,
            PlayerId(0),
            yard,
            Some(refinery),
            (20, 10),
            |_| true,
            &|_, _| true,
        )
        .expect("room on open rock");
        // A tile nearer the ore saves as much drive as it costs: the yard keeps its point.
        assert_eq!(base.centre, (20, 10));
        let refinery = world
            .building(base.refinery.expect("beside the yard"))
            .unwrap();
        assert!(
            refinery.origin.0 < base.centre.0 - 1,
            "on the ore side: {refinery:?}"
        );
        assert_eq!(base.last(), base.refinery.unwrap());
    }

    #[test]
    fn without_ore_the_yard_goes_on_the_nearest_site() {
        let mut world = World::new(rules(), rock_map(30, 30), 0);
        let yard = world.rules().building_kind("construction_yard").unwrap();
        let base = place_base(
            &mut world,
            PlayerId(1),
            yard,
            None,
            (15, 15),
            |_| true,
            &|_, _| true,
        )
        .expect("room on open rock");
        assert_eq!(base.centre, (15, 15));
        assert_eq!((base.refinery, base.last()), (None, base.yard));
    }
}
