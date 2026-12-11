//! Siting the bases on a generated map: each player's yard and refinery where its own ore is a
//! short drive away and there is room to grow, and the starting units around them (rock grown
//! around bases that lack room is `paving`). Also the ore and room measures the editor's checks
//! use.

mod base;
mod group;
mod ore;
mod reach;
mod room;
mod tiles;

use game_core::{Map, PlayerId, World};

use crate::{Note, PLAYERS, START_BUILDING, START_CREDITS, START_REFINERY};
use base::place_base;

#[cfg(test)]
pub(crate) use base::STEP_COST;
pub(crate) use base::place_refinery;
pub(crate) use group::spawn_group;
pub(crate) use ore::{field_drives, home_tile, without_own_ore};
pub(crate) use room::{full_room, room, room_on};
pub(crate) use tiles::{distance_sq, footprint};

/// How far west (player 0) and east (player 1) of the map centre the bases are sought, in
/// tiles.
const BASE_OFFSET: i32 = 10;

/// The map of `world` without its buildings: the ground it was set up on.
pub(crate) fn world_map_bare(world: &World) -> Map {
    let mut map = world.map().clone();
    for y in 0..map.height() {
        for x in 0..map.width() {
            map.set_blocked(x, y, false);
        }
    }
    map
}

/// Gives every player a base on its own side of the map centre ([`place_base`]): a
/// construction yard near its side point but where ore is a short drive away, and a refinery
/// beside it toward that ore. Then starting credits and its group of units on the open tiles
/// nearest the yard from which they can drive to the refinery (or around the side point if
/// there is no base).
///
/// Players are set up in turn, each base placed knowing the ones before it. If that leaves a
/// player whose nearest ore field is nearer an enemy base than its own ([`without_own_ore`]),
/// the setup starts over with those players placed last, so they pick their sites knowing
/// where the enemy stands; the second setup is kept if every player then has ore of its own.
/// What is worth telling goes to `notes`.
pub(crate) fn set_up_players(world: &mut World, notes: &mut Vec<Note>) {
    let fresh = world.clone();
    let order: Vec<u8> = (0..PLAYERS).collect();
    let mut told = Vec::new();
    set_up_in_order(world, &order, &mut told);
    let short = without_own_ore(world);
    if short.is_empty() {
        notes.append(&mut told);
        return;
    }
    let (mut last, mut first): (Vec<u8>, Vec<u8>) = order
        .into_iter()
        .partition(|&p| short.contains(&PlayerId(p)));
    first.append(&mut last);
    let mut retry = fresh;
    let mut retold = Vec::new();
    set_up_in_order(&mut retry, &first, &mut retold);
    if without_own_ore(&retry).is_empty() {
        *world = retry;
        notes.append(&mut retold);
        notes.push(Note::Reordered(first));
    } else {
        notes.append(&mut told);
        notes.push(Note::NoOwnOre(short));
    }
}

/// [`set_up_players`] with the players in `order`.
fn set_up_in_order(world: &mut World, order: &[u8], notes: &mut Vec<Note>) {
    let (width, height) = (world.map().width(), world.map().height());
    let centre = (width / 2, height / 2);
    let yard = world.rules().building_kind(START_BUILDING);
    let refinery = world.rules().building_kind(START_REFINERY);
    for &player in order {
        let owner = PlayerId(player);
        let side = if player % 2 == 0 { -1 } else { 1 };
        let home = (centre.0 + side * BASE_OFFSET, centre.1);
        // At least HALF_MARGIN tiles into its own half of the map.
        let own_half = |x: i32| side * (x - centre.0) >= HALF_MARGIN;
        // Ore on its own side of the centre line (a column on it holds none).
        let own_ore = |x: i32, _| side * (2 * x + 1 - width) > 0;
        let base = yard
            .and_then(|kind| place_base(world, owner, kind, refinery, home, own_half, &own_ore));
        match base {
            Some(base) => {
                notes.push(Note::Yard {
                    player: owner,
                    at: base.centre,
                });
                if refinery.is_some() && base.refinery.is_none() {
                    notes.push(Note::NoRefinerySite(owner));
                }
            }
            None if yard.is_some() => notes.push(Note::NoYardSite(owner)),
            None => {}
        }
        world.set_credits(owner, START_CREDITS);
        // Units gather around the yard's centre, or the side point without one, where they
        // can drive to the base's last building (the refinery, or else the yard).
        let near = base.and_then(|base| {
            let last = world.building(base.last())?;
            home_tile(world.map(), last.origin, last.size)
        });
        let gather = base.map_or(home, |base| base.centre);
        if !spawn_group(world, owner, gather, near) {
            notes.push(Note::NoUnitTile(owner));
        }
    }
}

/// How far from the map's centre line, into its own half, a yard's centre must lie (where the
/// map has such sites), so two bases drawn to the same ore never share a spot or wall each
/// other's harvesters in.
const HALF_MARGIN: i32 = 6;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GROUP;
    use crate::test_support::{rock_map, rules};

    #[test]
    fn the_west_base_is_player_0s() {
        let mut world = World::new(rules(), rock_map(60, 30), 0);
        set_up_players(&mut world, &mut Vec::new());
        let all = world.buildings();
        assert_eq!(all.len(), 4);
        // Yard, then refinery, per player.
        let b = [&all[0], &all[2]];
        assert_eq!((b[0].owner, b[1].owner), (PlayerId(0), PlayerId(1)));
        assert!(b[0].origin.0 < 30 && b[1].origin.0 >= 30, "{b:?}");
        // On an open map without ore the yard is centred on its side point, with the
        // refinery on the nearest site beside it.
        assert_eq!(b[0].origin, (19, 14));
        for (yard, refinery) in [(&all[0], &all[1]), (&all[2], &all[3])] {
            assert_eq!(yard.owner, refinery.owner);
            let gap_x = (refinery.origin.0 - (yard.origin.0 + yard.size.0))
                .max(yard.origin.0 - (refinery.origin.0 + refinery.size.0));
            let gap_y = (refinery.origin.1 - (yard.origin.1 + yard.size.1))
                .max(yard.origin.1 - (refinery.origin.1 + refinery.size.1));
            assert!(gap_x.max(gap_y) <= 0, "{all:?}");
        }
        for unit in world.units() {
            let yard = &b[usize::from(unit.owner.0)];
            let (x, y) = unit.pos.tile();
            assert!((x - yard.origin.0 - 1).abs() <= 3 && (y - yard.origin.1 - 1).abs() <= 3);
        }
    }

    #[test]
    fn without_rock_there_is_no_yard_but_units_still_come() {
        let mut world = World::new(rules(), Map::new(1, 1), 0);
        set_up_players(&mut world, &mut Vec::new());
        assert!(world.buildings().is_empty());
        assert_eq!(world.units().len(), 2 * GROUP.len());
        assert!(world.units().iter().all(|u| u.pos.tile() == (0, 0)));
    }

    #[test]
    fn without_rock_the_missing_yards_are_told() {
        let mut world = World::new(rules(), Map::new(1, 1), 0);
        let mut notes = Vec::new();
        set_up_players(&mut world, &mut notes);
        assert!(notes.contains(&Note::NoYardSite(PlayerId(0))), "{notes:?}");
        assert!(notes.iter().all(Note::is_warning), "{notes:?}");
    }
}
