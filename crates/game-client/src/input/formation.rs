//! Formations (M1-13): where each unit of a group goes. A move (or attack-move) for a group
//! is one order per unit, each to its own slot of a compact grid around the target
//! ([`formation`]), so the units arrive side by side instead of crowding one point; the orders
//! themselves are built in [`orders`](super::orders).

use bevy::prelude::*;
use game_core::{UnitId, World};

use crate::sim;

/// Distance between formation slots, in tiles: a harvester's length and some room.
pub const SPACING: f32 = 1.25;

/// Slots for `units` (id and map position) ordered to `target` (map point, tile units): a
/// compact grid centred on the target, its rows across the direction of travel. Units keep
/// their places relative to each other: the front ones go to the front row, the left ones to
/// the left. Slots where `open` is false (impassable) move to the nearest open points of the
/// same grid; units without an open point within reach get no slot. One unit goes to the
/// target itself.
pub fn formation(
    units: &[(UnitId, Vec2)],
    target: Vec2,
    spacing: f32,
    open: impl Fn(Vec2) -> bool,
) -> Vec<(UnitId, Vec2)> {
    let n = units.len();
    if n == 0 {
        return Vec::new();
    }
    #[expect(clippy::cast_precision_loss, reason = "a handful of units")]
    let centroid = units.iter().map(|&(_, p)| p).sum::<Vec2>() / n as f32;
    // Forward and right in map coordinates (y south): north when there is no direction.
    let forward = (target - centroid).try_normalize().unwrap_or(Vec2::NEG_Y);
    let right = Vec2::new(-forward.y, forward.x);
    let at = |side: f32, ahead: f32| target + (right * side + forward * ahead) * spacing;

    // The grid: `cols` slots per row, the last row centred.
    let cols = n.isqrt() + usize::from(n.isqrt().pow(2) < n);
    let rows = n.div_ceil(cols);
    #[expect(clippy::cast_precision_loss, reason = "a handful of units")]
    let half = |count: usize| (count as f32 - 1.0) / 2.0;
    let mut slots: Vec<(f32, f32)> = Vec::with_capacity(n);
    for row in 0..rows {
        let count = if row + 1 == rows {
            n - cols * row
        } else {
            cols
        };
        for col in 0..count {
            #[expect(clippy::cast_precision_loss, reason = "a handful of units")]
            slots.push((col as f32 - half(count), half(rows) - row as f32));
        }
    }

    // Blocked slots: replaced by the nearest open points on the grid's lattice.
    let blocked = slots.iter().filter(|&&(s, a)| !open(at(s, a))).count();
    if blocked > 0 {
        slots.retain(|&(s, a)| open(at(s, a)));
        let (side_offset, ahead_offset) = (half(cols).fract(), half(rows).fract());
        #[expect(clippy::cast_possible_wrap, reason = "a handful of units")]
        let reach = cols as i32 + 3;
        let mut spare: Vec<(f32, f32)> = Vec::new();
        for j in -reach..=reach {
            for i in -reach..=reach {
                #[expect(clippy::cast_precision_loss, reason = "small grid")]
                let p = (i as f32 + side_offset, j as f32 + ahead_offset);
                if !slots.contains(&p) && open(at(p.0, p.1)) {
                    spare.push(p);
                }
            }
        }
        spare.sort_by(|a, b| {
            (a.0 * a.0 + a.1 * a.1)
                .total_cmp(&(b.0 * b.0 + b.1 * b.1))
                .then(b.1.total_cmp(&a.1))
                .then(a.0.total_cmp(&b.0))
        });
        slots.extend(spare.into_iter().take(blocked));
    }

    // Front to back in rows of `cols`, each row left to right; the units in the same order.
    let in_rows = |items: &mut Vec<(usize, f32, f32)>| {
        items.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.0.cmp(&b.0)));
        for row in items.chunks_mut(cols) {
            row.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        }
    };
    let mut slot_order: Vec<(usize, f32, f32)> = slots
        .iter()
        .enumerate()
        .map(|(i, &(s, a))| (i, s, a))
        .collect();
    in_rows(&mut slot_order);
    let mut unit_order: Vec<(usize, f32, f32)> = units
        .iter()
        .enumerate()
        .map(|(i, &(_, p))| (i, (p - centroid).dot(right), (p - centroid).dot(forward)))
        .collect();
    // Fewer slots than units: the units furthest back are left without one.
    in_rows(&mut unit_order);
    unit_order
        .iter()
        .zip(&slot_order)
        .map(|(&(unit, _, _), &(_, s, a))| (units[unit].0, at(s, a)))
        .collect()
}

/// Whether a map point is on a tile units can stand on, judged on the fixed-point position a
/// command would carry.
pub fn open_ground(world: &World) -> impl Fn(Vec2) -> bool + '_ {
    |p| {
        let (x, y) = sim::to_fx_vec(p).tile();
        world.map().is_passable(x, y)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn line(n: u32, from: Vec2) -> Vec<(UnitId, Vec2)> {
        (0..n)
            .map(|i| (UnitId(i), from + Vec2::new(i as f32, 0.0)))
            .collect()
    }

    #[test]
    fn one_unit_goes_to_the_target() {
        let units = line(1, Vec2::new(3.0, 3.0));
        let target = Vec2::new(10.3, 20.7);
        assert_eq!(
            formation(&units, target, 1.0, |_| true),
            [(UnitId(0), target)]
        );
    }

    #[test]
    fn a_compact_grid_of_distinct_slots_around_the_target() {
        for n in 1..=16 {
            let units = line(n, Vec2::new(0.0, 40.0));
            let target = Vec2::new(20.0, 10.0);
            let slots = formation(&units, target, 1.0, |_| true);
            assert_eq!(slots.len(), n as usize);
            let got: BTreeSet<UnitId> = slots.iter().map(|s| s.0).collect();
            assert_eq!(got.len(), n as usize, "every unit once");
            for (i, a) in slots.iter().enumerate() {
                for b in &slots[i + 1..] {
                    assert!(a.1.distance(b.1) > 0.99, "n {n}: {a:?} {b:?}");
                }
            }
            let centre = slots.iter().map(|s| s.1).sum::<Vec2>() / n as f32;
            assert!(centre.distance(target) < 0.5, "n {n}: centre {centre}");
            let side = (n as f32).sqrt().ceil();
            for s in &slots {
                assert!(s.1.distance(target) <= side * 0.75 + 0.01, "n {n}: {s:?}");
            }
        }
    }

    #[test]
    fn rows_face_the_direction_of_travel_and_keep_left_and_right() {
        // Four units in a row west to east, sent north: a 2×2 grid; the western two take
        // the western slots.
        let units = line(4, Vec2::new(10.0, 30.0));
        let target = Vec2::new(11.5, 10.0);
        let slots = formation(&units, target, 1.0, |_| true);
        let at = |id: u32| slots.iter().find(|s| s.0 == UnitId(id)).unwrap().1;
        assert!(at(0).x < at(1).x || at(0).x < at(3).x);
        assert!(at(0).x < target.x && at(3).x > target.x);
        // Rows across the direction of travel (north): two distinct y values.
        let mut ys: Vec<f32> = slots.iter().map(|s| s.1.y).collect();
        ys.sort_by(f32::total_cmp);
        ys.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        assert_eq!(ys.len(), 2, "{slots:?}");
    }

    #[test]
    fn blocked_slots_move_to_open_ground_nearby() {
        let units = line(9, Vec2::new(0.0, 0.0));
        let target = Vec2::new(20.5, 20.5);
        // A wall: everything east of x = 20.6 is blocked.
        let open = |p: Vec2| p.x < 20.6;
        let slots = formation(&units, target, 1.0, open);
        assert_eq!(slots.len(), 9);
        for (i, a) in slots.iter().enumerate() {
            assert!(open(a.1), "{a:?}");
            for b in &slots[i + 1..] {
                assert!(a.1.distance(b.1) > 0.99);
            }
            assert!(a.1.distance(target) < 4.0, "{a:?}");
        }
    }

    #[test]
    fn nowhere_to_go_means_no_orders() {
        let units = line(3, Vec2::ZERO);
        assert!(formation(&units, Vec2::new(9.0, 9.0), 1.0, |_| false).is_empty());
        assert!(formation(&[], Vec2::ZERO, 1.0, |_| true).is_empty());
    }
}
