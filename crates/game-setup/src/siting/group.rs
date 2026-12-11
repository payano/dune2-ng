//! A player's starting group of units ([`spawn_group`]).

use game_core::units::path::Pathfinder;
use game_core::{FxVec, PlayerId, UnitKind, World};

use super::tiles::distance_sq;
use crate::GROUP;

/// Spawns `owner`'s [`GROUP`] one unit per tile on the passable tiles nearest `gather`
/// (ties in row order), leaving a free ring around buildings; only in the walkable region of
/// `home` ([`Pathfinder::region`], see `home_tile`) if given and it has room. `false` if no
/// tile is walkable: the group is left out.
pub(crate) fn spawn_group(
    world: &mut World,
    owner: PlayerId,
    gather: (i32, i32),
    home: Option<(i32, i32)>,
) -> bool {
    let map = world.map();
    let pathfinder = Pathfinder::new(map);
    let region = home.and_then(|(x, y)| pathfinder.region(x, y));
    let in_region = |x: i32, y: i32| region.is_none_or(|r| pathfinder.region(x, y) == Some(r));
    let open = |x: i32, y: i32| {
        map.is_passable(x, y)
            && in_region(x, y)
            && (-1..=1).all(|dy| (-1..=1).all(|dx| !map.is_blocked(x + dx, y + dy)))
    };
    let mut tiles: Vec<(i32, i32)> = (0..map.height())
        .flat_map(|y| (0..map.width()).map(move |x| (x, y)))
        .filter(|&(x, y)| open(x, y))
        .collect();
    if tiles.is_empty() {
        // A cramped map: any passable tile will do.
        tiles = (0..map.height())
            .flat_map(|y| (0..map.width()).map(move |x| (x, y)))
            .filter(|&(x, y)| map.is_passable(x, y))
            .collect();
    }
    tiles.sort_by_key(|&tile| (distance_sq(tile, gather), tile.1, tile.0));
    if tiles.is_empty() {
        return false;
    }
    let kinds: Vec<UnitKind> = GROUP
        .iter()
        .filter_map(|name| world.rules().unit_kind(name))
        .collect();
    for (i, kind) in kinds.into_iter().enumerate() {
        // More units than tiles: they share the last ones (the sim spreads them out).
        let (x, y) = tiles[i.min(tiles.len() - 1)];
        world.spawn_unit(owner, kind, FxVec::tile_center(x, y));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{rock_map, rules};

    #[test]
    fn the_group_stands_nearest_its_gathering_point() {
        let mut world = World::new(rules(), rock_map(20, 20), 0);
        assert!(spawn_group(&mut world, PlayerId(1), (10, 10), None));
        assert_eq!(world.units().len(), GROUP.len());
        assert!(world.units().iter().all(|u| u.owner == PlayerId(1)));
        assert!(
            world
                .units()
                .iter()
                .all(|u| distance_sq(u.pos.tile(), (10, 10)) <= 2)
        );
    }

    #[test]
    fn without_a_walkable_tile_the_group_is_left_out() {
        let mut map = rock_map(3, 3);
        for y in 0..3 {
            for x in 0..3 {
                map.set_blocked(x, y, true);
            }
        }
        let mut world = World::new(rules(), map, 0);
        assert!(!spawn_group(&mut world, PlayerId(0), (1, 1), None));
        assert!(world.units().is_empty());
    }
}
