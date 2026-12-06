//! TEMPORARY hand-made map, shown until generated maps replace it (backlog M1-05). Then the
//! call in `app::run` becomes `game_core::mapgen::generate(&MapGenParams::default())` and this
//! module is deleted.
//!
//! The layout exercises every case the terrain art handles: open sand, a dune belt crossing
//! the whole map, a rock plateau with a mountain ridge on the north edge, a second plateau on
//! the east edge with a small peak, a lone outcrop, and ore fields of different richness on
//! sand, on dunes and against the south edge.

use game_core::{Map, Terrain};

use crate::noise;

const WIDTH: i32 = 96;
const HEIGHT: i32 = 64;

/// How far blob edges wander from a perfect ellipse, in tiles.
const ROUGHNESS: f32 = 1.5;
/// Noise stream for blob edges.
const EDGE_SALT: u32 = 0x7E57;

/// An elliptical area with a ragged edge.
struct Blob {
    centre: (i32, i32),
    radii: (i32, i32),
}

impl Blob {
    const fn new(centre: (i32, i32), radii: (i32, i32)) -> Blob {
        Blob { centre, radii }
    }

    /// How far inside the blob `(x, y)` is: 1 at the centre, 0 at the edge, negative outside.
    fn depth(&self, x: i32, y: i32) -> f32 {
        let dx = (x - self.centre.0) as f32 / self.radii.0 as f32;
        let dy = (y - self.centre.1) as f32 / self.radii.1 as f32;
        let ragged = (noise::value(x, y, 3, EDGE_SALT) * 2.0 - 1.0) * ROUGHNESS;
        let radius = self.radii.0.min(self.radii.1) as f32;
        1.0 - (dx * dx + dy * dy).sqrt() + ragged / radius
    }
}

/// An ore field: `peak` ore at its centre, thinning toward its edge.
struct OreField {
    area: Blob,
    peak: u16,
}

impl OreField {
    /// Ore at `(x, y)`: rich across most of the field, thinning quickly near its edge.
    fn richness(&self, x: i32, y: i32) -> f32 {
        self.area.depth(x, y).clamp(0.0, 1.0).sqrt() * f32::from(self.peak)
    }
}

/// Builds the 96×64 test map.
#[must_use]
pub fn build() -> Map {
    let rock = [
        Blob::new((22, 8), (17, 12)),
        Blob::new((82, 46), (16, 10)),
        Blob::new((54, 24), (4, 3)),
    ];
    let mountains = [
        Blob::new((20, 3), (10, 4)),
        Blob::new((30, 12), (3, 2)),
        Blob::new((86, 44), (3, 2)),
    ];
    let ore = [
        OreField {
            area: Blob::new((46, 46), (7, 6)),
            peak: 1000,
        },
        OreField {
            area: Blob::new((22, 40), (6, 4)),
            peak: 600,
        },
        OreField {
            area: Blob::new((64, 63), (6, 4)),
            peak: 250,
        },
        OreField {
            area: Blob::new((46, 8), (3, 3)),
            peak: 800,
        },
    ];

    let mut map = Map::new(WIDTH, HEIGHT);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let terrain = if mountains.iter().any(|b| b.depth(x, y) > 0.0) {
                Terrain::Mountain
            } else if rock.iter().any(|b| b.depth(x, y) > 0.0) {
                Terrain::Rock
            } else if in_dune_belt(x, y) {
                Terrain::Dunes
            } else {
                Terrain::Sand
            };
            map.set_terrain(x, y, terrain);
            if terrain.is_passable() && !terrain.is_buildable() {
                let amount = ore
                    .iter()
                    .map(|field| field.richness(x, y))
                    .fold(0.0, f32::max);
                map.set_ore(x, y, amount.round() as u16);
            }
        }
    }
    map
}

/// A wavy band of dunes from the west edge to the east edge, rising toward the north-east.
fn in_dune_belt(x: i32, y: i32) -> bool {
    const HALF_WIDTH: f32 = 4.0;
    let centre = 46.0 - x as f32 * 0.3 + (noise::value(x, 0, 12, EDGE_SALT) - 0.5) * 8.0;
    let half_width = HALF_WIDTH + (noise::value(x, y, 4, EDGE_SALT + 1) - 0.5) * 3.0;
    (y as f32 - centre).abs() < half_width
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_every_terrain_and_ore() {
        let map = build();
        assert_eq!((map.width(), map.height()), (WIDTH, HEIGHT));
        for terrain in Terrain::ALL {
            assert!(
                map.terrain_layer().contains(&terrain),
                "{terrain:?} missing"
            );
        }
        let ore_tiles = map.ore_layer().iter().filter(|&&ore| ore > 0).count();
        assert!(ore_tiles > 50, "{ore_tiles} ore tiles");
    }

    #[test]
    fn ore_lies_only_on_sand_and_dunes() {
        let map = build();
        for (&terrain, &ore) in map.terrain_layer().iter().zip(map.ore_layer()) {
            if ore > 0 {
                assert!(
                    matches!(terrain, Terrain::Sand | Terrain::Dunes),
                    "{terrain:?}"
                );
            }
        }
    }

    #[test]
    fn ore_amounts_vary() {
        let map = build();
        let amounts: Vec<u16> = map.ore_layer().iter().copied().filter(|&a| a > 0).collect();
        let (min, max) = (amounts.iter().min().unwrap(), amounts.iter().max().unwrap());
        assert!(*min < 200 && *max > 800, "ore from {min} to {max}");
    }

    #[test]
    fn terrain_reaches_the_map_edges() {
        let map = build();
        let edge_terrain = |tiles: &mut dyn Iterator<Item = (i32, i32)>| {
            let mut found: Vec<Terrain> =
                tiles.map(|(x, y)| map.get(x, y).unwrap().terrain).collect();
            found.sort();
            found.dedup();
            found
        };
        let north = edge_terrain(&mut (0..WIDTH).map(|x| (x, 0)));
        let east = edge_terrain(&mut (0..HEIGHT).map(|y| (WIDTH - 1, y)));
        let west = edge_terrain(&mut (0..HEIGHT).map(|y| (0, y)));
        assert!(north.contains(&Terrain::Mountain), "north: {north:?}");
        assert!(
            east.contains(&Terrain::Rock) && east.contains(&Terrain::Dunes),
            "east: {east:?}"
        );
        assert!(west.contains(&Terrain::Dunes), "west: {west:?}");
        let south_ore = (0..WIDTH).any(|x| map.get(x, HEIGHT - 1).unwrap().ore > 0);
        assert!(south_ore, "an ore field touches the south edge");
    }
}
