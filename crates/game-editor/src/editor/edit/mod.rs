//! The map editor's document: a [`MapData`] changed only by [`Op`]s, with undo and redo.
//!
//! Pure data, no Bevy: every edit the editor makes goes through [`Doc::apply`], which turns
//! the operation into a [`Change`] holding each value it changed before and after. Undo
//! writes the befores back, redo the afters, so both restore the map exactly. A brush stroke
//! (many operations while a button is held) is one undo step: [`Doc::begin_stroke`] and
//! [`Doc::end_stroke`] around it.
//!
//! Heights are edited as the map file stores them: a level per tile and the ramps
//! ([`Relief`](game_core::Relief)). After every change the corner heights the edit can reach are derived again
//! by the shared rule, so the map's corners always match its relief.
//!
//! Edits never touch a `World` (determinism rule 4): the editor shows a world built from
//! the document, and a game on the map starts from the map as saved.

mod op;

use game_data::MapData;

pub use game_setup::blank::{NEW_MAX_SIDE, NEW_MIN_SIDE, carries_ore, new_map};
pub use op::Op;
use op::{Step, steps_of, write_steps};

/// What one undo step changes: the steps of one operation, or of every operation of a stroke,
/// in the order they were made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    steps: Vec<Step>,
    /// Tells changes apart, so the document knows whether it is back where it was saved.
    serial: u64,
}

/// The map being edited and its history.
#[derive(Clone, Debug)]
pub struct Doc {
    data: MapData,
    /// Changes made, oldest first: undo takes the last.
    done: Vec<Change>,
    /// Changes undone, most recently undone last: redo takes the last.
    undone: Vec<Change>,
    /// A stroke is open: changes join the last one instead of making a new undo step.
    stroke: bool,
    /// The stroke has made a change of its own yet.
    stroke_changed: bool,
    next_serial: u64,
    /// The serial of the last change done when the map was saved or opened (0: none).
    saved: u64,
    /// Counts every change to the data (edits, undo, redo), for views to notice them.
    revision: u64,
}

impl Doc {
    /// A document holding `data`, unchanged since it was opened.
    pub fn new(data: MapData) -> Doc {
        Doc {
            data,
            done: Vec::new(),
            undone: Vec::new(),
            stroke: false,
            stroke_changed: false,
            next_serial: 1,
            saved: 0,
            revision: 0,
        }
    }

    pub fn data(&self) -> &MapData {
        &self.data
    }

    /// Counts every change to the data; equal revisions hold equal data.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Applies `op` and records it for undo; anything undone can no longer be redone.
    /// Returns whether anything changed (an operation that changes nothing is not recorded).
    pub fn apply(&mut self, op: Op) -> bool {
        let steps = steps_of(&self.data, op);
        if steps.is_empty() {
            return false;
        }
        write_steps(&mut self.data, &steps, true);
        self.undone.clear();
        self.revision += 1;
        match self.done.last_mut() {
            Some(last) if self.stroke && self.stroke_changed => {
                match (&mut last.steps[..], &steps[..]) {
                    // Maps replaced again and again (the generator while a slider is dragged):
                    // one step from the first map to the last, not a copy of every map between.
                    ([Step::Replace { to, .. }], [Step::Replace { to: newer, .. }]) => {
                        to.clone_from(newer);
                    }
                    _ => last.steps.extend(steps),
                }
            }
            _ => {
                let serial = self.next_serial;
                self.next_serial += 1;
                self.done.push(Change { steps, serial });
                self.stroke_changed = self.stroke;
            }
        }
        true
    }

    /// Starts a stroke: the operations until [`Doc::end_stroke`] are one undo step.
    pub fn begin_stroke(&mut self) {
        self.stroke = true;
        self.stroke_changed = false;
    }

    /// Ends a stroke.
    pub fn end_stroke(&mut self) {
        self.stroke = false;
        self.stroke_changed = false;
    }

    /// Takes back the last change; `false` if there is none.
    pub fn undo(&mut self) -> bool {
        self.end_stroke();
        let Some(change) = self.done.pop() else {
            return false;
        };
        write_steps(&mut self.data, &change.steps, false);
        self.undone.push(change);
        self.revision += 1;
        true
    }

    /// Makes the last undone change again; `false` if there is none.
    pub fn redo(&mut self) -> bool {
        self.end_stroke();
        let Some(change) = self.undone.pop() else {
            return false;
        };
        write_steps(&mut self.data, &change.steps, true);
        self.done.push(change);
        self.revision += 1;
        true
    }

    /// Undo steps available.
    pub fn undo_count(&self) -> usize {
        self.done.len()
    }

    /// Redo steps available.
    pub fn redo_count(&self) -> usize {
        self.undone.len()
    }

    /// Notes that the map as it is now was saved.
    pub fn mark_saved(&mut self) {
        self.saved = self.top_serial();
    }

    /// Whether the map differs from the one last saved or opened: changes made since, or
    /// changes undone from it.
    pub fn is_dirty(&self) -> bool {
        self.top_serial() != self.saved
    }

    fn top_serial(&self) -> u64 {
        self.done.last().map_or(0, |c| c.serial)
    }
}

/// Whether `data` can be saved and loaded again: the checks a map file gets on loading.
///
/// # Errors
/// The reason the file would be refused.
pub fn check(data: &MapData) -> Result<(), game_data::MapError> {
    data.to_file()?.to_data().map(|_| ())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use game_core::{Ramp, Terrain};

    /// A new map of the smallest size.
    pub(super) fn data() -> MapData {
        new_map(NEW_MIN_SIDE, NEW_MIN_SIDE)
    }

    /// Every tile of `xs` by `ys` at `level`.
    pub(crate) fn block(
        (x0, x1): (i32, i32),
        (y0, y1): (i32, i32),
        level: u8,
    ) -> Vec<((i32, i32), u8)> {
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| ((x, y), level)))
            .collect()
    }

    /// A ramp down the east side of the block over x 20..30, y 2..12.
    pub(crate) fn ramp_east() -> Ramp {
        Ramp {
            top: (29, 4),
            down: (1, 0),
            level: 1,
        }
    }

    /// Whether the map's corners are those its relief writes.
    pub(super) fn consistent(data: &MapData) -> bool {
        let mut map = data.map.clone();
        data.relief.write_corners(&mut map);
        map == data.map
    }

    /// A tile of plain sand on `data`'s map.
    pub(super) fn sand_tile(data: &MapData) -> (i32, i32) {
        let map = &data.map;
        (0..map.height())
            .flat_map(|y| (0..map.width()).map(move |x| (x, y)))
            .find(|&(x, y)| map.get(x, y).unwrap() == game_core::Tile::default())
            .expect("plain sand somewhere")
    }

    #[test]
    fn undo_and_redo_restore_each_edit_exactly() {
        let start = data();
        let mut doc = Doc::new(start.clone());
        let ops = [
            Op::Terrain {
                tiles: vec![(0, 0), (1, 0), (2, 0)],
                terrain: Terrain::Dunes,
            },
            Op::Ore {
                tiles: vec![(1, 0), (2, 0), (3, 0)],
                amount: 450,
            },
            Op::Levels(vec![((0, 0), 2), ((1, 1), 1)]),
            Op::Levels(block((20, 30), (2, 12), 1)),
            Op::Ramps(vec![ramp_east()]),
            Op::Terrain {
                tiles: vec![(2, 0)],
                terrain: Terrain::Rock,
            },
            Op::Starts(vec![(5, 5), (40, 40), (20, 30)]),
            Op::Replace(Box::new(new_map(64, 50))),
            Op::Ore {
                tiles: vec![(3, 3)],
                amount: 77,
            },
        ];
        let mut states = vec![start];
        for op in ops {
            assert!(doc.apply(op.clone()), "{op:?} changes something");
            states.push(doc.data().clone());
        }
        assert_eq!(doc.undo_count(), states.len() - 1);
        for expected in states.iter().rev().skip(1) {
            assert!(doc.undo());
            assert_eq!(doc.data(), expected);
            assert!(consistent(doc.data()));
        }
        assert!(!doc.undo());
        for expected in &states[1..] {
            assert!(doc.redo());
            assert_eq!(doc.data(), expected);
            assert!(consistent(doc.data()));
        }
        assert!(!doc.redo());
    }

    #[test]
    fn an_edit_after_undo_drops_the_redo_steps() {
        let mut doc = Doc::new(data());
        let tile = |x| Op::Terrain {
            tiles: vec![(x, 0)],
            terrain: Terrain::Mountain,
        };
        doc.apply(tile(0));
        doc.apply(tile(1));
        doc.undo();
        assert_eq!(doc.redo_count(), 1);
        doc.apply(tile(2));
        assert_eq!(doc.redo_count(), 0);
        assert!(!doc.redo());
        assert_eq!(doc.data().map.get(1, 0).unwrap().terrain, Terrain::Sand);
        assert_eq!(doc.data().map.get(2, 0).unwrap().terrain, Terrain::Mountain);
    }

    #[test]
    fn a_stroke_is_one_undo_step() {
        let start = data();
        let mut doc = Doc::new(start.clone());
        doc.apply(Op::Terrain {
            tiles: vec![(0, 0)],
            terrain: Terrain::Dunes,
        });
        let before_stroke = doc.data().clone();
        doc.begin_stroke();
        // An operation that changes nothing does not start the stroke's undo step...
        assert!(!doc.apply(Op::Terrain {
            tiles: vec![(0, 0)],
            terrain: Terrain::Dunes,
        }));
        for x in 1..6 {
            doc.apply(Op::Terrain {
                tiles: vec![(x, 0), (x, 1)],
                terrain: Terrain::Rock,
            });
        }
        doc.end_stroke();
        assert_eq!(doc.undo_count(), 2);
        doc.undo();
        // ...so undo takes back the stroke, not the edit before it.
        assert_eq!(doc.data(), &before_stroke);
        doc.undo();
        assert_eq!(doc.data(), &start);
    }

    #[test]
    fn maps_replaced_in_one_stroke_keep_only_the_first_and_last() {
        let start = data();
        let mut doc = Doc::new(start.clone());
        doc.begin_stroke();
        for side in [50, 60, 70] {
            doc.apply(Op::Replace(Box::new(new_map(side, side))));
        }
        doc.end_stroke();
        assert_eq!(doc.undo_count(), 1);
        assert!(matches!(&doc.done[0].steps[..], [Step::Replace { .. }]));
        assert_eq!(doc.data().map.width(), 70);
        doc.undo();
        assert_eq!(doc.data(), &start);
        doc.redo();
        assert_eq!(doc.data().map.width(), 70);
    }

    #[test]
    fn dirty_follows_the_saved_state_through_undo_and_redo() {
        let mut doc = Doc::new(data());
        let paint = |x| Op::Terrain {
            tiles: vec![(x, 0)],
            terrain: Terrain::Dunes,
        };
        assert!(!doc.is_dirty());
        doc.apply(paint(0));
        assert!(doc.is_dirty());
        doc.undo();
        assert!(!doc.is_dirty(), "back to the map as opened");
        doc.redo();
        doc.mark_saved();
        assert!(!doc.is_dirty());
        doc.apply(paint(1));
        assert!(doc.is_dirty());
        doc.undo();
        assert!(!doc.is_dirty());
        doc.undo();
        assert!(doc.is_dirty(), "undone past the save");
        // A different edit from the same point is not the saved map either.
        doc.apply(paint(3));
        assert!(doc.is_dirty());
    }

    #[test]
    fn the_revision_counts_every_change() {
        let mut doc = Doc::new(data());
        doc.apply(Op::Starts(vec![(1, 1), (2, 2)]));
        doc.undo();
        doc.redo();
        assert_eq!(doc.revision(), 3);
        doc.redo();
        assert_eq!(doc.revision(), 3);
    }
}
