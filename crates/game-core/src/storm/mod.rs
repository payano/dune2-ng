//! Storms (M3-08): a map hazard that threatens everyone.
//!
//! # When
//! A game has storms when its rules have storm stats ([`Rules::storm`]) and they are switched
//! on at setup ([`World::set_storms`]); a new world has them off. The first storm forms after
//! the storm's `calm` ticks, and each next one `calm` ticks after the last has blown out, so
//! there is at most one at a time.
//!
//! # Where
//! A storm forms over the centre of a random tile on the map's edge (a side, then a place along
//! it) and drifts toward the centre of a random tile of the map by the storm's `speed` per
//! tick; on reaching it, it heads for another, until it has lasted its `duration` in steps.
//! Every choice comes from the world's generator, so all peers see the same storm.
//!
//! # Damage
//! In the step it forms, and every `interval` steps after, a storm hits everything within its
//! `radius` of its centre: units by their position, buildings by the nearest point of their
//! footprint ([`nearest_point`]). Each takes the storm's damage against its armour
//! ([`StormType::damage_to`]); whoever owns it, and whether anyone sees the storm or not.
//! What runs out of hit points is destroyed at the end of the step like any other loss (see
//! [`destruction`](crate::destruction)).
//!
//! Storms run in [`World::step`] after the projectiles and before the dead are removed.

use crate::fx::FxVec;
use crate::map::Map;
use crate::rng::Rng;
#[cfg(doc)]
use crate::rules::Rules;
use crate::rules::StormType;
use crate::units::combat::{in_range, nearest_point};
use crate::world::World;

/// A storm crossing the map (see the module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Storm {
    /// Its centre, in tile units.
    pub pos: FxVec,
    /// Its centre at the start of the most recent step, for drawing between ticks; equal to
    /// `pos` in the step it formed.
    pub prev_pos: FxVec,
    /// The tile centre it drifts toward.
    pub goal: FxVec,
    /// The tick of the step it formed in.
    pub formed: u64,
    /// The tick at which it blows out: the step that starts at this tick removes it.
    pub ends: u64,
}

/// Whether a game has storms, and the storm or calm under way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Weather {
    /// Storms switched on for this game ([`World::set_storms`]).
    pub(crate) on: bool,
    /// The storm crossing the map, if any.
    pub(crate) storm: Option<Storm>,
    /// While there is no storm, the tick of the step in which the next one forms.
    pub(crate) next: u64,
}

impl World {
    /// The storm crossing the map, if any (see [`storm`](crate::storm)).
    #[must_use]
    pub const fn storm(&self) -> Option<&Storm> {
        self.weather.storm.as_ref()
    }

    /// Whether this game has storms switched on ([`World::set_storms`]).
    #[must_use]
    pub const fn storms_on(&self) -> bool {
        self.weather.on
    }

    /// Switches storms on or off for this game during scenario setup. With them on, and storm
    /// stats in the rules, the first storm forms after the storm's calm.
    ///
    /// # Panics
    /// If the world has already stepped.
    pub fn set_storms(&mut self, on: bool) {
        assert_eq!(
            self.tick(),
            0,
            "set_storms is for setup before the first step"
        );
        self.weather = Weather {
            on,
            storm: None,
            next: self.rules.storm.as_ref().map_or(0, |s| u64::from(s.calm)),
        };
    }

    /// One step of the weather: a storm that is over blows out and the calm begins; a storm
    /// forms when the calm is over, or the storm under way drifts on; then it hits if it is
    /// time.
    pub(crate) fn run_storms(&mut self) {
        let Some(stats) = &self.rules.storm else {
            return;
        };
        if !self.weather.on {
            return;
        }
        let now = self.tick();
        let weather = &mut self.weather;
        if weather.storm.as_ref().is_some_and(|s| s.ends <= now) {
            weather.storm = None;
            weather.next = now + u64::from(stats.calm);
        }
        let storm = match &mut weather.storm {
            Some(storm) => {
                drift(storm, stats, &mut self.rng, &self.map);
                storm
            }
            None if now >= weather.next => match form(stats, now, &mut self.rng, &self.map) {
                Some(storm) => weather.storm.insert(storm),
                None => return,
            },
            None => return,
        };
        if !(now - storm.formed).is_multiple_of(u64::from(stats.interval)) {
            return;
        }
        let centre = storm.pos;
        for unit in &mut self.units {
            if in_range(centre, unit.pos, stats.radius)
                && let Some(ty) = self.rules.unit(unit.kind)
            {
                unit.health = unit.health.saturating_sub(stats.damage_to(ty.armour));
            }
        }
        for building in &mut self.buildings {
            if in_range(centre, nearest_point(building, centre), stats.radius)
                && let Some(ty) = self.rules.building(building.kind)
            {
                building.health = building.health.saturating_sub(stats.damage_to(ty.armour));
            }
        }
    }
}

/// A storm forming in the step at `now` over a random tile on the edge of `map`, heading for a
/// random tile; `None` on a map without tiles.
fn form(stats: &StormType, now: u64, rng: &mut Rng, map: &Map) -> Option<Storm> {
    let (w, h) = (map.width(), map.height());
    if w <= 0 || h <= 0 {
        return None;
    }
    let (x, y) = match rng.range(0, 4) {
        0 => (rng.range(0, w), 0),
        1 => (rng.range(0, w), h - 1),
        2 => (0, rng.range(0, h)),
        _ => (w - 1, rng.range(0, h)),
    };
    let pos = FxVec::tile_center(x, y);
    Some(Storm {
        pos,
        prev_pos: pos,
        goal: random_tile(rng, w, h),
        formed: now,
        ends: now + u64::from(stats.duration),
    })
}

/// Moves `storm` one tick toward its goal, first picking a new goal if it is there.
fn drift(storm: &mut Storm, stats: &StormType, rng: &mut Rng, map: &Map) {
    storm.prev_pos = storm.pos;
    if storm.pos == storm.goal {
        storm.goal = random_tile(rng, map.width(), map.height());
    }
    storm.pos = storm.pos.step_towards(storm.goal, stats.speed);
}

/// The centre of a random tile of a `w` × `h` map; both positive.
fn random_tile(rng: &mut Rng, w: i32, h: i32) -> FxVec {
    let x = rng.range(0, w);
    let y = rng.range(0, h);
    FxVec::tile_center(x, y)
}

#[cfg(test)]
mod tests;
