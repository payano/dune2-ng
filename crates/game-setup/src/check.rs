//! The map editor's live checks on a map's start positions (M4-10), made with the start setup's
//! own code, so a map that passes them plays as the checks promise.
//!
//! On the map as it is: the file would load; there are enough starts for a game; every
//! walkable region apart from the largest (the main ground) is closed, so no ground unit gets
//! there or out ([`Pathfinder::region`]: plateaus without a ramp, pockets walled in by
//! mountains). Then the pieces are put up as [`start_on_map`](crate::start_on_map) puts them
//! up, on every start (a game plays the first [`PLAYERS`]): on a map of standard bases those
//! first, as the game adds them (`placed_bases`). For each start: its standard base, if it
//! has one, is whole (its yard fits and its refinery has a site); it has buildings at all;
//! its base has room to grow (`room`, as the generated starts are paved to have); its
//! harvesters reach ore, and the nearest field they reach is nearer this base than any other
//! (`without_own_ore`); it stands on the main ground; every building and unit the map places
//! for its player has a known type and fits where it stands.

use std::collections::BTreeMap;

use crate::bases::placed_bases;
use crate::pieces::spawn_placed_building;
use crate::siting::{field_drives, full_room, room, without_own_ore};
use crate::{BaseProblem, PLAYERS, PieceProblem, START_BUILDING, check_placed_unit};
use game_core::units::path::Pathfinder;
use game_core::{PlayerId, Rules, World};
use game_data::{MapData, MapError};

/// Something the checks found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Fewer starts than a game has players.
    TooFewStarts { have: usize, need: usize },
    /// The map file would be refused on loading, for this reason.
    File(MapError),
    /// This many walkable regions are cut off from the main ground.
    Closed(usize),
    /// The start's standard base is not whole.
    Base(BaseProblem),
    /// The map gives the start's player no buildings.
    NoBuildings,
    /// The base has room for only this many of the buildings of a full base.
    Cramped { room: usize, full: usize },
    /// The base's harvesters reach no ore.
    NoOre,
    /// The nearest ore the base reaches is as near another base, or nearer.
    OreNotOwn,
    /// The start is not on the main ground.
    CutOff,
    /// A building the map places for this start's player is left out of a game.
    Building {
        kind: String,
        at: (i32, i32),
        why: PieceProblem,
    },
    /// A unit the map places for this start's player is left out of a game.
    Unit {
        kind: String,
        at: (i32, i32),
        why: PieceProblem,
    },
}

impl Problem {
    /// Whether a game cannot start on the map while this lasts (at a played start, for the
    /// problems of a start).
    pub fn stops_play(&self) -> bool {
        matches!(
            self,
            Problem::TooFewStarts { .. }
                | Problem::File(_)
                | Problem::Base(_)
                | Problem::Building { .. }
                | Problem::Unit { .. }
        )
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Problem::TooFewStarts { have, need } => {
                write!(f, "{have} start positions: a game needs {need}")
            }
            Problem::File(why) => write!(f, "the map file would be refused: {why}"),
            Problem::Closed(1) => f.write_str("an area no ramp joins to the main ground"),
            Problem::Closed(n) => write!(f, "{n} areas no ramp joins to the main ground"),
            Problem::Base(problem) => problem.fmt(f),
            Problem::Cramped { room, full } => {
                write!(f, "room for {room} of the {full} buildings of a full base")
            }
            Problem::NoBuildings => {
                f.write_str("no buildings: its player has nothing to build with")
            }
            Problem::NoOre => f.write_str("its harvesters reach no ore"),
            Problem::OreNotOwn => f.write_str("its nearest ore is as near another base"),
            Problem::CutOff => f.write_str("cut off from the main ground: no ramp leads there"),
            Problem::Building { kind, at, why } | Problem::Unit { kind, at, why } => {
                write!(f, "{kind} at {at:?}: {why}")
            }
        }
    }
}

/// What the checks found on one start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartCheck {
    /// How many buildings its base has room for, and how many a full base has.
    pub room: Option<(usize, usize)>,
    pub problems: Vec<Problem>,
}

/// What the checks found on a map.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MapCheck {
    /// Problems of the map as a whole.
    pub problems: Vec<Problem>,
    /// One per start, in order.
    pub starts: Vec<StartCheck>,
    /// The tiles of every closed region, row by row; the regions in the order of their first
    /// tiles.
    pub closed: Vec<Vec<(i32, i32)>>,
}

impl MapCheck {
    /// Whether a game can start on the map: no problem stops play, at the map or at the
    /// starts a game plays.
    pub fn plays(&self) -> bool {
        let played = self.starts.iter().take(usize::from(PLAYERS));
        !(self.problems.iter())
            .chain(played.flat_map(|s| &s.problems))
            .any(Problem::stops_play)
    }

    /// Whether the checks found nothing at all.
    pub fn clean(&self) -> bool {
        self.problems.is_empty() && self.starts.iter().all(|s| s.problems.is_empty())
    }
}

/// Checks `data`'s starts (see the module docs) with `rules`, on a world seeded with `seed`.
pub fn check(data: &MapData, seed: u64, rules: &Rules) -> MapCheck {
    let mut out = MapCheck::default();
    let need = usize::from(PLAYERS);
    if data.starts.len() < need {
        out.problems.push(Problem::TooFewStarts {
            have: data.starts.len(),
            need,
        });
    }
    if let Err(error) = data.to_file().and_then(|file| file.to_data()) {
        out.problems.push(Problem::File(error));
    }

    let map = &data.map;
    let pathfinder = Pathfinder::new(map);
    let mut regions = BTreeMap::<u32, Vec<(i32, i32)>>::new();
    for y in 0..map.height() {
        for x in 0..map.width() {
            if let Some(region) = pathfinder.region(x, y) {
                regions.entry(region).or_default().push((x, y));
            }
        }
    }
    // The largest; on a tie, the one whose first tile comes first.
    let main = (regions.iter())
        .max_by_key(|(_, tiles)| (tiles.len(), std::cmp::Reverse((tiles[0].1, tiles[0].0))))
        .map(|(&region, _)| region);
    out.closed = (regions.into_iter())
        .filter(|&(region, _)| Some(region) != main)
        .map(|(_, tiles)| tiles)
        .collect();
    out.closed.sort_by_key(|tiles| (tiles[0].1, tiles[0].0));
    if !out.closed.is_empty() {
        out.problems.push(Problem::Closed(out.closed.len()));
    }

    let Some(yard) = rules.building_kind(START_BUILDING) else {
        return out;
    };
    let Ok(with) = placed_bases(data, seed, rules) else {
        return out;
    };
    let placed = &with.data;
    let mut world = World::new(rules.clone(), map.clone(), seed);
    let mut left_out = Vec::new();
    for building in &placed.buildings {
        if usize::from(building.player) < placed.starts.len()
            && let Err(why) = spawn_placed_building(&mut world, building)
        {
            left_out.push((building, why));
        }
    }
    let full = full_room(&world, yard);
    let short = without_own_ore(&world);
    let drives = field_drives(&world);
    for (player, &(x, y)) in (0..).zip(&placed.starts) {
        let owner = PlayerId(player);
        let mut problems: Vec<Problem> = (with.problems.iter())
            .filter(|(i, _)| *i == usize::from(player))
            .map(|&(_, problem)| Problem::Base(problem))
            .collect();
        let mut space = None;
        let has_buildings = world.buildings().iter().any(|b| b.owner == owner);
        // A broken standard base says enough: room and ore follow from a whole one.
        if has_buildings && problems.is_empty() {
            let n = room(&world, owner, yard, (x, y));
            space = Some((n, full));
            if n < full {
                problems.push(Problem::Cramped { room: n, full });
            }
            let reaches = (drives.iter())
                .find(|(p, _)| *p == owner)
                .is_some_and(|(_, d)| d.iter().any(|&d| d != u32::MAX));
            if !reaches {
                problems.push(Problem::NoOre);
            } else if short.contains(&owner) {
                problems.push(Problem::OreNotOwn);
            }
        } else if problems.is_empty() {
            problems.push(Problem::NoBuildings);
        }
        let region = pathfinder.region(x, y);
        if region.is_some() && region != main {
            problems.push(Problem::CutOff);
        }
        for (b, why) in left_out.iter().filter(|(b, _)| b.player == player) {
            problems.push(Problem::Building {
                kind: b.kind.clone(),
                at: b.at,
                why: why.clone(),
            });
        }
        for unit in placed.units.iter().filter(|u| u.player == player) {
            if let Err(why) = check_placed_unit(&world, unit) {
                problems.push(Problem::Unit {
                    kind: unit.kind.clone(),
                    at: unit.at,
                    why,
                });
            }
        }
        out.starts.push(StartCheck {
            room: space,
            problems,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::{Map, Relief, Terrain};

    fn rules() -> Rules {
        game_data::load_shipped_rules().expect("rules")
    }

    /// A flat sand map of `side`, a round rock pad of `pad` around each start and an ore
    /// field of radius 3 at each of `ore`.
    fn map(side: i32, starts: &[(i32, i32)], pad: i32, ore: &[(i32, i32)]) -> MapData {
        let mut map = Map::new(side, side);
        let disc = |c: (i32, i32), r: i32| {
            (c.1 - r..=c.1 + r)
                .flat_map(move |y| (c.0 - r..=c.0 + r).map(move |x| (x, y)))
                .filter(move |&(x, y)| (x - c.0).pow(2) + (y - c.1).pow(2) <= r * r)
        };
        for &s in starts {
            for (x, y) in disc(s, pad) {
                if map.in_bounds(x, y) {
                    map.set_terrain(x, y, Terrain::Rock);
                }
            }
        }
        for &o in ore {
            for (x, y) in disc(o, 3) {
                if map.get(x, y).is_some_and(|t| t.terrain == Terrain::Sand) {
                    map.set_ore(x, y, 600);
                }
            }
        }
        MapData::new(map, Relief::flat(side, side), starts.to_vec())
    }

    /// Two starts on wide pads in opposite corners of a 64-tile map, each with ore beside it.
    fn good() -> MapData {
        map(64, &[(14, 14), (49, 49)], 11, &[(27, 27), (36, 36)])
    }

    fn start_problems(found: &MapCheck, start: usize) -> &[Problem] {
        &found.starts[start].problems
    }

    #[test]
    fn a_good_map_passes_and_plays() {
        let data = good();
        let found = check(&data, 0, &rules());
        assert!(found.clean(), "{found:#?}");
        assert!(found.plays());
        assert!(found.closed.is_empty());
        let (room, full) = found.starts[0].room.unwrap();
        assert_eq!(room, full);
        assert!(crate::start_on_map(&data, 0, &rules()).is_ok());
    }

    #[test]
    fn too_few_starts_stop_play() {
        let mut data = good();
        data.starts.truncate(1);
        let found = check(&data, 0, &rules());
        assert!(
            found
                .problems
                .contains(&Problem::TooFewStarts { have: 1, need: 2 })
        );
        assert!(found.problems.iter().any(|p| matches!(p, Problem::File(_))));
        assert!(!found.plays());
    }

    #[test]
    fn a_yard_that_does_not_fit_stops_play() {
        // A pad of radius 0: only the start's own tile is rock.
        let data = map(64, &[(14, 14), (49, 49)], 0, &[(27, 27), (36, 36)]);
        let found = check(&data, 0, &rules());
        for start in 0..2 {
            assert!(
                matches!(
                    start_problems(&found, start),
                    [Problem::Base(BaseProblem::Yard(_))]
                ),
                "{found:#?}"
            );
        }
        assert!(!found.plays());
        // The game refuses the map for the same reason.
        let error = crate::start_on_map(&data, 0, &rules()).unwrap_err();
        assert!(error.to_string().contains("does not fit"), "{error}");
    }

    #[test]
    fn a_small_pad_is_cramped_but_plays() {
        let data = map(64, &[(14, 14), (49, 49)], 5, &[(27, 27), (36, 36)]);
        let found = check(&data, 0, &rules());
        let [Problem::Cramped { room, full }] = start_problems(&found, 0) else {
            panic!("{found:#?}");
        };
        assert!(room < full);
        assert!(found.plays());
        assert!(crate::start_on_map(&data, 0, &rules()).is_ok());
    }

    #[test]
    fn a_pad_with_no_site_for_the_refinery_stops_play() {
        let data = map(64, &[(14, 14), (49, 49)], 3, &[(27, 27), (36, 36)]);
        let found = check(&data, 0, &rules());
        assert_eq!(
            start_problems(&found, 0),
            [Problem::Base(BaseProblem::Refinery)]
        );
        assert!(!found.plays());
        let error = crate::start_on_map(&data, 0, &rules()).unwrap_err();
        assert!(
            error.to_string().contains("no site for the refinery"),
            "{error}"
        );
    }

    #[test]
    fn a_start_without_ore_of_its_own_is_flagged() {
        // Both fields beside player 1: player 0's nearest ore is player 1's.
        let data = map(64, &[(14, 14), (49, 49)], 11, &[(38, 38), (52, 36)]);
        let found = check(&data, 0, &rules());
        assert_eq!(start_problems(&found, 0), [Problem::OreNotOwn]);
        assert!(start_problems(&found, 1).is_empty(), "{found:#?}");
        assert!(found.plays());
        // No ore at all.
        let data = map(64, &[(14, 14), (49, 49)], 11, &[]);
        let found = check(&data, 0, &rules());
        assert_eq!(start_problems(&found, 0), [Problem::NoOre]);
        assert_eq!(start_problems(&found, 1), [Problem::NoOre]);
    }

    #[test]
    fn a_plateau_without_a_ramp_is_closed_and_its_start_cut_off() {
        let mut data = good();
        // Player 1's corner raised a level: a plateau with no way down.
        for y in 36..64 {
            for x in 36..64 {
                data.relief.set_level(x, y, 1);
            }
        }
        data.relief.write_corners(&mut data.map);
        let found = check(&data, 0, &rules());
        assert!(found.problems.contains(&Problem::Closed(1)), "{found:#?}");
        assert!(found.closed[0].contains(&(49, 49)));
        assert!(!found.closed[0].contains(&(14, 14)));
        assert!(start_problems(&found, 1).contains(&Problem::CutOff));
        assert!(!start_problems(&found, 0).contains(&Problem::CutOff));

        // A ramp down its west cliff joins it again.
        let ramp = data.relief.ramp((36, 50), (-1, 0));
        data.relief.check_new_ramp(&ramp).expect("the ramp fits");
        data.relief.set_ramps(vec![ramp]);
        data.relief.write_corners(&mut data.map);
        let found = check(&data, 0, &rules());
        assert!(found.closed.is_empty(), "{found:#?}");
        assert!(!start_problems(&found, 1).contains(&Problem::CutOff));
    }

    #[test]
    fn checks_cover_every_start_but_only_the_played_ones_stop_play() {
        let mut data = good();
        // A third start on a single rock tile: no yard fits, but a game plays only two.
        data.map.set_terrain(5, 58, Terrain::Rock);
        data.starts.push((5, 58));
        let found = check(&data, 0, &rules());
        assert_eq!(found.starts.len(), 3);
        assert!(matches!(
            start_problems(&found, 2),
            [Problem::Base(BaseProblem::Yard(_))]
        ));
        assert!(found.problems.is_empty(), "{found:#?}");
        assert!(found.plays());
        // On sand the file itself is refused.
        data.map.set_terrain(5, 58, Terrain::Sand);
        let found = check(&data, 0, &rules());
        assert!(found.problems.iter().any(|p| matches!(p, Problem::File(_))));
        assert!(!found.plays());
    }

    #[test]
    fn generated_starts_pass() {
        let rules = rules();
        for seed in 0..3 {
            let data = crate::start_map(seed, &rules).expect("a map");
            let found = check(&data, seed, &rules);
            assert!(found.plays(), "seed {seed}: {found:#?}");
            for start in &found.starts {
                assert!(
                    !start.problems.iter().any(|p| matches!(p, Problem::Base(_))),
                    "seed {seed}: {found:#?}"
                );
            }
        }
    }

    #[test]
    fn the_editors_new_maps_pass() {
        let rules = rules();
        for (w, h) in [(48, 48), (64, 64), (128, 96), (48, 160)] {
            let data = crate::blank::new_map(w, h);
            let found = check(&data, 0, &rules);
            assert!(found.clean(), "{w}x{h}: {found:#?}");
        }
    }

    #[test]
    fn placed_pieces_that_would_be_left_out_are_problems_of_their_start() {
        use game_data::map_file::Placed;
        let mut data = crate::blank::new_map(64, 64);
        data.starts.push((16, 47));
        data.buildings = vec![
            Placed::new(0, "power_plant", (19, 11)),
            Placed::new(1, "factory", (30, 30)),
            Placed::new(2, "castle", (16, 40)),
        ];
        data.units = vec![Placed::new(0, "tank", (16, 16))];
        let found = check(&data, 1, &rules());
        let names = |i: usize| -> Vec<String> {
            found.starts[i]
                .problems
                .iter()
                .map(ToString::to_string)
                .collect()
        };
        assert_eq!(names(0), ["tank at (16, 16): not on open ground"]);
        assert!(
            names(1)
                .iter()
                .any(|p| p.starts_with("factory at (30, 30): does not fit")),
            "{:?}",
            names(1)
        );
        assert!(
            names(2).iter().any(|p| p.contains("castle")),
            "{:?}",
            names(2)
        );
        assert!(!found.plays());
        // Without the third start (not on rock) and what does not fit: it plays.
        data.starts.pop();
        data.buildings.truncate(1);
        data.units.clear();
        let found = check(&data, 1, &rules());
        assert!(found.plays(), "{found:#?}");
    }

    #[test]
    fn a_player_without_buildings_is_flagged_but_plays() {
        use game_data::StartBases;
        use game_data::map_file::Placed;
        let mut data = crate::standard_bases(&good(), &[], 0, &rules());
        assert_eq!(data.bases, StartBases::Placed);
        // Player 1's buildings taken away; its units stay.
        data.buildings.retain(|b| b.player == 0);
        let found = check(&data, 0, &rules());
        assert!(start_problems(&found, 0).is_empty(), "{found:#?}");
        assert_eq!(start_problems(&found, 1), [Problem::NoBuildings]);
        assert!(found.plays());
        // A yard placed where it does not fit is a problem of its own.
        data.buildings.push(Placed::new(1, START_BUILDING, (0, 0)));
        let found = check(&data, 0, &rules());
        assert!(
            matches!(
                start_problems(&found, 1),
                [Problem::NoBuildings, Problem::Building { .. }]
            ),
            "{found:#?}"
        );
        assert!(!found.plays());
    }
}
