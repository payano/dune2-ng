//! The map editor's document: a [`MapData`] changed only by [`Op`]s, with undo and redo.
//!
//! Pure data, no Bevy: every edit the editor makes goes through [`Doc::apply`], which turns
//! the operation into a [`Change`] holding each value it changed before and after. Undo
//! writes the befores back, redo the afters, so both restore the map exactly. A brush stroke
//! (many operations while a button is held) is one undo step: [`Doc::begin_stroke`] and
//! [`Doc::end_stroke`] around it.
//!
//! Heights are edited as the map file stores them: a level per tile and the ramps
//! ([`Relief`]). After every change the corner heights the edit can reach are derived again
//! by the shared rule, so the map's corners always match its relief.
//!
//! Edits never touch a `World` (determinism rule 4): the editor shows a world built from
//! the document, and a game on the map starts from the map as saved.

use std::collections::BTreeSet;

use game_core::relief::MAX_LEVEL;
use game_core::{Map, Ramp, Relief, Terrain};
use game_data::MapData;
use game_data::map_file::Placed;

/// An edit to the map, as the editor's tools ask for it. Tiles or corners off the map are
/// skipped, so a brush may hang over the edge.
#[derive(Clone, Debug, PartialEq, Eq)]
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
    /// Sets the level of each tile (the first time a tile is named counts; levels above
    /// [`MAX_LEVEL`] are taken as it). Ramps the new levels break are removed with it.
    Levels(Vec<((i32, i32), u8)>),
    /// Sets the ramps. The tools only make ramps that fit ([`Relief::check_new_ramp`]).
    Ramps(Vec<Ramp>),
    /// Sets the start positions, player 0 first.
    Starts(Vec<(i32, i32)>),
    /// Takes away start `i` with the buildings and units placed for its player; the players
    /// after it move up one, theirs with them.
    RemoveStart(usize),
    /// Sets the buildings placed before the game starts.
    Buildings(Vec<Placed>),
    /// Sets the units placed before the game starts.
    Units(Vec<Placed>),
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
    Level {
        at: (i32, i32),
        from: u8,
        to: u8,
    },
    Ramps {
        from: Vec<Ramp>,
        to: Vec<Ramp>,
    },
    Starts {
        from: Vec<(i32, i32)>,
        to: Vec<(i32, i32)>,
    },
    Buildings {
        from: Vec<Placed>,
        to: Vec<Placed>,
    },
    Units {
        from: Vec<Placed>,
        to: Vec<Placed>,
    },
    Replace {
        from: Box<MapData>,
        to: Box<MapData>,
    },
}

impl Step {
    /// Writes the value after the step (`forward`) or before it into `data`. Corner heights
    /// are left to [`write_steps`].
    fn write(&self, data: &mut MapData, forward: bool) {
        fn pick<T>(forward: bool, from: T, to: T) -> T {
            if forward { to } else { from }
        }
        match self {
            Step::Terrain { at, from, to } => {
                data.map.set_terrain(at.0, at.1, pick(forward, *from, *to));
            }
            Step::Ore { at, from, to } => data.map.set_ore(at.0, at.1, pick(forward, *from, *to)),
            Step::Level { at, from, to } => {
                data.relief.set_level(at.0, at.1, pick(forward, *from, *to));
            }
            Step::Ramps { from, to } => data.relief.set_ramps(pick(forward, from, to).clone()),
            Step::Starts { from, to } => data.starts.clone_from(pick(forward, from, to)),
            Step::Buildings { from, to } => data.buildings.clone_from(pick(forward, from, to)),
            Step::Units { from, to } => data.units.clone_from(pick(forward, from, to)),
            Step::Replace { from, to } => *data = (**pick(forward, from, to)).clone(),
        }
    }

    /// The corners whose height this step can change through the relief.
    fn corners(&self, out: &mut BTreeSet<(i32, i32)>) {
        match self {
            Step::Level { at: (x, y), .. } => {
                out.extend([(*x, *y), (x + 1, *y), (*x, y + 1), (x + 1, y + 1)]);
            }
            Step::Ramps { from, to } => {
                for ramp in from.iter().chain(to) {
                    if from.contains(ramp) != to.contains(ramp) {
                        out.extend(ramp.wedge().map(|(corner, _)| corner));
                    }
                }
            }
            Step::Terrain { .. }
            | Step::Ore { .. }
            | Step::Starts { .. }
            | Step::Buildings { .. }
            | Step::Units { .. }
            | Step::Replace { .. } => {}
        }
    }
}

/// Writes `steps` into `data`, forward in order or backward in reverse, then derives the
/// corner heights they can have changed.
fn write_steps(data: &mut MapData, steps: &[Step], forward: bool) {
    let mut corners = BTreeSet::new();
    let mut each = |step: &Step| {
        step.write(data, forward);
        step.corners(&mut corners);
    };
    if forward {
        steps.iter().for_each(&mut each);
    } else {
        steps.iter().rev().for_each(&mut each);
    }
    if !corners.is_empty() {
        data.relief.write_corners_at(&mut data.map, &corners);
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
        Op::Levels(levels) => {
            let mut seen = BTreeSet::new();
            let mut after = data.relief.clone();
            for (at, level) in levels {
                let to = level.min(MAX_LEVEL);
                match data.relief.level(at.0, at.1) {
                    Some(from) if seen.insert(at) && from != to => {
                        steps.push(Step::Level { at, from, to });
                        after.set_level(at.0, at.1, to);
                    }
                    _ => {}
                }
            }
            // Ramps that no longer climb one level go with the change (undo brings them back).
            let ramps = data.relief.ramps();
            let kept: Vec<Ramp> = (ramps.iter())
                .filter(|ramp| after.check_ramp(ramp).is_ok())
                .copied()
                .collect();
            if !steps.is_empty() && kept.len() != ramps.len() {
                steps.push(Step::Ramps {
                    from: ramps.to_vec(),
                    to: kept,
                });
            }
        }
        Op::Ramps(ramps) => {
            if ramps != data.relief.ramps() {
                steps.push(Step::Ramps {
                    from: data.relief.ramps().to_vec(),
                    to: ramps,
                });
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
        Op::RemoveStart(i) => {
            if i < data.starts.len() {
                let mut starts = data.starts.clone();
                starts.remove(i);
                steps.extend(steps_of(data, Op::Starts(starts)));
                let player = u8::try_from(i).unwrap_or(u8::MAX);
                let renumber = |list: &[Placed]| -> Vec<Placed> {
                    (list.iter())
                        .filter(|p| p.player != player)
                        .map(|p| Placed {
                            player: p.player - u8::from(p.player > player),
                            ..p.clone()
                        })
                        .collect()
                };
                steps.extend(steps_of(data, Op::Buildings(renumber(&data.buildings))));
                steps.extend(steps_of(data, Op::Units(renumber(&data.units))));
            }
        }
        Op::Buildings(buildings) => {
            if buildings != data.buildings {
                steps.push(Step::Buildings {
                    from: data.buildings.clone(),
                    to: buildings,
                });
            }
        }
        Op::Units(units) => {
            if units != data.units {
                steps.push(Step::Units {
                    from: data.units.clone(),
                    to: units,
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
    let mut seen = BTreeSet::new();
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

/// Radius in tiles of the rock pad around each start of a new map: room for a full base
/// (the editor's checks, [`crate::scenario::check`]).
const PAD_RADIUS: i32 = 10;

/// Radius in tiles of the ore field beside each start of a new map.
const ORE_RADIUS: i32 = 4;

/// How far from a start toward the middle row its ore field lies, in tiles: just off its pad.
const ORE_DISTANCE: i32 = 15;

/// Ore per tile of a new map's fields: the generator's rim and core amounts.
const ORE_RIM: u16 = 300;
const ORE_CORE: u16 = 900;

/// A new flat `width` × `height` map (each side [`NEW_MIN_SIDE`] to [`NEW_MAX_SIDE`]) that
/// can be played at once and passes the editor's checks: sand, two starts in opposite
/// corners, each on a round rock pad with an ore field below or above it, toward the middle
/// row (toward the centre, the two fields would meet on the smallest maps).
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
    for &(sx, sy) in &starts {
        fill_disc(&mut map, (sx, sy), PAD_RADIUS, |map, x, y, _| {
            map.set_terrain(x, y, Terrain::Rock);
        });
    }
    for &(sx, sy) in &starts {
        let down = if 2 * sy < height { 1 } else { -1 };
        fill_disc(
            &mut map,
            (sx, sy + down * ORE_DISTANCE),
            ORE_RADIUS,
            |map, x, y, d2| {
                if map.get(x, y).is_some_and(|t| carries_ore(t.terrain)) {
                    let core = d2 * 4 <= ORE_RADIUS * ORE_RADIUS;
                    map.set_ore(x, y, if core { ORE_CORE } else { ORE_RIM });
                }
            },
        );
    }
    MapData::new(map, Relief::flat(width, height), starts)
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

    /// Every tile of `xs` by `ys` at `level`.
    fn block((x0, x1): (i32, i32), (y0, y1): (i32, i32), level: u8) -> Vec<((i32, i32), u8)> {
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| ((x, y), level)))
            .collect()
    }

    /// A ramp down the east side of the block over x 20..30, y 2..12.
    fn ramp_east() -> Ramp {
        Ramp {
            top: (29, 4),
            down: (1, 0),
            level: 1,
        }
    }

    /// Whether the map's corners are those its relief writes.
    fn consistent(data: &MapData) -> bool {
        let mut map = data.map.clone();
        data.relief.write_corners(&mut map);
        map == data.map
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
    fn removing_a_start_takes_its_pieces_and_moves_the_later_players_up() {
        let mut d = data();
        d.starts.push((40, 40));
        d.buildings = vec![
            Placed::new(0, "wall", (1, 1)),
            Placed::new(1, "wall", (2, 2)),
            Placed::new(2, "wall", (3, 3)),
        ];
        d.units = vec![
            Placed::new(2, "tank", (4, 4)),
            Placed::new(1, "tank", (5, 5)),
        ];
        let mut doc = Doc::new(d.clone());
        assert!(doc.apply(Op::RemoveStart(1)));
        assert_eq!(doc.data().starts, [d.starts[0], (40, 40)]);
        assert_eq!(
            doc.data().buildings,
            [
                Placed::new(0, "wall", (1, 1)),
                Placed::new(1, "wall", (3, 3))
            ]
        );
        assert_eq!(doc.data().units, [Placed::new(1, "tank", (4, 4))]);
        assert_eq!(doc.undo_count(), 1);
        doc.undo();
        assert_eq!(doc.data(), &d);
        assert!(!doc.apply(Op::RemoveStart(7)));
        // Placing and taking away pieces undo too.
        doc.apply(Op::Units(Vec::new()));
        doc.apply(Op::Buildings(Vec::new()));
        doc.undo();
        doc.undo();
        assert_eq!(doc.data(), &d);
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
            Op::Levels(vec![((0, 0), 0), ((NEW_MIN_SIDE + 1, 0), 3)]),
            Op::Ramps(Vec::new()),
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
        doc.apply(Op::Levels(block((20, 30), (2, 12), 1)));
        doc.apply(Op::Ramps(vec![ramp_east()]));
        let text = doc.data().to_text().expect("writes");
        let loaded = game_data::map_file::map_from_str(&text).expect("loads");
        assert_eq!(&loaded, doc.data());
    }

    #[test]
    fn levels_make_cliffs_and_a_ramp_joins_them() {
        let mut doc = Doc::new(data());
        doc.apply(Op::Levels(block((20, 30), (2, 12), 1)));
        let map = &doc.data().map;
        assert!(map.is_passable(25, 6) && !map.is_passable(29, 5) && map.is_passable(31, 5));
        assert_eq!(doc.data().relief.check_new_ramp(&ramp_east()), Ok(()));
        doc.apply(Op::Ramps(vec![ramp_east()]));
        let map = &doc.data().map;
        assert!((25..=34).all(|x| map.is_passable(x, 5)), "up the ramp");
        assert!(consistent(doc.data()));
    }

    #[test]
    fn a_level_edit_that_breaks_a_ramp_takes_it_away_and_undo_brings_it_back() {
        let mut doc = Doc::new(data());
        doc.apply(Op::Levels(block((20, 30), (2, 12), 1)));
        doc.apply(Op::Ramps(vec![ramp_east()]));
        let with_ramp = doc.data().clone();
        // Raising the ramp's foot: it no longer climbs one level.
        doc.apply(Op::Levels(vec![((33, 5), 1)]));
        assert!(doc.data().relief.ramps().is_empty());
        assert!(consistent(doc.data()));
        check(doc.data()).expect("still saves");
        doc.undo();
        assert_eq!(doc.data(), &with_ramp);
        // An edit elsewhere keeps it.
        doc.apply(Op::Levels(vec![((40, 40), 2)]));
        assert_eq!(doc.data().relief.ramps(), [ramp_east()]);
    }

    #[test]
    fn painted_levels_and_ramps_give_the_generators_heights() {
        use game_core::mapgen::{self, MapGenParams};
        for seed in [0, 5] {
            let (map, report) = mapgen::generate_with_report(&MapGenParams {
                seed,
                ..MapGenParams::default()
            });
            let (w, h) = (map.width(), map.height());
            let mut flat = map.clone();
            Relief::flat(w, h).write_corners(&mut flat);
            let mut doc = Doc::new(MapData::new(flat, Relief::flat(w, h), vec![]));
            let levels = (0..h)
                .flat_map(|y| (0..w).map(move |x| (x, y)))
                .zip(&report.levels)
                .map(|(at, &l)| (at, l))
                .collect();
            doc.apply(Op::Levels(levels));
            doc.apply(Op::Ramps(report.ramps.clone()));
            assert!(doc.data().map == map, "seed {seed}");
            doc.undo();
            doc.undo();
            assert!(doc.data().map.height_layer().iter().all(|&c| c == 0));
        }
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
