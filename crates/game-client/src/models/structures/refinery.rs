//! The refinery.

use bevy::prelude::*;

use super::{DARK, HAZARD, INSET, METAL, SLAB, WALL, WALL_DARK, block, slab_line, south_door};
use crate::models::kit::{MeshBuilder, Paint, Shading, at};

/// The refinery: round silos along the north, pipes over to a processing hall along the
/// south, and an unloading bay in the hall's front for harvesters.
pub(super) fn refinery(base: &mut MeshBuilder, m: &mut MeshBuilder, w: f32, d: f32) {
    let hall_d = d * 0.42;
    let hall_z = d / 2.0 - INSET - hall_d / 2.0;
    let hall_w = w - 2.0 * INSET;
    let top = block(
        m,
        Vec3::new(0.0, 0.0, hall_z),
        Vec2::new(hall_w, hall_d),
        0.38,
    );
    // Unloading bay: a wide dark opening framed in hazard stripes, and a marked lane.
    let bay_x = -hall_w * 0.18;
    south_door(m, bay_x, hall_z + hall_d / 2.0, 0.75, 0.26);
    slab_line(base, bay_x, d / 2.0 - 0.08, 0.8);
    // Hopper on the roof where the ore goes in.
    m.prism(
        at(hall_w * 0.25, top, hall_z),
        4,
        0.14,
        0.22,
        0.18,
        METAL,
        Shading::Flat,
    );

    silos(m, w, d, top);
    // A slim flare stack on the east end.
    let flare = Vec3::new(w / 2.0 - INSET + 0.05, 0.0, hall_z - hall_d / 2.0 - 0.06);
    m.cylinder(at(flare.x, SLAB, flare.z), 8, 0.045, 1.15, METAL);
    m.cylinder(at(flare.x, SLAB + 1.1, flare.z), 8, 0.06, 0.08, HAZARD);
}

/// A row of round silos along the north, each piped down into the hall's roof at height `top`.
fn silos(m: &mut MeshBuilder, w: f32, d: f32, top: f32) {
    let count = (w.round() as i32).max(1);
    let r = (d * 0.2).min(0.36);
    let silo_h = 0.95;
    let silo_z = -d / 2.0 + INSET + r;
    let silo_x = |i: i32| -w / 2.0 + (i as f32 + 0.5) * w / count as f32;
    let header_y = SLAB + silo_h - 0.12;
    for i in 0..count {
        let x = silo_x(i);
        // Legs, body, bands and a team-coloured dome.
        m.cylinder(at(x, SLAB, silo_z), 16, r * 0.8, 0.12, DARK);
        m.cylinder(at(x, SLAB + 0.1, silo_z), 16, r, silo_h - 0.1, WALL);
        for y in [0.35, 0.7] {
            m.cylinder(at(x, SLAB + y, silo_z), 16, r + 0.012, 0.04, WALL_DARK);
        }
        m.prism(
            at(x, SLAB + silo_h, silo_z),
            16,
            r,
            r * 0.25,
            0.2,
            Paint::TEAM,
            Shading::Soft,
        );
        // Pipe from the silo down into the hall roof.
        let pipe_z = silo_z + r + 0.04;
        m.cylinder(
            at(x, top - 0.02, pipe_z),
            8,
            0.035,
            header_y - top + 0.06,
            METAL,
        );
    }
    // A header pipe across the silos.
    m.cylinder(
        Transform::from_xyz(silo_x(0), header_y, silo_z + r + 0.04)
            .with_rotation(Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2)),
        8,
        0.04,
        silo_x(count - 1) - silo_x(0),
        METAL,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Team-coloured triangles of the silos of a `w` × 2 refinery: one dome per silo.
    fn domes(w: f32) -> usize {
        let mut m = MeshBuilder::new();
        silos(&mut m, w, 2.0, 0.5);
        m.build().team.triangles()
    }

    #[test]
    fn there_is_a_silo_for_every_tile_of_width() {
        assert!(domes(1.0) > 0);
        assert_eq!(domes(3.0), 3 * domes(1.0));
        assert_eq!(domes(4.0), 4 * domes(1.0));
    }

    #[test]
    fn the_silos_stand_along_the_north_side() {
        let mut m = MeshBuilder::new();
        silos(&mut m, 3.0, 2.0, 0.5);
        let (lo, hi) = m.build().bounds().expect("not empty");
        assert!(lo.z >= -1.0, "{lo}: on the footprint");
        assert!(lo.z + hi.z < 0.0, "{lo} {hi}: mostly in the north half");
    }
}
