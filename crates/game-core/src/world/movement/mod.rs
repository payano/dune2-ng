//! Movement: units walking along their waypoints, never into a blocked tile.

mod blocked;

pub(crate) use blocked::blocked_stop;

use alloc::vec::Vec;

use super::{Unit, World};
use crate::fx::{Fx, FxVec};
use crate::map::Map;
use crate::units::crowd;

impl World {
    /// Steps 7 to 9 of [`World::step`]: every unit walks, crowds settle, and units whose move
    /// was blocked ask for a new path.
    pub(super) fn move_units(&mut self) {
        let before: Vec<_> = self.units.iter().map(crowd::remaining).collect();
        self.crowd_grid.build(&self.map, &self.units);
        let side_steps = crowd::avoidance(&self.units, &self.crowd_grid);
        let mut blocked = Vec::new();
        for (unit, side_step) in self.units.iter_mut().zip(side_steps) {
            if advance(&self.map, unit, side_step) {
                blocked.push(unit.id);
            }
        }

        self.crowd_grid.build(&self.map, &self.units);
        crowd::arrive_on_contact(&mut self.units, &self.crowd_grid);
        crowd::separate(&self.map, &mut self.units, &self.crowd_grid);
        crowd::stop_stalled(&mut self.units, &before);

        for id in blocked {
            self.request_path(id);
        }
    }
}

/// Moves `unit` one tick along its waypoints, if it has any (see [`World::step`]), or one
/// side step in direction `side_step` if that is given and clear. Returns `true` if the move
/// was blocked; the unit then stands at the stop point with its waypoints dropped.
fn advance(map: &Map, unit: &mut Unit, side_step: Option<FxVec>) -> bool {
    crowd::skip_passed_waypoint(map, unit);
    let Some(&next) = unit.path.first() else {
        return false;
    };
    if let Some(direction) = side_step
        && (next - unit.pos).length() > unit.speed
    {
        let to = unit
            .pos
            .step_towards(unit.pos + direction * unit.speed, unit.speed);
        if blocked_stop(map, unit.pos, to).is_none() && blocked_stop(map, to, next).is_none() {
            unit.pos = to;
            return false;
        }
    }
    let mut budget = unit.speed;
    while let Some(&next) = unit.path.first() {
        let to = unit.pos.step_towards(next, budget);
        if let Some(stop) = blocked_stop(map, unit.pos, to) {
            unit.pos = stop;
            unit.path.clear();
            return true;
        }
        let travelled = length_ceil(to - unit.pos);
        unit.pos = to;
        if to != next {
            break;
        }
        unit.path.remove(0);
        budget -= travelled;
        if budget <= Fx::ZERO {
            break;
        }
    }
    if unit.path.is_empty() {
        unit.target = None;
        unit.stall = 0;
    }
    false
}

/// The length of `v`, rounded up to the next raw unit.
fn length_ceil(v: FxVec) -> Fx {
    let floor = v.length();
    let (x, y) = (i64::from(v.x.raw()), i64::from(v.y.raw()));
    let f = i64::from(floor.raw());
    if f * f < x * x + y * y {
        floor + Fx::EPSILON
    } else {
        floor
    }
}

#[cfg(test)]
mod tests;
