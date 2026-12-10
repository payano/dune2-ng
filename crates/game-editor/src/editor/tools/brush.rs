//! The brush (M4-07): the tiles it covers, the tiles a drag sweeps, and the edit painting
//! them makes. Plain data, tested without a window.

use std::collections::BTreeSet;

use game_core::Terrain;

use super::Tool;
use super::place::Piece;
use crate::editor::edit::Op;

/// The largest brush radius, in tiles.
pub const MAX_RADIUS: i32 = 12;

/// The ore amounts the Ore tool offers, per tile. The generator's fields hold 300 at the rim
/// to 900 in the middle; 300 ore shows as one crystal cluster, up to three.
pub const ORE_RANGE: std::ops::RangeInclusive<u16> = 50..=1500;

/// The tool in hand and how it paints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Brush {
    pub tool: Tool,
    /// 0 paints one tile; `r` a round patch `2r + 1` tiles across.
    pub radius: i32,
    /// What the Ore tool puts on each tile.
    pub ore: u16,
    /// What the Place tool places.
    pub piece: Piece,
    /// The player the Place tool places for.
    pub owner: u8,
}

impl Default for Brush {
    fn default() -> Brush {
        Brush {
            tool: Tool::Terrain(Terrain::Sand),
            radius: 2,
            ore: 600,
            piece: Piece::Unit(0),
            owner: 0,
        }
    }
}

impl Brush {
    /// The tiles the brush covers centred on `at`, row by row (some may lie off the map).
    pub fn tiles(&self, at: (i32, i32)) -> Vec<(i32, i32)> {
        let r = self.radius.clamp(0, MAX_RADIUS);
        // r² + r rather than r²: rounder patches, and radius 1 is the full 3×3.
        let reach = r * r + r;
        (-r..=r)
            .flat_map(|dy| (-r..=r).map(move |dx| (dx, dy)))
            .filter(|(dx, dy)| dx * dx + dy * dy <= reach)
            .map(|(dx, dy)| (at.0 + dx, at.1 + dy))
            .collect()
    }

    /// The tiles a drag from `from` to `to` paints: the brush at every tile of the line
    /// between them, so a fast drag leaves no gaps. Sorted, each once.
    pub fn swept(&self, from: (i32, i32), to: (i32, i32)) -> Vec<(i32, i32)> {
        let tiles: BTreeSet<(i32, i32)> = line(from, to)
            .into_iter()
            .flat_map(|at| self.tiles(at))
            .collect();
        tiles.into_iter().collect()
    }

    /// The edit painting `tiles` makes; `None` for the height and ramp tools, which work
    /// differently ([`stroke`](super::stroke)).
    pub fn op(&self, tiles: Vec<(i32, i32)>) -> Option<Op> {
        match self.tool {
            Tool::Terrain(terrain) => Some(Op::Terrain { tiles, terrain }),
            Tool::Ore => Some(Op::Ore {
                tiles,
                amount: self.ore,
            }),
            Tool::ClearOre => Some(Op::Ore { tiles, amount: 0 }),
            Tool::Height | Tool::Ramp | Tool::Start | Tool::Place => None,
        }
    }

    /// One size larger (`+1`) or smaller (`-1`), within 0 to [`MAX_RADIUS`].
    pub fn resize(&mut self, by: i32) {
        self.radius = (self.radius + by).clamp(0, MAX_RADIUS);
    }
}

/// The tiles on the straight line from `a` to `b`, both included (Bresenham).
pub fn line(a: (i32, i32), b: (i32, i32)) -> Vec<(i32, i32)> {
    let (dx, dy) = ((b.0 - a.0).abs(), -(b.1 - a.1).abs());
    let (sx, sy) = ((b.0 - a.0).signum(), (b.1 - a.1).signum());
    let mut err = dx + dy;
    let mut at = a;
    let mut out = vec![at];
    while at != b {
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            at.0 += sx;
        }
        if e2 <= dx {
            err += dx;
            at.1 += sy;
        }
        out.push(at);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::edit;
    use crate::editor::tests::editor;
    use crate::editor::tools::tests::held;
    use crate::editor::tools::{Press, stroke};

    fn brush(radius: i32) -> Brush {
        Brush {
            radius,
            ..Brush::default()
        }
    }

    #[test]
    fn brush_sizes_are_round_patches() {
        assert_eq!(brush(0).tiles((5, 5)), vec![(5, 5)]);
        assert_eq!(brush(1).tiles((0, 0)).len(), 9);
        assert_eq!(brush(2).tiles((0, 0)).len(), 21);
        let big = brush(MAX_RADIUS + 5).tiles((0, 0));
        assert_eq!(big, brush(MAX_RADIUS).tiles((0, 0)), "clamped");
        // Symmetric, and the corners of the square are cut off.
        for r in 0..=MAX_RADIUS {
            let tiles: BTreeSet<_> = brush(r).tiles((0, 0)).into_iter().collect();
            for &(x, y) in &tiles {
                assert!(tiles.contains(&(-x, y)) && tiles.contains(&(y, x)));
            }
            assert!(tiles.contains(&(r, 0)) && tiles.contains(&(0, -r)));
            assert_eq!(r > 1, !tiles.contains(&(r, r)), "radius {r}");
        }
    }

    #[test]
    fn resize_stays_in_range() {
        let mut b = brush(0);
        b.resize(-1);
        assert_eq!(b.radius, 0);
        b.resize(1);
        assert_eq!(b.radius, 1);
        b.radius = MAX_RADIUS;
        b.resize(1);
        assert_eq!(b.radius, MAX_RADIUS);
    }

    #[test]
    fn lines_join_both_ends_without_gaps() {
        assert_eq!(line((2, 3), (2, 3)), vec![(2, 3)]);
        assert_eq!(line((0, 0), (3, 0)), vec![(0, 0), (1, 0), (2, 0), (3, 0)]);
        for (a, b) in [((0, 0), (7, 3)), ((5, -2), (-4, 6)), ((1, 9), (1, -9))] {
            let l = line(a, b);
            assert_eq!((l[0], *l.last().unwrap()), (a, b));
            for pair in l.windows(2) {
                let step = ((pair[1].0 - pair[0].0).abs(), (pair[1].1 - pair[0].1).abs());
                assert!(step.0 <= 1 && step.1 <= 1 && step != (0, 0), "{a:?}→{b:?}");
            }
        }
    }

    #[test]
    fn a_drag_covers_the_brush_all_along() {
        let b = brush(1);
        let swept: BTreeSet<_> = b.swept((0, 0), (10, 4)).into_iter().collect();
        for at in line((0, 0), (10, 4)) {
            for tile in b.tiles(at) {
                assert!(swept.contains(&tile));
            }
        }
        assert_eq!(swept.len(), b.swept((0, 0), (10, 4)).len(), "each once");
    }

    #[test]
    fn each_tool_makes_its_edit() {
        let tiles = vec![(1, 1)];
        let mut b = Brush {
            tool: Tool::Terrain(Terrain::Mountain),
            ..Brush::default()
        };
        assert_eq!(
            b.op(tiles.clone()),
            Some(Op::Terrain {
                tiles: tiles.clone(),
                terrain: Terrain::Mountain
            })
        );
        b.tool = Tool::Ore;
        b.ore = 777;
        assert_eq!(
            b.op(tiles.clone()),
            Some(Op::Ore {
                tiles: tiles.clone(),
                amount: 777
            })
        );
        b.tool = Tool::ClearOre;
        assert_eq!(
            b.op(tiles.clone()),
            Some(Op::Ore {
                tiles: tiles.clone(),
                amount: 0
            })
        );
        b.tool = Tool::Height;
        assert_eq!(b.op(tiles), None);
    }

    #[test]
    fn ore_paints_only_on_sand_and_dunes() {
        let mut ed = editor();
        let rock = ed.data().starts[0];
        ed.brush = Brush {
            tool: Tool::Ore,
            radius: MAX_RADIUS,
            ore: 450,
            ..Brush::default()
        };
        stroke(
            &mut ed,
            Press {
                started: true,
                ..held(rock)
            },
        );
        stroke(&mut ed, Press::default());
        let map = &ed.data().map;
        let mut sand = 0;
        for (x, y) in ed.brush.tiles(rock) {
            let tile = map.get(x, y).unwrap();
            match tile.terrain {
                Terrain::Rock | Terrain::Mountain => assert_eq!(tile.ore, 0),
                _ => {
                    assert_eq!(tile.ore, 450);
                    sand += 1;
                }
            }
        }
        assert!(sand > 0, "the brush reached past the pad");
        edit::check(ed.data()).expect("saves");
        // Clear ore takes it away again.
        ed.brush.tool = Tool::ClearOre;
        stroke(
            &mut ed,
            Press {
                started: true,
                ..held(rock)
            },
        );
        stroke(&mut ed, Press::default());
        for (x, y) in ed.brush.tiles(rock) {
            assert_eq!(ed.data().map.get(x, y).unwrap().ore, 0);
        }
    }
}
