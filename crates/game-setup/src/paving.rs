//! Rock grown around a construction yard that lacks room for a proper base: on a generated
//! map for every cramped base ([`pave_cramped_bases`]), in the editor for the start just
//! placed ([`room_to_build`]).

use game_core::{Map, PlayerId, Rules, Sketch, Terrain, World, tile_distance_sq};
use game_data::MapData;

use crate::bases::{BaseProblem, build_start_bases};
use crate::siting::{full_room, room, room_on};
use crate::{Note, START_BUILDING, START_REFINERY};
use game_data::StartBases;

/// How far around a cramped yard's centre [`pave_until`] turns sand into rock at most, in tiles:
/// as far as `Ai::find_site` looks for sites.
const PAVE_RADIUS: i32 = game_core::ai::SITE_RADIUS;

/// How near ore [`pave`] leaves sand alone, in tiles (as the generator keeps rock clear of
/// ore), so ore fields keep their sandy rim and buildings stay off the harvesters' way.
const PAVE_ORE_GAP: i32 = 2;

/// `map` (the one `world` was set up on, before any building) with rock grown around every
/// yard of `world` that lacks room for a proper base ([`room`] under [`full_room`],
/// [`pave_until`]). `None` if every base
/// already has room. Each paved base goes to `notes`.
pub(crate) fn pave_cramped_bases(
    world: &World,
    mut map: Map,
    seed: u64,
    notes: &mut Vec<Note>,
) -> Option<Map> {
    let yard_kind = world.rules().building_kind(START_BUILDING)?;
    let full = full_room(world, yard_kind);
    let mut paved = false;
    for yard in world.buildings().iter().filter(|b| b.kind == yard_kind) {
        let home = (
            yard.origin.0 + yard.size.0 / 2,
            yard.origin.1 + yard.size.1 / 2,
        );
        let has_room =
            |map: &Map| room_on(&mut bases(world, map, seed), yard.owner, yard_kind, home) >= full;
        if pave_until(&mut map, home, has_room) {
            notes.push(Note::Paved {
                player: yard.owner,
                at: home,
            });
            paved = true;
        }
    }
    paved.then_some(map)
}

/// The tiles of `data`'s map that become rock so that the base on start `start` (an index
/// into its starts) has room to build, as a generated map's cramped bases get it: flat sand
/// and dunes without ore within a couple of tiles, in a circle about the start as small as
/// gives the room. Room is measured as the editor's checks measure it
/// ([`check`](crate::check::check)), on the standard base this start gets (yard and refinery)
/// among the placed buildings (on a map of standard bases, among every start's standard base).
/// Empty if the base has room already or its yard does not fit; `seed` is the one the map is
/// played with.
pub fn room_to_build(data: &MapData, start: usize, seed: u64, rules: &Rules) -> Vec<(i32, i32)> {
    let Some(&home) = data.starts.get(start) else {
        return Vec::new();
    };
    let Ok(player) = u8::try_from(start) else {
        return Vec::new();
    };
    let Some(yard) = rules.building_kind(START_BUILDING) else {
        return Vec::new();
    };
    let refinery = rules.building_kind(START_REFINERY);
    // On placed bases only this start's standard base is built; the others stand as placed.
    let based: Vec<usize> = match data.bases {
        StartBases::Placed => vec![start],
        StartBases::Standard => (0..data.starts.len()).collect(),
    };
    let has_room = |map: &Map| {
        let mut world = World::new(rules.clone(), map.clone(), seed);
        let setup = build_start_bases(
            &mut world,
            &data.starts,
            &based,
            &data.buildings,
            yard,
            refinery,
        );
        match setup.problems.iter().find(|(i, _)| *i == start) {
            // A yard that does not fit is not this function's to mend: nothing to grow around.
            Some((_, BaseProblem::Yard(_))) => true,
            Some((_, BaseProblem::Refinery)) => false,
            None => room(&world, PlayerId(player), yard, home) >= full_room(&world, yard),
        }
    };
    let mut map = data.map.clone();
    if !pave_until(&mut map, home, has_room) {
        return Vec::new();
    }
    (0..map.height())
        .flat_map(|y| (0..map.width()).map(move |x| (x, y)))
        .filter(|&(x, y)| map.get(x, y) != data.map.get(x, y))
        .collect()
}

/// Grows rock on `map` about `home` unless it `has_room` already: flat sand and dunes without
/// ore within [`PAVE_ORE_GAP`] tiles become rock in a circle, widened a tile at a time up to
/// [`PAVE_RADIUS`] until it has room. Whether it paved anything: a base paved as far as it
/// goes in an earlier round, and still cramped, gets nothing more.
fn pave_until(map: &mut Map, home: (i32, i32), has_room: impl Fn(&Map) -> bool) -> bool {
    if has_room(map) {
        return false;
    }
    let mut paved = false;
    for radius in 1..=PAVE_RADIUS {
        // Only a radius that turned a tile asks again: the room is the same otherwise.
        if pave(map, home, radius) {
            paved = true;
            if has_room(map) {
                break;
            }
        }
    }
    paved
}

/// The buildings of `world` alone on `map`, on a sketch (room needs no more): the starting
/// units stand around the yards and leave later, so they take no room.
fn bases(world: &World, map: &Map, seed: u64) -> Sketch {
    let mut bare = Sketch::new(&World::new(world.rules().clone(), map.clone(), seed));
    for b in world.buildings() {
        // Placed before on this ground, and rock stays rock.
        let _ = bare.spawn_building(b.owner, b.kind, b.origin);
    }
    bare
}

/// Turns the flat sand and dunes of `map` within `radius` tiles of `centre`, and without ore
/// within [`PAVE_ORE_GAP`] tiles, into rock. Whether any tile turned.
fn pave(map: &mut Map, centre: (i32, i32), radius: i32) -> bool {
    let mut paved = false;
    for y in centre.1 - radius..=centre.1 + radius {
        for x in centre.0 - radius..=centre.0 + radius {
            let sandy = map
                .get(x, y)
                .is_some_and(|t| matches!(t.terrain, Terrain::Sand | Terrain::Dunes));
            let near_ore = (-PAVE_ORE_GAP..=PAVE_ORE_GAP).any(|dy| {
                (-PAVE_ORE_GAP..=PAVE_ORE_GAP)
                    .any(|dx| map.get(x + dx, y + dy).is_some_and(|t| t.ore > 0))
            });
            if tile_distance_sq((x, y), centre) <= radius * radius
                && sandy
                && map.slope(x, y) == Some(0)
                && !near_ore
            {
                map.set_terrain(x, y, Terrain::Rock);
                paved = true;
            }
        }
    }
    paved
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::Relief;

    fn test_rules() -> Rules {
        game_data::load_shipped_rules().expect("shipped data loads")
    }

    /// A blank 64×64 sand map with starts on 3×3 rock pads at `starts`.
    fn padded(starts: &[(i32, i32)]) -> MapData {
        let mut map = Map::new(64, 64);
        for &(sx, sy) in starts {
            for (x, y) in (sx - 1..=sx + 1).flat_map(|x| (sy - 1..=sy + 1).map(move |y| (x, y))) {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        MapData::new(map, Relief::flat(64, 64), starts.to_vec())
    }

    #[test]
    fn a_yard_on_a_bare_pad_gets_rock_to_build_on() {
        let rules = test_rules();
        let mut data = padded(&[(20, 20), (44, 44)]);
        let rock = room_to_build(&data, 0, 1, &rules);
        assert!(rock.len() > 9, "{} tiles", rock.len());
        assert!(
            rock.iter()
                .all(|&t| tile_distance_sq(t, (20, 20)) <= PAVE_RADIUS.pow(2))
        );
        assert!(!rock.contains(&(20, 20)), "the pad is rock already");
        // With that rock laid the base has its room, as the checks measure it.
        for &(x, y) in &rock {
            data.map.set_terrain(x, y, Terrain::Rock);
        }
        assert_eq!(room_to_build(&data, 0, 1, &rules), []);
        let found = crate::check::check(&data, 1, &rules);
        let (have, full) = found.starts[0].room.expect("a base");
        assert!(have >= full, "room {have}/{full}");
    }

    #[test]
    fn a_start_without_a_yard_lays_nothing() {
        let rules = test_rules();
        let data = padded(&[(20, 20)]);
        assert_eq!(room_to_build(&data, 1, 1, &rules), []);
        // Its yard on sand: not this function's to mend.
        let mut sand = data.clone();
        sand.map.set_terrain(20, 20, Terrain::Sand);
        assert_eq!(room_to_build(&sand, 0, 1, &rules), []);
    }

    #[test]
    fn paving_keeps_off_ore_and_its_rim() {
        let mut map = Map::new(32, 32);
        map.set_ore(10, 10, 100);
        assert!(pave(&mut map, (10, 10), 5));
        assert!(!pave(&mut map, (10, 10), 5), "nothing more to turn");
        assert_eq!(map.get(10, 12).map(|t| t.terrain), Some(Terrain::Sand));
        assert_eq!(map.get(10, 13).map(|t| t.terrain), Some(Terrain::Rock));
        assert_eq!(map.get(10, 16).map(|t| t.terrain), Some(Terrain::Sand));
    }
}
