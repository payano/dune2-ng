//! The Height tool (M4-09): heights are levels and ramps, as the map file stores them. A left
//! drag raises the tiles it touches by one level and a right drag lowers them, each tile at
//! most once per stroke; with Shift the drag flattens them to the level where it began.

use std::collections::BTreeSet;

use game_core::Relief;
use game_core::map::relief::MAX_LEVEL;

use crate::editor::edit::Op;

/// What a stroke of the Height tool does to each tile it touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Height {
    Raise,
    Lower,
    /// To this level: the one where the stroke began.
    Flatten(u8),
}

impl Height {
    /// The level a tile at `level` gets.
    pub fn apply(self, level: u8) -> u8 {
        match self {
            Height::Raise => level.saturating_add(1).min(MAX_LEVEL),
            Height::Lower => level.saturating_sub(1),
            Height::Flatten(to) => to,
        }
    }
}

/// A stroke of the Height tool: what it does, and the tiles it has changed already.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeightStroke {
    how: Height,
    touched: BTreeSet<(i32, i32)>,
}

impl HeightStroke {
    /// A stroke begun on `tile`: flattening to its level with Shift, else lowering with the
    /// right button and raising with the left.
    pub fn begin(relief: &Relief, tile: (i32, i32), shift: bool, right: bool) -> HeightStroke {
        let level = relief.level(tile.0, tile.1).unwrap_or(0);
        let how = match (shift, right) {
            (true, _) => Height::Flatten(level),
            (false, true) => Height::Lower,
            (false, false) => Height::Raise,
        };
        HeightStroke {
            how,
            touched: BTreeSet::new(),
        }
    }

    /// The new levels of `tiles` not yet changed by this stroke (those on the map).
    pub fn op(&mut self, relief: &Relief, tiles: Vec<(i32, i32)>) -> Op {
        let levels = tiles
            .into_iter()
            .filter_map(|(x, y)| {
                let level = relief.level(x, y)?;
                (self.touched.insert((x, y))).then(|| ((x, y), self.how.apply(level)))
            })
            .collect();
        Op::Levels(levels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;
    use crate::editor::tests::editor;
    use crate::editor::tools::brush::Brush;
    use crate::editor::tools::tests::{held, pressed};
    use crate::editor::tools::{Press, Tool, stroke};

    #[test]
    fn levels_stay_between_flat_and_the_highest() {
        assert_eq!(Height::Raise.apply(MAX_LEVEL), MAX_LEVEL);
        assert_eq!(Height::Lower.apply(0), 0);
        assert_eq!(Height::Flatten(2).apply(0), 2);
    }

    fn level_at(ed: &Editor, at: (i32, i32)) -> u8 {
        ed.data().relief.level(at.0, at.1).unwrap()
    }

    #[test]
    fn the_height_tool_raises_lowers_and_flattens_each_tile_once_per_stroke() {
        let mut ed = editor();
        ed.brush = Brush {
            tool: Tool::Height,
            radius: 1,
            ore: 600,
            ..Brush::default()
        };
        // Back and forth over the same tiles: each goes up one level only.
        stroke(&mut ed, pressed((30, 30)));
        stroke(&mut ed, held((34, 30)));
        stroke(&mut ed, held((30, 30)));
        stroke(&mut ed, Press::default());
        assert_eq!(level_at(&ed, (30, 30)), 1);
        assert_eq!(level_at(&ed, (32, 31)), 1);
        assert_eq!(level_at(&ed, (32, 33)), 0);
        assert_eq!(ed.doc.undo_count(), 1);
        // A second stroke raises again; the corners follow.
        stroke(&mut ed, pressed((31, 30)));
        stroke(&mut ed, Press::default());
        assert_eq!(level_at(&ed, (31, 30)), 2);
        assert_eq!(ed.data().map.tile_corners(31, 30), Some([8; 4]));
        // Right lowers.
        stroke(
            &mut ed,
            Press {
                right: true,
                ..pressed((31, 30))
            },
        );
        stroke(&mut ed, Press::default());
        assert_eq!(level_at(&ed, (31, 30)), 1);
        // Shift flattens to the level where the stroke began: 0 here, across the raised tiles.
        ed.brush.radius = 0;
        stroke(
            &mut ed,
            Press {
                shift: true,
                ..pressed((26, 30))
            },
        );
        stroke(
            &mut ed,
            Press {
                shift: true,
                ..held((36, 30))
            },
        );
        stroke(&mut ed, Press::default());
        assert!((26..=36).all(|x| level_at(&ed, (x, 30)) == 0));
        assert_eq!(level_at(&ed, (31, 31)), 1, "outside the drag");
        // Each stroke is one undo step.
        assert_eq!(ed.doc.undo_count(), 4);
        for _ in 0..4 {
            ed.doc.undo();
        }
        assert!(ed.data().relief.levels().iter().all(|&l| l == 0));
        assert!(ed.data().map.height_layer().iter().all(|&h| h == 0));
    }
}
