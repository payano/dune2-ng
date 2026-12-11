//! Crowd behaviour: units keep apart, step aside for oncoming traffic, and stop when the
//! spot they were sent to is taken.
//!
//! Units are discs [`UNIT_SPACING`] wide. All rules read a snapshot of the positions (a
//! spatial grid with one bucket per tile, filled in id order) and then apply their results, so
//! they do not depend on the order units are visited in; everything is integer arithmetic on
//! raw [`Fx`] values. A unit is *moving* while it has waypoints, *idle* without a target.
//!
//! # Avoidance
//! Before moving, a moving unit that finds another moving unit coming the other way (their
//! headings at 90° or more apart) less than a tile ahead and within a unit width of its line
//! steps diagonally to its right this tick. Both do, so they pass each other on the left, like
//! traffic. The side step is skipped if it would hit an obstacle or lose sight of the
//! unit's next waypoint.
//!
//! # Separation
//! After moving, every pair of units closer than [`UNIT_SPACING`] is pushed apart along the
//! line between them, by half the overlap per tick: shared equally between two moving or two
//! non-moving units, all of it on the non-moving one when a moving unit meets one that is not
//! (moving units shove parked ones aside). Units on the very same point split in a direction
//! chosen from their ids. A unit's push is capped at [`MAX_PUSH`] per tick, and is applied
//! only if the straight move is clear of obstacles and, for a moving unit, keeps its next
//! waypoint in sight (or the one after, which then becomes the next); failing that, its x or
//! y part alone is tried (units slide along walls), else the unit stays. So units are never
//! pushed into impassable tiles.
//!
//! # Waypoints
//! A moving unit within [`SKIP_RANGE`] of its next waypoint that can see the one after heads
//! for that one instead, so units pushed past a corner do not turn back to it.
//!
//! # Arrival and jams
//! A group sent to one point cannot all stand on it. Each unit ordered by a `Move` gets an
//! *arrival radius* of `UNIT_SPACING × ⌈√n⌉` for a group of `n`, about the radius of the
//! crowd they will form. A moving unit on its last leg and within that radius of its
//! destination stops (becomes idle) when
//! - it touches an idle unit that is closer to the destination (the spot is taken), or
//! - it is *stalled*: its route ahead has shrunk by less than a quarter of its speed per
//!   tick for [`STALL_TICKS`] ticks in a row (it is jammed in the crowd).
//!
//! A unit stalled for [`GIVE_UP_TICKS`] anywhere stops too, so no jam lasts for ever.

use alloc::vec;
use alloc::vec::Vec;

use crate::fx::{Fx, FxVec};
use crate::map::Map;
use crate::map::grid;
use crate::world::{Unit, blocked_stop};

/// The distance between unit centres below which units push each other apart, in tiles.
pub const UNIT_SPACING: Fx = Fx::from_ratio(7, 10);

/// Overlaps below this are ignored, so crowds come to rest instead of trembling.
const SLOP: Fx = Fx::from_ratio(1, 128);

/// The longest separation push per tick, in tiles.
pub const MAX_PUSH: Fx = Fx::from_ratio(1, 8);

/// Ticks without progress on the last leg, near the destination, before a unit stops.
pub const STALL_TICKS: u8 = 10;

/// Ticks without progress anywhere before a unit gives up its order: the guarantee that no
/// jam lasts for ever.
pub const GIVE_UP_TICKS: u8 = 200;

/// How close to its next waypoint a unit checks whether it can head for the one after.
pub const SKIP_RANGE: Fx = Fx::from_int(2);

const ONE: i64 = Fx::ONE.raw() as i64;

/// The arrival radius for a group of `n` units (see the module docs).
pub(crate) fn arrival_radius(n: usize) -> Fx {
    // The smallest square of unit spacings with room for all `n`.
    let mut root: i32 = 1;
    while grid::len(root, root) < n {
        root += 1;
    }
    UNIT_SPACING * root
}

/// Units bucketed by tile, each bucket in id order. Scratch space, rebuilt from the units
/// whenever it is used, so it is not simulation state.
#[derive(Clone, Default)]
pub(crate) struct Grid {
    width: i32,
    height: i32,
    /// Bucket `c` is `items[start[c]..start[c + 1]]`.
    start: Vec<u32>,
    items: Vec<u32>,
    cursor: Vec<u32>,
}

impl core::fmt::Debug for Grid {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Grid").finish_non_exhaustive()
    }
}

impl Grid {
    pub(crate) fn build(&mut self, map: &Map, units: &[Unit]) {
        self.width = map.width();
        self.height = map.height();
        let cells = map.terrain_layer().len();
        self.start.clear();
        self.start.resize(cells + 1, 0);
        for unit in units {
            let cell = self.cell(unit.pos);
            self.start[cell + 1] += 1;
        }
        for c in 0..cells {
            self.start[c + 1] += self.start[c];
        }
        self.cursor.clear();
        self.cursor.extend_from_slice(&self.start[..cells]);
        self.items.clear();
        self.items.resize(units.len(), 0);
        // Unit indices are kept as u32 (half the memory); a world never holds 2^32 units.
        for (i, unit) in (0_u32..).zip(units) {
            let cell = self.cell(unit.pos);
            self.items[self.cursor[cell] as usize] = i;
            self.cursor[cell] += 1;
        }
    }

    /// Indices of the units on the 3×3 tiles around `pos`: every unit within one tile of it.
    pub(crate) fn near(&self, pos: FxVec) -> impl Iterator<Item = usize> + '_ {
        let (tx, ty) = pos.tile();
        (ty - 1..=ty + 1)
            .flat_map(move |y| (tx - 1..=tx + 1).map(move |x| (x, y)))
            .filter(|&(x, y)| x >= 0 && y >= 0 && x < self.width && y < self.height)
            .flat_map(|(x, y)| {
                let c = (y * self.width + x).unsigned_abs() as usize;
                self.items[self.start[c] as usize..self.start[c + 1] as usize].iter()
            })
            .map(|&i| i as usize)
    }

    fn cell(&self, pos: FxVec) -> usize {
        let (x, y) = pos.tile();
        debug_assert!(x >= 0 && y >= 0 && x < self.width && y < self.height);
        (y * self.width + x).unsigned_abs() as usize
    }
}

/// Raw components of `v`, widened.
fn raw(v: FxVec) -> (i64, i64) {
    (i64::from(v.x.raw()), i64::from(v.y.raw()))
}

fn dist_sq(a: FxVec, b: FxVec) -> i64 {
    let (dx, dy) = raw(a - b);
    dx * dx + dy * dy
}

fn to_fx(raw: i64) -> Fx {
    Fx::from_raw_wide(raw)
}

/// The unit vector (raw, scaled by `ONE`) from a moving unit toward its next waypoint.
fn heading(unit: &Unit) -> Option<(i64, i64)> {
    let &next = unit.path.first()?;
    if unit.speed <= Fx::ZERO {
        return None;
    }
    let (dx, dy) = raw(next - unit.pos);
    let len = (dx * dx + dy * dy).isqrt();
    (len > 0).then(|| (dx * ONE / len, dy * ONE / len))
}

/// For each unit, the direction to side-step in this tick (heading plus its right-hand
/// perpendicular, so about √2 long), or `None` (see the module docs).
pub(crate) fn avoidance(units: &[Unit], grid: &Grid) -> Vec<Option<FxVec>> {
    let headings: Vec<_> = units.iter().map(heading).collect();
    let spacing = i64::from(UNIT_SPACING.raw());
    let mut result = vec![None; units.len()];
    for (i, unit) in units.iter().enumerate() {
        let Some((hx, hy)) = headings[i] else {
            continue;
        };
        let oncoming = grid.near(unit.pos).any(|j| {
            let Some((ox, oy)) = headings[j] else {
                return false;
            };
            if j == i || hx * ox + hy * oy > 0 {
                return false;
            }
            let (rx, ry) = raw(units[j].pos - unit.pos);
            if rx * rx + ry * ry > ONE * ONE {
                return false;
            }
            let ahead = (rx * hx + ry * hy) / ONE;
            let lateral = (hx * ry - hy * rx) / ONE;
            ahead > 0 && lateral.abs() < spacing
        });
        if oncoming {
            // (-hy, hx) is a quarter turn; with y growing south it is the unit's right.
            result[i] = Some(FxVec::new(to_fx(hx - hy), to_fx(hy + hx)));
        }
    }
    result
}

/// Makes `unit` idle where it stands.
fn stop(unit: &mut Unit) {
    unit.path.clear();
    unit.target = None;
    unit.stall = 0;
}

/// The squared arrival radius if `unit` is moving on its last leg, else `None`.
fn last_leg(unit: &Unit) -> Option<(FxVec, i64)> {
    match unit.path.as_slice() {
        [dest] => {
            let r = i64::from(unit.arrive_radius.raw());
            Some((*dest, r * r))
        }
        _ => None,
    }
}

/// Stops moving units that touch an idle unit nearer to their destination (see the module
/// docs). `grid` must hold the current positions.
pub(crate) fn arrive_on_contact(units: &mut [Unit], grid: &Grid) {
    let spacing_sq = i64::from(UNIT_SPACING.raw()).pow(2);
    let arrived: Vec<usize> = (0..units.len())
        .filter(|&i| {
            let unit = &units[i];
            let Some((dest, radius_sq)) = last_leg(unit) else {
                return false;
            };
            let own = dist_sq(unit.pos, dest);
            own <= radius_sq
                && grid.near(unit.pos).any(|j| {
                    let other = &units[j];
                    j != i
                        && other.target.is_none()
                        && dist_sq(other.pos, unit.pos) < spacing_sq
                        && dist_sq(other.pos, dest) < own
                })
        })
        .collect();
    for i in arrived {
        stop(&mut units[i]);
    }
}

/// A unit vector (raw) for splitting two units on the same point.
fn split_direction(a: u32, b: u32) -> (i64, i64) {
    // The eight compass directions; diagonals are 1/√2 ≈ 46341/65536.
    const D: i64 = 46_341;
    const DIRS: [(i64, i64); 8] = [
        (ONE, 0),
        (D, D),
        (0, ONE),
        (-D, D),
        (-ONE, 0),
        (-D, -D),
        (0, -ONE),
        (D, -D),
    ];
    DIRS[(a.wrapping_mul(3).wrapping_add(b.wrapping_mul(5)) % 8) as usize]
}

/// Pushes overlapping units apart (see the module docs). `grid` must hold the current
/// positions.
pub(crate) fn separate(map: &Map, units: &mut [Unit], grid: &Grid) {
    let spacing = i64::from(UNIT_SPACING.raw());
    let reach = spacing - i64::from(SLOP.raw());
    let mut pushes = vec![(0i64, 0i64); units.len()];
    for i in 0..units.len() {
        for j in grid.near(units[i].pos).filter(|&j| j > i) {
            let (a, b) = (&units[i], &units[j]);
            let (dx, dy) = raw(a.pos - b.pos);
            let d_sq = dx * dx + dy * dy;
            if d_sq >= reach * reach {
                continue;
            }
            let d = d_sq.isqrt();
            let overlap = spacing - d;
            // The full overlap as a vector from b to a.
            let (vx, vy) = if d == 0 {
                let (ux, uy) = split_direction(a.id.0, b.id.0);
                (ux * overlap / ONE, uy * overlap / ONE)
            } else {
                (dx * overlap / d, dy * overlap / d)
            };
            // Shares in quarters of the overlap: half of it is resolved per tick.
            let (share_a, share_b) = match (a.path.is_empty(), b.path.is_empty()) {
                (false, true) => (0, 2),
                (true, false) => (2, 0),
                _ => (1, 1),
            };
            pushes[i].0 += vx * share_a / 4;
            pushes[i].1 += vy * share_a / 4;
            pushes[j].0 -= vx * share_b / 4;
            pushes[j].1 -= vy * share_b / 4;
        }
    }
    let max = i64::from(MAX_PUSH.raw());
    for (unit, (px, py)) in units.iter_mut().zip(pushes) {
        let len_sq = px * px + py * py;
        if len_sq == 0 {
            continue;
        }
        let (px, py) = if len_sq > max * max {
            let len = len_sq.isqrt();
            (px * max / len, py * max / len)
        } else {
            (px, py)
        };
        let push = FxVec::new(to_fx(px), to_fx(py));
        apply_push(map, unit, push);
    }
}

/// Moves `unit` by `push`, or by one axis of it, if that is clear (see the module docs).
fn apply_push(map: &Map, unit: &mut Unit, push: FxVec) {
    let options = [
        push,
        FxVec::new(push.x, Fx::ZERO),
        FxVec::new(Fx::ZERO, push.y),
    ];
    for offset in options {
        if offset == FxVec::ZERO {
            continue;
        }
        let to = unit.pos + offset;
        if blocked_stop(map, unit.pos, to).is_some() {
            continue;
        }
        let sees = |k: usize| {
            unit.path
                .get(k)
                .is_some_and(|&w| blocked_stop(map, to, w).is_none())
        };
        if unit.path.is_empty() || sees(0) {
            unit.pos = to;
            return;
        }
        if sees(1) {
            unit.pos = to;
            unit.path.remove(0);
            return;
        }
    }
}

/// Drops the next waypoint of a moving unit within [`SKIP_RANGE`] of it if the one after is
/// in sight: a unit pushed past a corner need not go back to it.
pub(crate) fn skip_passed_waypoint(map: &Map, unit: &mut Unit) {
    if let [next, after, ..] = unit.path[..]
        && dist_sq(unit.pos, next) <= i64::from(SKIP_RANGE.raw()).pow(2)
        && blocked_stop(map, unit.pos, after).is_none()
    {
        unit.path.remove(0);
    }
}

/// The length of the route still ahead of a moving unit, or `None` if it has no waypoints.
pub(crate) fn remaining(unit: &Unit) -> Option<Fx> {
    let mut at = unit.pos;
    let mut total = Fx::ZERO;
    for &waypoint in &unit.path {
        total += (waypoint - at).length();
        at = waypoint;
    }
    (!unit.path.is_empty()).then_some(total)
}

/// Updates stall counts and stops stalled units (see the module docs), given each unit's
/// [`remaining`] route at the start of the tick's movement.
pub(crate) fn stop_stalled(units: &mut [Unit], before: &[Option<Fx>]) {
    for (unit, &before) in units.iter_mut().zip(before) {
        let (Some(before), Some(after)) = (before, remaining(unit)) else {
            unit.stall = 0;
            continue;
        };
        if (before - after) * 4 >= unit.speed {
            unit.stall = 0;
            continue;
        }
        unit.stall = unit.stall.saturating_add(1);
        let near = last_leg(unit).is_some_and(|(dest, r_sq)| dist_sq(unit.pos, dest) <= r_sq);
        if (near && unit.stall >= STALL_TICKS) || unit.stall >= GIVE_UP_TICKS {
            stop(unit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;
    use crate::map::Terrain;
    use crate::rules::PlayerId;
    use crate::rules::tests::rules;
    use crate::world::{UnitId, World};

    fn centre(x: i32, y: i32) -> FxVec {
        FxVec::tile_center(x, y)
    }

    fn move_to(units: &[UnitId], target: FxVec) -> Command {
        Command::move_to(PlayerId(0), units.to_vec(), target)
    }

    /// Steps `ticks` times, checking after every step that no unit stands on an impassable
    /// tile. Returns the first tick after which every unit was idle, if any.
    fn run(world: &mut World, ticks: u32) -> Option<u32> {
        let mut settled = None;
        for tick in 1..=ticks {
            world.step(&[]);
            for unit in world.units() {
                let (x, y) = unit.pos.tile();
                assert!(world.map().is_passable(x, y), "tick {tick}: {unit:?}");
            }
            if settled.is_none() && world.units().iter().all(|u| u.target.is_none()) {
                settled = Some(tick);
            }
        }
        settled
    }

    /// The smallest distance between two units.
    fn min_gap(world: &World) -> Fx {
        let units = world.units();
        let mut gap = Fx::MAX;
        for (i, a) in units.iter().enumerate() {
            for b in &units[i + 1..] {
                gap = gap.min((a.pos - b.pos).length());
            }
        }
        gap
    }

    fn assert_at_rest(world: &mut World, ticks: u32) {
        for tick in 0..ticks {
            world.step(&[]);
            for unit in world.units() {
                assert_eq!(
                    unit.pos, unit.prev_pos,
                    "{tick} ticks after settling: {unit:?}"
                );
            }
        }
    }

    #[test]
    fn arrival_radius_grows_with_the_group() {
        assert_eq!(arrival_radius(1), UNIT_SPACING);
        assert_eq!(arrival_radius(4), UNIT_SPACING * 2);
        assert_eq!(arrival_radius(5), UNIT_SPACING * 3);
        assert_eq!(arrival_radius(50), UNIT_SPACING * 8);
    }

    #[test]
    fn stacked_units_spread_out_and_rest() {
        let mut world = World::new(rules(), Map::new(12, 12), 1);
        for _ in 0..10 {
            world.spawn_with_speed(centre(6, 6), Fx::from_ratio(1, 8));
        }
        run(&mut world, 200);
        let gap = min_gap(&world);
        assert!(gap >= UNIT_SPACING - SLOP * 2, "gap {gap}");
        assert_at_rest(&mut world, 40);
    }

    #[test]
    fn a_group_sent_to_one_point_settles_around_it() {
        let mut world = World::new(rules(), Map::new(30, 30), 1);
        let mut ids = Vec::new();
        for y in 0..4 {
            for x in 0..5 {
                ids.push(world.spawn_with_speed(centre(2 + x, 2 + y), Fx::from_ratio(1, 5)));
            }
        }
        let target = centre(20, 20);
        world.step(&[move_to(&ids, target)]);
        let settled = run(&mut world, 400).expect("the group settles");
        assert!(settled < 200, "settled after {settled} ticks");
        let gap = min_gap(&world);
        assert!(gap >= UNIT_SPACING - SLOP * 2, "gap {gap}");
        // Packed around the target: within the arrival radius, plus a little for the push
        // from late arrivals.
        for unit in world.units() {
            let distance = (unit.pos - target).length();
            assert!(
                distance <= arrival_radius(20) + UNIT_SPACING,
                "{unit:?} at {distance}"
            );
        }
        assert_at_rest(&mut world, 60);
    }

    #[test]
    fn groups_crossing_head_on_get_through() {
        let mut world = World::new(rules(), Map::new(32, 12), 1);
        let (mut west, mut east) = (Vec::new(), Vec::new());
        for y in 4..8 {
            west.push(world.spawn_with_speed(centre(3, y), Fx::from_ratio(1, 6)));
            west.push(world.spawn_with_speed(centre(4, y), Fx::from_ratio(1, 6)));
            east.push(world.spawn_with_speed(centre(27, y), Fx::from_ratio(1, 5)));
            east.push(world.spawn_with_speed(centre(28, y), Fx::from_ratio(1, 5)));
        }
        let (west_goal, east_goal) = (centre(28, 6), centre(3, 6));
        world.step(&[move_to(&west, west_goal), move_to(&east, east_goal)]);
        let settled = run(&mut world, 600).expect("both groups settle");
        assert!(settled < 300, "settled after {settled} ticks");
        for (ids, goal) in [(&west, west_goal), (&east, east_goal)] {
            for &id in ids {
                let unit = world.unit(id).expect("exists");
                let distance = (unit.pos - goal).length();
                assert!(
                    distance <= arrival_radius(8) + UNIT_SPACING,
                    "{unit:?} at {distance}"
                );
            }
        }
        assert_at_rest(&mut world, 40);
    }

    #[test]
    fn two_units_head_on_pass_each_other_and_arrive_exactly() {
        let mut world = World::new(rules(), Map::new(20, 5), 1);
        let a = world.spawn_with_speed(centre(2, 2), Fx::from_ratio(1, 4));
        let b = world.spawn_with_speed(centre(17, 2), Fx::from_ratio(1, 4));
        world.step(&[move_to(&[a], centre(17, 2)), move_to(&[b], centre(2, 2))]);
        let mut closest = Fx::MAX;
        for _ in 0..100 {
            world.step(&[]);
            closest = closest.min(min_gap(&world));
        }
        assert_eq!(world.unit(a).expect("a").pos, centre(17, 2));
        assert_eq!(world.unit(b).expect("b").pos, centre(2, 2));
        // They stepped aside rather than pushing through each other.
        assert!(closest >= UNIT_SPACING / 2, "closest {closest}");
    }

    #[test]
    fn a_moving_unit_shoves_through_a_parked_group() {
        let mut world = World::new(rules(), Map::new(20, 9), 1);
        for y in 2..7 {
            for x in 9..11 {
                world.spawn_with_speed(centre(x, y), Fx::from_ratio(1, 8));
            }
        }
        let mover = world.spawn_with_speed(centre(2, 4), Fx::from_ratio(1, 4));
        world.step(&[move_to(&[mover], centre(17, 4))]);
        run(&mut world, 200);
        assert_eq!(world.unit(mover).expect("mover").pos, centre(17, 4));
    }

    #[test]
    fn crowds_against_walls_stay_on_passable_ground() {
        // A pocket walled by mountains on three sides; twelve units squeeze into it.
        let mut map = Map::new(16, 12);
        for y in 0..12 {
            for x in 0..16 {
                let wall = (x == 8 && y != 6) || (y == 3 && x >= 8) || (y == 9 && x >= 8);
                if wall {
                    map.set_terrain(x, y, Terrain::Mountain);
                }
            }
        }
        let mut world = World::new(rules(), map, 1);
        let ids: Vec<_> = (0..12)
            .map(|i| world.spawn_with_speed(centre(1 + i % 4, 4 + i / 4), Fx::from_ratio(1, 3)))
            .collect();
        world.step(&[move_to(&ids, centre(10, 6))]);
        let settled = run(&mut world, 600);
        assert!(settled.is_some(), "{:?}", world.units());
    }
}
