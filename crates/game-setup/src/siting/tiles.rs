//! Tiles and footprints: the ring of tiles around a footprint, where footprints fit, distances.

use game_core::{BuildingKind, Map, World};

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
}
