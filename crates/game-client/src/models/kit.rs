//! The model kit: meshes built in code from convex primitives (box, bevelled box, prism,
//! cylinder, cone, wedge).
//!
//! Every primitive is painted either a fixed colour or the team colour ([`Paint`]). The two go
//! into separate meshes ([`PartMeshes`]): the fixed colours as vertex colours under one shared
//! neutral material, the team areas as grey shades under a material per team colour. So one
//! mesh serves every team, and the team colour is a material slot, as it will be for loaded
//! models.
//!
//! Faces are convex polygons fanned into triangles, with their own vertices (no sharing
//! between faces), counter-clockwise seen from outside. [`Shading::Flat`] gives each face its
//! face normal; [`Shading::Soft`] averages the normals of a primitive's faces that meet at a
//! vertex at less than [`SOFT_CREASE_DEGREES`], so cylinders look round and bevels rounded
//! while caps and box corners stay sharp.
//!
//! Vertex colours are linear: palette colours are written in sRGB and converted here.

use bevy::asset::RenderAssetUsages;
use bevy::math::Affine3A;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;

/// Faces meeting at a smaller angle than this are smoothed by [`Shading::Soft`].
pub const SOFT_CREASE_DEGREES: f32 = 60.0;

/// Where a primitive goes: a [`Transform`], or any affine map (with mirroring or shear, which
/// a `Transform` cannot always hold exactly).
pub trait Frame {
    fn affine(self) -> Affine3A;
}

impl Frame for Transform {
    fn affine(self) -> Affine3A {
        self.compute_affine()
    }
}

impl Frame for Affine3A {
    fn affine(self) -> Affine3A {
        self
    }
}

/// How a primitive is shaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shading {
    /// One normal per face: crisp facets.
    Flat,
    /// Normals averaged across shallow edges (see [`SOFT_CREASE_DEGREES`]).
    Soft,
}

/// What colour a primitive gets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    /// A fixed colour (sRGB), the same for every team.
    Fixed(Color),
    /// The team colour, darkened by `shade` (1.0 = the team colour itself).
    Team(f32),
}

impl Paint {
    /// The full team colour.
    pub const TEAM: Paint = Paint::Team(1.0);
}

/// Vertex data of one mesh: positions, normals, linear vertex colours and triangle indices.
#[derive(Clone, Debug, Default)]
pub struct MeshData {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub colours: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

impl MeshData {
    /// Whether there is nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    #[cfg(test)]
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }

    /// Smallest and largest corner of the axis-aligned box around all vertices.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let mut points = self.positions.iter().map(|&p| Vec3::from(p));
        let first = points.next()?;
        Some(points.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
    }

    /// The Bevy mesh.
    pub fn into_mesh(self) -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colours)
        .with_inserted_indices(Indices::U32(self.indices))
    }

    /// Appends one primitive's faces (outward-wound) with the given shading and colour.
    fn push_faces(&mut self, faces: &[Vec<Vec3>], shading: Shading, colour: [f32; 4]) {
        let face_normals: Vec<Vec3> = faces.iter().map(|f| polygon_normal(f)).collect();
        let cos_crease = SOFT_CREASE_DEGREES.to_radians().cos();
        for (face, &n) in faces.iter().zip(&face_normals) {
            let base = u32::try_from(self.positions.len()).expect("mesh too large");
            for &p in face {
                let normal = match shading {
                    Shading::Flat => n,
                    Shading::Soft => soft_normal(faces, &face_normals, p, n, cos_crease),
                };
                self.positions.push(p.to_array());
                self.normals.push(normal.to_array());
                self.colours.push(colour);
            }
            let count = u32::try_from(face.len()).expect("face too large");
            for i in 1..count - 1 {
                self.indices.extend([base, base + i, base + i + 1]);
            }
        }
    }
}

/// The unit normal of a convex polygon wound counter-clockwise (Newell's method).
fn polygon_normal(points: &[Vec3]) -> Vec3 {
    let mut n = Vec3::ZERO;
    for (i, &a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        n += Vec3::new(
            (a.y - b.y) * (a.z + b.z),
            (a.z - b.z) * (a.x + b.x),
            (a.x - b.x) * (a.y + b.y),
        );
    }
    n.normalize_or_zero()
}

/// The average of the normals of `faces` that touch `p` and lie within the crease angle of
/// `own`.
fn soft_normal(faces: &[Vec<Vec3>], normals: &[Vec3], p: Vec3, own: Vec3, cos_crease: f32) -> Vec3 {
    let eps = 1e-5;
    let sum: Vec3 = faces
        .iter()
        .zip(normals)
        .filter(|(face, n)| {
            n.dot(own) >= cos_crease && face.iter().any(|q| q.distance_squared(p) < eps * eps)
        })
        .map(|(_, &n)| n)
        .sum();
    sum.try_normalize().unwrap_or(own)
}

/// The meshes of one model part: fixed colours and team-coloured areas.
#[derive(Clone, Debug, Default)]
pub struct PartMeshes {
    pub fixed: MeshData,
    pub team: MeshData,
}

impl PartMeshes {
    /// Bounds over both meshes.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        match (self.fixed.bounds(), self.team.bounds()) {
            (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
            (a, b) => a.or(b),
        }
    }
}

/// Builds the meshes of one model part from primitives. Each primitive takes a transform
/// (its local frame within the part), its paint and shading.
#[derive(Default)]
pub struct MeshBuilder {
    meshes: PartMeshes,
}

impl MeshBuilder {
    /// A part without any primitives yet.
    pub fn new() -> MeshBuilder {
        MeshBuilder::default()
    }

    /// The finished meshes.
    pub fn build(self) -> PartMeshes {
        self.meshes
    }

    /// Adds faces given in the primitive's local frame, wound counter-clockwise seen from
    /// outside. Degenerate faces are dropped.
    fn add(&mut self, t: Affine3A, faces: Vec<Vec<Vec3>>, paint: Paint, shading: Shading) {
        // A mirroring transform turns the winding inside out.
        let flip = t.matrix3.determinant() < 0.0;
        let faces: Vec<Vec<Vec3>> = faces
            .into_iter()
            .map(|face| {
                let mut face: Vec<Vec3> = face.into_iter().map(|p| t.transform_point3(p)).collect();
                // Corners that coincide (a wedge without a low end) would make empty triangles.
                face.dedup_by(|a, b| a.distance_squared(*b) < 1e-12);
                if face.len() > 1 && face[0].distance_squared(face[face.len() - 1]) < 1e-12 {
                    face.pop();
                }
                if flip {
                    face.reverse();
                }
                face
            })
            .filter(|face| face.len() >= 3 && polygon_normal(face) != Vec3::ZERO)
            .collect();
        let (target, colour) = match paint {
            Paint::Fixed(colour) => (&mut self.meshes.fixed, colour),
            Paint::Team(shade) => (&mut self.meshes.team, Color::srgb(shade, shade, shade)),
        };
        target.push_faces(&faces, shading, colour.to_linear().to_f32_array());
    }

    /// A box of full extent `size`, centred on the transform's origin.
    pub fn cuboid(&mut self, t: impl Frame, size: Vec3, paint: Paint) {
        self.bevel_box(t, size, 0.0, paint, Shading::Flat);
    }

    /// A box of full extent `size` whose edges are chamfered by `bevel` (clamped to just under
    /// half the smallest side). With `bevel` 0 it is a plain box.
    pub fn bevel_box(
        &mut self,
        t: impl Frame,
        size: Vec3,
        bevel: f32,
        paint: Paint,
        shading: Shading,
    ) {
        self.add(t.affine(), bevel_box_faces(size, bevel), paint, shading);
    }

    /// An `sides`-sided prism or frustum along local +Y from 0 to `height`, radius `r_bottom`
    /// at the bottom and `r_top` at the top (0 makes a pyramid or cone). Scale the transform
    /// for oval or flattened shapes.
    #[expect(
        clippy::too_many_arguments,
        reason = "one argument per shape parameter"
    )]
    pub fn prism(
        &mut self,
        t: impl Frame,
        sides: u32,
        r_bottom: f32,
        r_top: f32,
        height: f32,
        paint: Paint,
        shading: Shading,
    ) {
        self.add(
            t.affine(),
            prism_faces(sides, r_bottom, r_top, height),
            paint,
            shading,
        );
    }

    /// A round cylinder along local +Y from 0 to `height`: a soft-shaded prism.
    pub fn cylinder(
        &mut self,
        t: impl Frame,
        segments: u32,
        radius: f32,
        height: f32,
        paint: Paint,
    ) {
        self.prism(t, segments, radius, radius, height, paint, Shading::Soft);
    }

    /// A wedge: a box of full extent `size` whose top slopes from full height at -Z down to
    /// `low` (measured from the bottom) at +Z.
    pub fn wedge(&mut self, t: impl Frame, size: Vec3, low: f32, paint: Paint, shading: Shading) {
        self.add(t.affine(), wedge_faces(size, low), paint, shading);
    }
}

/// Unit sign vector of corner `i` (bit 0 = x, bit 1 = y, bit 2 = z).
fn corner_signs(i: u32) -> Vec3 {
    let s = |bit: u32| if i & bit == 0 { -1.0 } else { 1.0 };
    Vec3::new(s(1), s(2), s(4))
}

/// Orders a convex polygon counter-clockwise seen from the direction `outward`.
fn wind_outward(mut face: Vec<Vec3>, outward: Vec3) -> Vec<Vec3> {
    if polygon_normal(&face).dot(outward) < 0.0 {
        face.reverse();
    }
    face
}

fn bevel_box_faces(size: Vec3, bevel: f32) -> Vec<Vec<Vec3>> {
    let h = size / 2.0;
    let b = bevel.clamp(0.0, h.min_element() * 0.9);
    let inner = h - Vec3::splat(b);
    // The point of corner `s` that lies on the main face across `axis`.
    let corner = |s: Vec3, axis: usize| -> Vec3 {
        let mut p = s * inner;
        p[axis] = s[axis] * h[axis];
        p
    };
    let mut faces = Vec::new();
    for axis in 0..3 {
        let (a1, a2) = ((axis + 1) % 3, (axis + 2) % 3);
        for s in [-1.0f32, 1.0] {
            let quad = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                .into_iter()
                .map(|(u, v)| {
                    let mut sv = Vec3::ZERO;
                    sv[axis] = s;
                    sv[a1] = u;
                    sv[a2] = v;
                    corner(sv, axis)
                })
                .collect();
            let mut out = Vec3::ZERO;
            out[axis] = s;
            faces.push(wind_outward(quad, out));
        }
    }
    if b <= 0.0 {
        return faces;
    }
    // Edge strips between faces `a1` and `a2`, running along `axis`.
    for axis in 0..3 {
        let (a1, a2) = ((axis + 1) % 3, (axis + 2) % 3);
        for (s1, s2) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let quad = [(-1.0, a1), (-1.0, a2), (1.0, a2), (1.0, a1)]
                .into_iter()
                .map(|(along, which)| {
                    let mut sv = Vec3::ZERO;
                    sv[axis] = along;
                    sv[a1] = s1;
                    sv[a2] = s2;
                    corner(sv, which)
                })
                .collect();
            let mut out = Vec3::ZERO;
            out[a1] = s1;
            out[a2] = s2;
            faces.push(wind_outward(quad, out));
        }
    }
    for i in 0..8 {
        let s = corner_signs(i);
        let tri = vec![corner(s, 0), corner(s, 1), corner(s, 2)];
        faces.push(wind_outward(tri, s));
    }
    faces
}

fn prism_faces(sides: u32, r_bottom: f32, r_top: f32, height: f32) -> Vec<Vec<Vec3>> {
    let sides = sides.max(3);
    let ring = |r: f32, y: f32| -> Vec<Vec3> {
        (0..sides)
            .map(|i| {
                let a = i as f32 / sides as f32 * std::f32::consts::TAU;
                Vec3::new(a.cos() * r, y, a.sin() * r)
            })
            .collect()
    };
    let bottom = ring(r_bottom, 0.0);
    let top = ring(r_top, height);
    let apex = Vec3::new(0.0, height, 0.0);
    let pointed = r_top <= 1e-5;
    let mut faces = vec![wind_outward(bottom.clone(), Vec3::NEG_Y)];
    if !pointed {
        faces.push(wind_outward(top.clone(), Vec3::Y));
    }
    let n = bottom.len();
    for i in 0..n {
        let j = (i + 1) % n;
        let side = if pointed {
            vec![bottom[i], bottom[j], apex]
        } else {
            vec![bottom[i], bottom[j], top[j], top[i]]
        };
        let mid = (bottom[i] + bottom[j]) / 2.0;
        let out = Vec3::new(mid.x, 0.0, mid.z);
        faces.push(wind_outward(side, out));
    }
    faces
}

fn wedge_faces(size: Vec3, low: f32) -> Vec<Vec<Vec3>> {
    let h = size / 2.0;
    let yl = -h.y + low.clamp(0.0, size.y);
    let v = [
        Vec3::new(-h.x, -h.y, -h.z),
        Vec3::new(h.x, -h.y, -h.z),
        Vec3::new(h.x, -h.y, h.z),
        Vec3::new(-h.x, -h.y, h.z),
        Vec3::new(-h.x, h.y, -h.z),
        Vec3::new(h.x, h.y, -h.z),
        Vec3::new(h.x, yl, h.z),
        Vec3::new(-h.x, yl, h.z),
    ];
    let mut faces = vec![
        wind_outward(vec![v[0], v[1], v[2], v[3]], Vec3::NEG_Y),
        wind_outward(vec![v[4], v[5], v[6], v[7]], Vec3::Y),
        wind_outward(vec![v[0], v[1], v[5], v[4]], Vec3::NEG_Z),
        wind_outward(vec![v[0], v[3], v[7], v[4]], Vec3::NEG_X),
        wind_outward(vec![v[1], v[2], v[6], v[5]], Vec3::X),
    ];
    // The low end is a face unless it has no height.
    if low > 0.0 {
        faces.push(wind_outward(vec![v[3], v[2], v[6], v[7]], Vec3::Z));
    }
    faces
}

/// A transform at `(x, y, z)`.
pub fn at(x: f32, y: f32, z: f32) -> Transform {
    Transform::from_xyz(x, y, z)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GREY: Paint = Paint::Fixed(Color::srgb(0.5, 0.5, 0.5));

    fn one(f: impl FnOnce(&mut MeshBuilder)) -> MeshData {
        let mut b = MeshBuilder::new();
        f(&mut b);
        let m = b.build();
        assert!(m.team.is_empty());
        m.fixed
    }

    /// Normals are unit length, triangles wind counter-clockwise around their normals, and
    /// (for a convex shape around `centre`) face outward.
    fn check_well_formed(m: &MeshData, centre: Vec3) {
        assert_eq!(m.positions.len(), m.normals.len());
        assert_eq!(m.positions.len(), m.colours.len());
        assert_eq!(m.indices.len() % 3, 0);
        for n in &m.normals {
            assert!((Vec3::from(*n).length() - 1.0).abs() < 1e-4, "normal {n:?}");
        }
        for tri in m.indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(m.positions[tri[k] as usize]));
            let face = (b - a).cross(c - a);
            let n = Vec3::from(m.normals[tri[0] as usize]);
            assert!(face.dot(n) > 0.0, "winding disagrees with normal");
            assert!(
                face.dot((a + b + c) / 3.0 - centre) > 0.0,
                "face points inward"
            );
        }
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1e-4
    }

    #[test]
    fn cuboid_counts_and_bounds() {
        let m = one(|b| b.cuboid(at(1.0, 2.0, 3.0), Vec3::new(2.0, 1.0, 4.0), GREY));
        assert_eq!(m.positions.len(), 24);
        assert_eq!(m.indices.len(), 36);
        let (lo, hi) = m.bounds().unwrap();
        assert!(close(lo, Vec3::new(0.0, 1.5, 1.0)));
        assert!(close(hi, Vec3::new(2.0, 2.5, 5.0)));
        check_well_formed(&m, Vec3::new(1.0, 2.0, 3.0));
        // Flat: every normal is an axis.
        for n in &m.normals {
            assert!((Vec3::from(*n).abs().max_element() - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn bevel_box_counts_and_bounds() {
        let m = one(|b| b.bevel_box(at(0.0, 0.0, 0.0), Vec3::ONE, 0.1, GREY, Shading::Flat));
        // 6 faces + 12 edge strips (quads) + 8 corner triangles.
        assert_eq!(m.positions.len(), 18 * 4 + 8 * 3);
        assert_eq!(m.triangles(), 18 * 2 + 8);
        let (lo, hi) = m.bounds().unwrap();
        assert!(close(lo, Vec3::splat(-0.5)) && close(hi, Vec3::splat(0.5)));
        check_well_formed(&m, Vec3::ZERO);
    }

    #[test]
    fn bevel_is_clamped() {
        let m = one(|b| b.bevel_box(at(0.0, 0.0, 0.0), Vec3::ONE, 5.0, GREY, Shading::Flat));
        let (lo, hi) = m.bounds().unwrap();
        assert!(close(lo, Vec3::splat(-0.5)) && close(hi, Vec3::splat(0.5)));
        check_well_formed(&m, Vec3::ZERO);
    }

    #[test]
    fn prism_and_cone_counts() {
        let m = one(|b| b.prism(at(0.0, 0.0, 0.0), 8, 1.0, 0.5, 2.0, GREY, Shading::Flat));
        // Two 8-gon caps + 8 quads.
        assert_eq!(m.positions.len(), 2 * 8 + 8 * 4);
        assert_eq!(m.triangles(), 2 * 6 + 8 * 2);
        let (lo, hi) = m.bounds().unwrap();
        assert!((lo.y).abs() < 1e-6 && (hi.y - 2.0).abs() < 1e-6);
        assert!((hi.x - 1.0).abs() < 1e-6);
        check_well_formed(&m, Vec3::new(0.0, 1.0, 0.0));

        let cone = one(|b| b.prism(at(0.0, 0.0, 0.0), 6, 1.0, 0.0, 1.0, GREY, Shading::Flat));
        assert_eq!(cone.positions.len(), 6 + 6 * 3);
        assert_eq!(cone.triangles(), 4 + 6);
        check_well_formed(&cone, Vec3::new(0.0, 0.3, 0.0));
    }

    #[test]
    fn wedge_counts_and_slope() {
        let m = one(|b| b.wedge(at(0.0, 0.0, 0.0), Vec3::ONE, 0.25, GREY, Shading::Flat));
        assert_eq!(m.positions.len(), 24);
        assert_eq!(m.triangles(), 12);
        check_well_formed(&m, Vec3::new(0.0, -0.1, 0.0));
        // The sloped top tilts towards +Z.
        assert!(m.normals.iter().any(|n| n[1] > 0.5 && n[2] > 0.1));
        // With no low end the wedge loses its back face ...
        let sharp = one(|b| b.wedge(at(0.0, 0.0, 0.0), Vec3::ONE, 0.0, GREY, Shading::Flat));
        // ... and its sides become triangles.
        assert_eq!(sharp.triangles(), 8);
        assert_eq!(sharp.positions.len(), 18);
        check_well_formed(&sharp, Vec3::new(0.0, -0.2, -0.2));
    }

    #[test]
    fn transforms_rotate_and_scale() {
        let t = Transform::from_rotation(Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2))
            .with_scale(Vec3::new(1.0, 2.0, 1.0));
        let m = one(|b| b.prism(t, 8, 0.5, 0.5, 1.0, GREY, Shading::Flat));
        let (lo, hi) = m.bounds().unwrap();
        // Local +Y (scaled to 2) now runs along +X.
        assert!((lo.x).abs() < 1e-5 && (hi.x - 2.0).abs() < 1e-5);
        check_well_formed(&m, Vec3::new(1.0, 0.0, 0.0));
    }

    #[test]
    fn mirroring_keeps_faces_outward() {
        let t = Transform::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        let m = one(|b| b.wedge(t, Vec3::ONE, 0.25, GREY, Shading::Flat));
        check_well_formed(&m, Vec3::new(0.0, -0.1, 0.0));
    }

    #[test]
    fn soft_cylinder_sides_are_radial_and_caps_flat() {
        let m = one(|b| b.cylinder(at(0.0, 0.0, 0.0), 12, 1.0, 1.0, GREY));
        check_well_formed(&m, Vec3::new(0.0, 0.5, 0.0));
        for (p, n) in m.positions.iter().zip(&m.normals) {
            let (p, n) = (Vec3::from(*p), Vec3::from(*n));
            if n.y.abs() > 0.99 {
                continue; // cap
            }
            assert!(n.y.abs() < 1e-5);
            assert!(close(n, Vec3::new(p.x, 0.0, p.z).normalize()), "{p} {n}");
        }
        // Caps keep their flat normals: 12 vertices up, 12 down.
        assert_eq!(m.normals.iter().filter(|n| n[1] > 0.99).count(), 12);
        assert_eq!(m.normals.iter().filter(|n| n[1] < -0.99).count(), 12);
    }

    /// Distinct normals at one position.
    fn normals_at(m: &MeshData, p: Vec3) -> Vec<Vec3> {
        let mut out: Vec<Vec3> = Vec::new();
        for (q, n) in m.positions.iter().zip(&m.normals) {
            let n = Vec3::from(*n);
            if close(Vec3::from(*q), p) && !out.iter().any(|&o| close(o, n)) {
                out.push(n);
            }
        }
        out
    }

    #[test]
    fn flat_and_soft_differ_only_in_normals() {
        let flat = one(|b| b.prism(at(0.0, 0.0, 0.0), 8, 1.0, 1.0, 1.0, GREY, Shading::Flat));
        let soft = one(|b| b.prism(at(0.0, 0.0, 0.0), 8, 1.0, 1.0, 1.0, GREY, Shading::Soft));
        assert_eq!(flat.positions, soft.positions);
        assert_eq!(flat.indices, soft.indices);
        // A rim vertex: flat has the cap and both adjacent sides; soft merges the sides.
        let rim = Vec3::new(1.0, 1.0, 0.0);
        assert_eq!(normals_at(&flat, rim).len(), 3);
        assert_eq!(normals_at(&soft, rim).len(), 2);
    }

    #[test]
    fn soft_bevel_box_rounds_edges_but_keeps_faces_flat() {
        let m = one(|b| b.bevel_box(at(0.0, 0.0, 0.0), Vec3::ONE, 0.1, GREY, Shading::Soft));
        check_well_formed(&m, Vec3::ZERO);
        // The centre of the top face points straight up; its corner vertices lean outward.
        let corner = Vec3::new(0.4, 0.5, 0.4);
        let ns = normals_at(&m, corner);
        assert_eq!(ns.len(), 1, "smoothed across the bevel: {ns:?}");
        assert!(ns[0].y < 0.99 && ns[0].x > 0.0 && ns[0].z > 0.0);
    }

    #[test]
    fn team_paint_goes_to_the_team_mesh_as_grey() {
        let mut b = MeshBuilder::new();
        b.cuboid(at(0.0, 0.0, 0.0), Vec3::ONE, Paint::TEAM);
        b.cuboid(at(3.0, 0.0, 0.0), Vec3::ONE, Paint::Team(0.5));
        b.cuboid(at(0.0, 0.0, 0.0), Vec3::ONE, GREY);
        let m = b.build();
        assert_eq!(m.team.positions.len(), 48);
        assert_eq!(m.fixed.positions.len(), 24);
        assert_eq!(m.team.colours[0], [1.0, 1.0, 1.0, 1.0]);
        let shaded = m.team.colours[24];
        assert!(shaded[0] < 0.5 && shaded[0] == shaded[1] && shaded[1] == shaded[2]);
        let (lo, hi) = m.bounds().unwrap();
        assert!(close(lo, Vec3::splat(-0.5)) && close(hi, Vec3::new(3.5, 0.5, 0.5)));
    }

    #[test]
    fn vertex_colours_are_linear() {
        let m = one(|b| b.cuboid(at(0.0, 0.0, 0.0), Vec3::ONE, GREY));
        // sRGB 0.5 is about 0.214 linear.
        assert!((m.colours[0][0] - 0.214).abs() < 0.001);
    }

    #[test]
    fn into_mesh_keeps_counts() {
        let m = one(|b| b.cuboid(at(0.0, 0.0, 0.0), Vec3::ONE, GREY));
        let mesh = m.clone().into_mesh();
        assert_eq!(mesh.count_vertices(), 24);
        assert_eq!(mesh.indices().map(Indices::len), Some(36));
    }
}
