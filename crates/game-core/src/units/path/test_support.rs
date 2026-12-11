//! Maps and checks the pathfinding tests share.

use alloc::vec;
use alloc::vec::Vec;

use super::{NEIGHBOURS, path_cost};
use crate::map::{Map, Terrain};

/// Builds a map from rows of characters: `.` sand, `~` dunes, `r` rock, `#` mountain.
pub(super) fn parse(rows: &[&str]) -> Map {
    let height = i32::try_from(rows.len()).expect("small");
    let width = i32::try_from(rows[0].len()).expect("small");
    let mut map = Map::new(width, height);
    for (y, row) in (0..).zip(rows) {
        for (x, c) in (0..).zip(row.chars()) {
            let terrain = match c {
                '.' => Terrain::Sand,
                '~' => Terrain::Dunes,
                'r' => Terrain::Rock,
                '#' => Terrain::Mountain,
                _ => panic!("bad map char {c:?}"),
            };
            map.set_terrain(x, y, terrain);
        }
    }
    map
}

/// Every step is to a passable neighbour without cutting a corner.
pub(super) fn assert_valid(map: &Map, tiles: &[(i32, i32)]) {
    for &(x, y) in tiles {
        assert!(map.is_passable(x, y), "({x}, {y}) in {tiles:?}");
    }
    for pair in tiles.windows(2) {
        let ((ax, ay), (bx, by)) = (pair[0], pair[1]);
        let (dx, dy) = (bx - ax, by - ay);
        assert!(
            dx.abs() <= 1 && dy.abs() <= 1 && (dx, dy) != (0, 0),
            "{tiles:?}"
        );
        if dx != 0 && dy != 0 {
            assert!(map.is_passable(ax + dx, ay) && map.is_passable(ax, ay + dy));
        }
    }
}

/// Reference cheapest costs from `start` to every tile, by Bellman-Ford relaxation.
pub(super) fn reference_costs(map: &Map, start: (i32, i32)) -> Vec<Option<u32>> {
    let (w, h) = (map.width(), map.height());
    let idx = |x: i32, y: i32| usize::try_from(y * w + x).expect("in bounds");
    let mut cost: Vec<Option<u32>> = vec![None; idx(w - 1, h - 1) + 1];
    cost[idx(start.0, start.1)] = Some(0);
    let mut changed = true;
    while changed {
        changed = false;
        for y in 0..h {
            for x in 0..w {
                let Some(c) = cost[idx(x, y)] else { continue };
                for (dx, dy) in NEIGHBOURS {
                    let (nx, ny) = (x + dx, y + dy);
                    if !map.is_passable(nx, ny)
                        || (dx != 0
                            && dy != 0
                            && !(map.is_passable(nx, y) && map.is_passable(x, ny)))
                    {
                        continue;
                    }
                    let nc = c + path_cost(map, &[(x, y), (nx, ny)]).unwrap();
                    if cost[idx(nx, ny)].is_none_or(|old| nc < old) {
                        cost[idx(nx, ny)] = Some(nc);
                        changed = true;
                    }
                }
            }
        }
    }
    cost
}

/// A 12×7 map with a plateau (level 1) east of a cliff in column 5 and a ramp in rows
/// 2..=4 climbing it eastward over columns 2..=5 (the world tests use the same map).
pub(super) fn plateau_with_ramp() -> Map {
    let mut map = Map::new(12, 7);
    let top = Map::STEPS_PER_LEVEL;
    for cy in 0..=7 {
        for cx in 6..=12 {
            map.set_corner_height(cx, cy, top);
        }
    }
    for cy in 2..=5 {
        for (cx, height) in (2..=5).zip(0..) {
            map.set_corner_height(cx, cy, height);
        }
    }
    map
}
