//! Ore and the drive to it: each player's ore fields, whether a player has ore of its own
//! ([`without_own_ore`]), and the walkable region a base is reached from.

use std::cmp::Reverse;

use game_core::map::mapgen::ore;
use game_core::units::path::Pathfinder;
use game_core::{Map, PlayerId, World};

use super::tiles::{ring, tile_index};

/// Whether every player's last building, `owner`'s included, touches the walkable region that
/// holds the most ore (on a tie, the lowest-numbered one), so a new base neither walls itself
/// in nor an earlier one, not even with a little ore beside it.
pub(super) fn reaches_ore(world: &World, owner: PlayerId) -> bool {
    let map = world.map();
    let pathfinder = Pathfinder::new(map);
    let mut ore = std::collections::BTreeMap::<u32, u32>::new();
    for y in 0..map.height() {
        for x in 0..map.width() {
            let amount = map.get(x, y).map_or(0, |t| u32::from(t.ore));
            if let (true, Some(region)) = (amount > 0, pathfinder.region(x, y)) {
                *ore.entry(region).or_default() += amount;
            }
        }
    }
    let Some(richest) = ore
        .iter()
        .max_by_key(|&(&region, &amount)| (amount, Reverse(region)))
        .map(|(&region, _)| region)
    else {
        return false;
    };
    let mut owners: Vec<PlayerId> = world.buildings().iter().map(|b| b.owner).collect();
    owners.sort_unstable();
    owners.dedup();
    owners.contains(&owner)
        && owners.into_iter().all(|player| {
            world
                .buildings()
                .iter()
                .rfind(|b| b.owner == player)
                .is_some_and(|b| {
                    ring(map, b.origin, b.size)
                        .any(|(x, y)| pathfinder.region(x, y) == Some(richest))
                })
        })
}

/// For every tile, the cost of the cheapest drive from it to ore on a tile passing `own`, or
/// to any ore if no ore tile does ([`ore::drive_costs`]).
pub(super) fn to_ore(map: &Map, own: &dyn Fn(i32, i32) -> bool) -> Vec<u32> {
    let ore = |x, y| map.get(x, y).is_some_and(|t| t.ore > 0);
    let any_own = (0..map.height()).any(|y| (0..map.width()).any(|x| own(x, y) && ore(x, y)));
    ore::drive_costs(map, |x, y| ore(x, y) && (own(x, y) || !any_own))
}

/// The ore fields of `map`: its 8-connected groups of ore tiles, each as row-major tile
/// indices, in the order of their first tiles.
fn ore_fields(map: &Map) -> Vec<Vec<usize>> {
    let ore = |x, y| map.get(x, y).is_some_and(|t| t.ore > 0);
    let mut seen = vec![false; map.terrain_layer().len()];
    let mut fields = Vec::new();
    for y in 0..map.height() {
        for x in 0..map.width() {
            if !ore(x, y) || seen[tile_index(map, x, y)] {
                continue;
            }
            seen[tile_index(map, x, y)] = true;
            let mut field = vec![(x, y)];
            let mut next = 0;
            while let Some(&(fx, fy)) = field.get(next) {
                next += 1;
                for (dx, dy) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))) {
                    let (nx, ny) = (fx + dx, fy + dy);
                    if ore(nx, ny) && !seen[tile_index(map, nx, ny)] {
                        seen[tile_index(map, nx, ny)] = true;
                        field.push((nx, ny));
                    }
                }
            }
            fields.push(field.iter().map(|&(x, y)| tile_index(map, x, y)).collect());
        }
    }
    fields
}

/// For every player with a building, by player: the drive from its last building (the
/// refinery, where harvesters unload) to each ore field of [`ore_fields`] (`u32::MAX` if none
/// reaches it).
pub(crate) fn field_drives(world: &World) -> Vec<(PlayerId, Vec<u32>)> {
    let map = world.map();
    let fields = ore_fields(map);
    let mut owners: Vec<PlayerId> = world.buildings().iter().map(|b| b.owner).collect();
    owners.sort_unstable();
    owners.dedup();
    owners
        .into_iter()
        .map(|player| {
            let last = (world.buildings().iter())
                .rfind(|b| b.owner == player)
                .expect("an owner has a building");
            let ring: Vec<(i32, i32)> = ring(map, last.origin, last.size).collect();
            let costs = ore::drive_costs(map, |x, y| ring.contains(&(x, y)));
            let drives = (fields.iter())
                .map(|field| field.iter().map(|&i| costs[i]).min().unwrap_or(u32::MAX))
                .collect();
            (player, drives)
        })
        .collect()
}

/// A quick guess at whether a base placed at a site leaves every player with ore of its own
/// ([`without_own_ore`]), without building it: from every ore field's drive to every tile,
/// and with the site's yard footprint standing in for its refinery.
pub(super) struct OwnOreGuess {
    /// Per ore field ([`ore_fields`]), the drive from it to every tile, row-major.
    from_field: Vec<Vec<u32>>,
    /// The other players' drives to every field, as [`field_drives`] gives them.
    others: Vec<(PlayerId, Vec<u32>)>,
    /// The player placing a base.
    owner: PlayerId,
}

impl OwnOreGuess {
    pub(super) fn new(world: &World, owner: PlayerId) -> OwnOreGuess {
        let map = world.map();
        let mut field_of = vec![None; map.terrain_layer().len()];
        let fields = ore_fields(map);
        for (f, field) in fields.iter().enumerate() {
            for &i in field {
                field_of[i] = Some(f);
            }
        }
        let from_field = (0..fields.len())
            .map(|f| ore::drive_costs(map, |x, y| field_of[tile_index(map, x, y)] == Some(f)))
            .collect();
        let others = (field_drives(world).into_iter())
            .filter(|(player, _)| *player != owner)
            .collect();
        OwnOreGuess {
            from_field,
            others,
            owner,
        }
    }

    /// Whether a `size` base at `site` likely leaves every player ore of its own.
    pub(super) fn own(&self, map: &Map, site: (i32, i32), size: (i32, i32)) -> bool {
        let ring: Vec<(i32, i32)> = ring(map, site, size).collect();
        let drives = (self.from_field.iter())
            .map(|costs| {
                (ring.iter())
                    .map(|&(x, y)| costs[tile_index(map, x, y)])
                    .min()
                    .unwrap_or(u32::MAX)
            })
            .collect();
        let mut all = self.others.clone();
        all.push((self.owner, drives));
        short_of_ore(&all).is_empty()
    }
}

/// The players with a building whose nearest ore field by path from their last building (see
/// [`field_drives`]) is not nearer that building than every other player's, or who reach no
/// ore: players without ore of their own, short of driving past an enemy base.
pub(crate) fn without_own_ore(world: &World) -> Vec<PlayerId> {
    short_of_ore(&field_drives(world))
}

/// Of players with their drives to every ore field (see [`field_drives`]), those whose nearest
/// field is not nearer them than every other player, or who reach no ore.
fn short_of_ore(drives: &[(PlayerId, Vec<u32>)]) -> Vec<PlayerId> {
    (drives.iter())
        .filter(|(player, own)| {
            let nearest = (0..own.len()).min_by_key(|&f| own[f]);
            !nearest.is_some_and(|f| {
                own[f] != u32::MAX
                    && (drives.iter())
                        .filter(|(other, _)| other != player)
                        .all(|(_, theirs)| own[f] < theirs[f])
            })
        })
        .map(|&(player, _)| player)
        .collect()
}

/// The cheapest drive to ore from a passable tile touching a `size` footprint at `site` (edge
/// or corner), from the costs `to_ore`; `None` if no such tile reaches ore.
pub(super) fn drive_to_ore(
    map: &Map,
    (x, y): (i32, i32),
    (w, h): (i32, i32),
    to_ore: &[u32],
) -> Option<u32> {
    ring(map, (x, y), (w, h))
        .map(|(rx, ry)| to_ore[tile_index(map, rx, ry)])
        .filter(|&cost| cost != u32::MAX)
        .min()
}

/// The walkable region a building at `site` is reached from: that of the passable tile
/// touching it with the shortest drive to ore, or of the first passable one if none reaches
/// ore. `None` if nothing passable touches it.
pub(crate) fn home_region(map: &Map, site: (i32, i32), size: (i32, i32)) -> Option<u32> {
    let pathfinder = Pathfinder::new(map);
    let to_ore = to_ore(map, &|_, _| true);
    let passable: Vec<(i32, i32)> = ring(map, site, size)
        .filter(|&(x, y)| map.is_passable(x, y))
        .collect();
    let best = passable
        .iter()
        .min_by_key(|&&(x, y)| to_ore[tile_index(map, x, y)])?;
    pathfinder.region(best.0, best.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{rock_map, rules};

    /// A 40×10 rock map with sand columns 0..4 and 36..40, ore on the sand at the west
    /// (x 1) and east (x 38) edges, and a refinery for player 0 at the west and player 1 at the
    /// east.
    fn two_fields() -> World {
        let mut map = rock_map(40, 10);
        for y in 0..10 {
            for x in (0..4).chain(36..40) {
                map.set_terrain(x, y, game_core::Terrain::Sand);
            }
            map.set_ore(1, y, 100);
            map.set_ore(38, y, 100);
        }
        let mut world = World::new(rules(), map, 0);
        let refinery = world.rules().building_kind("refinery").unwrap();
        world.spawn_building(PlayerId(0), refinery, (5, 4)).unwrap();
        world
            .spawn_building(PlayerId(1), refinery, (32, 4))
            .unwrap();
        world
    }

    #[test]
    fn ore_fields_are_the_connected_ore_tiles() {
        let world = two_fields();
        let fields = ore_fields(world.map());
        assert_eq!(fields.len(), 2);
        assert!(fields.iter().all(|f| f.len() == 10));
        assert_eq!(fields[0][0], tile_index(world.map(), 1, 0));
    }

    #[test]
    fn each_player_has_the_field_on_its_side() {
        let mut world = two_fields();
        let drives = field_drives(&world);
        assert_eq!(drives.len(), 2);
        assert!(drives[0].1[0] < drives[0].1[1] && drives[1].1[1] < drives[1].1[0]);
        assert!(without_own_ore(&world).is_empty());
        assert!(
            reaches_ore(&world, PlayerId(0)),
            "the richest region: a tie, the first"
        );
        // A building of player 1's beside player 0's field: the field is no longer player 1's
        // own (nor, as near both, player 0's).
        let refinery = world.rules().building_kind("refinery").unwrap();
        world.spawn_building(PlayerId(1), refinery, (5, 0)).unwrap();
        assert!(without_own_ore(&world).contains(&PlayerId(1)));
    }

    #[test]
    fn the_drive_to_ore_comes_from_the_ring() {
        let world = two_fields();
        let to_ore = to_ore(world.map(), &|x, _| x < 20);
        let near = drive_to_ore(world.map(), (5, 0), (2, 2), &to_ore).unwrap();
        let far = drive_to_ore(world.map(), (30, 0), (2, 2), &to_ore).unwrap();
        assert!(near < far, "only the west field is own ore");
        assert!(home_region(world.map(), (5, 4), (3, 3)).is_some());
    }

    #[test]
    fn the_guess_agrees_with_a_built_base() {
        let world = two_fields();
        let guess = OwnOreGuess::new(&world, PlayerId(1));
        assert!(guess.own(world.map(), (32, 4), (3, 3)));
        assert!(!guess.own(world.map(), (5, 0), (3, 3)));
    }
}
