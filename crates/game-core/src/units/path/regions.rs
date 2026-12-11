//! Connected regions of the tile grid, labelled once per map so a search knows up front
//! whether its goal is reachable (see "Unreachable goals" in the module docs of
//! [`path`](super)).

use alloc::vec;
use alloc::vec::Vec;

/// Labels the 4-connected regions of tiles with non-zero weight, from 1 in row-major order of
/// their first tile; impassable tiles get 0.
pub(super) fn label_regions(width: i32, height: i32, weights: &[u8]) -> Vec<u32> {
    let mut regions = vec![0u32; weights.len()];
    let mut next = 0;
    let mut stack = Vec::new();
    let w = width.unsigned_abs() as usize;
    for start in 0..weights.len() {
        if weights[start] == 0 || regions[start] != 0 {
            continue;
        }
        next += 1;
        regions[start] = next;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            let mut visit = |n: usize| {
                if weights[n] != 0 && regions[n] == 0 {
                    regions[n] = next;
                    stack.push(n);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < w {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - w);
            }
            if y + 1 < height.unsigned_abs() as usize {
                visit(i + w);
            }
        }
    }
    regions
}

#[cfg(test)]
mod tests {
    use crate::units::path::Pathfinder;
    use crate::units::path::test_support::parse;

    #[test]
    fn regions_split_at_cliffs_and_mountains() {
        let map = parse(&["..#..", "..#..", "....."]);
        let finder = Pathfinder::new(&map);
        assert_eq!(finder.region(0, 0), finder.region(4, 0));
        let map = parse(&["..#..", "..#..", "..#.."]);
        let finder = Pathfinder::new(&map);
        assert_ne!(finder.region(0, 0), finder.region(4, 0));
        assert_eq!(finder.region(2, 0), None);
    }
}
