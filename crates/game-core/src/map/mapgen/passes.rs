//! Mountain passes: no basin of open ground stays walled in by mountains.
//!
//! Mountains are the highland tiles that score best ([`mountain_score`](super::mountain_score)),
//! and their ridges can close into rings, alone or together with the map edge. Ground inside such
//! a ring is cut off for good: ramps climb cliffs, but nothing crosses a mountain.
//!
//! [`select_mountains`] therefore selects, looks for *basins* (4-connected areas of non-mountain
//! tiles other than the largest one that hold a 3×3 square, so a base could stand there), and
//! for each basin keeps a pass open: the shortest way through mountain tiles to other open
//! ground, widened to three tiles. Pass tiles may not be mountains, so it selects again: the
//! same number of mountains, the next-best tiles taking the places of the pass. That can close
//! a new ring elsewhere, so it repeats until no basin is left, for at most [`MAX_ROUNDS`] rounds.
//!
//! Pass tiles are highland like the mountains they replace, so they become rock on the plateau
//! the mountains stood on, level with the rock on both sides.

use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;

use super::{Grid, select_top};

/// The most times mountains are selected. Each round opens every basin the last one left, and
/// a new ring needs the displaced mountains to close one, so two or three rounds are usual.
const MAX_ROUNDS: usize = 8;

/// The `count` highland tiles with the best `scores` that leave no basin walled in by mountains
/// (see the module docs), as a mask. Falls back to fewer passes when keeping them open would
/// leave fewer than `count` eligible tiles, and after [`MAX_ROUNDS`] to the last selection, so it
/// always picks exactly `count` tiles.
pub(super) fn select_mountains(
    grid: Grid,
    scores: &[u32],
    highland: &[bool],
    count: usize,
    salt: u32,
) -> Vec<bool> {
    let mut kept_open = vec![false; grid.len()];
    let mut eligible = highland.iter().filter(|&&h| h).count();
    let mut round = 0;
    loop {
        let mountain = select_top(scores, |i| highland[i] && !kept_open[i], count, salt);
        round += 1;
        if round == MAX_ROUNDS {
            return mountain;
        }
        let new: Vec<usize> = passes(grid, &mountain)
            .into_iter()
            .filter(|&i| !kept_open[i])
            .collect();
        if new.is_empty() || eligible - new.len() < count {
            return mountain;
        }
        eligible -= new.len();
        for i in new {
            kept_open[i] = true;
        }
    }
}

/// The tiles of the passes that would open every basin of `mountain` (see the module docs),
/// row-major indices in ascending order. Empty if there is no basin.
fn passes(grid: Grid, mountain: &[bool]) -> Vec<usize> {
    let open = Areas::of(grid, mountain);
    let Some(main) = open.largest() else {
        return Vec::new();
    };
    let mut pass = vec![false; grid.len()];
    let squares = open.with_squares(grid);
    for area in (0..open.size.len()).filter(|&a| a != main && squares[a]) {
        // Widen to three tiles: each mountain tile on the way and its mountain neighbours
        // across the way, on both sides of every step (so turns stay wide).
        for step in open.way_out(grid, mountain, area).windows(2) {
            let along_x = step[0].abs_diff(step[1]) == 1;
            for &i in step.iter().filter(|&&i| mountain[i]) {
                for n in core::iter::once(i).chain(grid.across(i, along_x)) {
                    pass[n] |= mountain[n];
                }
            }
        }
    }
    (0..grid.len()).filter(|&i| pass[i]).collect()
}

/// The 4-connected areas of non-mountain tiles.
struct Areas {
    /// Area of each tile, row-major; `None` for mountains.
    of_tile: Vec<Option<usize>>,
    /// Tiles per area. Areas are numbered in row-major order of their first tile.
    size: Vec<usize>,
}

impl Areas {
    fn of(grid: Grid, mountain: &[bool]) -> Areas {
        let mut areas = Areas {
            of_tile: vec![None; grid.len()],
            size: Vec::new(),
        };
        let mut stack = Vec::new();
        for start in 0..grid.len() {
            if mountain[start] || areas.of_tile[start].is_some() {
                continue;
            }
            let area = areas.size.len();
            areas.size.push(0);
            areas.of_tile[start] = Some(area);
            stack.push(start);
            while let Some(i) = stack.pop() {
                areas.size[area] += 1;
                for n in grid.sides(i) {
                    if !mountain[n] && areas.of_tile[n].is_none() {
                        areas.of_tile[n] = Some(area);
                        stack.push(n);
                    }
                }
            }
        }
        areas
    }

    /// The area with the most tiles; the lowest-numbered one on a tie.
    fn largest(&self) -> Option<usize> {
        (0..self.size.len()).max_by_key(|&a| (self.size[a], core::cmp::Reverse(a)))
    }

    /// For every area, whether it holds a 3×3 square of its own tiles.
    fn with_squares(&self, grid: Grid) -> Vec<bool> {
        let mut squares = vec![false; self.size.len()];
        for i in 0..grid.len() {
            if let Some(area) = self.of_tile[i]
                && !squares[area]
                && grid
                    .full_block(i)
                    .is_some_and(|mut block| block.all(|n| self.of_tile[n] == Some(area)))
            {
                squares[area] = true;
            }
        }
        squares
    }

    /// The shortest way from `area` through mountain tiles to a tile of another area, from that
    /// tile back to a tile of `area`, each a side neighbour of the next. Breadth-first from all of
    /// `area`'s tiles in row-major order, neighbours in [`Grid::sides`] order, so ties go the same
    /// way on every machine. Empty if mountains and the map edge seal `area` off from every other
    /// area.
    #[expect(
        clippy::expect_used,
        reason = "a tile is queued only after its predecessor is recorded"
    )]
    fn way_out(&self, grid: Grid, mountain: &[bool], area: usize) -> Vec<usize> {
        let mut came_from: Vec<Option<usize>> = vec![None; grid.len()];
        let mut queue: VecDeque<usize> = (0..grid.len())
            .filter(|&i| self.of_tile[i] == Some(area))
            .collect();
        for &i in &queue {
            came_from[i] = Some(i);
        }
        while let Some(i) = queue.pop_front() {
            for n in grid.sides(i) {
                if came_from[n].is_some() {
                    continue;
                }
                if !mountain[n] {
                    // Another area: the sides of `area`'s own tiles are its own or mountains.
                    let mut way = vec![n, i];
                    let mut at = i;
                    while mountain[at] {
                        at = came_from[at].expect("every queued tile has a predecessor");
                        way.push(at);
                    }
                    return way;
                }
                came_from[n] = Some(i);
                queue.push_back(n);
            }
        }
        Vec::new()
    }
}

impl Grid {
    /// The on-map tiles sharing an edge with tile `i`, in the order east, south, west, north.
    fn sides(self, i: usize) -> impl Iterator<Item = usize> {
        let (width, height) = (self.width as usize, self.height as usize);
        let (x, y) = (i % width, i / width);
        [
            (x + 1 < width).then(|| i + 1),
            (y + 1 < height).then(|| i + width),
            (x > 0).then(|| i - 1),
            (y > 0).then(|| i - width),
        ]
        .into_iter()
        .flatten()
    }

    /// The on-map side neighbours of tile `i` across a way running along the x axis (north and
    /// south) if `along_x`, else along the y axis (west and east).
    fn across(self, i: usize, along_x: bool) -> impl Iterator<Item = usize> {
        let (width, height) = (self.width as usize, self.height as usize);
        let (x, y) = (i % width, i / width);
        let [before, after] = if along_x {
            [
                (y > 0).then(|| i - width),
                (y + 1 < height).then(|| i + width),
            ]
        } else {
            [(x > 0).then(|| i - 1), (x + 1 < width).then(|| i + 1)]
        };
        [before, after].into_iter().flatten()
    }

    /// The 3×3 block with tile `i` as its north-west corner, if it lies on the map.
    fn full_block(self, i: usize) -> Option<impl Iterator<Item = usize>> {
        let width = self.width as usize;
        let (x, y) = (i % width, i / width);
        (x + 3 <= width && y + 3 <= self.height as usize)
            .then(|| (0..3).flat_map(move |dy| (0..3).map(move |dx| i + dy * width + dx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::String;

    fn grid_of(rows: &[&str]) -> (Grid, Vec<bool>) {
        let grid = Grid {
            width: u32::try_from(rows[0].len()).unwrap(),
            height: u32::try_from(rows.len()).unwrap(),
        };
        let mask = rows
            .iter()
            .flat_map(|row| row.bytes().map(|b| b == b'^'))
            .collect();
        (grid, mask)
    }

    fn draw(grid: Grid, mountain: &[bool], pass: &[usize]) -> Vec<String> {
        let width = grid.width as usize;
        (0..grid.height as usize)
            .map(|y| {
                (0..width)
                    .map(|x| {
                        let i = y * width + x;
                        if pass.contains(&i) {
                            'p'
                        } else if mountain[i] {
                            '^'
                        } else {
                            '.'
                        }
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_ring_gets_a_three_wide_pass() {
        let (grid, mountain) = grid_of(&[
            "..........",
            ".^^^^^^^..",
            ".^.....^..",
            ".^.....^..",
            ".^.....^..",
            ".^^^^^^^..",
            "..........",
        ]);
        let pass = passes(grid, &mountain);
        assert_eq!(
            draw(grid, &mountain, &pass),
            [
                "..........",
                ".p^^^^^^..",
                ".p.....^..",
                ".p.....^..",
                ".^.....^..",
                ".^^^^^^^..",
                "..........",
            ]
        );
    }

    #[test]
    fn small_pockets_and_open_ground_need_no_pass() {
        // The pocket is 2×3: no base fits, so it stays closed.
        let (grid, mountain) = grid_of(&[
            "........", ".^^^^...", ".^..^...", ".^..^...", ".^..^...", ".^^^^...",
        ]);
        assert!(passes(grid, &mountain).is_empty());
        let (grid, mountain) = grid_of(&["....", ".^^.", "...."]);
        assert!(passes(grid, &mountain).is_empty());
        let (grid, mountain) = grid_of(&["^^", "^^"]);
        assert!(passes(grid, &mountain).is_empty());
    }

    #[test]
    fn a_corner_walled_by_the_map_edge_is_opened() {
        let (grid, mountain) = grid_of(&[
            "....^.....",
            "....^.....",
            "....^.....",
            "....^.....",
            "^^^^^.....",
            "..........",
        ]);
        let pass = passes(grid, &mountain);
        assert!(!pass.is_empty());
        let opened: Vec<bool> = (0..grid.len())
            .map(|i| mountain[i] && !pass.contains(&i))
            .collect();
        let areas = Areas::of(grid, &opened);
        assert_eq!(areas.size.len(), 1, "{:?}", draw(grid, &mountain, &pass));
    }

    #[test]
    fn selection_keeps_the_count_and_opens_rings() {
        // Scores that make the best tiles a ring around a 3×3 basin, then a second ring.
        let (grid, ring) = grid_of(&[
            "...........",
            ".^^^^^.....",
            ".^...^.....",
            ".^...^.....",
            ".^...^.....",
            ".^^^^^.....",
            "...........",
        ]);
        let scores: Vec<u32> = (0..grid.len())
            .map(|i| {
                if ring[i] {
                    100
                } else {
                    u32::try_from(i).unwrap() % 7
                }
            })
            .collect();
        let highland = vec![true; grid.len()];
        let count = ring.iter().filter(|&&m| m).count();
        let mountain = select_mountains(grid, &scores, &highland, count, 0);
        assert_eq!(mountain.iter().filter(|&&m| m).count(), count);
        assert!(
            passes(grid, &mountain).is_empty(),
            "{:?}",
            draw(grid, &mountain, &[])
        );
    }

    #[test]
    fn selection_falls_back_when_there_is_no_room() {
        // Every highland tile must be a mountain: no pass can be kept open.
        let (grid, ring) = grid_of(&[
            ".......", ".^^^^^.", ".^...^.", ".^...^.", ".^...^.", ".^^^^^.", ".......",
        ]);
        let scores = vec![1; grid.len()];
        let count = ring.iter().filter(|&&m| m).count();
        let mountain = select_mountains(grid, &scores, &ring, count, 0);
        assert_eq!(mountain, ring);
    }
}
