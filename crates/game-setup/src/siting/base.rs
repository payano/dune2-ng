//! Choosing a base's sites: the yard where its own ore is a short drive away and there is room
//! to grow ([`place_base`]), and the refinery beside it toward that ore ([`place_refinery`]).

use std::cmp::Reverse;

use game_core::units::path;
use game_core::{
    BuildingId, BuildingKind, Footprint, PlaceError, PlayerId, Sketch, World, tile_distance_sq,
};

use super::ore::{Survey, base_rings, drive_to_ore, own_ore_tiles, to_ore};
use super::reach::OreRegions;
use super::room::{ROOM_COPIES, full_room, room_on};
use super::tiles::{
    footprint, footprint_tiles, ring, sites_by_distance, sites_near_base, tile_index,
};

/// The path cost of one straight step on sand ([`path`]): a base moved one tile further from
/// its side point must bring ore at least this much closer.
pub(crate) const STEP_COST: u32 = 4 * path::STRAIGHT_COST;

/// How many yard sites that count [`place_base`] compares, once one of them gives every base
/// ore of its own.
const BASE_TRIES: usize = 24;

/// How many yard sites [`place_base`] tries at most, looking for one that gives every base ore
/// of its own and room to grow, before it settles for the best of the rest (or the nearest).
/// Past the first [`BASE_TRIES`] that count, it tries only sites that `Plan::guess_own` expects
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
/// [`BASE_TRIES`] are tried on a [`Sketch`] of the world, with the refinery beside the yard
/// ([`place_refinery`]'s choice); a trial counts if the refinery fits and every base still
/// touches the region richest in ore once both stand ([`OreRegions`]), since buildings can
/// wall in the ground a site was scored from. The trials that count are ranked by [`Rank`];
/// [`pave_cramped_bases`] makes room where no site has it.
///
/// Once [`BASE_TRIES`] trials have counted, the search turns strict: until a trial has both room
/// for one of each building and ore of its own for every base, it goes on, but only with sites
/// `Plan::guess_own` expects to give every base ore of its own and only counting trials that have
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
        own_ore: own_ore_tiles(world.map(), own_ore),
    };
    if let Some((_, layout)) = plan.best_trial(world, &valid) {
        return plan.build_on(world, layout);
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
struct Plan {
    owner: PlayerId,
    /// The yard.
    kind: BuildingKind,
    /// The refinery, if the rules have one.
    refinery: Option<BuildingKind>,
    /// The yard's footprint.
    size: (i32, i32),
    /// The valid yard site nearest the base's side point.
    nearest: (i32, i32),
    /// The player's own ore, per tile ([`own_ore_tiles`]).
    own_ore: Vec<bool>,
}

/// Where a trial put the base: the yard's site and the refinery's, if any.
#[derive(Clone, Copy, Debug)]
struct Layout {
    yard: (i32, i32),
    refinery: Option<(i32, i32)>,
}

/// A base built on a sketch of the world, that counts in [`place_base`]'s search.
struct Trial {
    layout: Layout,
    /// Some base's nearest ore field is not its own.
    short: bool,
    /// [`room`] around the yard.
    room: usize,
    /// The drive to own ore from the base's last building; `None` if none is in reach.
    drive: Option<u32>,
}

impl Plan {
    /// The centre tile of the yard at `site`.
    fn centre_of(&self, (x, y): (i32, i32)) -> (i32, i32) {
        (x + self.size.0 / 2, y + self.size.1 / 2)
    }

    /// [`STEP_COST`] per tile `site` lies from the nearest site.
    fn away_cost(&self, site: (i32, i32)) -> u32 {
        STEP_COST
            * tile_distance_sq(self.centre_of(site), self.centre_of(self.nearest))
                .isqrt()
                .unsigned_abs()
    }

    /// The sites of `valid` with own ore in reach, best score (drive plus [`Plan::away_cost`])
    /// first.
    fn scored(&self, world: &World, valid: &[(i32, i32)]) -> Vec<(i32, i32)> {
        let map = world.map();
        let to_ore = to_ore(map, &|x, y| self.own_ore[tile_index(map, x, y)]);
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
    fn best_trial(&self, world: &World, valid: &[(i32, i32)]) -> Option<(Rank, Layout)> {
        // Room for one of each building: enough to grow (a proper base is more, see `room`).
        let some = full_room(world, self.kind) / ROOM_COPIES;
        let mut best: Option<(Rank, Layout)> = None;
        let (mut counted, mut tries) = (0, 0);
        let mut survey = Survey::new(world.map());
        let mut sketch = Sketch::new(world);
        let regions = OreRegions::new(world.map());
        for (attempt, site) in self.scored(world, valid).into_iter().enumerate() {
            let strict = counted >= BASE_TRIES;
            let good_found = (best.as_ref()).is_some_and(|(rank, _)| !rank.short && !rank.cramped);
            if (strict && good_found) || tries >= MAX_BASE_TRIES {
                break;
            }
            if strict && !self.guess_own(world, &mut survey, site) {
                continue;
            }
            tries += 1;
            let Some(trial) = self.trial(&mut sketch, &mut survey, &regions, site) else {
                continue;
            };
            if strict && (trial.short || trial.room < some) {
                continue;
            }
            counted += 1;
            let Some(drive) = trial.drive else {
                continue;
            };
            let rank = Rank {
                cramped: trial.room < some,
                short: trial.short,
                room: Reverse(trial.room),
                score: drive + self.away_cost(site),
                attempt,
            };
            if best.as_ref().is_none_or(|(best, _)| rank < *best) {
                best = Some((rank, trial.layout));
            }
        }
        best
    }

    /// A quick guess at whether a yard at `site` leaves every player with ore of its own,
    /// without building it: with the yard's footprint standing in for its refinery.
    fn guess_own(&self, world: &World, survey: &mut Survey, site: (i32, i32)) -> bool {
        let map = world.map();
        let mut bases = base_rings(world);
        bases.retain(|(player, _)| *player != self.owner);
        let yard_ring = ring(map, site, self.size).map(|(x, y)| tile_index(map, x, y));
        bases.push((self.owner, yard_ring.collect()));
        survey.short_of_ore(map, &bases).is_empty()
    }

    /// The base built at `site` on `sketch`, if it went up and every base still reaches ore
    /// (`regions`, of the sketch's map). `sketch` and `survey` (of its map) are as they were
    /// again when done.
    fn trial(
        &self,
        sketch: &mut Sketch,
        survey: &mut Survey,
        regions: &OreRegions,
        site: (i32, i32),
    ) -> Option<Trial> {
        let mark = sketch.mark();
        let before = sketch.world().buildings().len();
        let layout = self.build(sketch, survey, site);
        let trial = layout.and_then(|layout| self.judge(sketch, survey, regions, layout));
        let built: Vec<_> = (sketch.world().buildings()[before..].iter())
            .map(|b| (b.origin, b.size))
            .collect();
        sketch.rewind(&mark);
        let map = sketch.world().map();
        for (origin, size) in built {
            survey.refresh(map, footprint_tiles(map, origin, size));
        }
        trial
    }

    /// The yard at `site` and, if the rules have one, the refinery, if both went up, with
    /// `survey` kept up to date with them.
    fn build(&self, sketch: &mut Sketch, survey: &mut Survey, site: (i32, i32)) -> Option<Layout> {
        put(sketch, survey, self.owner, self.kind, site)?;
        let refinery = match self.refinery {
            Some(kind) => {
                let world = sketch.world();
                let at = refinery_site(world, survey, self.owner, kind, site, &self.own_ore)?;
                put(sketch, survey, self.owner, kind, at)?;
                Some(at)
            }
            None => None,
        };
        Some(Layout {
            yard: site,
            refinery,
        })
    }

    /// The trial of a base `layout` built on `sketch`, if every base still reaches ore.
    fn judge(
        &self,
        sketch: &mut Sketch,
        survey: &mut Survey,
        regions: &OreRegions,
        layout: Layout,
    ) -> Option<Trial> {
        let yard = Footprint {
            origin: layout.yard,
            size: self.size,
        };
        // The base's last building: the refinery, where harvesters unload, or else the yard.
        let last = match (layout.refinery, self.refinery) {
            (Some(origin), Some(kind)) => Footprint {
                origin,
                size: footprint(sketch.world(), kind)?,
            },
            _ => yard,
        };
        let new = if last == yard {
            vec![yard]
        } else {
            vec![yard, last]
        };
        if !regions.reaches(sketch.world(), self.owner, &new) {
            return None;
        }
        let room = room_on(sketch, self.owner, self.kind, self.centre_of(layout.yard));
        let world = sketch.world();
        let map = world.map();
        let short = !survey.short_of_ore(map, &base_rings(world)).is_empty();
        let from = ring(map, last.origin, last.size).map(|(x, y)| tile_index(map, x, y));
        Some(Trial {
            layout,
            short,
            room,
            drive: survey.drive(map, from, &self.own_ore),
        })
    }

    /// Builds the base of `layout`, the one a trial chose, on the real `world`.
    fn build_on(&self, world: &mut World, layout: Layout) -> Option<Base> {
        let yard = world
            .spawn_building(self.owner, self.kind, layout.yard)
            .ok()?;
        let refinery = match (layout.refinery, self.refinery) {
            (Some(at), Some(kind)) => Some(world.spawn_building(self.owner, kind, at).ok()?),
            _ => None,
        };
        Some(Base {
            centre: self.centre_of(layout.yard),
            yard,
            refinery,
        })
    }
}

/// Puts a `kind` building of `owner` up at `at` on `sketch`, and tells `survey`.
fn put(
    sketch: &mut Sketch,
    survey: &mut Survey,
    owner: PlayerId,
    kind: BuildingKind,
    at: (i32, i32),
) -> Option<()> {
    sketch.spawn_building(owner, kind, at).ok()?;
    let world = sketch.world();
    let size = footprint(world, kind)?;
    survey.refresh(world.map(), footprint_tiles(world.map(), at, size));
    Some(())
}

/// Places `owner`'s refinery where the rules allow, preferring the site with the shortest drive
/// to its own ore (on a tile passing `own_ore`, see [`own_ore_tiles`]; [`drive_to_ore`]), then
/// the one nearest the yard at `yard_site`.
pub(crate) fn place_refinery(
    world: &mut World,
    owner: PlayerId,
    kind: BuildingKind,
    yard_site: (i32, i32),
    own_ore: &dyn Fn(i32, i32) -> bool,
) -> Option<BuildingId> {
    let own = own_ore_tiles(world.map(), own_ore);
    let mut survey = Survey::new(world.map());
    let site = refinery_site(world, &mut survey, owner, kind, yard_site, &own)?;
    world.spawn_building(owner, kind, site).ok()
}

/// Where [`place_refinery`] puts the refinery, with `survey` of `world`'s map and `own_ore`
/// per tile.
fn refinery_site(
    world: &World,
    survey: &mut Survey,
    owner: PlayerId,
    kind: BuildingKind,
    yard_site: (i32, i32),
    own_ore: &[bool],
) -> Option<(i32, i32)> {
    let size = footprint(world, kind)?;
    let candidates: Vec<(i32, i32)> = sites_near_base(world, owner, size, yard_site)
        .filter(|&site| world.can_place(owner, kind, site).is_ok())
        .collect();
    (survey.nearest_site(world.map(), size, &candidates, own_ore))
        .or_else(|| candidates.first().copied())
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
