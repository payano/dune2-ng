//! Starting worlds on a map file ([`start_on_map`]): the bases the map gives each player; and
//! the map editor's world on one ([`editor_world`]).

use game_core::{FxVec, PlayerId, Rules, World};
use game_data::map_file::Placed;
use game_data::{MapData, StartBases};

use crate::bases::{add_standard_bases, placed_bases};
use crate::pieces::spawn_placed_building;
use crate::{Note, PLAYERS, START_CREDITS, StartError, Started, check_placed_unit};

/// Builds the starting world on a loaded map (`--map`), with the simulation seeded by `seed`,
/// for the first [`PLAYERS`] of `data.starts`: the buildings and then the units the map places
/// for those players, and their starting credits. On a map of [`StartBases::Standard`] each of
/// them first gets its standard base around its start: a construction yard centred on it,
/// then a refinery beside it toward its own ore (ore nearer its start than any other, as a
/// generated start places it) unless the map places one, and the starting group as on a
/// generated map unless the map places units. Nothing is moved or paved: the map is as its
/// maker left it. Buildings and units placed for starts not played are left out.
///
/// # Errors
/// Too few starts, a placed building or unit of an unknown type or that does not fit, or (for
/// standard bases) a yard that does not fit on its start or no site for a refinery, each
/// naming the player and where.
pub fn start_on_map(data: &MapData, seed: u64, rules: &Rules) -> Result<Started, StartError> {
    let players = usize::from(PLAYERS);
    if data.starts.len() < players {
        return Err(StartError::TooFewStarts {
            have: data.starts.len(),
        });
    }
    let mut notes = Vec::new();
    if data.starts.len() > players {
        notes.push(Note::StartsUnplayed {
            starts: data.starts.len(),
        });
    }
    let played = |p: &&Placed| p.player < PLAYERS;
    let data = MapData {
        starts: data.starts[..players].to_vec(),
        buildings: data.buildings.iter().filter(played).cloned().collect(),
        units: data.units.iter().filter(played).cloned().collect(),
        ..data.clone()
    };
    let with = match data.bases {
        StartBases::Placed => None,
        StartBases::Standard => {
            let all: Vec<usize> = (0..players).collect();
            Some(add_standard_bases(&data, &all, seed, rules)?)
        }
    };
    let (data, problems) = match with {
        Some(with) => {
            notes.extend(with.notes);
            (with.data, with.problems)
        }
        None => (data, Vec::new()),
    };
    let world = spawn_pieces(&data, seed, rules)?;
    if let Some(&(i, problem)) = problems.first() {
        return Err(StartError::Base {
            player: u8::try_from(i).expect("a played start"),
            start: data.starts[i],
            problem,
        });
    }
    Ok(Started { world, notes })
}

/// The world on `data` (whose starts are all played) with every placed building in order,
/// then each player's credits and its placed units, player 0 first.
fn spawn_pieces(data: &MapData, seed: u64, rules: &Rules) -> Result<World, StartError> {
    let mut world = World::new(rules.clone(), data.map.clone(), seed);
    let piece_error = |piece: &Placed, problem| StartError::Piece {
        player: piece.player,
        kind: piece.kind.clone(),
        at: piece.at,
        problem,
    };
    for building in &data.buildings {
        spawn_placed_building(&mut world, building).map_err(|p| piece_error(building, p))?;
    }
    for player in (0..PLAYERS).take(data.starts.len()) {
        let owner = PlayerId(player);
        world.set_credits(owner, START_CREDITS);
        for unit in data.units.iter().filter(|u| u.player == player) {
            let kind = check_placed_unit(&world, unit).map_err(|p| piece_error(unit, p))?;
            world.spawn_unit(owner, kind, FxVec::tile_center(unit.at.0, unit.at.1));
        }
    }
    Ok(world)
}

/// The map editor's world on `data`: never stepped, with what the map puts on it so the editor
/// draws it: every placed building that fits (all players' starts, played or not) and every
/// placed unit on open ground. On a map of [`StartBases::Standard`], with the standard bases
/// as a game sets them up.
pub fn editor_world(data: &MapData, seed: u64, rules: &Rules) -> World {
    let placed = placed_bases(data, seed, rules).map(|with| with.data);
    let data = placed.as_ref().unwrap_or(data);
    let mut world = World::new(rules.clone(), data.map.clone(), seed);
    let has_start = |p: &&Placed| usize::from(p.player) < data.starts.len();
    for building in data.buildings.iter().filter(has_start) {
        // One that does not fit is left out of the drawing: the checks say why.
        let _ = spawn_placed_building(&mut world, building);
    }
    for unit in data.units.iter().filter(has_start) {
        if let Ok(kind) = check_placed_unit(&world, unit) {
            let at = FxVec::tile_center(unit.at.0, unit.at.1);
            world.spawn_unit(PlayerId(unit.player), kind, at);
        }
    }
    world
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{bases_room, check_own_ore, rock_map, rules};
    use crate::{
        GROUP, START_BUILDING, START_REFINERY, blank, next_seed, standard_bases, start, start_map,
    };
    use game_core::BuildingKind;

    #[test]
    fn a_saved_map_plays_with_the_same_bases() {
        // M4-05: a generated start saved as a map file and played from it puts every yard on
        // the same tiles, and the bases pass the start checks: room to grow and ore of their own.
        let mut seeds: Vec<u64> = (0..6).collect();
        seeds.extend(std::iter::successors(Some(next_seed(0)), |&s| Some(next_seed(s))).take(6));
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let rules = rules();
        std::thread::scope(|scope| {
            for chunk in seeds.chunks(seeds.len().div_ceil(threads)) {
                let rules = &rules;
                scope.spawn(move || {
                    for &seed in chunk {
                        let data = start_map(seed, rules).unwrap();
                        let text = data.to_text().unwrap();
                        let loaded = game_data::map_file::map_from_str(&text).unwrap();
                        assert!(loaded == data, "seed {seed:#x}: the file changed the map");
                        let world = start_on_map(&loaded, seed, rules).unwrap().world;
                        let generated = start(seed, rules).world;
                        check_loaded_start(&world, &format!("seed {seed:#x}"));
                        let yards = |w: &World| {
                            let mut yards: Vec<_> = (w.buildings().iter())
                                .filter(|b| b.kind == BuildingKind(0))
                                .map(|b| (b.owner, b.origin))
                                .collect();
                            yards.sort_unstable();
                            yards
                        };
                        assert_eq!(yards(&world), yards(&generated), "seed {seed:#x}");
                    }
                });
            }
        });
    }

    /// Panics unless every player of `world`, started on a loaded map, has a yard, a
    /// refinery, its credits and group, room to grow and ore of its own.
    fn check_loaded_start(world: &World, what: &str) {
        let yard = world.rules().building_kind(START_BUILDING).unwrap();
        let refinery = world.rules().building_kind(START_REFINERY).unwrap();
        for player in 0..PLAYERS {
            let owner = PlayerId(player);
            let kinds: Vec<BuildingKind> = (world.buildings().iter())
                .filter(|b| b.owner == owner)
                .map(|b| b.kind)
                .collect();
            assert_eq!(kinds, [yard, refinery], "{what}, player {player}");
            assert_eq!(world.credits(owner), START_CREDITS);
            let units = world.units().iter().filter(|u| u.owner == owner).count();
            assert_eq!(units, GROUP.len(), "{what}, player {player}");
        }
        for (player, room, full) in bases_room(world, 0) {
            assert!(
                room >= full,
                "{what}, player {player}: room for {room} of {full}"
            );
        }
        check_own_ore(world, 0);
    }

    #[test]
    fn the_shipped_maps_play() {
        let dir = game_data::find_data_dir().unwrap().join("../maps");
        let mut paths: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|e| e == "ron"))
            .collect();
        paths.sort();
        assert!(!paths.is_empty(), "no maps in {}", dir.display());
        for path in paths {
            let data = game_data::load_map(&path).unwrap_or_else(|e| panic!("{e}"));
            let world = start_on_map(&data, 0, &rules())
                .unwrap_or_else(|e| panic!("{e}"))
                .world;
            check_loaded_start(&world, &path.display().to_string());
        }
    }

    #[test]
    fn a_loaded_map_names_the_start_that_does_not_work() {
        let data = |starts| MapData::new(rock_map(40, 20), game_core::Relief::flat(40, 20), starts);
        let world = start_on_map(&data(vec![(10, 10), (30, 10)]), 0, &rules())
            .unwrap()
            .world;
        let yards: Vec<_> = (world.buildings().iter())
            .filter(|b| b.kind == BuildingKind(0))
            .map(|b| {
                (
                    b.owner,
                    b.origin.0 + b.size.0 / 2,
                    b.origin.1 + b.size.1 / 2,
                )
            })
            .collect();
        assert_eq!(yards, [(PlayerId(0), 10, 10), (PlayerId(1), 30, 10)]);
        let error = start_on_map(&data(vec![(10, 10), (39, 10)]), 0, &rules())
            .unwrap_err()
            .to_string();
        assert!(error.contains("player 1's start (39, 10)"), "{error}");
        assert!(error.contains("off the map"), "{error}");
        let error = start_on_map(&data(vec![(10, 10), (11, 10)]), 0, &rules())
            .unwrap_err()
            .to_string();
        assert!(error.contains("player 1's start (11, 10)"), "{error}");
        let error = start_on_map(&data(vec![(10, 10)]), 0, &rules())
            .unwrap_err()
            .to_string();
        assert!(error.contains("1 start positions"), "{error}");
    }

    /// A new 64×64 editor map: starts (16, 16) and (47, 47) on rock pads of radius 10.
    fn pads() -> MapData {
        blank::new_map(64, 64)
    }

    fn kinds(world: &World, owner: u8) -> (Vec<String>, Vec<String>) {
        let rules = world.rules();
        let buildings = (world.buildings().iter())
            .filter(|b| b.owner == PlayerId(owner))
            .map(|b| rules.building(b.kind).unwrap().name.clone())
            .collect();
        let units = (world.units().iter())
            .filter(|u| u.owner == PlayerId(owner))
            .map(|u| rules.unit(u.kind).unwrap().name.clone())
            .collect();
        (buildings, units)
    }

    #[test]
    fn placed_buildings_and_units_start_the_game() {
        let mut data = pads();
        data.buildings = vec![
            Placed::new(0, "power_plant", (19, 12)),
            Placed::new(0, "refinery", (12, 19)),
            Placed::new(0, "gun_turret", (20, 20)),
            Placed::new(1, "factory", (50, 44)),
        ];
        data.units = vec![
            Placed::new(0, "tank", (22, 16)),
            Placed::new(0, "harvester", (16, 22)),
        ];
        let world = start_on_map(&data, 1, &rules()).expect("plays").world;
        let (b0, u0) = kinds(&world, 0);
        // The yard on the start, then the placed buildings; the placed refinery is the only one.
        assert_eq!(
            b0,
            ["construction_yard", "power_plant", "refinery", "gun_turret"]
        );
        let refinery =
            (world.buildings().iter()).find(|b| b.owner == PlayerId(0) && b.origin == (12, 19));
        assert!(refinery.is_some());
        // Its placed units instead of the starting group.
        assert_eq!(u0, ["tank", "harvester"]);
        let tank = world
            .units()
            .iter()
            .find(|u| u.owner == PlayerId(0))
            .unwrap();
        assert_eq!(tank.pos, FxVec::tile_center(22, 16));
        // Player 1: the yard, its factory and a refinery of its own; the usual group.
        let (b1, u1) = kinds(&world, 1);
        assert_eq!(b1, ["construction_yard", "factory", "refinery"]);
        assert_eq!(u1, GROUP);
    }

    #[test]
    fn a_map_without_placed_pieces_starts_as_before() {
        let data = pads();
        let world = start_on_map(&data, 1, &rules()).expect("plays").world;
        for player in 0..PLAYERS {
            let (b, u) = kinds(&world, player);
            assert_eq!(b, ["construction_yard", "refinery"]);
            assert_eq!(u, GROUP);
        }
    }

    #[test]
    fn standard_bases_placed_as_pieces_play_the_same_game() {
        // #64: the editor turns standard bases into placed pieces; the game they start must be
        // the one the standard bases start, to the last bit.
        let mut with_pieces = pads();
        with_pieces.buildings = vec![
            Placed::new(0, "power_plant", (19, 12)),
            Placed::new(1, "factory", (50, 44)),
        ];
        with_pieces.units = vec![Placed::new(0, "tank", (22, 16))];
        for data in [pads(), with_pieces, start_map(3, &rules()).unwrap()] {
            let placed = standard_bases(&data, &[0, 1], 1, &rules());
            assert_eq!(placed.bases, StartBases::Placed);
            let text = placed.to_text().unwrap();
            let loaded = game_data::map_file::map_from_str(&text).unwrap();
            let standard = start_on_map(&data, 1, &rules()).expect("plays").world;
            let pieces = start_on_map(&loaded, 1, &rules()).expect("plays").world;
            assert_eq!(pieces.checksum(), standard.checksum());
        }
    }

    #[test]
    fn placed_bases_are_all_a_player_starts_with() {
        let mut data = pads();
        data.bases = StartBases::Placed;
        // Player 0: a factory instead of a yard, no units; player 1: a yard and one tank.
        data.buildings = vec![
            Placed::new(0, "factory", (14, 14)),
            Placed::new(1, START_BUILDING, (46, 46)),
        ];
        data.units = vec![Placed::new(1, "tank", (40, 47))];
        let world = start_on_map(&data, 1, &rules()).expect("plays").world;
        assert_eq!(kinds(&world, 0), (vec!["factory".to_owned()], vec![]));
        assert_eq!(
            kinds(&world, 1),
            (vec![START_BUILDING.to_owned()], vec!["tank".to_owned()])
        );
        assert_eq!(world.credits(PlayerId(0)), START_CREDITS);
        // Nothing at all is a map too.
        data.buildings.clear();
        data.units.clear();
        let world = start_on_map(&data, 1, &rules()).expect("plays").world;
        assert!(world.buildings().is_empty() && world.units().is_empty());
    }

    #[test]
    fn placed_pieces_that_do_not_fit_or_are_unknown_stop_the_game() {
        let refused = |buildings: Vec<Placed>, units: Vec<Placed>| {
            let mut data = pads();
            data.buildings = buildings;
            data.units = units;
            start_on_map(&data, 1, &rules()).unwrap_err().to_string()
        };
        // On the yard.
        let error = refused(vec![Placed::new(0, "power_plant", (16, 16))], vec![]);
        assert!(
            error.contains("player 0's power_plant at (16, 16): does not fit"),
            "{error}"
        );
        // Off the rock pad.
        let error = refused(vec![Placed::new(1, "factory", (30, 30))], vec![]);
        assert!(error.contains("needs flat rock"), "{error}");
        let error = refused(vec![Placed::new(0, "castle", (20, 20))], vec![]);
        assert!(
            error.contains("castle") && error.contains("no such type"),
            "{error}"
        );
        let error = refused(vec![], vec![Placed::new(1, "tank", (47, 47))]);
        assert!(
            error.contains("player 1's tank at (47, 47): not on open ground"),
            "{error}"
        );
        let error = refused(vec![], vec![Placed::new(1, "walker", (40, 40))]);
        assert!(error.contains("no such type"), "{error}");
    }

    #[test]
    fn pieces_of_starts_not_played_are_left_out() {
        let mut data = pads();
        data.starts.push((16, 47));
        data.buildings = vec![Placed::new(2, "castle", (0, 0))];
        data.units = vec![Placed::new(2, "tank", (16, 40))];
        let world = start_on_map(&data, 1, &rules()).expect("plays").world;
        assert!(world.buildings().iter().all(|b| b.owner.0 < PLAYERS));
        assert!(world.units().iter().all(|u| u.owner.0 < PLAYERS));
    }

    #[test]
    fn the_editor_world_holds_the_standard_bases_and_what_is_placed() {
        let mut data = pads();
        data.buildings = vec![
            Placed::new(0, "power_plant", (19, 12)),
            // Does not fit: left out of the drawing, the checks say why.
            Placed::new(1, "factory", (30, 30)),
        ];
        data.units = vec![
            Placed::new(1, "tank", (40, 47)),
            Placed::new(0, "tank", (16, 16)),
        ];
        let world = editor_world(&data, 1, &rules());
        let (b0, u0) = kinds(&world, 0);
        let (b1, u1) = kinds(&world, 1);
        assert_eq!(b0, ["construction_yard", "power_plant", "refinery"]);
        assert_eq!(b1, ["construction_yard", "refinery"]);
        // Player 0 has a unit placed, so no group; it stands on the yard and is left out.
        assert!(u0.is_empty(), "the tank on the yard is left out");
        assert_eq!(u1, ["tank"]);
        assert_eq!(world.tick(), 0);
        // On placed bases, only what is placed.
        data.bases = StartBases::Placed;
        let world = editor_world(&data, 1, &rules());
        assert_eq!(kinds(&world, 0).0, ["power_plant"]);
        assert!(kinds(&world, 1).0.is_empty());
    }
}
