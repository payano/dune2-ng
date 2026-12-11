//! Chunk meshes from the [`Surface`]: two triangles per lattice cell, smooth normals that
//! stay sharp along cliff edges, and skirts that hide cracks between chunks of different
//! detail.
//!
//! # Levels of detail
//! A chunk is meshed at [`LEVELS`] levels: level `l` uses every `2^l`-th grid vertex, so level 0
//! has [`SUB`] cells per tile side, level 1 half as many and level 2 one. Coarser levels sample
//! the same surface, so every vertex of a coarse mesh is also a vertex of the finer ones.
//! [`level_error`] measures how far a level strays from the full surface, so the level choice
//! can keep detail where it shows.
//!
//! # Skirts
//! Where two chunks of different levels meet, the finer edge has vertices the coarser one
//! skips, and a thin crack can open between them. Every chunk edge inside the grid therefore
//! hangs a vertical strip (skirt) down to below the lowest ground near it, facing outward.
//! It lies under the terrain surface, so it is only visible through such a crack.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::math::{IRect, IVec2, Vec3};
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};

use super::surface::{SUB, Surface};

/// Faces meeting at more than this angle keep separate normals: the edge looks sharp.
const CREASE_DEGREES: f32 = 32.0;
/// Number of detail levels; level `l` steps `2^l` grid vertices per cell.
pub const LEVELS: usize = 3;
const _: () = assert!(
    SUB % (1 << (LEVELS - 1)) == 0,
    "coarsest cell must fit a tile"
);
/// How far below the lowest nearby edge vertex a skirt reaches, in world units.
const SKIRT_EXTRA_DEPTH: f32 = 0.05;
/// How many grid vertices along its edge each way a skirt's depth looks: two tiles, which
/// covers the span of any cell at any level that touches the skirt segments of a point.
pub const SKIRT_REACH: i32 = 2 * SUB;

/// Grid vertices per cell side at `level`.
pub const fn step(level: usize) -> i32 {
    1 << level
}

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
    /// grid, at detail `level`. Normals at the chunk's border take the neighbouring cells into
    /// account, so chunks at the same level join without seams.
    pub fn build(surface: &Surface, tiles: IRect, level: usize) -> ChunkMesh {
        assert!(level < LEVELS, "no detail level {level}");
        let lattice = Lattice {
            surface,
            step: step(level),
        };
        let per_tile = SUB / lattice.step;
        let cells = IRect::new(
            tiles.min.x * per_tile,
            tiles.min.y * per_tile,
            (tiles.max.x + 1) * per_tile - 1,
            (tiles.max.y + 1) * per_tile - 1,
        );
        let near = Cells::compute(&lattice, cells.inflate(1).intersect(lattice.all_cells()));

        let mut mesh = ChunkMesh::default();
        let mut emitted: HashMap<(i32, i32, u8), u32> = HashMap::new();
        let cos_crease = CREASE_DEGREES.to_radians().cos();
        for cz in cells.min.y..=cells.max.y {
            for cx in cells.min.x..=cells.max.x {
                for tri in 0..2 {
                    let corners = near.triangle(cx, cz, tri);
                    let own = near.normal(cx, cz, tri).normalize();
                    for (lx, lz) in corners {
                        // Smooth over the faces around this vertex that bend little from
                        // this one; faces across a crease are left out.
                        let around = near.around(lx, lz);
                        let mut mask = 0u8;
                        for (bit, &(ax, az, at)) in around.iter().enumerate() {
                            if near.normal(ax, az, at).normalize().dot(own) >= cos_crease {
                                mask |= 1 << bit;
                            }
                        }
                        let index = *emitted.entry((lx, lz, mask)).or_insert_with(|| {
                            let normal: Vec3 = around
                                .iter()
                                .enumerate()
                                .filter(|(bit, _)| mask & (1 << bit) != 0)
                                .map(|(_, &(ax, az, at))| near.normal(ax, az, at))
                                .sum();
                            mesh.push_vertex(&lattice, lx, lz, normal.normalize(), None);
                            (mesh.positions.len() - 1) as u32
                        });
                        mesh.indices.push(index);
                    }
                }
            }
        }
        mesh.add_skirts(&lattice, &near, cells);
        mesh
    }

    /// The number of triangles, skirts included.
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }

    /// Adds a vertex at lattice point `(lx, lz)`, or below it at height `skirt_bottom`.
    fn push_vertex(
        &mut self,
        lattice: &Lattice,
        lx: i32,
        lz: i32,
        normal: Vec3,
        skirt_bottom: Option<f32>,
    ) {
        let (gx, gz) = lattice.grid(lx, lz);
        let splat = lattice.surface.splat(gx, gz);
        let mut position = lattice.position(lx, lz);
        if let Some(y) = skirt_bottom {
            position.y = y;
        }
        self.positions.push(position.to_array());
        self.normals.push(normal.to_array());
        self.splat.push(splat.layers);
        self.extra.push([splat.ramp, 0.0]);
    }

    /// Hangs a skirt under every edge of `cells` that doesn't lie on the grid's border.
    fn add_skirts(&mut self, lattice: &Lattice, near: &Cells, cells: IRect) {
        let all = lattice.all_cells();
        // Vertex rectangle of the chunk (inclusive), in lattice units.
        let (x0, z0, x1, z1) = (cells.min.x, cells.min.y, cells.max.x + 1, cells.max.y + 1);
        // Each side: whether it is inside the grid, and which way is outward.
        let sides = [
            (cells.min.y > all.min.y, Vec3::NEG_Z),
            (cells.max.y < all.max.y, Vec3::Z),
            (cells.min.x > all.min.x, Vec3::NEG_X),
            (cells.max.x < all.max.x, Vec3::X),
        ];
        for (inside, outward) in sides {
            if !inside {
                continue;
            }
            // The side's vertices in order.
            let edge: Vec<(i32, i32)> = if outward == Vec3::NEG_Z {
                (x0..=x1).map(|x| (x, z0)).collect()
            } else if outward == Vec3::Z {
                (x0..=x1).map(|x| (x, z1)).collect()
            } else if outward == Vec3::NEG_X {
                (z0..=z1).map(|z| (x0, z)).collect()
            } else {
                (z0..=z1).map(|z| (x1, z)).collect()
            };
            let mut previous: Option<(u32, u32)> = None;
            for (lx, lz) in edge {
                // The surface's smooth normal, so the skirt is lit like the ground above it.
                let normal: Vec3 = near
                    .around(lx, lz)
                    .iter()
                    .map(|&(ax, az, at)| near.normal(ax, az, at))
                    .sum::<Vec3>()
                    .normalize();
                let bottom = lattice.skirt_bottom(lx, lz, outward);
                let top_index = self.positions.len() as u32;
                self.push_vertex(lattice, lx, lz, normal, None);
                self.push_vertex(lattice, lx, lz, normal, Some(bottom));
                if let Some((prev_top, prev_bottom)) = previous {
                    // Two triangles, wound so they face `outward`.
                    let mut quad = [
                        [prev_top, prev_bottom, top_index],
                        [top_index, prev_bottom, top_index + 1],
                    ];
                    let p = |i: u32| Vec3::from_array(self.positions[i as usize]);
                    let face = (p(prev_bottom) - p(prev_top)).cross(p(top_index) - p(prev_top));
                    if face.dot(outward) < 0.0 {
                        for tri in &mut quad {
                            tri.swap(1, 2);
                        }
                    }
                    self.indices.extend(quad.into_iter().flatten());
                }
                previous = Some((top_index, top_index + 1));
            }
        }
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

/// How far the mesh of `tiles` at `level` strays from the full surface, in world units: the
/// largest height difference at any grid vertex, or the largest blend-weight difference times
/// a tile's width (a wrong weight shows over about a tile), whichever is larger. Level 0 is
/// the surface itself.
pub fn level_error(surface: &Surface, tiles: IRect, level: usize) -> f32 {
    let lattice = Lattice {
        surface,
        step: step(level),
    };
    let s = lattice.step;
    let last_cell = |g: i32| (g + 1) * SUB / s - 1;
    let mut error = 0.0f32;
    for gz in tiles.min.y * SUB..=(tiles.max.y + 1) * SUB {
        for gx in tiles.min.x * SUB..=(tiles.max.x + 1) * SUB {
            // The cell holding this vertex (on the chunk's far edge: the last cell).
            let cx = gx.div_euclid(s).min(last_cell(tiles.max.x));
            let cz = gz.div_euclid(s).min(last_cell(tiles.max.y));
            let u = (gx - cx * s) as f32 / s as f32;
            let v = (gz - cz * s) as f32 / s as f32;
            // Barycentric weights of corners 00, 10, 01, 11 in the triangle under (u, v).
            let w = if lattice.main_diagonal(cx, cz) {
                if u >= v {
                    [1.0 - u, u - v, 0.0, v]
                } else {
                    [1.0 - v, 0.0, v - u, u]
                }
            } else if u + v <= 1.0 {
                [1.0 - u - v, u, v, 0.0]
            } else {
                [0.0, 1.0 - v, 1.0 - u, u + v - 1.0]
            };
            let corners = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dz)| {
                let (cgx, cgz) = lattice.grid(cx + dx, cz + dz);
                (surface.height(cgx, cgz), surface.splat(cgx, cgz))
            });
            let mut height = 0.0;
            let mut weights = [0.0f32; 5];
            for (k, (h, splat)) in corners.iter().enumerate() {
                height += w[k] * h;
                for (i, layer) in splat.layers.iter().chain([&splat.ramp]).enumerate() {
                    weights[i] += w[k] * layer;
                }
            }
            let exact = surface.splat(gx, gz);
            let splat_error = exact
                .layers
                .iter()
                .chain([&exact.ramp])
                .zip(weights)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            error = error
                .max((height - surface.height(gx, gz)).abs())
                .max(splat_error);
        }
    }
    error
}

/// The surface's grid seen at one level of detail: lattice point `(lx, lz)` is grid vertex
/// `(lx * step, lz * step)`.
struct Lattice<'a> {
    surface: &'a Surface,
    step: i32,
}

impl Lattice<'_> {
    fn grid(&self, lx: i32, lz: i32) -> (i32, i32) {
        (lx * self.step, lz * self.step)
    }

    fn position(&self, lx: i32, lz: i32) -> Vec3 {
        let (gx, gz) = self.grid(lx, lz);
        Vec3::new(
            gx as f32 / SUB as f32,
            self.surface.height(gx, gz),
            gz as f32 / SUB as f32,
        )
    }

    /// Whether cell `(cx, cz)` is split along the diagonal from `(cx, cz)` to
    /// `(cx + 1, cz + 1)`: the one whose ends differ least in height, so creases follow the
    /// contour of a cliff instead of cutting across it.
    fn main_diagonal(&self, cx: i32, cz: i32) -> bool {
        let h = |dx, dz| self.position(cx + dx, cz + dz).y;
        (h(0, 0) - h(1, 1)).abs() <= (h(1, 0) - h(0, 1)).abs()
    }

    /// All cells of the grid at this level (inclusive).
    fn all_cells(&self) -> IRect {
        let g = self.surface.vertex_bounds();
        IRect::new(
            g.min.x / self.step,
            g.min.y / self.step,
            g.max.x / self.step - 1,
            g.max.y / self.step - 1,
        )
    }

    /// The height a skirt under lattice point `(lx, lz)` on an edge running across `outward`
    /// reaches down to: below every grid vertex on that edge within [`SKIRT_REACH`].
    fn skirt_bottom(&self, lx: i32, lz: i32, outward: Vec3) -> f32 {
        let (gx, gz) = self.grid(lx, lz);
        let along = if outward.x != 0.0 { IVec2::Y } else { IVec2::X };
        let bounds = self.surface.vertex_bounds();
        (-SKIRT_REACH..=SKIRT_REACH)
            .map(|d| IVec2::new(gx, gz) + along * d)
            .filter(|&p| bounds.contains(p))
            .map(|p| self.surface.height(p.x, p.y))
            .fold(f32::MAX, f32::min)
            - SKIRT_EXTRA_DEPTH
    }
}

/// Triangulation and face normals of a rectangle of lattice cells. Cell `(cx, cz)` spans
/// lattice points `(cx, cz)` to `(cx + 1, cz + 1)`.
struct Cells {
    rect: IRect,
    /// Per cell: whether it is split along the diagonal from `(cx, cz)` to `(cx+1, cz+1)`.
    main_diagonal: Vec<bool>,
    /// Per cell and triangle: the face normal scaled by twice the triangle's area.
    normals: Vec<[Vec3; 2]>,
}

impl Cells {
    fn compute(lattice: &Lattice, rect: IRect) -> Cells {
        let mut cells = Cells {
            rect,
            main_diagonal: Vec::new(),
            normals: Vec::new(),
        };
        for cz in rect.min.y..=rect.max.y {
            for cx in rect.min.x..=rect.max.x {
                let main = lattice.main_diagonal(cx, cz);
                cells.main_diagonal.push(main);
                let normal = |tri| {
                    let [a, b, c] = triangle_corners(cx, cz, main, tri)
                        .map(|(lx, lz)| lattice.position(lx, lz));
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

    /// The triangles that have lattice point `(lx, lz)` as a corner, in a fixed order, as
    /// `(cx, cz, triangle)`.
    fn around(&self, lx: i32, lz: i32) -> Vec<(i32, i32, usize)> {
        let mut out = Vec::with_capacity(6);
        for (cx, cz) in [(lx - 1, lz - 1), (lx, lz - 1), (lx - 1, lz), (lx, lz)] {
            if self.index(cx, cz).is_none() {
                continue;
            }
            for tri in 0..2 {
                if self.triangle(cx, cz, tri).contains(&(lx, lz)) {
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
    use game_core::map::mapgen::{self, MapGenParams};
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

    fn p(mesh: &ChunkMesh, i: u32) -> Vec3 {
        Vec3::from_array(mesh.positions[i as usize])
    }

    fn face_normal(mesh: &ChunkMesh, t: &[u32]) -> Vec3 {
        (p(mesh, t[1]) - p(mesh, t[0])).cross(p(mesh, t[2]) - p(mesh, t[0]))
    }

    /// The ground triangles: those that are not part of a skirt (skirts are vertical).
    fn ground(mesh: &ChunkMesh) -> Vec<[u32; 3]> {
        mesh.indices
            .chunks(3)
            .filter(|t| face_normal(mesh, t).y.abs() > 1e-6)
            .map(|t| [t[0], t[1], t[2]])
            .collect()
    }

    #[test]
    fn ground_faces_up_at_every_level() {
        let surface = plateau();
        for level in 0..LEVELS {
            let mesh = ChunkMesh::build(&surface, IRect::new(0, 0, 7, 7), level);
            let cells = (8 * SUB / step(level)) as usize;
            assert_eq!(ground(&mesh).len(), cells * cells * 2, "level {level}");
            for t in ground(&mesh) {
                assert!(face_normal(&mesh, &t).y > 0.0, "triangle {t:?} faces down");
            }
            for n in &mesh.normals {
                let n = Vec3::from_array(*n);
                assert!(n.y > 0.0 && (n.length() - 1.0).abs() < 1e-4, "{n}");
            }
        }
    }

    #[test]
    fn flat_ground_shares_vertices() {
        let map = Map::new(4, 4);
        let surface = Surface::build(&map);
        let mesh = ChunkMesh::build(&surface, IRect::new(0, 0, 3, 3), 0);
        let side = 4 * SUB as usize + 1;
        let used: std::collections::BTreeSet<u32> = ground(&mesh).into_iter().flatten().collect();
        assert_eq!(used.len(), side * side);
        assert!(mesh.normals.iter().all(|n| *n == [0.0, 1.0, 0.0]));
    }

    #[test]
    fn cliff_edges_split_normals() {
        let surface = plateau();
        let mesh = ChunkMesh::build(&surface, IRect::new(0, 0, 7, 7), 0);
        let used: std::collections::BTreeSet<u32> = ground(&mesh).into_iter().flatten().collect();
        let side = (8 * SUB + 1) as usize;
        assert!(used.len() > side * side, "no vertex was split");
    }

    #[test]
    fn coarse_levels_reuse_fine_vertices() {
        let surface = plateau();
        let fine = ChunkMesh::build(&surface, IRect::new(0, 0, 7, 7), 0);
        let coarse = ChunkMesh::build(&surface, IRect::new(0, 0, 7, 7), 2);
        assert!(coarse.triangles() * 8 < fine.triangles());
        for t in ground(&coarse) {
            for i in t {
                assert!(fine.positions.contains(&coarse.positions[i as usize]));
            }
        }
    }

    #[test]
    fn skirts_hang_on_inner_edges_and_face_outward() {
        let surface = plateau();
        // A chunk in the middle of the grid has skirts on all four sides.
        let mesh = ChunkMesh::build(&surface, IRect::new(2, 2, 5, 5), 1);
        let (lo, hi) = (2.0, 6.0);
        let mut sides = [0; 4];
        for t in mesh.indices.chunks(3) {
            let n = face_normal(&mesh, t);
            if n.y.abs() > 1e-6 {
                continue;
            }
            let c = (p(&mesh, t[0]) + p(&mesh, t[1]) + p(&mesh, t[2])) / 3.0;
            let side = if c.z == lo {
                0
            } else if c.z == hi {
                1
            } else if c.x == lo {
                2
            } else {
                assert_eq!(c.x, hi, "skirt off the chunk's edge: {c}");
                3
            };
            let outward = [Vec3::NEG_Z, Vec3::Z, Vec3::NEG_X, Vec3::X][side];
            assert!(n.dot(outward) > 0.0, "skirt facing in on side {side}");
            sides[side] += 1;
        }
        let segments = (4 * SUB / step(1)) as usize;
        assert_eq!(sides, [segments * 2; 4]);

        // A chunk on the grid's border has none there.
        let b = surface.vertex_bounds();
        let tiles = IRect::new(b.min.x / SUB, b.min.y / SUB, b.min.x / SUB + 3, 0);
        let corner = ChunkMesh::build(&surface, tiles, 0);
        for t in corner.indices.chunks(3) {
            if face_normal(&corner, t).y.abs() <= 1e-6 {
                let c = (p(&corner, t[0]) + p(&corner, t[1]) + p(&corner, t[2])) / 3.0;
                assert!(c.x > b.min.x as f32 / SUB as f32 && c.z > b.min.y as f32 / SUB as f32);
            }
        }
    }

    /// Where a fine chunk meets a coarse one, the gap between their edges lies within the
    /// skirts: at every point along the edge both skirts reach below both edges.
    #[test]
    fn skirts_cover_cracks_between_levels() {
        let map = mapgen::generate(&MapGenParams {
            width: 64,
            height: 64,
            seed: 3,
            ..MapGenParams::default()
        });
        let surface = Surface::build(&map);
        for (fine, coarse) in [(0, 2), (0, 1), (1, 2)] {
            let west = ChunkMesh::build(&surface, IRect::new(0, 0, 31, 63), fine);
            let east = ChunkMesh::build(&surface, IRect::new(32, 0, 63, 63), coarse);
            // Each mesh's ground edge height and skirt bottom along x = 32, by z.
            let profile = |mesh: &ChunkMesh| {
                let mut top = Vec::new();
                let mut bottom = Vec::new();
                for t in mesh.indices.chunks(3) {
                    let vertical = face_normal(mesh, t).y.abs() <= 1e-6;
                    for &i in t {
                        let v = p(mesh, i);
                        if v.x == 32.0 {
                            let list = if vertical { &mut bottom } else { &mut top };
                            list.push((v.z, v.y));
                        }
                    }
                }
                for list in [&mut top, &mut bottom] {
                    list.sort_by(|a, b| a.partial_cmp(b).unwrap());
                    list.dedup_by(|a, b| a.0 == b.0 && a.1 >= b.1);
                }
                (top, bottom)
            };
            let at = |line: &[(f32, f32)], z: f32| {
                let i = line.partition_point(|v| v.0 < z).clamp(1, line.len() - 1);
                let (a, b) = (line[i - 1], line[i]);
                a.1 + (b.1 - a.1) * ((z - a.0) / (b.0 - a.0)).clamp(0.0, 1.0)
            };
            let (west_top, west_skirt) = profile(&west);
            let (east_top, east_skirt) = profile(&east);
            for k in 0..=64 * 16 {
                let z = k as f32 / 16.0;
                let gap_low = at(&west_top, z).min(at(&east_top, z));
                for skirt in [&west_skirt, &east_skirt] {
                    assert!(at(skirt, z) < gap_low, "levels {fine}/{coarse}, z {z}");
                }
            }
        }
    }

    #[test]
    fn level_error_grows_with_coarseness_and_vanishes_on_flat_ground() {
        let flat = Surface::build(&Map::new(8, 8));
        for level in 0..LEVELS {
            assert_eq!(level_error(&flat, IRect::new(0, 0, 7, 7), level), 0.0);
        }
        let surface = plateau();
        let errors: Vec<f32> = (0..LEVELS)
            .map(|level| level_error(&surface, IRect::new(0, 0, 7, 7), level))
            .collect();
        assert_eq!(errors[0], 0.0);
        assert!(errors[1] > 0.0 && errors[2] > errors[1], "{errors:?}");
        // The rock tile in the middle loses its centre at level 2: its weight there drops
        // from 1 to the average of its corners.
        assert!(errors[2] >= 0.75, "{errors:?}");
    }

    #[test]
    fn level_error_matches_the_mesh() {
        // Sample the coarse mesh's ground triangles at grid vertices and compare heights.
        let surface = plateau();
        let tiles = IRect::new(0, 0, 7, 7);
        let coarse = ChunkMesh::build(&surface, tiles, 1);
        let mut worst = 0.0f32;
        for t in ground(&coarse) {
            let [a, b, c] = t.map(|i| p(&coarse, i));
            for gz in 0..=8 * SUB {
                for gx in 0..=8 * SUB {
                    let q = Vec3::new(gx as f32 / SUB as f32, 0.0, gz as f32 / SUB as f32);
                    // Barycentric coordinates in the xz plane.
                    let d = (b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z);
                    let l1 = ((q.x - a.x) * (c.z - a.z) - (c.x - a.x) * (q.z - a.z)) / d;
                    let l2 = ((b.x - a.x) * (q.z - a.z) - (q.x - a.x) * (b.z - a.z)) / d;
                    if l1 < -1e-5 || l2 < -1e-5 || l1 + l2 > 1.0 + 1e-5 {
                        continue;
                    }
                    let h = a.y + l1 * (b.y - a.y) + l2 * (c.y - a.y);
                    worst = worst.max((h - surface.height(gx, gz)).abs());
                }
            }
        }
        let error = level_error(&surface, tiles, 1);
        assert!(worst > 0.0 && worst <= error + 1e-5, "{worst} vs {error}");
    }

    #[test]
    fn neighbouring_chunks_agree_on_their_shared_edge() {
        let surface = plateau();
        let west = ChunkMesh::build(&surface, IRect::new(0, 0, 3, 7), 0);
        let east = ChunkMesh::build(&surface, IRect::new(4, 0, 7, 7), 0);
        let edge = |mesh: &ChunkMesh| {
            let mut v: Vec<_> = ground(mesh)
                .into_iter()
                .flatten()
                .map(|i| (mesh.positions[i as usize], mesh.normals[i as usize]))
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
