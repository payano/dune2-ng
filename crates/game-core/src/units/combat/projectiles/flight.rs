//! The geometry of a shell's flight in fixed-point 3D: a position over the map in tile units
//! and a height in height steps (see "Projectiles" in the docs of
//! [`combat`](crate::units::combat)). Plain functions of the numbers, no world.

use crate::fx::{Fx, FxVec};
use crate::map::Map;
use crate::map::vision::{EYE, TARGET};

/// How high over its ground a shooter fires from, in height steps: as high as a viewer's eye
/// in fog of war (`EYE` quarter steps), so a gun can hit what it sees from where it stands.
pub const MUZZLE_LIFT: Fx = Fx::from_ratio(EYE, 4);

/// How high over the ground at a unit's position shells fly to, in height steps: the point a
/// viewer looks at in fog of war (`TARGET` quarter steps).
pub const HIT_LIFT: Fx = Fx::from_ratio(TARGET, 4);

/// How high over the ground at a building's nearest point shells fly to, in height steps:
/// a plateau level, about half as high as a building stands. Buildings are big: aimed at
/// their foot, every shot from below a plateau would end in its rim.
pub const BUILDING_HIT_LIFT: Fx = Fx::from_int(4);

/// How far apart, in tiles over the ground, a shell's height is compared with the ground's
/// along the stretch it flew in a tick. A quarter tile finds every ridge a tile wide.
pub const SAMPLE: Fx = Fx::from_ratio(1, 4);

/// A point in the air: where over the map, and how high.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Point {
    /// Position over the map, in tile units.
    pub(super) pos: FxVec,
    /// Height, in height steps.
    pub(super) height: Fx,
}

/// The fixed course of a lobbed shell ([`Flight::Arc`](crate::Flight::Arc)), worked out at
/// launch: it flies from the projectile's `from` to its `aim` in `ticks` even steps over the
/// ground, its height the straight line's from `start_height` to `land_height` plus a
/// parabola that peaks `apex` steps over it halfway.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArcPath {
    /// The height it leaves the muzzle at, in height steps.
    pub start_height: Fx,
    /// The height it lands at, in height steps.
    pub land_height: Fx,
    /// How high the arc rises over the straight line at its middle, in height steps.
    pub apex: Fx,
    /// Ticks from launch to landing; at least one.
    pub ticks: u32,
    /// Ticks flown so far, up to `ticks`.
    pub flown: u32,
    /// How near its landing point the target must be to take the hit, in tiles.
    pub hit_radius: Fx,
}

impl ArcPath {
    /// The arc from `start` to `land` for a weapon flying `speed` tiles per tick over the
    /// ground (positive), whose arcs rise `rise` steps per tile of length.
    pub(super) fn new(start: Point, land: Point, speed: Fx, rise: Fx, hit_radius: Fx) -> ArcPath {
        let length = (land.pos - start.pos).length();
        let ticks = u64::from(length.raw().unsigned_abs())
            .div_ceil(u64::from(speed.raw().max(1).unsigned_abs()))
            .max(1);
        ArcPath {
            start_height: start.height,
            land_height: land.height,
            apex: rise * length,
            // A length is below 2^31 raw units and the speed at least one, so this fits.
            ticks: u32::try_from(ticks).unwrap_or(u32::MAX),
            flown: 0,
            hit_radius,
        }
    }

    /// Where the shell is after `tick` of its ticks, flying from `from` to `aim`: exactly
    /// `from` at tick 0 and `aim` at the last.
    #[must_use]
    pub(super) fn point(&self, from: FxVec, aim: FxVec, tick: u32) -> Point {
        let (t, n) = (u64::from(tick.min(self.ticks)), u64::from(self.ticks));
        let pos = FxVec::new(lerp(from.x, aim.x, t, n), lerp(from.y, aim.y, t, n));
        let line = lerp(self.start_height, self.land_height, t, n);
        // 4·t·(n − t)/n² is 0 at either end and 1 halfway; i128 holds it for any tick count.
        let bump = i128::from(self.apex.raw()) * 4 * i128::from(t) * i128::from(n - t)
            / (i128::from(n) * i128::from(n));
        Point {
            pos,
            height: line + Fx::from_raw(between(bump, 0, self.apex.raw())),
        }
    }

    /// Where the ground catches the rest of this arc, flying from `from` to `aim`: each tick
    /// still to fly checked as [`caught`] checks it in flight, so this foretells exactly
    /// where the shell will land early. `None` if it clears the ground all the way.
    #[must_use]
    pub(super) fn caught(&self, map: &Map, from: FxVec, aim: FxVec) -> Option<Point> {
        (self.flown..self.ticks).find_map(|tick| {
            caught(
                map,
                self.point(from, aim, tick),
                self.point(from, aim, tick + 1),
            )
        })
    }
}

/// The value `num / den` of the way from `a` to `b` (`num <= den`, `den > 0`), rounded
/// toward `a`.
fn lerp(a: Fx, b: Fx, num: u64, den: u64) -> Fx {
    let d = i128::from(b.raw()) - i128::from(a.raw());
    let raw = i128::from(a.raw()) + d * i128::from(num) / i128::from(den);
    Fx::from_raw(between(raw, a.raw(), b.raw()))
}

/// `value`, which lies between `a` and `b` (either way round), as an `i32`. Clamping first
/// makes the conversion exact without a fallible cast.
fn between(value: i128, a: i32, b: i32) -> i32 {
    let (lo, hi) = (a.min(b), a.max(b));
    let clamped = value.clamp(i128::from(lo), i128::from(hi));
    i32::try_from(clamped).unwrap_or(lo)
}

/// One tick of a guided shell at `here` flying `speed` tiles over the ground toward `aim`:
/// the next point along the straight line between them, or `aim` itself once within reach.
pub(super) fn guided_step(here: Point, aim: Point, speed: Fx) -> Point {
    let pos = here.pos.step_towards(aim.pos, speed);
    if pos == aim.pos {
        return aim;
    }
    // The height keeps the share of the climb that the ground still left to cover has.
    let before = (aim.pos - here.pos).length().raw().unsigned_abs();
    let after = (aim.pos - pos).length().raw().unsigned_abs();
    Point {
        pos,
        height: lerp(
            aim.height,
            here.height,
            u64::from(after),
            u64::from(before.max(1)),
        ),
    }
}

/// Where the ground catches a shell flying straight from `from` to `to`: the first point
/// sampled every [`SAMPLE`] tiles past `from` (up to and including `to`) where the ground is
/// higher than the shell, at the ground's height there. `None` if it clears the ground all
/// the way.
pub(super) fn caught(map: &Map, from: Point, to: Point) -> Option<Point> {
    let length = (to.pos - from.pos).length();
    let samples = u64::from(length.raw().unsigned_abs())
        .div_ceil(u64::from(SAMPLE.raw().unsigned_abs()))
        .max(1);
    (1..=samples).find_map(|i| {
        let pos = FxVec::new(
            lerp(from.pos.x, to.pos.x, i, samples),
            lerp(from.pos.y, to.pos.y, i, samples),
        );
        let ground = map.height_at(pos);
        (ground > lerp(from.height, to.height, i, samples)).then_some(Point {
            pos,
            height: ground,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(x: i32, y: i32, height: Fx) -> Point {
        Point {
            pos: FxVec::tile_center(x, y),
            height,
        }
    }

    #[test]
    fn an_arc_takes_whole_ticks_and_ends_exactly_where_it_was_aimed() {
        let (from, aim) = (point(1, 1, Fx::from_int(2)), point(7, 1, Fx::ONE));
        let arc = ArcPath::new(from, aim, Fx::HALF, Fx::ONE, Fx::HALF);
        assert_eq!((arc.ticks, arc.apex), (12, Fx::from_int(6)));
        assert_eq!(arc.point(from.pos, aim.pos, 0), from);
        assert_eq!(arc.point(from.pos, aim.pos, 12), aim);
        let middle = arc.point(from.pos, aim.pos, 6);
        assert_eq!(middle.pos, FxVec::tile_center(4, 1));
        assert_eq!(middle.height, Fx::from_ratio(3, 2) + Fx::from_int(6));
        // A length that is not a whole number of steps takes one more tick.
        let longer = point(7, 1, Fx::ONE).pos + FxVec::new(Fx::EPSILON, Fx::ZERO);
        let aim = Point { pos: longer, ..aim };
        assert_eq!(
            ArcPath::new(from, aim, Fx::HALF, Fx::ONE, Fx::HALF).ticks,
            13
        );
    }

    #[test]
    fn an_arc_is_symmetric_and_a_flat_one_follows_the_line() {
        let (from, aim) = (point(0, 0, Fx::ONE), point(10, 0, Fx::ONE));
        let arc = ArcPath::new(from, aim, Fx::ONE, Fx::HALF, Fx::HALF);
        for t in 0..=arc.ticks {
            let there = arc.point(from.pos, aim.pos, t).height;
            assert_eq!(there, arc.point(from.pos, aim.pos, arc.ticks - t).height);
        }
        let flat = ArcPath::new(from, aim, Fx::ONE, Fx::ZERO, Fx::HALF);
        assert!((0..=flat.ticks).all(|t| flat.point(from.pos, aim.pos, t).height == Fx::ONE));
    }

    #[test]
    fn a_point_blank_arc_lands_in_one_tick() {
        let here = point(3, 3, Fx::ONE);
        let arc = ArcPath::new(here, here, Fx::HALF, Fx::from_int(4), Fx::HALF);
        assert_eq!((arc.ticks, arc.apex), (1, Fx::ZERO));
    }

    #[test]
    fn a_guided_step_keeps_to_the_straight_line_and_lands_on_the_aim() {
        let aim = point(4, 0, Fx::ONE);
        let mut here = point(0, 0, Fx::from_int(5));
        let mut steps = 0;
        while here != aim {
            here = guided_step(here, aim, Fx::ONE);
            steps += 1;
            // Height falls one step per tile flown: 4 steps over 4 tiles.
            let flown = Fx::from_int(steps).min(Fx::from_int(4));
            assert_eq!(here.height, Fx::from_int(5) - flown);
        }
        assert_eq!(steps, 4);
    }

    #[test]
    fn the_ground_catches_a_shell_at_the_first_sample_below_it() {
        let mut map = Map::new(8, 3);
        for cy in 0..=3 {
            map.set_corner_height(4, cy, 8);
        }
        let (from, to) = (point(1, 1, Fx::ONE), point(6, 1, Fx::ONE));
        let at = caught(&map, from, to).expect("the ridge is in the way");
        // Ground rises from 0 at x = 3 to 8 at x = 4: it passes height 1 at x = 3.125, and the
        // first sample past that is x = 3.25, where the ground is 2 steps high.
        assert_eq!(
            at.pos,
            FxVec::new(Fx::from_ratio(13, 4), Fx::from_ratio(3, 2))
        );
        assert_eq!(at.height, Fx::from_int(2));
        let over = |p: Point| Point {
            height: Fx::from_int(9),
            ..p
        };
        assert_eq!(caught(&map, over(from), over(to)), None);
        assert_eq!(caught(&map, from, from), None);
    }

    #[test]
    fn an_arc_foretells_where_the_ground_catches_it() {
        let mut map = Map::new(12, 3);
        let (from, aim) = (point(1, 1, Fx::ONE), point(9, 1, Fx::ONE));
        // Rising half a step a tile, the arc peaks 4 steps over the line halfway, at x = 5.5.
        let arc = ArcPath::new(from, aim, Fx::HALF, Fx::HALF, Fx::HALF);
        for (ridge, over) in [(4, true), (12, false)] {
            for cy in 0..=3 {
                map.set_corner_height(6, cy, ridge);
            }
            match arc.caught(&map, from.pos, aim.pos) {
                None => assert!(over, "ridge {ridge} catches nothing"),
                Some(at) => {
                    assert!(!over, "ridge {ridge} catches the arc");
                    // On the slope up to the ridge, above where the arc would fly over flat
                    // ground there.
                    assert!(at.pos.x > Fx::from_int(5) && at.pos.x <= Fx::from_int(6));
                    assert!(at.height > Fx::from_int(5));
                }
            }
        }
        // Eleven ticks in, at x = 7, the arc is past the ridge and has nothing left to hit.
        let late = ArcPath { flown: 11, ..arc };
        assert_eq!(late.caught(&map, from.pos, aim.pos), None);
    }
}
