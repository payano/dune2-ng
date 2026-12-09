//! Ore drawn as small clusters of crystals, one merged mesh per chunk. More ore on a tile
//! means more clusters ([`ore_level`]); the layout per tile is fixed by a hash of its position,
//! so re-meshing doesn't make crystals jump.
//!
//! Each chunk has two meshes: [`Detail::Near`] with every crystal, and [`Detail::Far`] with one
//! plain crystal per cluster, for when single crystals are a pixel or two wide.

use bevy::asset::RenderAssetUsages;
use bevy::math::{IRect, Quat, Vec3};
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use bevy::prelude::*;
use game_core::Map;

use super::noise;
use super::surface::Surface;

/// Ore per extra crystal cluster on a tile (generated fields hold 300 to 900).
const ORE_PER_CLUSTER: u16 = 300;
/// Most clusters on one tile.
const MAX_CLUSTERS: u16 = 3;
/// Sides of a crystal's prism, near and far.
const NEAR_SIDES: usize = 6;
const FAR_SIDES: usize = 3;

/// How much of each cluster a mesh draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    /// Every crystal.
    Near,
    /// One crystal per cluster, as tall as its tallest and as wide as the cluster's core.
    Far,
}

/// How many crystal clusters a tile with `ore` shows: `0` without ore, up to [`MAX_CLUSTERS`].
pub fn ore_level(ore: u16) -> u8 {
    if ore == 0 {
        0
    } else {
        (1 + (ore - 1) / ORE_PER_CLUSTER).min(MAX_CLUSTERS) as u8
    }
}

/// The crystal mesh for the tiles in `tiles` (inclusive, clamped to the map), or `None` when
/// they hold no ore.
pub fn build_chunk(map: &Map, surface: &Surface, tiles: IRect, detail: Detail) -> Option<Mesh> {
    let mut out = Crystals {
        detail,
        ..Crystals::default()
    };
    let on_map = tiles.intersect(IRect::new(0, 0, map.width() - 1, map.height() - 1));
    for y in on_map.min.y..=on_map.max.y {
        for x in on_map.min.x..=on_map.max.x {
            let level = map.get(x, y).map_or(0, |t| ore_level(t.ore));
            for cluster in 0..u32::from(level) {
                out.cluster(surface, x, y, cluster);
            }
        }
    }
    (!out.positions.is_empty()).then(|| out.into_mesh())
}

struct Crystals {
    detail: Detail,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    colours: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl Default for Crystals {
    fn default() -> Crystals {
        Crystals {
            detail: Detail::Near,
            positions: Vec::new(),
            normals: Vec::new(),
            colours: Vec::new(),
            indices: Vec::new(),
        }
    }
}

impl Crystals {
    fn cluster(&mut self, surface: &Surface, x: i32, y: i32, cluster: u32) {
        let rnd = |k: u32| noise::cell(x, y, cluster * 64 + k);
        let centre = Vec2::new(x as f32 + 0.2 + 0.6 * rnd(0), y as f32 + 0.2 + 0.6 * rnd(1));
        let count = 3 + (rnd(2) * 3.0) as u32;
        for i in 0..count {
            let r = |k: u32| rnd(8 + i * 8 + k);
            let angle = r(0) * std::f32::consts::TAU;
            let offset = Vec2::from_angle(angle) * (0.04 + 0.12 * r(1)) * f32::from(i > 0);
            let at = centre + offset;
            let base = Vec3::new(at.x, surface.height_at(at.x, at.y) - 0.04, at.y);
            // Lean outward from the cluster's middle.
            let lean = Quat::from_axis_angle(
                Vec3::new(-offset.y, 0.0, offset.x).normalize_or(Vec3::X),
                (0.15 + 0.35 * r(2)) * f32::from(i > 0),
            ) * Quat::from_rotation_y(r(3) * std::f32::consts::TAU);
            let height = 0.16 + 0.26 * r(4) * if i == 0 { 1.3 } else { 1.0 };
            let radius = 0.035 + 0.035 * r(5);
            let tint = Color::srgb(0.25 + 0.15 * r(6), 0.78 + 0.12 * r(7), 0.72)
                .to_linear()
                .to_f32_array();
            match self.detail {
                Detail::Near => self.crystal(base, lean, height, radius, tint, NEAR_SIDES),
                Detail::Far => {
                    // The first crystal stands upright in the middle: widen it to cover the
                    // cluster and stop.
                    self.crystal(base, lean, height, radius + 0.06, tint, FAR_SIDES);
                    return;
                }
            }
        }
    }

    /// A prism with `sides` sides and a pointed tip, flat shaded, standing on `base`.
    fn crystal(
        &mut self,
        base: Vec3,
        rotation: Quat,
        height: f32,
        radius: f32,
        colour: [f32; 4],
        sides: usize,
    ) {
        let ring = |y: f32, r: f32| -> Vec<Vec3> {
            (0..sides)
                .map(|k| {
                    let a = k as f32 / sides as f32 * std::f32::consts::TAU;
                    base + rotation * Vec3::new(a.cos() * r, y, a.sin() * r)
                })
                .collect()
        };
        let bottom = ring(0.0, radius);
        let shoulder = ring(height * 0.72, radius * 0.9);
        let tip = base + rotation * Vec3::new(0.0, height, 0.0);
        for k in 0..sides {
            let n = (k + 1) % sides;
            self.face(&[bottom[k], shoulder[k], shoulder[n], bottom[n]], colour);
            self.face(&[shoulder[k], tip, shoulder[n]], colour);
        }
    }

    /// A flat convex polygon, its corners counter-clockwise seen from outside.
    fn face(&mut self, corners: &[Vec3], colour: [f32; 4]) {
        let normal = (corners[1] - corners[0])
            .cross(corners[2] - corners[0])
            .normalize_or_zero();
        let base = self.positions.len() as u32;
        for c in corners {
            self.positions.push(c.to_array());
            self.normals.push(normal.to_array());
            self.colours.push(colour);
        }
        for k in 1..corners.len() as u32 - 1 {
            self.indices.extend([base, base + k, base + k + 1]);
        }
    }

    fn into_mesh(self) -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colours)
        .with_inserted_indices(Indices::U32(self.indices))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_grow_with_ore_and_cap() {
        assert_eq!(ore_level(0), 0);
        assert_eq!(ore_level(1), 1);
        assert_eq!(ore_level(300), 1);
        assert_eq!(ore_level(301), 2);
        assert_eq!(ore_level(900), 3);
        assert_eq!(ore_level(u16::MAX), 3);
    }

    #[test]
    fn crystals_face_outward_and_sit_on_their_tile() {
        let mut map = Map::new(4, 4);
        map.set_ore(2, 1, 900);
        let surface = Surface::build(&map);
        assert!(build_chunk(&map, &surface, IRect::new(0, 0, 1, 3), Detail::Near).is_none());
        let mesh = build_chunk(&map, &surface, IRect::new(0, 0, 3, 3), Detail::Near).expect("ore");
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("positions");
        };
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(normals)) =
            mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
        else {
            panic!("normals");
        };
        let centre =
            positions.iter().map(|p| Vec3::from_array(*p)).sum::<Vec3>() / positions.len() as f32;
        assert!(
            (1.5..3.5).contains(&centre.x) && (0.5..2.5).contains(&centre.z),
            "{centre}"
        );
        // Every face points away from the middle of its own crystal.
        let per_crystal = NEAR_SIDES * (4 + 3);
        assert_eq!(positions.len() % per_crystal, 0);
        for (ps, ns) in positions
            .chunks(per_crystal)
            .zip(normals.chunks(per_crystal))
        {
            let mid = ps.iter().map(|p| Vec3::from_array(*p)).sum::<Vec3>() / ps.len() as f32;
            for (p, n) in ps.iter().zip(ns) {
                let (p, n) = (Vec3::from_array(*p), Vec3::from_array(*n));
                assert!(n.dot(p - mid) > 0.0, "face at {p} points inward");
            }
        }
    }

    #[test]
    fn far_mesh_has_one_plain_crystal_per_cluster() {
        let mut map = Map::new(8, 8);
        for x in 0..8 {
            map.set_ore(x, 3, 900);
        }
        let surface = Surface::build(&map);
        let all = IRect::new(0, 0, 7, 7);
        let near = build_chunk(&map, &surface, all, Detail::Near).expect("near");
        let far = build_chunk(&map, &surface, all, Detail::Far).expect("far");
        let triangles = |mesh: &Mesh| mesh.indices().map_or(0, |i| i.len() / 3);
        // 8 tiles of 3 clusters, each one crystal of 3 sides × (quad + tip) triangles.
        assert_eq!(triangles(&far), 8 * 3 * FAR_SIDES * 3);
        assert!(
            triangles(&near) >= 6 * triangles(&far),
            "{}",
            triangles(&near)
        );
    }
}
