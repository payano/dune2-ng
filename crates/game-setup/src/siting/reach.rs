//! Whether every base still reaches the richest ore once a new one stands ([`reaches_ore`]),
//! and the same asked of many trial bases without labelling the whole map for each
//! ([`OreRegions`]).

use std::cmp::Reverse;

use game_core::units::path::Pathfinder;
use game_core::{Map, PlayerId, World};

use super::tiles::{Footprint, ring, tile_index};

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

/// How far around new buildings [`OreRegions`] looks for a way around them, in tiles: enough
/// for a base on open ground; one in a narrow pass is checked on the whole map.
const DETOUR: i32 = 8;

/// The walkable regions of a map before a trial base goes up, and the one richest in ore: to
/// tell [`reaches_ore`] for many trial bases, each labelling a 512 × 512 map took longer than
/// the rest of the trial.
///
/// New buildings change the regions only if they cut one in two. If every pair of tiles beside
/// them that shared a region still meets by a way around them close by, every way through them
/// has a way around, so the regions are as before less the buildings' tiles, and hold the same
/// ore (buildings never stand on ore).
pub(super) struct OreRegions {
    /// Per tile, row-major, its region of [`Pathfinder::region`]; 0 where impassable.
    labels: Vec<u32>,
    richest: Richest,
}

/// The region with the most ore.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Richest {
    /// No walkable region holds ore.
    None,
    /// This one region holds more than any other.
    One(u32),
    /// Two or more hold the most: which counts depends on the regions' numbering after the
    /// buildings go up, so the whole map is labelled again.
    Tied,
}

impl OreRegions {
    /// The regions of `map` as it is now.
    pub(super) fn new(map: &Map) -> OreRegions {
        let pathfinder = Pathfinder::new(map);
        let labels: Vec<u32> = (0..map.height())
            .flat_map(|y| (0..map.width()).map(move |x| (x, y)))
            .map(|(x, y)| pathfinder.region(x, y).unwrap_or(0))
            .collect();
        let mut ore = std::collections::BTreeMap::<u32, u32>::new();
        for (i, &amount) in map.ore_layer().iter().enumerate() {
            if amount > 0 && labels[i] != 0 {
                *ore.entry(labels[i]).or_default() += u32::from(amount);
            }
        }
        let most = ore.values().max().copied();
        let mut richest = ore.iter().filter(|&(_, &amount)| Some(amount) == most);
        let richest = match (richest.next(), richest.next()) {
            (None, _) => Richest::None,
            (Some((&region, _)), None) => Richest::One(region),
            (Some(_), Some(_)) => Richest::Tied,
        };
        OreRegions { labels, richest }
    }

    /// [`reaches_ore`] for `world`: this map with the buildings `new` put up
    /// since, and nothing else changed.
    pub(super) fn reaches(&self, world: &World, owner: PlayerId, new: &[Footprint]) -> bool {
        let richest = match self.richest {
            Richest::None => return false,
            Richest::Tied => return reaches_ore(world, owner),
            Richest::One(region) => region,
        };
        let map = world.map();
        if self.splits(map, new) {
            return reaches_ore(world, owner);
        }
        let mut owners: Vec<PlayerId> = world.buildings().iter().map(|b| b.owner).collect();
        owners.sort_unstable();
        owners.dedup();
        owners.contains(&owner)
            && owners.into_iter().all(|player| {
                (world.buildings().iter())
                    .rfind(|b| b.owner == player)
                    .is_some_and(|b| {
                        ring(map, b.origin, b.size).any(|(x, y)| {
                            !map.is_blocked(x, y) && self.labels[tile_index(map, x, y)] == richest
                        })
                    })
            })
    }

    /// Whether the buildings `new` on `map` may cut a region in two: two tiles beside them of
    /// one region that do not meet within [`DETOUR`] tiles of them.
    fn splits(&self, map: &Map, new: &[Footprint]) -> bool {
        let Some(window) = Window::around(map, new) else {
            return false;
        };
        let walkable = |x: i32, y: i32| {
            window.contains(x, y)
                && !window.covered(new, x, y)
                && self.labels[tile_index(map, x, y)] != 0
        };
        // The walkable tiles beside the buildings, and which of them meet within the window.
        let beside: Vec<(i32, i32)> = (window.tiles())
            .filter(|&(x, y)| walkable(x, y))
            .filter(|&(x, y)| {
                STEPS
                    .iter()
                    .any(|(dx, dy)| window.covered(new, x + dx, y + dy))
            })
            .collect();
        let mut group = vec![0u32; window.len()];
        let mut groups = 0;
        for &(x, y) in &beside {
            if group[window.index(x, y)] != 0 {
                continue;
            }
            groups += 1;
            group[window.index(x, y)] = groups;
            let mut open = vec![(x, y)];
            while let Some((ox, oy)) = open.pop() {
                for (dx, dy) in STEPS {
                    let (nx, ny) = (ox + dx, oy + dy);
                    if walkable(nx, ny) && group[window.index(nx, ny)] == 0 {
                        group[window.index(nx, ny)] = groups;
                        open.push((nx, ny));
                    }
                }
            }
        }
        // Two tiles of one region in different groups may no longer meet.
        let mut seen: Vec<(u32, u32)> = (beside.iter())
            .map(|&(x, y)| {
                (
                    self.labels[tile_index(map, x, y)],
                    group[window.index(x, y)],
                )
            })
            .collect();
        seen.sort_unstable();
        seen.dedup();
        seen.windows(2).any(|pair| pair[0].0 == pair[1].0)
    }
}

/// The four steps between tiles of a region ([`Pathfinder::region`] joins tiles by edges).
const STEPS: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

/// The tiles within [`DETOUR`] of a set of footprints, on the map.
struct Window {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Window {
    /// The window around the footprints `new` on `map`; `None` if there are
    /// none.
    fn around(map: &Map, new: &[Footprint]) -> Option<Window> {
        let (x0, y0, x1, y1) = (new.iter())
            .map(|f| {
                (
                    f.origin.0,
                    f.origin.1,
                    f.origin.0 + f.size.0,
                    f.origin.1 + f.size.1,
                )
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))?;
        let (x0, y0) = ((x0 - DETOUR).max(0), (y0 - DETOUR).max(0));
        let (x1, y1) = (
            (x1 + DETOUR).min(map.width()),
            (y1 + DETOUR).min(map.height()),
        );
        Some(Window {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }

    fn contains(&self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }

    /// Whether `(x, y)` lies on one of the footprints `new`.
    fn covered(&self, new: &[Footprint], x: i32, y: i32) -> bool {
        new.iter().any(|f| f.contains(x, y))
    }

    fn tiles(&self) -> impl Iterator<Item = (i32, i32)> + use<> {
        let (x0, y0, w, h) = (self.x, self.y, self.w, self.h);
        (y0..y0 + h).flat_map(move |y| (x0..x0 + w).map(move |x| (x, y)))
    }

    fn len(&self) -> usize {
        usize::try_from(self.w * self.h).expect("a window on the map")
    }

    /// Row-major index of `(x, y)` within the window.
    fn index(&self, x: i32, y: i32) -> usize {
        usize::try_from((y - self.y) * self.w + (x - self.x)).expect("in the window")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{rock_map, rules};
    use game_core::Terrain;

    /// A 40×21 rock map split by a mountain wall at x 20 but for a gap of `gap` rows at y 9, ore
    /// on sand at the east edge, and a yard of player 0 at the west.
    fn walled(gap: i32) -> World {
        let mut map = rock_map(40, 21);
        for y in 0..21 {
            if !(9..9 + gap).contains(&y) {
                map.set_terrain(20, y, Terrain::Mountain);
            }
            map.set_terrain(39, y, Terrain::Sand);
            map.set_ore(39, y, 100);
        }
        let mut world = World::new(rules(), map, 0);
        let yard = world.rules().building_kind("construction_yard").unwrap();
        world.spawn_building(PlayerId(0), yard, (5, 9)).unwrap();
        world
    }

    /// Whether a refinery of player 0 at `at` on `world` leaves it reaching the ore, asked of
    /// [`OreRegions`] and of the whole map, which must agree.
    fn both(world: &World, at: (i32, i32)) -> bool {
        let regions = OreRegions::new(world.map());
        let mut after = world.clone();
        let refinery = after.rules().building_kind("refinery").unwrap();
        let size = super::super::tiles::footprint(&after, refinery).unwrap();
        after.spawn_building(PlayerId(0), refinery, at).unwrap();
        let quick = regions.reaches(&after, PlayerId(0), &[Footprint { origin: at, size }]);
        assert_eq!(
            quick,
            reaches_ore(&after, PlayerId(0)),
            "refinery at {at:?}"
        );
        quick
    }

    #[test]
    fn a_building_in_the_open_leaves_the_ore_in_reach() {
        let world = walled(3);
        let open = Footprint {
            origin: (8, 9),
            size: (3, 3),
        };
        assert!(!OreRegions::new(world.map()).splits(world.map(), &[open]));
        assert!(both(&world, (8, 9)));
    }

    #[test]
    fn a_building_that_fills_the_pass_is_checked_on_the_whole_map() {
        let world = walled(3);
        let regions = OreRegions::new(world.map());
        assert!(
            regions.splits(
                world.map(),
                &[Footprint {
                    origin: (19, 9),
                    size: (3, 3)
                }]
            ),
            "the pass is shut"
        );
        // Its east side still touches the ore's region, so the base reaches it: the yard is
        // not the last building.
        assert!(both(&world, (19, 9)));
        assert!(both(&world, (23, 9)));
    }

    #[test]
    fn without_ore_nothing_is_in_reach() {
        let mut world = walled(3);
        let mut map = super::super::world_map_bare(&world);
        for y in 0..21 {
            map.set_ore(39, y, 0);
        }
        world = World::new(world.rules().clone(), map, 0);
        let yard = world.rules().building_kind("construction_yard").unwrap();
        world.spawn_building(PlayerId(0), yard, (5, 9)).unwrap();
        assert!(!both(&world, (8, 9)));
    }
}
