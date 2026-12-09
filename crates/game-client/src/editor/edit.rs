//! The map editor's document: a [`MapData`] changed only by [`Op`]s, with undo and redo.
//!
//! Pure data, no Bevy: every edit the editor makes goes through [`Doc::apply`], which turns
//! the operation into a [`Change`] holding each value it changed before and after. Undo
//! writes the befores back, redo the afters, so both restore the map exactly. A brush stroke
//! (many operations while a button is held) is one undo step: [`Doc::begin_stroke`] and
//! [`Doc::end_stroke`] around it.
//!
//! Edits never touch a `World` (determinism rule 4): the editor shows a world built from
//! the document, and a game on the map starts from the map as saved.

use game_core::{Map, Terrain};
use game_data::MapData;

/// An edit to the map, as the editor's tools ask for it. Tiles or corners off the map are
/// skipped, so a brush may hang over the edge.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the editor's tools (M4-07 to M4-10) make these")
)]
pub enum Op {
    /// Sets the terrain of these tiles. Tiles turned into rock or mountain lose their ore,
    /// which lies only on sand and dunes.
    Terrain {
        tiles: Vec<(i32, i32)>,
        terrain: Terrain,
    },
    /// Sets the ore amount of these tiles (0 clears it). Rock and mountain tiles are skipped:
    /// ore lies only on sand and dunes, as map files require.
    Ore { tiles: Vec<(i32, i32)>, amount: u16 },
    /// Sets the height in steps of these corners.
    Corners {
        corners: Vec<(i32, i32)>,
        height: u8,
    },
    /// Sets the start positions, player 0 first.
    Starts(Vec<(i32, i32)>),
    /// Replaces the whole map (New, Open, Generate), so that too can be undone.
    Replace(Box<MapData>),
}

/// One value an operation changed: where, what it was and what it became.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Terrain {
        at: (i32, i32),
        from: Terrain,
        to: Terrain,
    },
    Ore {
        at: (i32, i32),
        from: u16,
        to: u16,
    },
    Corner {
        at: (i32, i32),
        from: u8,
        to: u8,
    },
    Starts {
        from: Vec<(i32, i32)>,
        to: Vec<(i32, i32)>,
    },
    Replace {
        from: Box<MapData>,
        to: Box<MapData>,
    },
}

impl Step {
    /// Writes the value after the step (`forward`) or before it into `data`.
    fn write(&self, data: &mut MapData, forward: bool) {
        fn pick<T>(forward: bool, from: T, to: T) -> T {
            if forward { to } else { from }
        }
        match self {
            Step::Terrain { at, from, to } => {
                data.map.set_terrain(at.0, at.1, pick(forward, *from, *to));
            }
            Step::Ore { at, from, to } => data.map.set_ore(at.0, at.1, pick(forward, *from, *to)),
            Step::Corner { at, from, to } => {
                data.map
                    .set_corner_height(at.0, at.1, pick(forward, *from, *to));
            }
            Step::Starts { from, to } => data.starts.clone_from(pick(forward, from, to)),
            Step::Replace { from, to } => *data = (**pick(forward, from, to)).clone(),
        }
    }
}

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
        for step in &steps {
            step.write(&mut self.data, true);
        }
        self.undone.clear();
        self.revision += 1;
        match self.done.last_mut() {
            Some(last) if self.stroke && self.stroke_changed => last.steps.extend(steps),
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
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the brush tools (M4-07 on) make strokes")
    )]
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
        for step in change.steps.iter().rev() {
            step.write(&mut self.data, false);
        }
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
        for step in &change.steps {
            step.write(&mut self.data, true);
        }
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

/// The steps that carry out `op` on `data`: only values that change, each tile or corner once.
fn steps_of(data: &MapData, op: Op) -> Vec<Step> {
    let map = &data.map;
    let mut steps = Vec::new();
    match op {
        Op::Terrain { tiles, terrain } => {
            for at in unique(tiles) {
                let Some(tile) = map.get(at.0, at.1) else {
                    continue;
                };
                if tile.terrain != terrain {
                    steps.push(Step::Terrain {
                        at,
                        from: tile.terrain,
                        to: terrain,
                    });
                }
                if tile.ore > 0 && !carries_ore(terrain) {
                    steps.push(Step::Ore {
                        at,
                        from: tile.ore,
                        to: 0,
                    });
                }
            }
        }
        Op::Ore { tiles, amount } => {
            for at in unique(tiles) {
                match map.get(at.0, at.1) {
                    Some(tile) if carries_ore(tile.terrain) && tile.ore != amount => {
                        steps.push(Step::Ore {
                            at,
                            from: tile.ore,
                            to: amount,
                        });
                    }
                    _ => {}
                }
            }
        }
        Op::Corners { corners, height } => {
            for at in unique(corners) {
                match map.corner_height(at.0, at.1) {
                    Some(from) if from != height => steps.push(Step::Corner {
                        at,
                        from,
                        to: height,
                    }),
                    _ => {}
                }
            }
        }
        Op::Starts(starts) => {
            if starts != data.starts {
                steps.push(Step::Starts {
                    from: data.starts.clone(),
                    to: starts,
                });
            }
        }
        Op::Replace(to) => {
            if *to != *data {
                steps.push(Step::Replace {
                    from: Box::new(data.clone()),
                    to,
                });
            }
        }
    }
    steps
}

/// `points` without repeats, in their first order.
fn unique(points: Vec<(i32, i32)>) -> Vec<(i32, i32)> {
    let mut seen = std::collections::BTreeSet::new();
    points.into_iter().filter(|p| seen.insert(*p)).collect()
}

/// Whether ore may lie on `terrain` (as map files require).
fn carries_ore(terrain: Terrain) -> bool {
    matches!(terrain, Terrain::Sand | Terrain::Dunes)
}

/// The smallest side the editor makes a new map with.
pub const NEW_MIN_SIDE: i32 = 48;

/// The largest side the editor makes a new map with.
pub const NEW_MAX_SIDE: i32 = 512;

/// Radius in tiles of the rock pad around each start of a new map.
const PAD_RADIUS: i32 = 7;

/// Radius in tiles of the ore field beside each start of a new map.
const ORE_RADIUS: i32 = 4;

/// How far from a start toward the map centre its ore field lies, in tiles.
const ORE_DISTANCE: f32 = 13.0;

/// Ore per tile of a new map's fields: the generator's rim and core amounts.
const ORE_RIM: u16 = 300;
const ORE_CORE: u16 = 900;

/// A new flat `width` × `height` map (each side [`NEW_MIN_SIDE`] to [`NEW_MAX_SIDE`]) that
/// can be played at once: sand, two starts in opposite corners, each on a round rock pad with
/// an ore field on the side toward the centre.
///
/// # Panics
/// If a side is outside [`NEW_MIN_SIDE`]..=[`NEW_MAX_SIDE`].
pub fn new_map(width: i32, height: i32) -> MapData {
    let sides = NEW_MIN_SIDE..=NEW_MAX_SIDE;
    assert!(
        sides.contains(&width) && sides.contains(&height),
        "new map {width}x{height}"
    );
    let mut map = Map::new(width, height);
    let starts = vec![
        (width / 4, height / 4),
        (width - 1 - width / 4, height - 1 - height / 4),
    ];
    let centre = (width as f32 / 2.0, height as f32 / 2.0);
    for &(sx, sy) in &starts {
        fill_disc(&mut map, (sx, sy), PAD_RADIUS, |map, x, y, _| {
            map.set_terrain(x, y, Terrain::Rock);
        });
    }
    for &(sx, sy) in &starts {
        let (dx, dy) = (centre.0 - sx as f32, centre.1 - sy as f32);
        let len = dx.hypot(dy);
        #[expect(clippy::cast_possible_truncation, reason = "a tile on a small map")]
        let at = (
            (sx as f32 + dx / len * ORE_DISTANCE).round() as i32,
            (sy as f32 + dy / len * ORE_DISTANCE).round() as i32,
        );
        fill_disc(&mut map, at, ORE_RADIUS, |map, x, y, d2| {
            if map.get(x, y).is_some_and(|t| carries_ore(t.terrain)) {
                let core = d2 * 4 <= ORE_RADIUS * ORE_RADIUS;
                map.set_ore(x, y, if core { ORE_CORE } else { ORE_RIM });
            }
        });
    }
    MapData { map, starts }
}

/// Calls `f(map, x, y, distance²)` for the tiles of `map` within `radius` of `centre`.
fn fill_disc(
    map: &mut Map,
    centre: (i32, i32),
    radius: i32,
    mut f: impl FnMut(&mut Map, i32, i32, i32),
) {
    for y in centre.1 - radius..=centre.1 + radius {
        for x in centre.0 - radius..=centre.0 + radius {
            let d2 = (x - centre.0).pow(2) + (y - centre.1).pow(2);
            if d2 <= radius * radius && map.in_bounds(x, y) {
                f(map, x, y, d2);
            }
        }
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
mod tests {
    use super::*;

    fn data() -> MapData {
        new_map(NEW_MIN_SIDE, NEW_MIN_SIDE)
    }

    fn sand_tile(data: &MapData) -> (i32, i32) {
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
            Op::Corners {
                corners: vec![(0, 0), (1, 1)],
                height: 8,
            },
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
        }
        assert!(!doc.undo());
        for expected in &states[1..] {
            assert!(doc.redo());
            assert_eq!(doc.data(), expected);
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
    fn operations_that_change_nothing_are_not_recorded() {
        let d = data();
        let rock = d.starts[0];
        let mut doc = Doc::new(d.clone());
        let none = [
            Op::Terrain {
                tiles: vec![rock],
                terrain: Terrain::Rock,
            },
            Op::Terrain {
                tiles: vec![(-1, 0), (0, 9999)],
                terrain: Terrain::Rock,
            },
            Op::Ore {
                tiles: vec![rock],
                amount: 300,
            },
            Op::Corners {
                corners: vec![(0, 0), (NEW_MIN_SIDE + 1, 0)],
                height: 0,
            },
            Op::Starts(d.starts.clone()),
            Op::Replace(Box::new(d.clone())),
        ];
        for op in none {
            assert!(!doc.apply(op.clone()), "{op:?}");
        }
        assert_eq!(doc.undo_count(), 0);
        assert_eq!(doc.revision(), 0);
        assert!(!doc.is_dirty());
    }

    #[test]
    fn ore_is_refused_on_rock_and_mountain_and_cleared_by_them() {
        let d = data();
        let sand = sand_tile(&d);
        let rock = d.starts[0];
        let mut doc = Doc::new(d);
        doc.apply(Op::Terrain {
            tiles: vec![(sand.0 + 1, sand.1)],
            terrain: Terrain::Mountain,
        });
        doc.apply(Op::Ore {
            tiles: vec![sand, rock, (sand.0 + 1, sand.1)],
            amount: 500,
        });
        let map = &doc.data().map;
        assert_eq!(map.get(sand.0, sand.1).unwrap().ore, 500);
        assert_eq!(map.get(rock.0, rock.1).unwrap().ore, 0);
        assert_eq!(map.get(sand.0 + 1, sand.1).unwrap().ore, 0);
        // Rock painted over ore takes it away; undo brings both back.
        doc.apply(Op::Terrain {
            tiles: vec![sand],
            terrain: Terrain::Rock,
        });
        assert_eq!(doc.data().map.get(sand.0, sand.1).unwrap().ore, 0);
        check(doc.data()).expect("still a valid map");
        doc.undo();
        let tile = doc.data().map.get(sand.0, sand.1).unwrap();
        assert_eq!((tile.terrain, tile.ore), (Terrain::Sand, 500));
        // Dunes keep it.
        doc.apply(Op::Terrain {
            tiles: vec![sand],
            terrain: Terrain::Dunes,
        });
        assert_eq!(doc.data().map.get(sand.0, sand.1).unwrap().ore, 500);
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

    #[test]
    fn an_edited_map_saves_and_loads_unchanged() {
        let mut doc = Doc::new(data());
        let sand = sand_tile(doc.data());
        doc.apply(Op::Terrain {
            tiles: vec![sand, (sand.0, sand.1 + 1)],
            terrain: Terrain::Dunes,
        });
        doc.apply(Op::Ore {
            tiles: vec![sand],
            amount: 1234,
        });
        doc.apply(Op::Corners {
            corners: vec![(0, 0), (0, 1), (1, 0), (1, 1)],
            height: 4,
        });
        let text = doc.data().to_text().expect("writes");
        let loaded = game_data::map_file::map_from_str(&text).expect("loads");
        assert_eq!(&loaded, doc.data());
    }

    #[test]
    fn new_maps_load_and_play() {
        let rules = game_data::load_shipped_rules().expect("rules");
        for (w, h) in [
            (NEW_MIN_SIDE, NEW_MIN_SIDE),
            (64, 48),
            (128, 128),
            (200, 90),
        ] {
            let d = new_map(w, h);
            assert_eq!((d.map.width(), d.map.height()), (w, h));
            check(&d).unwrap_or_else(|e| panic!("{w}x{h}: {e}"));
            crate::scenario::start_on_map(&d, 1, rules.clone())
                .unwrap_or_else(|e| panic!("{w}x{h}: {e}"));
            let ore: usize = d.map.ore_layer().iter().filter(|&&o| o > 0).count();
            assert!(ore >= 2 * 30, "{w}x{h}: {ore} ore tiles");
        }
    }

    #[test]
    fn check_names_what_a_file_would_be_refused_for() {
        let mut d = data();
        d.starts.truncate(1);
        assert_eq!(check(&d), Err(game_data::MapError::StartCount(1)));
    }
}
