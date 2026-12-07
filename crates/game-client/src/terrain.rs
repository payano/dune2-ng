//! Placeholder terrain: the map's height layer as one flat-shaded mesh, coloured by terrain.
//!
//! Just enough to see the map in 3D until M1-21 brings the chunked terrain mesh with blended
//! materials. Every tile is a quad on its four corner heights, so ramps and cliffs appear
//! exactly where the simulation has them.

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use game_core::{Map, Terrain};

use crate::sim::Sim;

/// World units per height step. One plateau level ([`Map::STEPS_PER_LEVEL`] steps) is 0.9
/// tiles high, as confirmed with the look prototype (M1-18).
pub const STEP_HEIGHT: f32 = 0.9 / Map::STEPS_PER_LEVEL as f32;

/// Spawns the terrain mesh of the map in [`Sim`].
pub fn spawn(
    mut commands: Commands,
    sim: Res<Sim>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let data = MeshData::build(sim.world().map());
    let mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, data.positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, data.normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, data.colors)
    .with_inserted_indices(Indices::U32(data.indices));
    commands.spawn((
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(materials.add(StandardMaterial {
            // The vertex colours carry the terrain colour.
            base_color: Color::WHITE,
            perceptual_roughness: 0.92,
            reflectance: 0.2,
            ..default()
        })),
    ));
}

/// Vertex data: four vertices per tile (its own, so each tile is flat-shaded), two triangles.
/// World axes: x = tile x, z = tile y, y = up.
struct MeshData {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    /// Linear RGBA.
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl MeshData {
    fn build(map: &Map) -> MeshData {
        let tiles = (map.width() * map.height()) as usize;
        let mut data = MeshData {
            positions: Vec::with_capacity(tiles * 4),
            normals: Vec::with_capacity(tiles * 4),
            colors: Vec::with_capacity(tiles * 4),
            indices: Vec::with_capacity(tiles * 6),
        };
        for y in 0..map.height() {
            for x in 0..map.width() {
                data.push_tile(map, x, y);
            }
        }
        data
    }

    fn push_tile(&mut self, map: &Map, x: i32, y: i32) {
        let (Some(tile), Some(corners), Some(slope)) =
            (map.get(x, y), map.tile_corners(x, y), map.slope(x, y))
        else {
            return;
        };
        let [nw, ne, sw, se] = corners.map(|h| f32::from(h) * STEP_HEIGHT);
        let (x0, z0) = (x as f32, y as f32);
        let quad = [
            Vec3::new(x0, nw, z0),
            Vec3::new(x0 + 1.0, ne, z0),
            Vec3::new(x0, sw, z0 + 1.0),
            Vec3::new(x0 + 1.0, se, z0 + 1.0),
        ];
        // Cross of the diagonals: the average normal of a quad, upward.
        let normal = (quad[3] - quad[0]).cross(quad[1] - quad[2]).normalize();
        let color = tile_color(tile.terrain, tile.ore, slope > Map::MAX_WALK_SLOPE);
        let base = self.positions.len() as u32;
        for corner in quad {
            self.positions.push(corner.to_array());
            self.normals.push(normal.to_array());
            self.colors.push(color);
        }
        // Counter-clockwise seen from above (+y), Bevy's front face.
        self.indices.extend([0, 2, 1, 1, 2, 3].map(|i| base + i));
    }
}

/// Flat placeholder colours in the palette of the look prototype.
fn tile_color(terrain: Terrain, ore: u16, cliff: bool) -> [f32; 4] {
    let srgb = match terrain {
        _ if cliff => [0.48, 0.36, 0.27],
        Terrain::Sand => [0.80, 0.62, 0.40],
        Terrain::Dunes => [0.86, 0.68, 0.44],
        Terrain::Rock => [0.50, 0.42, 0.36],
        Terrain::Mountain => [0.44, 0.37, 0.33],
    };
    let srgb = if ore > 0 && !cliff {
        [0.42, 0.50, 0.44]
    } else {
        srgb
    };
    Color::srgb(srgb[0], srgb[1], srgb[2])
        .to_linear()
        .to_f32_array()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesh_follows_corner_heights() {
        let mut map = Map::new(3, 2);
        map.set_corner_height(1, 1, 4);
        let data = MeshData::build(&map);
        assert_eq!(data.positions.len(), 3 * 2 * 4);
        assert_eq!(data.indices.len(), 3 * 2 * 6);
        assert!(
            data.indices
                .iter()
                .all(|&i| (i as usize) < data.positions.len())
        );
        // Corner (1, 1) is the south-east vertex of tile (0, 0), the first quad.
        assert_eq!(data.positions[3], [1.0, 4.0 * STEP_HEIGHT, 1.0]);
        assert_eq!(data.positions[0], [0.0, 0.0, 0.0]);
        // Every normal points up and is unit length.
        for n in &data.normals {
            let n = Vec3::from_array(*n);
            assert!(n.y > 0.0 && (n.length() - 1.0).abs() < 1e-5, "{n}");
        }
    }

    #[test]
    fn triangles_face_up() {
        let data = MeshData::build(&Map::new(1, 1));
        let p = |i: usize| Vec3::from_array(data.positions[data.indices[i] as usize]);
        for t in (0..data.indices.len()).step_by(3) {
            let normal = (p(t + 1) - p(t)).cross(p(t + 2) - p(t));
            assert!(normal.y > 0.0, "triangle {t} faces down");
        }
    }

    #[test]
    fn one_level_matches_the_prototype() {
        assert!((STEP_HEIGHT * f32::from(Map::STEPS_PER_LEVEL) - 0.9).abs() < 1e-6);
    }
}
