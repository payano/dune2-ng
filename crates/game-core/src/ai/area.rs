//! The ground around a base, for checking that a new building walls none of it off
//! ([`Ai::find_site`](super::Ai::find_site)).

use alloc::vec;
use alloc::vec::Vec;

use super::tiles::is_open;
use crate::base::building::Footprint;
use crate::map::grid;
use crate::world::World;

/// A square of the map around a base, for checking that a building does not wall off part
/// of it.
pub(super) struct Area {
    x0: i32,
    y0: i32,
    side: i32,
    /// Row-major over the square: passable and free of buildings.
    pub(super) open: Vec<bool>,
}

impl Area {
    pub(super) fn around(world: &World, centre: (i32, i32), radius: i32) -> Area {
        let (x0, y0, side) = (centre.0 - radius, centre.1 - radius, 2 * radius + 1);
        let open = (y0..y0 + side)
            .flat_map(|y| (x0..x0 + side).map(move |x| (x, y)))
            .map(|(x, y)| is_open(world, x, y))
            .collect();
        Area { x0, y0, side, open }
    }

    /// The index in `open` of map tile `(x, y)`, or `None` outside the square.
    fn cell(&self, x: i32, y: i32) -> Option<usize> {
        grid::index(self.side, self.side, x - self.x0, y - self.y0)
    }

    /// `open` with the tiles of the footprint `(origin, size)` inside the square closed.
    fn closing(&self, origin: (i32, i32), size: (i32, i32)) -> Vec<bool> {
        let mut open = self.open.clone();
        for (x, y) in Footprint::new(origin, size).tiles() {
            if let Some(n) = self.cell(x, y) {
                open[n] = false;
            }
        }
        open
    }

    /// Floods from the tiles on `stack` (already closed in `open`) through open tiles joined
    /// by edges, closing each one reached. Returns how many tiles it took off the stack,
    /// counting a tile as often as it was put on.
    fn flood(&self, open: &mut [bool], mut stack: Vec<(i32, i32)>) -> u32 {
        let mut popped = 0;
        while let Some((x, y)) = stack.pop() {
            popped += 1;
            for next in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                if let Some(n) = self.cell(next.0, next.1).filter(|&n| open[n]) {
                    open[n] = false;
                    stack.push(next);
                }
            }
        }
        popped
    }

    /// How many open tiles connect to the square's edge (joined by edges, since units do not
    /// squeeze diagonally between obstacles), with the footprint `(origin, size)` closed if
    /// given: the ground in the square from which units can drive out of it.
    pub(super) fn outside(&self, closed: Option<((i32, i32), (i32, i32))>) -> u32 {
        let mut open = match closed {
            Some((origin, size)) => self.closing(origin, size),
            None => self.open.clone(),
        };
        let (west, north) = (self.x0, self.y0);
        let (east, south) = (west + self.side - 1, north + self.side - 1);
        // Corner tiles are listed twice, so an open one is counted twice (#50).
        let edge: Vec<(i32, i32)> = (0..self.side)
            .flat_map(|k| {
                let (x, y) = (west + k, north + k);
                [(x, north), (x, south), (west, y), (east, y)]
            })
            .filter(|&(x, y)| self.cell(x, y).is_some_and(|n| open[n]))
            .collect();
        for &(x, y) in &edge {
            if let Some(n) = self.cell(x, y) {
                open[n] = false;
            }
        }
        self.flood(&mut open, edge)
    }

    /// Into how many groups the open tiles around the footprint `(origin, size)` (touching it
    /// at an edge or corner, inside the square) fall, joined by edges through open tiles of
    /// the square, with the footprint itself closed if `closed`. More groups once closed than
    /// open means the building would split the ground around it, even where every part still
    /// reaches the square's edge (a one-tile neck between a base and its ore).
    pub(super) fn ring_groups(&self, origin: (i32, i32), size: (i32, i32), closed: bool) -> u32 {
        let mut open = if closed {
            self.closing(origin, size)
        } else {
            self.open.clone()
        };
        let footprint = Footprint::new(origin, size);
        let ring = Footprint::new((origin.0 - 1, origin.1 - 1), (size.0 + 2, size.1 + 2))
            .tiles()
            .filter(|&(x, y)| !footprint.contains(x, y));
        let mut groups = 0;
        for (x, y) in ring {
            let Some(n) = self.cell(x, y).filter(|&n| open[n]) else {
                continue;
            };
            groups += 1;
            open[n] = false;
            self.flood(&mut open, vec![(x, y)]);
        }
        groups
    }

    /// How many of the footprint's tiles are open.
    pub(super) fn covered(&self, origin: (i32, i32), size: (i32, i32)) -> u32 {
        Footprint::new(origin, size)
            .tiles()
            .filter(|&(x, y)| self.cell(x, y).is_some_and(|n| self.open[n]))
            .map(|_| 1)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::tests::{rock_map, rules};
    use crate::map::Terrain;

    /// A 9×9 rock world split by a mountain wall at x = 4 with one gap at (4, 4).
    fn walled() -> World {
        let mut map = rock_map(9, 9);
        for y in (0..9).filter(|&y| y != 4) {
            map.set_terrain(4, y, Terrain::Mountain);
        }
        World::new(rules(), map, 1)
    }

    #[test]
    fn closing_a_neck_splits_the_ground_around_it() {
        let world = walled();
        let area = Area::around(&world, (4, 4), 3);
        let gap = ((4, 4), (1, 1));
        assert_eq!(area.covered(gap.0, gap.1), 1);
        assert_eq!(area.ring_groups(gap.0, gap.1, false), 1);
        assert_eq!(area.ring_groups(gap.0, gap.1, true), 2);
    }

    #[test]
    fn outside_counts_the_ground_that_reaches_the_edge() {
        // A 7×7 square of open rock, then with its middle tile closed.
        let world = World::new(rules(), rock_map(20, 20), 1);
        let area = Area::around(&world, (10, 10), 3);
        // Corner tiles of the edge count twice (#50).
        assert_eq!(area.outside(None), 49 + 4);
        assert_eq!(area.outside(Some(((10, 10), (1, 1)))), 48 + 4);
    }
}
