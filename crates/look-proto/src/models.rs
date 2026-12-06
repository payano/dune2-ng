//! Units and a building made from the model kit. Models face -Z; +Y is up; 1 unit = 1 tile.

use std::f32::consts::FRAC_PI_2;

use bevy::prelude::*;

use crate::kit::{MeshBuilder, at};

pub const BODY: Color = Color::srgb(0.70, 0.68, 0.62);
pub const BODY_DARK: Color = Color::srgb(0.48, 0.47, 0.44);
pub const TRACK: Color = Color::srgb(0.16, 0.15, 0.15);
pub const GLASS: Color = Color::srgb(0.10, 0.14, 0.18);
pub const CONCRETE: Color = Color::srgb(0.58, 0.57, 0.54);
pub const HAZARD: Color = Color::srgb(0.85, 0.66, 0.12);

/// Faction colours: A = blue, B = red.
pub fn faction(f: u8) -> Color {
    match f {
        0 => Color::srgb(0.12, 0.38, 0.85),
        _ => Color::srgb(0.82, 0.16, 0.10),
    }
}

fn rot_x(t: Transform, a: f32) -> Transform {
    t.with_rotation(Quat::from_rotation_x(a))
}
fn rot_z(t: Transform, a: f32) -> Transform {
    t.with_rotation(Quat::from_rotation_z(a))
}

pub struct TankMeshes {
    pub hull: Mesh,
    pub turret: Mesh,
}

pub fn tank(f: u8) -> TankMeshes {
    let fc = faction(f);
    let mut hull = MeshBuilder::default();
    for side in [-1.0f32, 1.0] {
        hull.bevel_box(
            at(side * 0.21, 0.09, 0.0),
            Vec3::new(0.15, 0.17, 0.86),
            0.05,
            TRACK,
        );
        // Track guards.
        hull.cuboid(
            at(side * 0.21, 0.185, 0.0),
            Vec3::new(0.13, 0.02, 0.8),
            TRACK,
        );
    }
    hull.bevel_box(at(0.0, 0.2, 0.04), Vec3::new(0.32, 0.15, 0.66), 0.03, BODY);
    // Sloped glacis plate at the front.
    hull.wedge(
        Transform::from_xyz(0.0, 0.2, -0.36)
            .with_rotation(Quat::from_rotation_y(std::f32::consts::PI)),
        Vec3::new(0.32, 0.15, 0.12),
        0.04,
        BODY,
    );
    // Faction stripes along the hull sides.
    for side in [-1.0f32, 1.0] {
        hull.cuboid(at(side * 0.162, 0.23, 0.06), Vec3::new(0.01, 0.04, 0.5), fc);
    }
    // Engine deck grille.
    hull.cuboid(at(0.0, 0.28, 0.27), Vec3::new(0.22, 0.012, 0.12), BODY_DARK);

    let mut turret = MeshBuilder::default();
    turret.bevel_box(at(0.0, 0.0, 0.02), Vec3::new(0.27, 0.12, 0.32), 0.04, fc);
    turret.cuboid(at(0.0, 0.065, 0.1), Vec3::new(0.18, 0.012, 0.1), BODY_DARK);
    // Barrel: an octagonal prism pointing -Z, with a muzzle brake.
    turret.prism(
        rot_x(at(0.0, 0.0, -0.12), -FRAC_PI_2),
        8,
        0.028,
        0.024,
        0.42,
        BODY_DARK,
    );
    turret.prism(
        rot_x(at(0.0, 0.0, -0.5), -FRAC_PI_2),
        8,
        0.04,
        0.04,
        0.07,
        TRACK,
    );
    // Hatch and sensor.
    turret.prism(at(0.06, 0.06, 0.08), 6, 0.04, 0.035, 0.03, BODY_DARK);
    turret.cuboid(at(-0.08, 0.08, 0.1), Vec3::new(0.02, 0.06, 0.02), TRACK);
    TankMeshes {
        hull: hull.build(),
        turret: turret.build(),
    }
}

pub fn harvester(f: u8) -> Mesh {
    let fc = faction(f);
    let mut m = MeshBuilder::default();
    for side in [-1.0f32, 1.0] {
        m.bevel_box(
            at(side * 0.3, 0.11, 0.05),
            Vec3::new(0.2, 0.22, 1.0),
            0.06,
            TRACK,
        );
    }
    // Chassis and ore hopper.
    m.bevel_box(
        at(0.0, 0.27, 0.1),
        Vec3::new(0.56, 0.16, 0.86),
        0.03,
        BODY_DARK,
    );
    m.bevel_box(at(0.0, 0.47, 0.22), Vec3::new(0.52, 0.26, 0.58), 0.05, BODY);
    for side in [-1.0f32, 1.0] {
        m.cuboid(at(side * 0.262, 0.47, 0.22), Vec3::new(0.01, 0.08, 0.5), fc);
    }
    m.cuboid(
        at(0.0, 0.605, 0.22),
        Vec3::new(0.42, 0.015, 0.46),
        Color::srgb(0.2, 0.42, 0.4),
    );
    // Hopper ribs.
    for z in [0.02, 0.22, 0.42] {
        m.cuboid(at(0.0, 0.47, z), Vec3::new(0.54, 0.27, 0.025), BODY_DARK);
    }
    // Cab at the front left with a dark window band.
    m.bevel_box(at(-0.13, 0.48, -0.26), Vec3::new(0.24, 0.24, 0.2), 0.04, fc);
    m.cuboid(at(-0.13, 0.53, -0.361), Vec3::new(0.2, 0.07, 0.01), GLASS);
    // Intake scoop and roller.
    m.wedge(
        at(0.0, 0.16, -0.5),
        Vec3::new(0.62, 0.14, 0.14),
        0.03,
        BODY_DARK,
    );
    m.prism(
        rot_z(at(-0.32, 0.1, -0.58), -FRAC_PI_2),
        8,
        0.07,
        0.07,
        0.64,
        HAZARD,
    );
    // Exhaust stack.
    m.prism(at(0.2, 0.55, -0.22), 6, 0.035, 0.03, 0.22, TRACK);
    m.build()
}

pub fn buggy(f: u8) -> Mesh {
    let fc = faction(f);
    let mut m = MeshBuilder::default();
    for (x, z) in [(-0.17, -0.16), (0.17, -0.16), (-0.17, 0.18), (0.17, 0.18)] {
        let sx: f32 = if x < 0.0 { -1.0 } else { 1.0 };
        m.prism(
            rot_z(at(x - sx * 0.04, 0.08, z), -sx * FRAC_PI_2),
            8,
            0.08,
            0.08,
            0.08,
            TRACK,
        );
    }
    m.bevel_box(at(0.0, 0.15, 0.02), Vec3::new(0.26, 0.08, 0.56), 0.03, BODY);
    m.wedge(
        Transform::from_xyz(0.0, 0.15, -0.3)
            .with_rotation(Quat::from_rotation_y(std::f32::consts::PI)),
        Vec3::new(0.26, 0.08, 0.1),
        0.02,
        BODY,
    );
    m.cuboid(at(0.0, 0.2, 0.02), Vec3::new(0.27, 0.02, 0.4), fc);
    // Roll cage and a light gun.
    m.cuboid(at(0.0, 0.27, 0.08), Vec3::new(0.24, 0.02, 0.02), TRACK);
    for x in [-0.11, 0.11] {
        m.cuboid(at(x, 0.23, 0.08), Vec3::new(0.02, 0.1, 0.02), TRACK);
    }
    m.prism(
        rot_x(at(0.0, 0.3, 0.04), -FRAC_PI_2),
        6,
        0.015,
        0.015,
        0.22,
        TRACK,
    );
    m.build()
}

/// A 3×3 construction yard centred on the origin.
pub fn construction_yard(f: u8) -> Mesh {
    let fc = faction(f);
    let mut m = MeshBuilder::default();
    // Foundation slab with a hazard rim.
    m.bevel_box(at(0.0, 0.0, 0.0), Vec3::new(2.9, 0.2, 2.9), 0.05, CONCRETE);
    for (x, z, sx, sz) in [
        (0.0, -1.42, 2.7, 0.04),
        (0.0, 1.42, 2.7, 0.04),
        (-1.42, 0.0, 0.04, 2.7),
        (1.42, 0.0, 0.04, 2.7),
    ] {
        m.cuboid(at(x, 0.08, z), Vec3::new(sx, 0.05, sz), HAZARD);
    }
    // Main assembly hall with a sloped roof.
    m.bevel_box(at(-0.25, 0.45, 0.15), Vec3::new(1.9, 0.7, 1.5), 0.06, BODY);
    m.wedge(
        Transform::from_xyz(-0.25, 0.9, 0.15).with_rotation(Quat::from_rotation_y(FRAC_PI_2)),
        Vec3::new(1.5, 0.2, 1.9),
        0.04,
        fc,
    );
    // Wall band under the roof line.
    m.cuboid(
        at(-0.25, 0.75, 0.15),
        Vec3::new(1.92, 0.06, 1.52),
        BODY_DARK,
    );
    // Big hangar door facing south (+Z).
    m.cuboid(at(-0.35, 0.36, 0.905), Vec3::new(1.0, 0.5, 0.02), BODY_DARK);
    for i in 0..5 {
        m.cuboid(
            at(-0.35, 0.16 + i as f32 * 0.1, 0.92),
            Vec3::new(1.0, 0.012, 0.01),
            TRACK,
        );
    }
    // Control tower in the north-east corner.
    m.prism(at(0.95, 0.1, -0.85), 8, 0.32, 0.26, 1.1, BODY);
    m.prism(at(0.95, 1.2, -0.85), 8, 0.36, 0.36, 0.2, GLASS);
    m.prism(at(0.95, 1.4, -0.85), 8, 0.36, 0.18, 0.12, fc);
    // Antenna.
    m.prism(at(0.95, 1.52, -0.85), 4, 0.015, 0.008, 0.35, TRACK);
    // Crane: mast and boom.
    m.cuboid(at(1.05, 0.7, 0.75), Vec3::new(0.12, 1.2, 0.12), HAZARD);
    m.cuboid(at(0.55, 1.33, 0.75), Vec3::new(1.2, 0.08, 0.1), HAZARD);
    m.cuboid(at(1.2, 1.33, 0.75), Vec3::new(0.2, 0.14, 0.18), BODY_DARK);
    m.cuboid(at(0.1, 1.05, 0.75), Vec3::new(0.01, 0.5, 0.01), TRACK);
    m.cuboid(at(0.1, 0.78, 0.75), Vec3::new(0.12, 0.06, 0.12), BODY_DARK);
    // Vents and tanks on the side.
    for z in [-0.4, 0.0, 0.4] {
        m.prism(at(-1.35, 0.1, z + 0.15), 8, 0.1, 0.1, 0.32, BODY_DARK);
    }
    m.build()
}

/// Ore crystal clusters for one tile at `origin`; `amount` 0..1 sets size and count.
pub fn crystals(m: &mut MeshBuilder, origin: Vec3, amount: f32, seed: u32) {
    let color = Color::srgb(0.22, 0.80, 0.72);
    let r = |k: u32| crate::noise::cell(seed as i32, k as i32, 991);
    let clusters = 1 + u32::from(r(0) < amount);
    for c in 0..clusters {
        let centre =
            origin + Vec3::new(r(c * 10 + 1) * 0.6 - 0.3, -0.04, r(c * 10 + 2) * 0.6 - 0.3);
        let count = 3 + (r(c * 10 + 3) * 3.0 + amount * 2.0) as u32;
        for i in 0..count {
            let q = |k: u32| crate::noise::cell(seed as i32, (c * 100 + i * 9 + k) as i32, 313);
            // Crystals lean outward from the cluster centre.
            let dir = q(0) * std::f32::consts::TAU;
            let lean = if i == 0 { 0.0 } else { 0.35 + q(1) * 0.4 };
            let tilt = Quat::from_rotation_y(dir) * Quat::from_rotation_x(lean);
            let h = (0.12 + q(2) * 0.16) * (0.6 + amount * 0.6) * if i == 0 { 1.4 } else { 1.0 };
            let rad = 0.035 + q(3) * 0.03;
            let t = Transform::from_translation(centre).with_rotation(tilt);
            m.prism(t, 6, rad, rad * 0.85, h, color);
            m.prism(
                t * Transform::from_xyz(0.0, h, 0.0),
                6,
                rad * 0.85,
                0.0,
                rad * 1.6,
                color,
            );
        }
    }
}
