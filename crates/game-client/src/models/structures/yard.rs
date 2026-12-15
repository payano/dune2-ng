//! The construction yard.

use bevy::prelude::*;

use super::{
    CONCRETE_DARK, DARK, GLASS, HAZARD, INSET, SLAB, TEAM_DARK, block, slab_line, south_door,
};
use crate::models::kit::{MeshBuilder, Shading, at};

/// Height of the crane's mast above the slab.
const MAST: f32 = 1.15;

/// The construction yard: a long hall across the north, a control tower on its east end, a
/// tower crane on its west end swinging its boom over a marked landing pad in front.
pub(super) fn yard(base: &mut MeshBuilder, m: &mut MeshBuilder, w: f32, d: f32) {
    landing_pad(base, w, d);
    let size = Vec2::new(w - 2.0 * INSET - 0.55, d * 0.46);
    let z = -d / 2.0 + INSET + size.y / 2.0;
    hall(m, -0.55 / 2.0, z, size);
    control_tower(m, w / 2.0 - INSET, z + 0.08);
    let foot = Vec3::new(-w / 2.0 + INSET + 0.22, 0.0, z + size.y / 2.0 + 0.12);
    crane(m, foot, w * 0.72);
}

/// The landing pad in front: a darker square framed by hazard lines.
fn landing_pad(base: &mut MeshBuilder, w: f32, d: f32) {
    let pad_z = d / 2.0 - INSET - 0.45;
    let pad = Vec2::new(w * 0.52, 0.8);
    base.cuboid(
        at(0.0, SLAB + 0.002, pad_z),
        Vec3::new(pad.x, 0.004, pad.y),
        CONCRETE_DARK,
    );
    for z in [pad_z - pad.y / 2.0, pad_z + pad.y / 2.0] {
        slab_line(base, 0.0, z, pad.x);
    }
    base.cuboid(
        at(0.0, SLAB + 0.006, pad_z),
        Vec3::new(0.32, 0.006, 0.32),
        TEAM_DARK,
    );
}

/// The long hall, `size` (x, z) large and centred on `(x, z)`.
fn hall(m: &mut MeshBuilder, x: f32, z: f32, size: Vec2) {
    let top = block(m, Vec3::new(x, 0.0, z), size, 0.5);
    // A skylight ridge along the roof.
    m.wedge(
        Transform::from_xyz(x, top + 0.05, z - 0.12),
        Vec3::new(size.x * 0.7, 0.1, 0.24),
        0.0,
        GLASS,
        Shading::Flat,
    );
    south_door(m, x - 0.2, z + size.y / 2.0, 0.6, 0.34);
}

/// The control tower, its east wall at `east`: taller than the hall, with a glass band and a
/// team roof.
fn control_tower(m: &mut MeshBuilder, east: f32, z: f32) {
    let size = Vec2::new(0.5, 0.62);
    let x = east - size.x / 2.0;
    let top = block(m, Vec3::new(x, 0.0, z), size, 0.86);
    m.cuboid(
        at(x, top - 0.2, z),
        Vec3::new(size.x + 0.02, 0.1, size.y + 0.02),
        GLASS,
    );
    m.cylinder(at(x + 0.1, top, z - 0.1), 6, 0.012, 0.28, DARK);
}

/// The tower crane standing at `mast`: a braced mast, a `jib` this long reaching east over the
/// pad, and a counter-jib with its weight to the west.
fn crane(m: &mut MeshBuilder, mast: Vec3, jib: f32) {
    crane_mast(m, mast);
    crane_jib(m, mast, jib);
    crane_hook(m, mast.x + jib * 0.62, mast.z);
}

/// Four posts and their braces.
fn crane_mast(m: &mut MeshBuilder, mast: Vec3) {
    let s = 0.07;
    for (dx, dz) in [(-s, -s), (s, -s), (-s, s), (s, s)] {
        m.cuboid(
            at(mast.x + dx, SLAB + MAST / 2.0, mast.z + dz),
            Vec3::new(0.025, MAST, 0.025),
            HAZARD,
        );
    }
    let mut y = SLAB + 0.12;
    while y < SLAB + MAST - 0.05 {
        m.cuboid(
            at(mast.x, y, mast.z),
            Vec3::new(2.0 * s + 0.03, 0.018, 2.0 * s + 0.03),
            HAZARD,
        );
        y += 0.16;
    }
}

/// The jib and counter-jib on top of the mast, the apex over them and the operator's cab.
fn crane_jib(m: &mut MeshBuilder, mast: Vec3, jib: f32) {
    let jib_y = SLAB + MAST;
    m.cuboid(
        at(mast.x + jib / 2.0, jib_y, mast.z),
        Vec3::new(jib, 0.07, 0.1),
        HAZARD,
    );
    m.cuboid(
        at(mast.x - 0.22, jib_y, mast.z),
        Vec3::new(0.44, 0.06, 0.09),
        HAZARD,
    );
    m.cuboid(
        at(mast.x - 0.33, jib_y - 0.06, mast.z),
        Vec3::new(0.16, 0.14, 0.16),
        CONCRETE_DARK,
    );
    // Apex and operator's cab.
    m.prism(
        at(mast.x, jib_y + 0.035, mast.z),
        4,
        0.08,
        0.0,
        0.22,
        HAZARD,
        Shading::Flat,
    );
    m.cuboid(
        at(mast.x + 0.13, jib_y - 0.1, mast.z + 0.02),
        Vec3::new(0.12, 0.12, 0.12),
        GLASS,
    );
}

/// The trolley at `(x, z)` on the jib, its hook line and a load.
fn crane_hook(m: &mut MeshBuilder, x: f32, z: f32) {
    let jib_y = SLAB + MAST;
    m.cuboid(at(x, jib_y - 0.05, z), Vec3::new(0.08, 0.04, 0.12), DARK);
    m.cuboid(at(x, jib_y - 0.3, z), Vec3::new(0.012, 0.5, 0.012), DARK);
    m.cuboid(at(x, jib_y - 0.6, z), Vec3::new(0.2, 0.12, 0.2), TEAM_DARK);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn top(build: impl FnOnce(&mut MeshBuilder)) -> Vec3 {
        let mut m = MeshBuilder::new();
        build(&mut m);
        m.build().bounds().expect("not empty").1
    }

    #[test]
    fn the_crane_towers_over_the_control_tower_and_the_tower_over_the_hall() {
        let hall_top = top(|m| hall(m, 0.0, 0.0, Vec2::new(2.0, 1.2))).y;
        let tower_top = top(|m| control_tower(m, 1.0, 0.0)).y;
        let crane_top = top(|m| crane(m, Vec3::ZERO, 2.0));
        assert!(hall_top < tower_top && tower_top < crane_top.y);
        assert!(crane_top.y > SLAB + MAST);
        // The jib reaches its full length east of the mast.
        assert!((crane_top.x - 2.0).abs() < 1e-3, "{crane_top}");
    }
}
