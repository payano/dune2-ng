//! Blocking: where a straight move must stop before it enters an impassable or off-map tile.

use core::cmp::Ordering;

use crate::fx::{Fx, FxVec};
use crate::map::Map;

/// Where a straight move from `from` to `to` must stop because it would enter an impassable or
/// off-map tile, or `None` if every tile the segment touches is passable.
///
/// `from` must be on a passable tile, and both points within a few tiles of the map, so every
/// coordinate and product below fits its type with room to spare.
///
/// # Geometry
/// The segment is traced tile by tile in exact integer arithmetic (a grid traversal), so a move
/// of any length is checked against every tile it crosses. It crosses a tile boundary where the
/// line meets it, and enters the tile beyond once it reaches a position that floors to that
/// tile ([`FxVec::tile`]): at the boundary itself when moving in the positive direction, one
/// raw unit past it when moving in the negative direction. If the line meets a column boundary
/// and a row boundary at the same point, it passes through their corner, which counts as
/// touching both tiles beside the diagonal step: the step is open only if those two and the
/// diagonal tile are all passable. This holds for all four diagonal directions alike.
///
/// # Stop point
/// When blocked, the result is the point where the line meets the blocked tile's boundary,
/// rounded toward `from` on each axis and then clamped into the last passable tile. It is on
/// that tile, within one raw unit of the obstacle and of the segment, and never behind `from`
/// on either axis.
pub(crate) fn blocked_stop(map: &Map, from: FxVec, to: FxVec) -> Option<FxVec> {
    let (ax, ay) = (Axis::of(from.x, to.x), Axis::of(from.y, to.y));
    let (x0, y0) = (ax.raw(from.x), ay.raw(from.y));
    let (x1, y1) = (ax.raw(to.x), ay.raw(to.y));
    let (dx, dy) = (x1 - x0, y1 - y0);
    let passable = |tx: i32, ty: i32| map.is_passable(ax.tile(tx), ay.tile(ty));

    let start = from.tile();
    let (mut tx, mut ty) = (ax.tile(start.0), ay.tile(start.1));
    loop {
        // The boundaries ahead: the far edges of the current column and row.
        let bx = (tx + 1) << Fx::FRAC_BITS;
        let by = (ty + 1) << Fx::FRAC_BITS;
        let order = match (x1 >= ax.first(tx + 1), y1 >= ay.first(ty + 1)) {
            (false, false) => return None,
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            // Compares the line parameters `(bx - x0) / dx` and `(by - y0) / dy`.
            (true, true) => {
                (i64::from(bx - x0) * i64::from(dy)).cmp(&(i64::from(by - y0) * i64::from(dx)))
            }
        };
        let (ahead, open) = match order {
            Ordering::Less => ((tx + 1, ty), passable(tx + 1, ty)),
            Ordering::Greater => ((tx, ty + 1), passable(tx, ty + 1)),
            Ordering::Equal => (
                (tx + 1, ty + 1),
                passable(tx + 1, ty) && passable(tx, ty + 1) && passable(tx + 1, ty + 1),
            ),
        };
        if !open {
            let (num, den) = if order == Ordering::Greater {
                (by - y0, dy)
            } else {
                (bx - x0, dx)
            };
            let x = lerp_floor(x0, dx, num, den).clamp(ax.first(tx), ax.first(tx + 1) - 1);
            let y = lerp_floor(y0, dy, num, den).clamp(ay.first(ty), ay.first(ty + 1) - 1);
            return Some(FxVec::new(ax.pos(x), ay.pos(y)));
        }
        (tx, ty) = ahead;
    }
}

/// `start + delta * num / den`, rounded toward `start`, for `0 <= num <= den` and `delta >= 0`.
fn lerp_floor(start: i32, delta: i32, num: i32, den: i32) -> i32 {
    let offset = i64::from(delta) * i64::from(num) / i64::from(den);
    // `num <= den` keeps the offset within `0..=delta`, so it always fits.
    start + i32::try_from(offset).unwrap_or(delta)
}

/// One axis of a move, seen in a frame where the move runs in the non-negative direction, so
/// [`blocked_stop`] only has to trace that direction.
///
/// A negative axis is negated: an exact reflection of the line, which maps tile boundaries and
/// corners onto boundaries and corners. Negation turns the raw points `[t·2¹⁶, (t+1)·2¹⁶)` of
/// tile `t` into `(t'·2¹⁶, (t'+1)·2¹⁶]` with `t' = !t`, so in such a frame every tile owns the
/// raw points one higher; [`Axis::first`] accounts for that.
#[derive(Clone, Copy)]
struct Axis {
    negated: bool,
}

impl Axis {
    /// The frame for a move from `from` to `to`.
    fn of(from: Fx, to: Fx) -> Axis {
        Axis { negated: to < from }
    }

    /// A position's raw value in this frame.
    fn raw(self, v: Fx) -> i32 {
        if self.negated { -v.raw() } else { v.raw() }
    }

    /// The position with raw value `raw` in this frame.
    fn pos(self, raw: i32) -> Fx {
        Fx::from_raw(if self.negated { -raw } else { raw })
    }

    /// Maps a tile index to this frame and back.
    fn tile(self, t: i32) -> i32 {
        if self.negated { !t } else { t }
    }

    /// The smallest raw value in this frame that lies in tile `t` of this frame.
    fn first(self, t: i32) -> i32 {
        (t << Fx::FRAC_BITS) + i32::from(self.negated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Terrain;
    use crate::rng::Rng;
    use crate::rules::tests::rules;
    use crate::world::World;
    use crate::world::movement::tests::travel;
    use crate::world::tests::{TILE, centre, map_with_mountains, move_to, raw_vec, unit};
    use alloc::format;

    const DIRECTIONS: [(i32, i32); 8] = [
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
        (-1, 0),
        (-1, -1),
        (0, -1),
        (1, -1),
    ];

    #[test]
    fn blocked_moves_stop_on_the_last_passable_tile_in_every_direction() {
        // From the centre of tile 3, a mountain on tile 3 + 2d stops the unit at the far edge
        // of tile 3 + d: the edge's last raw point moving up, the tile's first one moving down.
        let stop = |d: i32| match d {
            1 => 5 * TILE - 1,
            0 => 3 * TILE + TILE / 2,
            _ => 2 * TILE,
        };
        for (dx, dy) in DIRECTIONS {
            for speed in [Fx::from_ratio(1, 8), Fx::ONE, Fx::from_int(10)] {
                let map = map_with_mountains(7, 7, &[(3 + 2 * dx, 3 + 2 * dy)]);
                let u = travel(map, centre(3, 3), centre(3 + 3 * dx, 3 + 3 * dy), speed);
                let ctx = format!("direction ({dx}, {dy}), speed {speed}");
                assert_eq!(u.pos, raw_vec(stop(dx), stop(dy)), "{ctx}");
                assert_eq!(u.pos.tile(), (3 + dx, 3 + dy), "{ctx}");
            }
        }
    }

    #[test]
    fn fast_units_cannot_tunnel_through_a_thin_wall() {
        let wall = [(4, 0), (4, 1), (4, 2)];
        for speed in [
            Fx::ONE,
            Fx::from_int(3),
            Fx::from_int(10),
            Fx::from_int(1000),
        ] {
            let east = travel(
                map_with_mountains(9, 3, &wall),
                centre(1, 1),
                centre(7, 1),
                speed,
            );
            assert_eq!(east.pos, raw_vec(4 * TILE - 1, centre(1, 1).y.raw()));

            let west = travel(
                map_with_mountains(9, 3, &wall),
                centre(7, 1),
                centre(1, 1),
                speed,
            );
            assert_eq!(west.pos, raw_vec(5 * TILE, centre(7, 1).y.raw()));

            let slanted = travel(
                map_with_mountains(9, 3, &wall),
                centre(1, 0),
                centre(7, 2),
                speed,
            );
            assert_eq!(slanted.pos.x.raw(), 4 * TILE - 1, "speed {speed}");
            assert_eq!(slanted.pos.tile(), (3, 1), "speed {speed}");
        }
    }

    #[test]
    fn diagonally_touching_mountains_block_the_gap_between_them() {
        let falling = [(2, 1), (1, 2)];
        let rising = [(1, 1), (2, 2)];
        let cases = [
            (falling, (1, 1), (2, 2), raw_vec(2 * TILE - 1, 2 * TILE - 1)),
            (falling, (2, 2), (1, 1), raw_vec(2 * TILE, 2 * TILE)),
            (rising, (2, 1), (1, 2), raw_vec(2 * TILE, 2 * TILE - 1)),
            (rising, (1, 2), (2, 1), raw_vec(2 * TILE - 1, 2 * TILE)),
        ];
        for (mountains, (fx, fy), (tx, ty), stop) in cases {
            for speed in [Fx::from_ratio(1, 8), Fx::from_int(10)] {
                let map = map_with_mountains(4, 4, &mountains);
                let u = travel(map, centre(fx, fy), centre(tx, ty), speed);
                let ctx = format!("({fx}, {fy}) -> ({tx}, {ty}), speed {speed}");
                assert_eq!(u.pos, stop, "{ctx}");
                assert_eq!(u.pos.tile(), (fx, fy), "{ctx}");
            }
        }
    }

    #[test]
    fn a_single_mountain_beside_a_diagonal_step_blocks_it() {
        // From the centre of (2, 2) diagonally into each neighbouring corner tile, with a
        // mountain on either tile beside the step: the unit stops at the shared corner.
        let corner = |d: i32| if d > 0 { 3 * TILE - 1 } else { 2 * TILE };
        for (dx, dy) in DIRECTIONS
            .into_iter()
            .filter(|&(dx, dy)| dx != 0 && dy != 0)
        {
            for mountain in [(2 + dx, 2), (2, 2 + dy)] {
                for speed in [Fx::from_ratio(1, 8), Fx::from_int(10)] {
                    let map = map_with_mountains(5, 5, &[mountain]);
                    let u = travel(map, centre(2, 2), centre(2 + dx, 2 + dy), speed);
                    let ctx = format!("direction ({dx}, {dy}), mountain {mountain:?}");
                    assert_eq!(u.pos, raw_vec(corner(dx), corner(dy)), "{ctx}");
                }
            }
        }
    }

    #[test]
    fn a_mountain_corner_blocks_moves_through_it_but_not_past_it() {
        let map = || map_with_mountains(4, 4, &[(2, 1)]);
        let fast = Fx::from_int(10);
        let corner = raw_vec(2 * TILE - 1, 2 * TILE - 1);

        // Exactly through the corner of (2, 1), from (1, 1) into (2, 2).
        let through = travel(map(), centre(1, 1), centre(2, 2), fast);
        assert_eq!(through.pos, corner);

        // One raw unit lower, the line crosses the open tile (1, 2) instead.
        let below = raw_vec(TILE + TILE / 2, TILE + TILE / 2 + 1);
        let below_target = raw_vec(2 * TILE + TILE / 2, 2 * TILE + TILE / 2 + 1);
        assert_eq!(travel(map(), below, below_target, fast).pos, below_target);

        // One raw unit higher, it clips the mountain itself.
        let above = raw_vec(TILE + TILE / 2, TILE + TILE / 2 - 1);
        let above_target = raw_vec(2 * TILE + TILE / 2, 2 * TILE + TILE / 2 - 1);
        assert_eq!(travel(map(), above, above_target, fast).pos, corner);
    }

    #[test]
    fn blocked_stop_follows_floor_semantics_at_tile_boundaries() {
        // Tile 1 is the only passable one; its raw x range is TILE..=2 * TILE - 1.
        let map = map_with_mountains(3, 1, &[(0, 0), (2, 0)]);
        let y = TILE / 2;
        let at = |x: i32| raw_vec(x, y);
        let cases = [
            // Eastward: reaching 2 * TILE enters tile 2.
            (at(TILE + 100), at(2 * TILE - 1), None),
            (at(TILE + 100), at(2 * TILE), Some(at(2 * TILE - 1))),
            (at(2 * TILE - 1), at(2 * TILE), Some(at(2 * TILE - 1))),
            // Westward: TILE still floors to tile 1; one raw unit less is tile 0.
            (at(TILE + 100), at(TILE), None),
            (at(TILE + 100), at(TILE - 1), Some(at(TILE))),
            (at(TILE), at(TILE - 1), Some(at(TILE))),
            // Standing still.
            (at(TILE), at(TILE), None),
        ];
        for (from, to, expected) in cases {
            assert_eq!(blocked_stop(&map, from, to), expected, "{from:?} -> {to:?}");
        }
    }

    #[test]
    fn moves_off_the_map_are_blocked_at_its_edge() {
        // Orders cannot target off-map positions, so this checks the traversal directly.
        let map = Map::new(3, 3);
        let (half, end) = (TILE / 2, 3 * TILE);
        let mid = TILE + half;
        let cases = [
            (centre(0, 1), raw_vec(-half, mid), raw_vec(0, mid)),
            (
                centre(2, 1),
                raw_vec(end + half, mid),
                raw_vec(end - 1, mid),
            ),
            (centre(1, 0), raw_vec(mid, -half), raw_vec(mid, 0)),
            (
                centre(1, 2),
                raw_vec(mid, end + half),
                raw_vec(mid, end - 1),
            ),
            (centre(0, 0), raw_vec(-half, -half), raw_vec(0, 0)),
            (
                centre(2, 2),
                raw_vec(end + half, end + half),
                raw_vec(end - 1, end - 1),
            ),
            (
                centre(0, 2),
                raw_vec(-half, end + half),
                raw_vec(0, end - 1),
            ),
        ];
        for (from, to, stop) in cases {
            assert_eq!(
                blocked_stop(&map, from, to),
                Some(stop),
                "{from:?} -> {to:?}"
            );
        }
    }

    #[test]
    fn units_reach_the_outermost_positions_of_the_map() {
        let mut world = World::new(rules(), Map::new(3, 3), 1);
        let id = world.spawn_with_speed(centre(1, 1), Fx::from_int(10));
        for target in [raw_vec(0, 0), raw_vec(3 * TILE - 1, 3 * TILE - 1)] {
            world.step(&[move_to(&[id], target)]);
            assert_eq!(unit(&world, id).pos, target);
            assert_eq!(unit(&world, id).target, None);
        }
    }

    const SIDE: i32 = 12;

    /// A symmetry of a `SIDE`×`SIDE` map, applied alike to tiles and positions.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Symmetry {
        MirrorX,
        MirrorY,
        Transpose,
    }

    impl Symmetry {
        fn tile(self, (x, y): (i32, i32)) -> (i32, i32) {
            match self {
                Symmetry::MirrorX => (SIDE - 1 - x, y),
                Symmetry::MirrorY => (x, SIDE - 1 - y),
                Symmetry::Transpose => (y, x),
            }
        }

        /// The exact image of a point. A mirror maps tile `t` to `SIDE - 1 - t` for every
        /// point that is not on a tile boundary; points on one change sides, because a
        /// boundary belongs to the tile on its positive side.
        fn pos(self, p: FxVec) -> FxVec {
            let (x, y) = (p.x.raw(), p.y.raw());
            match self {
                Symmetry::MirrorX => raw_vec(SIDE * TILE - x, y),
                Symmetry::MirrorY => raw_vec(x, SIDE * TILE - y),
                Symmetry::Transpose => raw_vec(y, x),
            }
        }

        fn map(self, map: &Map) -> Map {
            let mut image = Map::new(SIDE, SIDE);
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let terrain = map.get(x, y).expect("in bounds").terrain;
                    let (ix, iy) = self.tile((x, y));
                    image.set_terrain(ix, iy, terrain);
                }
            }
            image
        }
    }

    /// A raw coordinate in `lo..hi` that is a multiple of `grain` but not on a tile boundary.
    fn interior_coord(rng: &mut Rng, lo: i32, hi: i32, grain: i32) -> i32 {
        loop {
            let v = rng.range(lo / grain, hi / grain) * grain;
            if v % TILE != 0 {
                return v;
            }
        }
    }

    #[test]
    fn blocked_stop_is_symmetric_and_self_consistent_on_random_maps() {
        let mut rng = Rng::new(0x5eed);
        let mut blocked = 0;
        for _ in 0..200 {
            let mut map = Map::new(SIDE, SIDE);
            for y in 0..SIDE {
                for x in 0..SIDE {
                    if rng.range(0, 10) < 3 {
                        map.set_terrain(x, y, Terrain::Mountain);
                    }
                }
            }
            let images = [Symmetry::MirrorX, Symmetry::MirrorY, Symmetry::Transpose]
                .map(|symmetry| (symmetry, symmetry.map(&map)));

            for case in 0..50 {
                // Every other case uses quarter tiles, so lines through exact corners are
                // common rather than vanishingly rare.
                let grain = if case % 2 == 0 { 1 } else { TILE / 4 };
                let from = loop {
                    let p = raw_vec(
                        interior_coord(&mut rng, 0, SIDE * TILE, grain),
                        interior_coord(&mut rng, 0, SIDE * TILE, grain),
                    );
                    let (tx, ty) = p.tile();
                    if map.is_passable(tx, ty) {
                        break p;
                    }
                };
                let near = |rng: &mut Rng, v: Fx| {
                    interior_coord(rng, v.raw() - 3 * TILE, v.raw() + 3 * TILE, grain)
                };
                let to = raw_vec(near(&mut rng, from.x), near(&mut rng, from.y));
                let ctx = format!("{from:?} -> {to:?}");
                let result = blocked_stop(&map, from, to);

                // Symmetric outcomes; mirrored stops may differ by the one raw unit that
                // decides which side of a boundary they are on.
                for (symmetry, image) in &images {
                    let actual = blocked_stop(image, symmetry.pos(from), symmetry.pos(to));
                    let expected = result.map(|stop| symmetry.pos(stop));
                    let ctx = format!("{symmetry:?}: {actual:?} vs {expected:?}: {ctx}");
                    match (actual, expected) {
                        (None, None) => {}
                        (Some(a), Some(b)) if *symmetry == Symmetry::Transpose => {
                            assert_eq!(a, b, "{ctx}");
                        }
                        (Some(a), Some(b)) => {
                            let gap = a - b;
                            assert!(gap.x.abs() <= Fx::EPSILON, "{ctx}");
                            assert!(gap.y.abs() <= Fx::EPSILON, "{ctx}");
                        }
                        _ => panic!("{ctx}"),
                    }
                }

                let Some(stop) = result else {
                    let (tx, ty) = to.tile();
                    assert!(
                        map.is_passable(tx, ty),
                        "clear path to a blocked tile: {ctx}"
                    );
                    continue;
                };
                blocked += 1;
                let (sx, sy) = stop.tile();
                assert!(map.is_passable(sx, sy), "stopped on a blocked tile: {ctx}");
                assert_eq!(blocked_stop(&map, from, stop), None, "path to stop: {ctx}");
                for (s, a, b) in [(stop.x, from.x, to.x), (stop.y, from.y, to.y)] {
                    assert!(
                        a.min(b) <= s && s <= a.max(b),
                        "stop off the segment box: {ctx}"
                    );
                }
                // Distance from the line = |d × (stop - from)| / |d| <= 2 raw units.
                let (d, s) = (to - from, stop - from);
                let cross = i128::from(d.x.raw()) * i128::from(s.y.raw())
                    - i128::from(d.y.raw()) * i128::from(s.x.raw());
                let len_sq = i128::from(d.x.raw()).pow(2) + i128::from(d.y.raw()).pow(2);
                assert!(cross * cross <= 4 * len_sq, "stop off the line: {ctx}");
            }
        }
        // Both outcomes must be well represented for the checks above to mean anything.
        assert!(
            (3_000..7_000).contains(&blocked),
            "{blocked} of 10 000 blocked"
        );
    }
}
