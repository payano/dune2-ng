//! Chunk meshes from the [`Surface`]: two triangles per grid cell, smooth normals that stay
//! sharp along cliff edges.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::math::{IRect, Vec3};
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};

use super::surface::{SUB, Surface};

/// Faces meeting at more than this angle keep separate normals: the edge looks sharp.
const CREASE_DEGREES: f32 = 32.0;

/// Vertex data of one chunk. World axes: x = map x, z = map y, y = up.
#[derive(Debug, Default)]
pub struct ChunkMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// Blend weights: dunes, rock, mountain, ore (see [`super::surface::Splat`]).
    pub splat: Vec<[f32; 4]>,
    /// `[ramp weight, 0]`.
    pub extra: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

impl ChunkMesh {
    /// Builds the mesh of the tiles in `tiles` (inclusive), which must lie on the surface's
    /// grid. Normals at the chunk's border take the neighbouring cells into account, so chunks
    /// join without seams.
    pub fn build(surface: &Surface, tiles: IRect) -> ChunkMesh {
        let cells = IRect::new(
            tiles.min.x * SUB,
            tiles.min.y * SUB,
            (tiles.max.x + 1) * SUB - 1,
            (tiles.max.y + 1) * SUB - 1,
        );
        let grid = surface.vertex_bounds();
        let all_cells = IRect::new(grid.min.x, grid.min.y, grid.max.x - 1, grid.max.y - 1);
        let near = Cells::compute(surface, cells.inflate(1).intersect(all_cells));

        let mut mesh = ChunkMesh::default();
        let mut emitted: HashMap<(i32, i32, u8), u32> = HashMap::new();
        let cos_crease = CREASE_DEGREES.to_radians().cos();
        for cz in cells.min.y..=cells.max.y {
            for cx in cells.min.x..=cells.max.x {
                for tri in 0..2 {
                    let corners = near.triangle(cx, cz, tri);
                    let own = near.normal(cx, cz, tri).normalize();
                    for (gx, gz) in corners {
                        // Smooth over the faces around this vertex that bend little from
                        // this one; faces across a crease are left out.
                        let around = near.around(gx, gz);
                        let mut mask = 0u8;
                        for (bit, &(ax, az, at)) in around.iter().enumerate() {
                            if near.normal(ax, az, at).normalize().dot(own) >= cos_crease {
                                mask |= 1 << bit;
                            }
                        }
                        let index = *emitted.entry((gx, gz, mask)).or_insert_with(|| {
                            let normal: Vec3 = around
                                .iter()
                                .enumerate()
                                .filter(|(bit, _)| mask & (1 << bit) != 0)
                                .map(|(_, &(ax, az, at))| near.normal(ax, az, at))
                                .sum();
                            mesh.push_vertex(surface, gx, gz, normal.normalize());
                            (mesh.positions.len() - 1) as u32
                        });
                        mesh.indices.push(index);
                    }
                }
            }
        }
        mesh
    }

    fn push_vertex(&mut self, surface: &Surface, gx: i32, gz: i32, normal: Vec3) {
        let splat = surface.splat(gx, gz);
        self.positions
            .push(vertex_position(surface, gx, gz).to_array());
        self.normals.push(normal.to_array());
        self.splat.push(splat.layers);
        self.extra.push([splat.ramp, 0.0]);
    }

    /// The Bevy mesh. Blend weights travel as vertex colours, the ramp weight as UVs.
    pub fn into_mesh(self) -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.splat)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.extra)
        .with_inserted_indices(Indices::U32(self.indices))
    }
}

fn vertex_position(surface: &Surface, gx: i32, gz: i32) -> Vec3 {
    Vec3::new(
        gx as f32 / SUB as f32,
        surface.height(gx, gz),
        gz as f32 / SUB as f32,
    )
}

/// Triangulation and face normals of a rectangle of grid cells. Cell `(cx, cz)` spans
/// vertices `(cx, cz)` to `(cx + 1, cz + 1)`.
struct Cells {
    rect: IRect,
    /// Per cell: whether it is split along the diagonal from `(cx, cz)` to `(cx+1, cz+1)`.
    main_diagonal: Vec<bool>,
    /// Per cell and triangle: the face normal scaled by twice the triangle's area.
    normals: Vec<[Vec3; 2]>,
}

impl Cells {
    fn compute(surface: &Surface, rect: IRect) -> Cells {
        let mut cells = Cells {
            rect,
            main_diagonal: Vec::new(),
            normals: Vec::new(),
        };
        for cz in rect.min.y..=rect.max.y {
            for cx in rect.min.x..=rect.max.x {
                let h = |dx, dz| surface.height(cx + dx, cz + dz);
                // Split along the diagonal whose ends differ least, so creases follow the
                // contour of a cliff instead of cutting across it.
                let main = (h(0, 0) - h(1, 1)).abs() <= (h(1, 0) - h(0, 1)).abs();
                cells.main_diagonal.push(main);
                let normal = |tri| {
                    let [a, b, c] = triangle_corners(cx, cz, main, tri)
                        .map(|(gx, gz)| vertex_position(surface, gx, gz));
                    (b - a).cross(c - a)
                };
                cells.normals.push([normal(0), normal(1)]);
            }
        }
        cells
    }

    fn index(&self, cx: i32, cz: i32) -> Option<usize> {
        let r = self.rect;
        (cx >= r.min.x && cz >= r.min.y && cx <= r.max.x && cz <= r.max.y)
            .then(|| ((cz - r.min.y) * (r.width() + 1) + (cx - r.min.x)) as usize)
    }

    fn triangle(&self, cx: i32, cz: i32, tri: usize) -> [(i32, i32); 3] {
        let main = self.main_diagonal[self.index(cx, cz).expect("cell in range")];
        triangle_corners(cx, cz, main, tri)
    }

    fn normal(&self, cx: i32, cz: i32, tri: usize) -> Vec3 {
        self.normals[self.index(cx, cz).expect("cell in range")][tri]
    }

    /// The triangles that have vertex `(gx, gz)` as a corner, in a fixed order, as
    /// `(cx, cz, triangle)`.
    fn around(&self, gx: i32, gz: i32) -> Vec<(i32, i32, usize)> {
        let mut out = Vec::with_capacity(6);
        for (cx, cz) in [(gx - 1, gz - 1), (gx, gz - 1), (gx - 1, gz), (gx, gz)] {
            if self.index(cx, cz).is_none() {
                continue;
            }
            for tri in 0..2 {
                if self.triangle(cx, cz, tri).contains(&(gx, gz)) {
                    out.push((cx, cz, tri));
                }
            }
        }
        out
    }
}

/// The corners of triangle `tri` (0 or 1) of cell `(cx, cz)`, counter-clockwise seen from
/// above.
fn triangle_corners(cx: i32, cz: i32, main_diagonal: bool, tri: usize) -> [(i32, i32); 3] {
    let (v00, v10, v01, v11) = ((cx, cz), (cx + 1, cz), (cx, cz + 1), (cx + 1, cz + 1));
    match (main_diagonal, tri) {
        (true, 0) => [v00, v01, v11],
        (true, _) => [v00, v11, v10],
        (false, 0) => [v00, v01, v10],
        (false, _) => [v10, v01, v11],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::{Map, Terrain};

    fn plateau() -> Surface {
        let mut map = Map::new(8, 8);
        for cy in 3..=5 {
            for cx in 3..=5 {
                map.set_corner_height(cx, cy, Map::STEPS_PER_LEVEL);
            }
        }
        map.set_terrain(4, 4, Terrain::Rock);
        Surface::build(&map)
    }

    #[test]
    fn triangles_face_up() {
        let surface = plateau();
        let mesh = ChunkMesh::build(&surface, IRect::new(0, 0, 7, 7));
        let p = |i: u32| Vec3::from_array(mesh.positions[i as usize]);
        for t in mesh.indices.chunks(3) {
            let normal = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            assert!(normal.y > 0.0, "triangle {t:?} faces down");
        }
        for n in &mesh.normals {
            let n = Vec3::from_array(*n);
            assert!(n.y > 0.0 && (n.length() - 1.0).abs() < 1e-4, "{n}");
        }
    }

    #[test]
    fn flat_ground_shares_vertices() {
        let map = Map::new(4, 4);
        let surface = Surface::build(&map);
        let mesh = ChunkMesh::build(&surface, IRect::new(0, 0, 3, 3));
        let side = (4 * SUB + 1) as usize;
        assert_eq!(mesh.positions.len(), side * side);
        assert_eq!(mesh.indices.len(), (4 * SUB * 4 * SUB * 6) as usize);
        assert!(mesh.normals.iter().all(|n| *n == [0.0, 1.0, 0.0]));
    }

    #[test]
    fn cliff_edges_split_normals() {
        let surface = plateau();
        let mesh = ChunkMesh::build(&surface, IRect::new(0, 0, 7, 7));
        let side = (8 * SUB + 1) as usize;
        assert!(mesh.positions.len() > side * side, "no vertex was split");
    }

    #[test]
    fn neighbouring_chunks_agree_on_their_shared_edge() {
        let surface = plateau();
        let west = ChunkMesh::build(&surface, IRect::new(0, 0, 3, 7));
        let east = ChunkMesh::build(&surface, IRect::new(4, 0, 7, 7));
        let edge = |mesh: &ChunkMesh| {
            let mut v: Vec<_> = mesh
                .positions
                .iter()
                .zip(&mesh.normals)
                .filter(|(p, _)| p[0] == 4.0)
                .map(|(p, n)| format!("{p:?} {n:?}"))
                .collect();
            v.sort();
            v.dedup();
            v
        };
        let (w, e) = (edge(&west), edge(&east));
        // Every position on the edge appears in both; the shared normals agree where the
        // faces on both sides are smooth.
        let pos = |v: &[String]| {
            let mut p: Vec<String> = v
                .iter()
                .map(|s| s.split(" [").next().unwrap().to_owned())
                .collect();
            p.dedup();
            p
        };
        assert_eq!(pos(&w), pos(&e));
        assert!(w.iter().filter(|s| e.contains(s)).count() >= (8 * SUB) as usize / 2);
    }
}
