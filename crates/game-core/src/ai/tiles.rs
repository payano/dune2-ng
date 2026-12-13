//! Tile helpers the AI's decisions share: distances, open ground, the tiles around a
//! footprint and the ground its units must reach to fight.

use crate::world::World;

/// How far around its ideal point a rally point is sought, in tiles.
pub(super) const RALLY_SEARCH: i32 = 10;

/// The point opposite `home` through the map centre: where an enemy is expected.
pub(super) fn opposite(world: &World, home: (i32, i32)) -> (i32, i32) {
    let map = world.map();
    (map.width() - 1 - home.0, map.height() - 1 - home.1)
}

/// The walkable region ([`Pathfinder::region`](crate::units::path::Pathfinder::region)) of the
/// open tile nearest the point opposite `home`: the ground units must reach to fight. Units
/// gather only where they can reach it.
pub(super) fn field_region(world: &World, home: (i32, i32)) -> Option<u32> {
    let (x, y) = nearest_open(world, opposite(world, home), RALLY_SEARCH)?;
    world.pathfinder.region(x, y)
}

/// The walkable region of the open tile nearest `home`: the ground the base stands on.
pub(super) fn ground_region(world: &World, home: (i32, i32)) -> Option<u32> {
    let (x, y) = nearest_open(world, home, RALLY_SEARCH)?;
    world.pathfinder.region(x, y)
}

/// Whether `(x, y)` is open and in the `field` region (any region if `None`).
pub(super) fn in_field(world: &World, field: Option<u32>, x: i32, y: i32) -> bool {
    is_open(world, x, y) && field.is_none_or(|r| world.pathfinder.region(x, y) == Some(r))
}

/// The middle tile of a footprint.
pub(super) fn centre(origin: (i32, i32), size: (i32, i32)) -> (i32, i32) {
    (origin.0 + size.0 / 2, origin.1 + size.1 / 2)
}

/// The squared distance between two tiles, in tiles².
pub(super) fn dist2(a: (i32, i32), b: (i32, i32)) -> i32 {
    (a.0 - b.0).pow(2) + (a.1 - b.1).pow(2)
}

/// The floor of the square root of a non-negative `n`.
pub(super) fn isqrt(n: i32) -> i32 {
    let mut r = 0;
    while (r + 1) * (r + 1) <= n {
        r += 1;
    }
    r
}

/// A passable tile with no building on it.
pub(super) fn is_open(world: &World, x: i32, y: i32) -> bool {
    world.map().is_passable(x, y) && !world.map().is_blocked(x, y)
}

/// The tiles touching a footprint, edge or corner.
pub(super) fn ring(origin: (i32, i32), size: (i32, i32)) -> impl Iterator<Item = (i32, i32)> {
    let (x0, y0, x1, y1) = (
        origin.0 - 1,
        origin.1 - 1,
        origin.0 + size.0,
        origin.1 + size.1,
    );
    (y0..=y1)
        .flat_map(move |y| (x0..=x1).map(move |x| (x, y)))
        .filter(move |&(x, y)| x == x0 || x == x1 || y == y0 || y == y1)
}

/// The open tile nearest `point` within `radius` tiles (ties to the lower row, then column).
pub(super) fn nearest_open(world: &World, point: (i32, i32), radius: i32) -> Option<(i32, i32)> {
    (-radius..=radius)
        .flat_map(|dy| (-radius..=radius).map(move |dx| (point.0 + dx, point.1 + dy)))
        .filter(|&(x, y)| is_open(world, x, y))
        .min_by_key(|&t| (dist2(t, point), t.1, t.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::tests::{P0, YARD, rock_map, rules};
    use crate::map::Terrain;
    use alloc::vec::Vec;

    #[test]
    fn isqrt_rounds_down() {
        let roots: Vec<i32> = [0, 1, 3, 4, 8, 9, 99, 100].map(isqrt).to_vec();
        assert_eq!(roots, [0, 1, 1, 2, 2, 3, 9, 10]);
    }

    #[test]
    fn the_ring_is_the_tiles_touching_a_footprint() {
        let tiles: Vec<_> = ring((1, 1), (2, 1)).collect();
        let expected = [
            (0, 0),
            (1, 0),
            (2, 0),
            (3, 0),
            (0, 1),
            (3, 1),
            (0, 2),
            (1, 2),
            (2, 2),
            (3, 2),
        ];
        assert_eq!(tiles, expected);
    }

    #[test]
    fn the_nearest_open_tile_skips_buildings_and_mountains() {
        // The yard covers (4..7, 4..7); a mountain at (5, 3) above it.
        let mut map = rock_map(40, 40);
        map.set_terrain(5, 3, Terrain::Mountain);
        let mut world = World::new(rules(), map, 1);
        world.spawn_building(P0, YARD, (4, 4)).expect("rock");
        assert_eq!(nearest_open(&world, (5, 5), 1), None);
        assert_eq!(nearest_open(&world, (5, 5), 2), Some((3, 5)));
        assert_eq!(opposite(&world, (5, 5)), (34, 34));
    }
}
