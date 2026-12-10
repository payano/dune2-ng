//! Helpers the tests of this crate share.

use game_core::{Map, PlayerId, Rules, Terrain, World};

use crate::PLAYERS;
use crate::siting::{STEP_COST, field_drives, full_room, room, without_own_ore, world_map_bare};

pub(crate) fn rules() -> Rules {
    game_data::load_shipped_rules().expect("shipped data loads")
}

pub(crate) fn rock_map(width: i32, height: i32) -> Map {
    let mut map = Map::new(width, height);
    for y in 0..height {
        for x in 0..width {
            map.set_terrain(x, y, Terrain::Rock);
        }
    }
    map
}

/// Per player of `started`: `room` around its yard with the bases alone (the starting
/// units stand around the yards and leave later), and `full_room`.
pub(crate) fn bases_room(started: &World, seed: u64) -> Vec<(u8, usize, usize)> {
    // The map as set up (paved, perhaps), without the buildings.
    let mut world = World::new(started.rules().clone(), world_map_bare(started), seed);
    for b in started.buildings() {
        world.spawn_building(b.owner, b.kind, b.origin).unwrap();
    }
    (0..PLAYERS)
        .map(|player| {
            let owner = PlayerId(player);
            let yard = world.buildings().iter().find(|b| b.owner == owner).unwrap();
            let home = (
                yard.origin.0 + yard.size.0 / 2,
                yard.origin.1 + yard.size.1 / 2,
            );
            let full = full_room(&world, yard.kind);
            (player, room(&world, owner, yard.kind, home), full)
        })
        .collect()
}

/// Panics unless every player's nearest ore field by path is nearer its refinery than any
/// enemy's.
pub(crate) fn check_own_ore(world: &World, seed: u64) {
    let drives = field_drives(world);
    for (player, own) in &drives {
        let nearest = (0..own.len()).min_by_key(|&f| own[f]).unwrap();
        for (_, theirs) in drives.iter().filter(|(other, _)| other != player) {
            assert!(
                own[nearest] < theirs[nearest],
                "seed {seed}, player {}: nearest field {} steps from its refinery, {} from the enemy's",
                player.0,
                own[nearest] / STEP_COST,
                theirs[nearest] / STEP_COST
            );
        }
    }
    assert!(without_own_ore(world).is_empty(), "seed {seed}");
}
