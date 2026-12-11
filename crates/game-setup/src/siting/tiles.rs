//! Tiles and footprints: the ring of tiles around a footprint, where footprints fit, distances.

use game_core::{BuildingKind, Map, PlayerId, World};

/// Where a building stands: its north-west tile and its size, in tiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Footprint {
    pub(super) origin: (i32, i32),
    pub(super) size: (i32, i32),
}

impl Footprint {
    /// Whether tile `(x, y)` lies on the footprint.
    pub(super) fn contains(self, x: i32, y: i32) -> bool {
        let ((fx, fy), (w, h)) = (self.origin, self.size);
        (fx..fx + w).contains(&x) && (fy..fy + h).contains(&y)
    }
}

/// The on-map tiles touching a `(w, h)` footprint at `(x, y)` at an edge or corner, row by row.
pub(super) fn ring(
    map: &Map,
    (x, y): (i32, i32),
    (w, h): (i32, i32),
) -> impl Iterator<Item = (i32, i32)> {
    ((y - 1)..=(y + h))
        .flat_map(move |ry| ((x - 1)..=(x + w)).map(move |rx| (rx, ry)))
        .filter(move |&(rx, ry)| {
            map.in_bounds(rx, ry) && (!(x..x + w).contains(&rx) || !(y..y + h).contains(&ry))
        })
}

/// Row-major index of in-bounds tile `(x, y)`.
pub(super) fn tile_index(map: &Map, x: i32, y: i32) -> usize {
    usize::try_from(y * map.width() + x).expect("on the map")
}

/// The footprint of `kind`.
pub(crate) fn footprint(world: &World, kind: BuildingKind) -> Option<(i32, i32)> {
    world.rules().building(kind).map(|t| (t.width, t.height))
}

/// Every origin where a `(w, h)` footprint fits on the map, its centre nearest `point`
/// first (ties in row order).
pub(super) fn sites_by_distance(
    world: &World,
    (w, h): (i32, i32),
    point: (i32, i32),
) -> impl Iterator<Item = (i32, i32)> + use<> {
    let map = world.map();
    let mut sites: Vec<(i32, i32)> = (0..=map.height() - h)
        .flat_map(|y| (0..=map.width() - w).map(move |x| (x, y)))
        .collect();
    sites.sort_by_key(|&(x, y)| (distance_sq((x + w / 2, y + h / 2), point), y, x));
    sites.into_iter()
}

/// [`sites_by_distance`] for a building of `owner` that must stand near its base: only the
/// origins within the rules' build distance of one of `owner`'s buildings (a superset of the
/// sites [`World::can_place`] allows), in the same order. A search of the whole map for a site
/// beside the base took tens of milliseconds a try on a 512 × 512 map.
pub(super) fn sites_near_base(
    world: &World,
    owner: PlayerId,
    (w, h): (i32, i32),
    point: (i32, i32),
) -> impl Iterator<Item = (i32, i32)> + use<> {
    let map = world.map();
    let reach = world.rules().build_distance;
    // Origins whose footprint lies within `reach` of a building at its origin with its size.
    let bounds = (world.buildings().iter())
        .filter(|b| b.owner == owner)
        .map(|b| {
            (
                (b.origin.0 - reach - w).max(0),
                (b.origin.1 - reach - h).max(0),
                (b.origin.0 + b.size.0 + reach).min(map.width() - w),
                (b.origin.1 + b.size.1 + reach).min(map.height() - h),
            )
        })
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
    let mut sites: Vec<(i32, i32)> = bounds
        .map(|(x0, y0, x1, y1)| (y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| (x, y))))
        .into_iter()
        .flatten()
        .collect();
    sites.sort_by_key(|&(x, y)| (distance_sq((x + w / 2, y + h / 2), point), y, x));
    sites.into_iter()
}

/// The row-major indices of the tiles of a `(w, h)` footprint at `(x, y)` that are on the map.
pub(super) fn footprint_tiles(
    map: &Map,
    (x, y): (i32, i32),
    (w, h): (i32, i32),
) -> impl Iterator<Item = usize> {
    (y..y + h)
        .flat_map(move |fy| (x..x + w).map(move |fx| (fx, fy)))
        .filter(|&(fx, fy)| map.in_bounds(fx, fy))
        .map(|(fx, fy)| tile_index(map, fx, fy))
}

/// The squared distance between two tiles, in tiles².
pub(crate) fn distance_sq(a: (i32, i32), b: (i32, i32)) -> i32 {
    (a.0 - b.0).pow(2) + (a.1 - b.1).pow(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{rock_map, rules};

    #[test]
    fn the_ring_is_the_tiles_around_a_footprint_on_the_map() {
        let map = Map::new(10, 10);
        let ring: Vec<_> = ring(&map, (2, 2), (2, 1)).collect();
        assert_eq!(ring.len(), 4 * 3 - 2);
        assert!(!ring.contains(&(2, 2)) && !ring.contains(&(3, 2)));
        assert_eq!(ring.first(), Some(&(1, 1)));
        assert_eq!(
            super::ring(&map, (0, 0), (1, 1)).count(),
            3,
            "cut off at the edge"
        );
    }

    #[test]
    fn sites_come_nearest_first() {
        let world = World::new(rules(), rock_map(8, 6), 0);
        let sites: Vec<_> = sites_by_distance(&world, (2, 2), (4, 3)).collect();
        assert_eq!(sites.len(), 7 * 5);
        assert_eq!(sites[0], (3, 2), "centred on the point");
        assert!(sites.windows(2).all(|w| {
            distance_sq((w[0].0 + 1, w[0].1 + 1), (4, 3))
                <= distance_sq((w[1].0 + 1, w[1].1 + 1), (4, 3))
        }));
        let yard = world.rules().building_kind("construction_yard").unwrap();
        assert_eq!(footprint(&world, yard), Some((3, 3)));
        assert_eq!(tile_index(world.map(), 3, 2), 19);
    }

    #[test]
    fn sites_near_a_base_are_the_allowed_ones_in_the_same_order() {
        let mut world = World::new(rules(), rock_map(40, 30), 0);
        let yard = world.rules().building_kind("construction_yard").unwrap();
        let refinery = world.rules().building_kind("refinery").unwrap();
        world.spawn_building(PlayerId(0), yard, (5, 20)).unwrap();
        world.spawn_building(PlayerId(1), yard, (30, 5)).unwrap();
        let size = footprint(&world, refinery).unwrap();
        let allowed = |sites: &mut dyn Iterator<Item = (i32, i32)>| -> Vec<(i32, i32)> {
            sites
                .filter(|&site| world.can_place(PlayerId(0), refinery, site).is_ok())
                .collect()
        };
        let near = allowed(&mut sites_near_base(&world, PlayerId(0), size, (6, 21)));
        assert!(!near.is_empty());
        assert_eq!(
            near,
            allowed(&mut sites_by_distance(&world, size, (6, 21))),
            "the same sites as on the whole map"
        );
        assert_eq!(
            sites_near_base(&world, PlayerId(2), size, (6, 21)).count(),
            0,
            "no base, no sites"
        );
        assert_eq!(
            footprint_tiles(world.map(), (39, 0), (2, 1)).collect::<Vec<_>>(),
            [39]
        );
    }
}
