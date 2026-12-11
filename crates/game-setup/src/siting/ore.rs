//! Ore and the drive to it: each player's ore fields, whether a player has ore of its own
//! ([`without_own_ore`]), the refinery site nearest ore ([`Survey::nearest_site`]), and the
//! walkable region a base is reached from.
//!
//! Siting a base weighs dozens of trial layouts, each asking how far ore lies. A drive cost to
//! every tile of a 512 × 512 map takes tens of milliseconds, so the trials ask a [`Survey`]
//! instead, whose searches reach only as far as the nearest ore. Drive costs are the same in
//! both directions, so a search from a base finds what one from the ore would.

use game_core::map::mapgen::drives::Drives;
use game_core::map::mapgen::ore;
use game_core::{Map, PlayerId, World};

use super::tiles::{ring, tile_index};

/// For every tile, the cost of the cheapest drive from it to ore on a tile passing `own`, or
/// to any ore if no ore tile does ([`ore::drive_costs`]).
pub(super) fn to_ore(map: &Map, own: &dyn Fn(i32, i32) -> bool) -> Vec<u32> {
    let target = own_ore_tiles(map, own);
    ore::drive_costs(map, |x, y| target[tile_index(map, x, y)])
}

/// Per tile, row-major, whether it holds ore on a tile passing `own`, or any ore if no ore
/// tile does: the ore a player's harvesters are meant for.
pub(super) fn own_ore_tiles(map: &Map, own: &dyn Fn(i32, i32) -> bool) -> Vec<bool> {
    let ore = |x, y| map.get(x, y).is_some_and(|t| t.ore > 0);
    let any_own = (0..map.height()).any(|y| (0..map.width()).any(|x| own(x, y) && ore(x, y)));
    (0..map.height())
        .flat_map(|y| (0..map.width()).map(move |x| (x, y)))
        .map(|(x, y)| ore(x, y) && (own(x, y) || !any_own))
        .collect()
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

/// The drives over one map and its ore fields, made once and asked many times while bases
/// are sited (see the module docs). Holds the map's tile weights: a building put up or taken
/// down must be [refreshed](Survey::refresh) before the next question.
#[derive(Clone, Debug)]
pub(crate) struct Survey {
    drives: Drives,
    /// Per tile, row-major, the ore field it belongs to ([`ore_fields`], by index).
    field_of: Vec<Option<usize>>,
}

impl Survey {
    /// The survey of `map` as it is now.
    pub(crate) fn new(map: &Map) -> Survey {
        let mut field_of = vec![None; map.terrain_layer().len()];
        for (f, field) in ore_fields(map).iter().enumerate() {
            for &i in field {
                field_of[i] = Some(f);
            }
        }
        Survey {
            drives: Drives::new(map),
            field_of,
        }
    }

    /// Takes the `tiles` (row-major indices) from `map`, which differs from the map last
    /// surveyed only there (a building put up or taken down) and holds the same ore.
    pub(crate) fn refresh(&mut self, map: &Map, tiles: impl IntoIterator<Item = usize>) {
        self.drives.refresh(map, tiles);
    }

    /// The cheapest drive from the passable tiles `from` to a tile `target` marks (row-major,
    /// see [`own_ore_tiles`]); `None` if none is in reach.
    pub(crate) fn drive(
        &mut self,
        map: &Map,
        from: impl IntoIterator<Item = usize>,
        target: &[bool],
    ) -> Option<u32> {
        (self.drives.nearest(map, from, |i| target[i])).map(|(cost, _)| cost)
    }

    /// Of `candidates` (sites for a `size` footprint, best first on ties), the one with the
    /// cheapest drive to a tile `target` marks ([`drive_to_ore`]); `None` if no such tile is in
    /// reach of any.
    pub(crate) fn nearest_site(
        &mut self,
        map: &Map,
        size: (i32, i32),
        candidates: &[(i32, i32)],
        target: &[bool],
    ) -> Option<(i32, i32)> {
        let rings: Vec<Vec<usize>> = (candidates.iter())
            .map(|&site| {
                (ring(map, site, size))
                    .map(|(x, y)| tile_index(map, x, y))
                    .collect()
            })
            .collect();
        nearest_of(&mut self.drives, map, &rings, |i| target[i]).map(|c| candidates[c])
    }

    /// Of players with the tiles around their last building (`bases`, as [`base_rings`]
    /// gives them), those whose nearest ore field by path is not nearer them than every other
    /// player, or who reach no ore: players without ore of their own, short of driving past an
    /// enemy base. As [`field_drives`] would tell it, but searching only as far as each
    /// player's nearest field.
    pub(crate) fn short_of_ore(
        &mut self,
        map: &Map,
        bases: &[(PlayerId, Vec<usize>)],
    ) -> Vec<PlayerId> {
        let Survey { drives, field_of } = self;
        let mut short = Vec::new();
        for (player, ring) in bases {
            let Some((cost, tiles)) =
                drives.nearest(map, ring.iter().copied(), |i| field_of[i].is_some())
            else {
                short.push(*player);
                continue;
            };
            // On a tie, the first field (as `ore_fields` orders them) is the nearest.
            let nearest = tiles.iter().filter_map(|&i| field_of[i]).min();
            let contested =
                (bases.iter())
                    .filter(|(other, _)| other != player)
                    .any(|(_, theirs)| {
                        let mut reached = false;
                        drives.run_until(map, theirs.iter().copied(), cost, |_, i| {
                            reached = field_of[i] == nearest;
                            reached
                        });
                        reached
                    });
            if contested {
                short.push(*player);
            }
        }
        short
    }
}

/// Of `candidates` (each a set of row-major tiles, best first on ties), the index of the one
/// with the cheapest drive from one of its tiles to a tile where `target` holds; `None` if no
/// such tile is in reach of any.
fn nearest_of(
    drives: &mut Drives,
    map: &Map,
    candidates: &[Vec<usize>],
    target: impl Fn(usize) -> bool,
) -> Option<usize> {
    let mut sources: Vec<usize> = candidates.iter().flatten().copied().collect();
    sources.sort_unstable();
    sources.dedup();
    // The cheapest drive from any candidate, and the ore it ends at; then the drives from that
    // ore alone, which reach a candidate at that cost only where the candidate has it.
    let (cost, ends) = drives.nearest(map, sources, target)?;
    drives.run(map, ends, cost);
    let costs = drives.costs();
    (candidates.iter()).position(|tiles| tiles.iter().any(|&i| costs[i] == cost))
}

/// For every player with a building, by player: the row-major tiles around its last building
/// (the refinery, where harvesters unload), from which its drives to ore are measured.
pub(crate) fn base_rings(world: &World) -> Vec<(PlayerId, Vec<usize>)> {
    let map = world.map();
    let mut owners: Vec<PlayerId> = world.buildings().iter().map(|b| b.owner).collect();
    owners.sort_unstable();
    owners.dedup();
    (owners.into_iter())
        .filter_map(|player| {
            let last = (world.buildings().iter()).rfind(|b| b.owner == player)?;
            let ring = ring(map, last.origin, last.size);
            Some((player, ring.map(|(x, y)| tile_index(map, x, y)).collect()))
        })
        .collect()
}

/// The players with a building whose nearest ore field by path from their last building (see
/// [`field_drives`]) is not nearer that building than every other player's, or who reach no
/// ore: players without ore of their own, short of driving past an enemy base.
pub(crate) fn without_own_ore(world: &World) -> Vec<PlayerId> {
    Survey::new(world.map()).short_of_ore(world.map(), &base_rings(world))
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

/// The tile a building at `site` is reached from: the passable tile touching it with the
/// shortest drive to ore (the first such on a tie), or the first passable one if none reaches
/// ore. `None` if nothing passable touches it. Its walkable region is where the base's units
/// belong.
pub(crate) fn home_tile(map: &Map, site: (i32, i32), size: (i32, i32)) -> Option<(i32, i32)> {
    let passable: Vec<(i32, i32)> = ring(map, site, size)
        .filter(|&(x, y)| map.is_passable(x, y))
        .collect();
    let tiles: Vec<Vec<usize>> = (passable.iter())
        .map(|&(x, y)| vec![tile_index(map, x, y)])
        .collect();
    let ore = |i: usize| map.ore_layer()[i] > 0;
    let best = nearest_of(&mut Drives::new(map), map, &tiles, ore).unwrap_or(0);
    passable.get(best).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::siting::reach::reaches_ore;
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
        // West of the west refinery, toward the ore.
        assert_eq!(home_tile(world.map(), (5, 4), (3, 3)), Some((4, 3)));
    }

    #[test]
    fn the_survey_agrees_with_the_drives_over_the_whole_map() {
        let mut world = two_fields();
        let map = world.map().clone();
        let mut survey = Survey::new(&map);
        assert!(survey.short_of_ore(&map, &base_rings(&world)).is_empty());
        // Player 1's last building beside player 0's field, as in the test above.
        let refinery = world.rules().building_kind("refinery").unwrap();
        world.spawn_building(PlayerId(1), refinery, (5, 0)).unwrap();
        let map = world.map();
        survey.refresh(
            map,
            (0..3).flat_map(|y| (5..8).map(move |x| tile_index(map, x, y))),
        );
        let short = survey.short_of_ore(map, &base_rings(&world));
        assert_eq!(short, without_own_ore(&world));
        assert!(short.contains(&PlayerId(1)));
        // The drive from the west refinery to the west field, as the whole-map costs give it.
        let west = own_ore_tiles(map, &|x, _| x < 20);
        let from: Vec<usize> = ring(map, (5, 4), (3, 3))
            .map(|(x, y)| tile_index(map, x, y))
            .collect();
        let whole = drive_to_ore(map, (5, 4), (3, 3), &to_ore(map, &|x, _| x < 20));
        assert_eq!(survey.drive(map, from, &west), whole);
    }

    #[test]
    fn the_nearest_site_is_the_first_with_the_cheapest_drive() {
        let world = two_fields();
        let map = world.map();
        let mut survey = Survey::new(map);
        let west = own_ore_tiles(map, &|x, _| x < 20);
        let to_ore = to_ore(map, &|x, _| x < 20);
        let candidates = [(20, 0), (10, 4), (10, 0), (6, 6)];
        let drives: Vec<u32> = (candidates.iter())
            .map(|&site| drive_to_ore(map, site, (2, 2), &to_ore).unwrap())
            .collect();
        // (10, 4) and (10, 0) are as near; the first of them wins.
        assert_eq!(drives[1], drives[2]);
        let mut expected = (0..candidates.len()).collect::<Vec<_>>();
        expected.sort_by_key(|&i| (drives[i], i));
        let site = survey.nearest_site(map, (2, 2), &candidates, &west);
        assert_eq!(site, Some(candidates[expected[0]]));
        let nowhere = vec![false; west.len()];
        assert_eq!(
            survey.nearest_site(map, (2, 2), &candidates, &nowhere),
            None
        );
    }
}
