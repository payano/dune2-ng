//! The edits the map editor makes ([`Op`]) and what each changes ([`Step`]): only the values
//! that differ, each with its value before and after, so undo and redo restore the map
//! exactly. Pure data, no Bevy.

use std::collections::BTreeSet;

use game_core::map::relief::MAX_LEVEL;
use game_core::{Map, Ramp, Relief, Terrain};
use game_data::MapData;
use game_data::map_file::Placed;

use super::carries_ore;

/// An edit to the map, as the editor's tools ask for it. Tiles or corners off the map are
/// skipped, so a brush may hang over the edge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// Sets the terrain of these tiles and clears their ore: a terrain brush paints over
    /// everything, and the Ore tool puts ore back.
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
    /// Sets the ramps. The tools only make ramps that fit
    /// ([`Relief::check_new_ramp`](game_core::Relief::check_new_ramp)).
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
pub(super) enum Step {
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
pub(super) fn write_steps(data: &mut MapData, steps: &[Step], forward: bool) {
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

/// The steps that carry out `op` on `data`: only values that change, each tile or corner once.
pub(super) fn steps_of(data: &MapData, op: Op) -> Vec<Step> {
    let map = &data.map;
    let mut steps = Vec::new();
    match op {
        Op::Terrain { tiles, terrain } => steps = terrain_steps(map, tiles, terrain),
        Op::Ore { tiles, amount } => steps = ore_steps(map, tiles, amount),
        Op::Levels(levels) => steps = level_steps(&data.relief, levels),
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
        Op::RemoveStart(i) => steps = without_start(data, i),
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

/// Painting `tiles` with `terrain`, which takes any ore on them away.
fn terrain_steps(map: &Map, tiles: Vec<(i32, i32)>, terrain: Terrain) -> Vec<Step> {
    let mut steps = Vec::new();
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
        if tile.ore > 0 {
            steps.push(Step::Ore {
                at,
                from: tile.ore,
                to: 0,
            });
        }
    }
    steps
}

/// Putting `amount` of ore on those of `tiles` that can carry it.
fn ore_steps(map: &Map, tiles: Vec<(i32, i32)>, amount: u16) -> Vec<Step> {
    let mut steps = Vec::new();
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
    steps
}

/// Setting each tile's level; the first one given for a tile counts.
fn level_steps(relief: &Relief, levels: Vec<((i32, i32), u8)>) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut seen = BTreeSet::new();
    let mut after = relief.clone();
    for (at, level) in levels {
        let to = level.min(MAX_LEVEL);
        match relief.level(at.0, at.1) {
            Some(from) if seen.insert(at) && from != to => {
                steps.push(Step::Level { at, from, to });
                after.set_level(at.0, at.1, to);
            }
            _ => {}
        }
    }
    // Ramps that no longer climb one level go with the change (undo brings them back).
    let ramps = relief.ramps();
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
    steps
}

/// Taking start `i` away with its player's pieces; later players move up one.
fn without_start(data: &MapData, i: usize) -> Vec<Step> {
    let mut steps = Vec::new();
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
    steps
}

/// `points` without repeats, in their first order.
fn unique(points: Vec<(i32, i32)>) -> Vec<(i32, i32)> {
    let mut seen = BTreeSet::new();
    points.into_iter().filter(|p| seen.insert(*p)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::edit::tests::{block, consistent, data, ramp_east, sand_tile};
    use crate::editor::edit::{Doc, NEW_MIN_SIDE, check, new_map};
    use game_core::Relief;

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
    fn ore_is_refused_on_rock_and_mountain() {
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
    }

    #[test]
    fn any_terrain_painted_over_ore_clears_it_and_undo_brings_both_back() {
        for (before, painted) in [
            (Terrain::Sand, Terrain::Sand),
            (Terrain::Sand, Terrain::Dunes),
            (Terrain::Dunes, Terrain::Sand),
            (Terrain::Sand, Terrain::Rock),
            (Terrain::Dunes, Terrain::Mountain),
        ] {
            let d = data();
            let sand = sand_tile(&d);
            let mut doc = Doc::new(d);
            doc.apply(Op::Terrain {
                tiles: vec![sand],
                terrain: before,
            });
            doc.apply(Op::Ore {
                tiles: vec![sand],
                amount: 500,
            });
            let undos = doc.undo_count();
            assert!(doc.apply(Op::Terrain {
                tiles: vec![sand],
                terrain: painted,
            }));
            let tile = doc.data().map.get(sand.0, sand.1).unwrap();
            assert_eq!(
                (tile.terrain, tile.ore),
                (painted, 0),
                "{before:?} → {painted:?}"
            );
            check(doc.data()).expect("still a valid map");
            doc.undo();
            assert_eq!(doc.undo_count(), undos, "one undo");
            let tile = doc.data().map.get(sand.0, sand.1).unwrap();
            assert_eq!(
                (tile.terrain, tile.ore),
                (before, 500),
                "{before:?} → {painted:?}"
            );
        }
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
        use game_core::map::mapgen::{self, MapGenParams};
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
            game_setup::start_on_map(&d, 1, &rules).unwrap_or_else(|e| panic!("{w}x{h}: {e}"));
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
