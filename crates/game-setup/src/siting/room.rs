//! How much room a base has to grow ([`room`]).

use game_core::{Ai, AiConfig, BuildingKind, Item, PlayerId, Sketch, World};

use super::tiles::{footprint, ring};

/// [`room`] counts up to this many of each building the yard makes: a proper base, room for
/// the AI's build order (no kind more than twice) and as much again for the player.
pub(super) const ROOM_COPIES: usize = 4;

/// How many buildings `owner`, with its yard (`yard`) centred on `home`, can put up where the AI
/// would ([`Ai::find_site`]) with a free tile all round each, on a sketch of `world`: one of
/// each building the yard makes (walls aside, which go up side by side) in turn, round after
/// round, until one does not fit or [`ROOM_COPIES`] rounds are done. Some generated starts sit
/// on a rock patch with room for the yard and refinery but little else, where a base never
/// grows.
pub(crate) fn room(world: &World, owner: PlayerId, yard: BuildingKind, home: (i32, i32)) -> usize {
    room_on(&mut Sketch::new(world), owner, yard, home)
}

/// [`room`] on `sketch`, which is as it was again when done.
pub(crate) fn room_on(
    sketch: &mut Sketch,
    owner: PlayerId,
    yard: BuildingKind,
    home: (i32, i32),
) -> usize {
    let mark = sketch.mark();
    let ai = Ai::new(owner, AiConfig::default());
    let kinds = room_kinds(sketch.world(), yard);
    let rounds = core::iter::repeat_n(&kinds, ROOM_COPIES).flatten();
    let room = rounds
        .take_while(|&&kind| {
            ai.find_site(sketch.world(), kind, home)
                .is_some_and(|site| {
                    let size = footprint(sketch.world(), kind).expect("a building type");
                    let map = sketch.world().map();
                    let lane = ring(map, site, size).all(|(x, y)| !map.is_blocked(x, y));
                    lane && sketch.spawn_building(owner, kind, site).is_ok()
                })
        })
        .count();
    sketch.rewind(&mark);
    room
}

/// The buildings [`room`] fits: those the yard (`yard`) makes, walls aside.
fn room_kinds(world: &World, yard: BuildingKind) -> Vec<BuildingKind> {
    let rules = world.rules();
    (rules.made_at(yard).into_iter())
        .filter_map(|item| match item {
            Item::Building(kind) => Some(kind),
            Item::Unit(_) | Item::BaseLevel(_) => None,
        })
        .filter(|&kind| rules.building(kind).is_some_and(|t| !t.wall))
        .collect()
}

/// [`room`] for a base with room enough: [`ROOM_COPIES`] of each building.
pub(crate) fn full_room(world: &World, yard: BuildingKind) -> usize {
    ROOM_COPIES * room_kinds(world, yard).len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{rock_map, rules};

    #[test]
    fn open_rock_has_full_room_and_a_small_patch_little() {
        let mut world = World::new(rules(), rock_map(60, 60), 0);
        let yard = world.rules().building_kind("construction_yard").unwrap();
        world.spawn_building(PlayerId(0), yard, (29, 29)).unwrap();
        let full = full_room(&world, yard);
        assert!(full > 0 && full.is_multiple_of(ROOM_COPIES));
        assert_eq!(room(&world, PlayerId(0), yard, (30, 30)), full);
        let mut cramped = World::new(rules(), rock_map(5, 5), 0);
        cramped.spawn_building(PlayerId(0), yard, (1, 1)).unwrap();
        assert!(room(&cramped, PlayerId(0), yard, (2, 2)) < full / ROOM_COPIES);
    }
}
