//! A tiny low-poly model kit: convex primitives with flat normals and per-vertex colour,
//! merged into one mesh per model part.

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::PrimitiveTopology;

#[derive(Default)]
pub struct MeshBuilder {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
}

impl MeshBuilder {
    /// Adds a convex polygon (fanned), oriented so its normal points away from `inside`.
    fn face(&mut self, pts: &[Vec3], inside: Vec3, color: Color) {
        let mut pts = pts.to_vec();
        let mut n = (pts[1] - pts[0]).cross(pts[2] - pts[0]);
        if n.length_squared() < 1e-12 {
            return;
        }
        let centroid = pts.iter().copied().sum::<Vec3>() / pts.len() as f32;
        if n.dot(centroid - inside) < 0.0 {
            pts.reverse();
            n = -n;
        }
        let n = n.normalize();
        let c = color.to_linear().to_f32_array();
        for i in 1..pts.len() - 1 {
            for p in [pts[0], pts[i], pts[i + 1]] {
                self.positions.push(p.to_array());
                self.normals.push(n.to_array());
                self.colors.push(c);
            }
        }
    }

    /// A box with chamfered edges. `size` is the full extent; `bevel` the chamfer width.
    pub fn bevel_box(&mut self, t: Transform, size: Vec3, bevel: f32, color: Color) {
        let h = size / 2.0;
        let b = bevel.min(h.min_element() * 0.9);
        // For each corner (sx, sy, sz): one point on each of the three faces meeting there.
        let corner = |s: Vec3, axis: usize| -> Vec3 {
            let mut p = s * (h - Vec3::splat(b));
            p[axis] = s[axis] * h[axis];
            p
        };
        let signs = |i: u32| {
            Vec3::new(
                if i & 1 == 0 { -1.0 } else { 1.0 },
                if i & 2 == 0 { -1.0 } else { 1.0 },
                if i & 4 == 0 { -1.0 } else { 1.0 },
            )
        };
        let tp = |p: Vec3| t.transform_point(p);
        let inside = t.translation;
        // Main faces.
        for axis in 0..3 {
            for s in [-1.0f32, 1.0] {
                let (a1, a2) = ((axis + 1) % 3, (axis + 2) % 3);
                let mut quad = Vec::new();
                for (u, v) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                    let mut sv = Vec3::ZERO;
                    sv[axis] = s;
                    sv[a1] = u;
                    sv[a2] = v;
                    quad.push(tp(corner(sv, axis)));
                }
                self.face(&quad, inside, color);
            }
        }
        if b <= 0.0 {
            return;
        }
        // Edge faces: between faces `a1` and `a2`, running along `axis`.
        for axis in 0..3 {
            let (a1, a2) = ((axis + 1) % 3, (axis + 2) % 3);
            for (s1, s2) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let mut pts = Vec::new();
                for (along, which) in [(-1.0, a1), (-1.0, a2), (1.0, a2), (1.0, a1)] {
                    let mut sv = Vec3::ZERO;
                    sv[axis] = along;
                    sv[a1] = s1;
                    sv[a2] = s2;
                    pts.push(tp(corner(sv, which)));
                }
                self.face(&pts, inside, color);
            }
        }
        // Corner triangles.
        for i in 0..8 {
            let s = signs(i);
            let pts = [tp(corner(s, 0)), tp(corner(s, 1)), tp(corner(s, 2))];
            self.face(&pts, inside, color);
        }
    }

    pub fn cuboid(&mut self, t: Transform, size: Vec3, color: Color) {
        self.bevel_box(t, size, 0.0, color);
    }

    /// An n-sided prism or frustum along local Y, from y=0 to y=height.
    pub fn prism(
        &mut self,
        t: Transform,
        sides: u32,
        r_bottom: f32,
        r_top: f32,
        height: f32,
        color: Color,
    ) {
        let ring = |r: f32, y: f32| -> Vec<Vec3> {
            (0..sides)
                .map(|i| {
                    let a = i as f32 / sides as f32 * std::f32::consts::TAU;
                    t.transform_point(Vec3::new(a.cos() * r, y, a.sin() * r))
                })
                .collect()
        };
        let bottom = ring(r_bottom, 0.0);
        let top = ring(r_top, height);
        let inside = t.transform_point(Vec3::new(0.0, height / 2.0, 0.0));
        if r_top > 1e-4 {
            self.face(&top, inside, color);
        }
        self.face(&bottom, inside, color);
        for i in 0..sides as usize {
            let j = (i + 1) % sides as usize;
            if r_top > 1e-4 {
                self.face(&[bottom[i], bottom[j], top[j], top[i]], inside, color);
            } else {
                self.face(&[bottom[i], bottom[j], top[0]], inside, color);
            }
        }
    }

    /// A wedge: a box whose top face slopes from full height at -z to `low` at +z.
    pub fn wedge(&mut self, t: Transform, size: Vec3, low: f32, color: Color) {
        let h = size / 2.0;
        let p = |x: f32, y: f32, z: f32| t.transform_point(Vec3::new(x, y, z));
        let yl = -h.y + low;
        let v = [
            p(-h.x, -h.y, -h.z),
            p(h.x, -h.y, -h.z),
            p(h.x, -h.y, h.z),
            p(-h.x, -h.y, h.z),
            p(-h.x, h.y, -h.z),
            p(h.x, h.y, -h.z),
            p(h.x, yl, h.z),
            p(-h.x, yl, h.z),
        ];
        let inside = t.transform_point(Vec3::new(0.0, -h.y + (h.y * 2.0 + low) / 4.0, 0.0));
        for f in [
            [0, 1, 2, 3],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [3, 2, 6, 7],
            [0, 3, 7, 4],
            [1, 2, 6, 5],
        ] {
            self.face(&f.map(|i| v[i]), inside, color);
        }
    }

    pub fn build(self) -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colors)
    }
}

pub fn at(x: f32, y: f32, z: f32) -> Transform {
    Transform::from_xyz(x, y, z)
}
