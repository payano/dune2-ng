//! A spatial index of the units: which stand near a point, without looking at all of them.

use alloc::vec::Vec;

use crate::fx::{Fx, FxVec};
use crate::map::Map;
use crate::world::Unit;

/// Units bucketed by where they stand, in square buckets `SIDE` tiles wide, each bucket in id
/// order. Scratch space, rebuilt from the units whenever it is used, so it is not simulation
/// state. Small buckets suit short reaches; building costs time per bucket, so wide ones suit
/// long reaches.
#[derive(Clone, Default)]
pub(crate) struct UnitGrid<const SIDE: i32> {
    /// Buckets per row and per column.
    columns: i32,
    rows: i32,
    /// Bucket `c` is `items[start[c]..start[c + 1]]`.
    start: Vec<u32>,
    items: Vec<u32>,
    cursor: Vec<u32>,
}

impl<const SIDE: i32> core::fmt::Debug for UnitGrid<SIDE> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("UnitGrid").finish_non_exhaustive()
    }
}

impl<const SIDE: i32> UnitGrid<SIDE> {
    /// Fills the grid with `units`, which all stand on `map`, where they are now.
    pub(crate) fn build(&mut self, map: &Map, units: &[Unit]) {
        // Rounded up: the last bucket of a row or column may reach past the map.
        self.columns = (map.width() + SIDE - 1) / SIDE;
        self.rows = (map.height() + SIDE - 1) / SIDE;
        let buckets = (self.columns * self.rows).unsigned_abs() as usize;
        self.start.clear();
        self.start.resize(buckets + 1, 0);
        for unit in units {
            let bucket = self.bucket_at(unit.pos);
            self.start[bucket + 1] += 1;
        }
        for c in 0..buckets {
            self.start[c + 1] += self.start[c];
        }
        self.cursor.clear();
        self.cursor.extend_from_slice(&self.start[..buckets]);
        self.items.clear();
        self.items.resize(units.len(), 0);
        // Unit indices are kept as u32 (half the memory); a world never holds 2^32 units.
        for (i, unit) in (0_u32..).zip(units) {
            let bucket = self.bucket_at(unit.pos);
            self.items[self.cursor[bucket] as usize] = i;
            self.cursor[bucket] += 1;
        }
    }

    /// Indices of the units in every bucket within `reach` of `pos` along both axes: all the
    /// units within `reach` of it and some farther ones, bucket by bucket (row-major), so not
    /// in id order.
    pub(crate) fn near(&self, pos: FxVec, reach: Fx) -> impl Iterator<Item = usize> + '_ {
        let offset = FxVec::new(reach, reach);
        let (x0, y0) = Self::bucket_of(pos - offset);
        let (x1, y1) = Self::bucket_of(pos + offset);
        let columns = x0.max(0)..=x1.min(self.columns - 1);
        (y0.max(0)..=y1.min(self.rows - 1))
            .flat_map(move |y| columns.clone().map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let c = self.index(x, y);
                self.items[self.start[c] as usize..self.start[c + 1] as usize].iter()
            })
            .map(|&i| i as usize)
    }

    /// The column and row of the bucket `pos` falls in (off the grid if `pos` is).
    fn bucket_of(pos: FxVec) -> (i32, i32) {
        let (x, y) = pos.tile();
        (x.div_euclid(SIDE), y.div_euclid(SIDE))
    }

    fn bucket_at(&self, pos: FxVec) -> usize {
        let (x, y) = Self::bucket_of(pos);
        self.index(x, y)
    }

    fn index(&self, x: i32, y: i32) -> usize {
        debug_assert!(x >= 0 && y >= 0 && x < self.columns && y < self.rows);
        (y * self.columns + x).unsigned_abs() as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::tests::rules;
    use crate::rules::{PlayerId, UnitKind};
    use crate::world::World;

    /// A 21 × 10 world (no multiple of the bucket sides tested) with a unit on every tile
    /// whose coordinates add up to a multiple of 3.
    fn scattered() -> World {
        let mut world = World::new(rules(), Map::new(21, 10), 1);
        for (x, y) in (0..10).flat_map(|y| (0..21).map(move |x| (x, y))) {
            if (x + y) % 3 == 0 {
                world.spawn_unit(PlayerId(0), UnitKind(0), FxVec::tile_center(x, y));
            }
        }
        world
    }

    /// Whether a unit within `reach` of `pos` along both axes is always found, and none twice.
    fn finds_all<const SIDE: i32>(world: &World, pos: FxVec, reach: Fx) {
        let mut grid = UnitGrid::<SIDE>::default();
        grid.build(world.map(), world.units());
        let mut found: Vec<usize> = grid.near(pos, reach).collect();
        found.sort_unstable();
        let count = found.len();
        found.dedup();
        assert_eq!(found.len(), count, "a unit twice, side {SIDE}, {pos:?}");
        for (i, unit) in world.units().iter().enumerate() {
            let off = unit.pos - pos;
            if off.x.abs() <= reach && off.y.abs() <= reach {
                assert!(found.contains(&i), "side {SIDE}, {pos:?} misses {i}");
            }
        }
    }

    #[test]
    fn every_unit_in_reach_is_found_once_on_and_off_the_map() {
        let world = scattered();
        for (x, y) in (-9..19).flat_map(|y| (-9..30).map(move |x| (x, y))) {
            for reach in [Fx::ZERO, Fx::ONE, Fx::from_ratio(9, 2), Fx::from_int(40)] {
                let pos = FxVec::tile_center(x, y);
                finds_all::<1>(&world, pos, reach);
                finds_all::<8>(&world, pos, reach);
            }
        }
    }

    #[test]
    fn units_out_of_the_buckets_in_reach_are_left_out() {
        let world = scattered();
        let mut grid = UnitGrid::<1>::default();
        grid.build(world.map(), world.units());
        for i in grid.near(FxVec::tile_center(10, 5), Fx::ONE) {
            let (x, y) = world.units()[i].pos.tile();
            assert!((9..=11).contains(&x) && (4..=6).contains(&y), "({x}, {y})");
        }
    }

    #[test]
    fn a_bucket_keeps_its_units_in_id_order() {
        let world = scattered();
        let mut grid = UnitGrid::<32>::default();
        grid.build(world.map(), world.units());
        let found: Vec<usize> = grid.near(FxVec::ZERO, Fx::ZERO).collect();
        assert_eq!(found, (0..world.units().len()).collect::<Vec<_>>());
    }
}
