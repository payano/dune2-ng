//! The gun turret.

use bevy::prelude::*;

use super::{DARK, METAL, SLAB, WALL, WALL_DARK};
use crate::models::kit::{MeshBuilder, Paint, Shading, at};

/// Height of a gun turret's drum above the slab; its turret part is mounted on top.
const DRUM: f32 = 0.24;

/// A gun turret: a squat eight-sided armoured drum with a team band and a darker foot.
/// Returns the mount (on top of the drum) and meshes of its turning part: a low armoured
/// housing, team-coloured on top, with a long barrel and a muzzle brake toward -Z, at the
/// height shells fly at.
pub(super) fn gun_turret(m: &mut MeshBuilder, w: f32, d: f32) -> (Transform, MeshBuilder) {
    let r = w.min(d) * 0.4;
    m.prism(
        at(0.0, SLAB, 0.0),
        8,
        r + 0.03,
        r + 0.03,
        0.05,
        DARK,
        Shading::Flat,
    );
    m.prism(
        at(0.0, SLAB, 0.0),
        8,
        r,
        r * 0.86,
        DRUM,
        WALL_DARK,
        Shading::Flat,
    );
    m.prism(
        at(0.0, SLAB + DRUM * 0.55, 0.0),
        8,
        r * 0.925,
        r * 0.9,
        0.06,
        Paint::TEAM,
        Shading::Flat,
    );
    // Firing slits round the drum.
    for i in 0..4 {
        let a = std::f32::consts::FRAC_PI_4 + i as f32 * std::f32::consts::FRAC_PI_2;
        let (x, z) = (a.sin() * r * 0.9, a.cos() * r * 0.9);
        m.cuboid(
            at(x, SLAB + DRUM * 0.3, z).with_rotation(Quat::from_rotation_y(a)),
            Vec3::new(0.12, 0.03, 0.04),
            DARK,
        );
    }
    (at(0.0, SLAB + DRUM, 0.0), gun(r))
}

/// The turning part, on a drum of radius `r`.
fn gun(r: f32) -> MeshBuilder {
    let mut t = MeshBuilder::new();
    t.prism(
        at(0.0, 0.0, 0.0),
        8,
        r * 0.78,
        r * 0.7,
        0.05,
        METAL,
        Shading::Flat,
    );
    t.bevel_box(
        at(0.0, 0.1, 0.03),
        Vec3::new(0.34, 0.11, 0.38),
        0.035,
        WALL,
        Shading::Flat,
    );
    t.bevel_box(
        at(0.0, 0.16, 0.05),
        Vec3::new(0.26, 0.03, 0.26),
        0.01,
        Paint::TEAM,
        Shading::Flat,
    );
    // Barrel along -Z (local +Y turned forward), with a sleeve and a muzzle brake.
    let forward = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    let along = |z: f32| Transform::from_xyz(0.0, 0.1, z).with_rotation(forward);
    t.cylinder(along(-0.14), 8, 0.05, 0.12, DARK);
    t.cylinder(along(-0.2), 8, 0.03, 0.42, METAL);
    t.cylinder(along(-0.6), 8, 0.042, 0.07, DARK);
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gun_turns_on_top_of_the_drum() {
        let mut drum = MeshBuilder::new();
        let (mount, _) = gun_turret(&mut drum, 1.0, 1.0);
        let (_, drum_hi) = drum.build().bounds().expect("not empty");
        assert!((mount.translation.y - (SLAB + DRUM)).abs() < 1e-4);
        assert!(drum_hi.y <= mount.translation.y + 1e-4, "{drum_hi}");
    }

    #[test]
    fn the_barrel_reaches_past_the_drum_toward_minus_z() {
        let r = 0.4;
        let (lo, hi) = gun(r).build().bounds().expect("not empty");
        assert!(lo.z < -r - 0.2, "{lo}");
        assert!(hi.z < r, "{hi}: the back stays over the drum");
        assert!(!gun(r).build().team.is_empty());
    }
}
