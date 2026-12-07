//! The unit designs, built from the [kit](super::kit). Models face -Z with +Y up; one world
//! unit is one tile, and the origin is the ground point under the model's centre.
//!
//! Team colour covers the large surfaces seen from above (track guards, turret, cargo tank),
//! so a unit still reads as its team when it is only a few pixels across.

use std::f32::consts::FRAC_PI_2;

use bevy::prelude::*;

use super::kit::{MeshBuilder, Paint, Shading, at};
use super::{Blueprint, ModelKind, PartBlueprint, PartName};

const BODY: Paint = Paint::Fixed(Color::srgb(0.66, 0.65, 0.60));
const BODY_DARK: Paint = Paint::Fixed(Color::srgb(0.36, 0.36, 0.35));
const RUBBER: Paint = Paint::Fixed(Color::srgb(0.13, 0.12, 0.12));
const GLASS: Paint = Paint::Fixed(Color::srgb(0.10, 0.16, 0.22));
const HAZARD: Paint = Paint::Fixed(Color::srgb(0.88, 0.68, 0.12));
/// Darker team colour for trim next to the full team colour.
const TEAM_DARK: Paint = Paint::Team(0.62);

/// Rotation that turns local +Y (the axis of prisms and cylinders) to -Z (forward).
fn forward() -> Quat {
    Quat::from_rotation_x(-FRAC_PI_2)
}

/// Rotation that turns local +Y to +X (sideways, for wheels and rollers).
fn sideways() -> Quat {
    Quat::from_rotation_z(-FRAC_PI_2)
}

/// The code-built blueprint of `kind`.
pub fn blueprint(kind: ModelKind) -> Blueprint {
    match kind {
        ModelKind::Tank => tank(),
        ModelKind::Harvester => harvester(),
    }
}

/// Where the tank's turret sits on its body.
const TANK_TURRET_MOUNT: Vec3 = Vec3::new(0.0, 0.27, 0.06);

/// A light battle tank: tracked body with wide team-coloured guards and a hexagonal turret.
fn tank() -> Blueprint {
    let mut body = MeshBuilder::new();
    for side in [-1.0f32, 1.0] {
        let x = side * 0.24;
        // Tracks with their road wheels showing as hubs on the outside.
        body.bevel_box(
            at(x, 0.085, 0.0),
            Vec3::new(0.15, 0.17, 0.92),
            0.06,
            RUBBER,
            Shading::Soft,
        );
        let hub_x = if side > 0.0 { x + 0.07 } else { x - 0.09 };
        for z in [-0.27, -0.09, 0.09, 0.27] {
            body.cylinder(
                at(hub_x, 0.085, z).with_rotation(sideways()),
                8,
                0.055,
                0.02,
                BODY_DARK,
            );
        }
        // Track guards: the widest team-coloured surface, slanting down at the front.
        body.bevel_box(
            at(side * 0.25, 0.185, 0.05),
            Vec3::new(0.19, 0.05, 0.84),
            0.015,
            Paint::TEAM,
            Shading::Flat,
        );
        body.wedge(
            Transform::from_xyz(side * 0.25, 0.185, -0.43)
                .with_rotation(Quat::from_rotation_y(std::f32::consts::PI)),
            Vec3::new(0.19, 0.05, 0.12),
            0.015,
            Paint::TEAM,
            Shading::Flat,
        );
    }
    // Hull between the tracks, with a sloped glacis plate at the front.
    body.bevel_box(
        at(0.0, 0.2, 0.06),
        Vec3::new(0.32, 0.15, 0.68),
        0.025,
        BODY,
        Shading::Flat,
    );
    body.wedge(
        Transform::from_xyz(0.0, 0.2, -0.34)
            .with_rotation(Quat::from_rotation_y(std::f32::consts::PI)),
        Vec3::new(0.32, 0.15, 0.12),
        0.05,
        BODY,
        Shading::Flat,
    );
    // Engine deck at the back: dark grille and two exhausts.
    body.cuboid(at(0.0, 0.28, 0.32), Vec3::new(0.24, 0.012, 0.14), BODY_DARK);
    for x in [-0.1, 0.1] {
        body.cylinder(
            at(x, 0.2, 0.4).with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
            6,
            0.025,
            0.05,
            RUBBER,
        );
    }

    let mut turret = MeshBuilder::new();
    // Hexagonal turret, stretched front to back, with a darker skirt.
    turret.prism(
        Transform::from_scale(Vec3::new(1.0, 1.0, 1.3)),
        6,
        0.2,
        0.16,
        0.11,
        Paint::TEAM,
        Shading::Flat,
    );
    turret.prism(
        Transform::from_xyz(0.0, -0.025, 0.0).with_scale(Vec3::new(1.0, 1.0, 1.3)),
        6,
        0.17,
        0.2,
        0.025,
        TEAM_DARK,
        Shading::Flat,
    );
    // Commander's hatch and a sensor mast.
    turret.cylinder(at(0.06, 0.11, 0.07), 10, 0.045, 0.025, BODY_DARK);
    turret.cuboid(at(-0.08, 0.15, 0.12), Vec3::new(0.015, 0.09, 0.015), RUBBER);
    // Mantlet and gun: a long barrel with a fume extractor and a muzzle sleeve.
    turret.bevel_box(
        at(0.0, 0.055, -0.24),
        Vec3::new(0.12, 0.08, 0.08),
        0.02,
        BODY_DARK,
        Shading::Soft,
    );
    let gun = |z: f32| Transform::from_xyz(0.0, 0.055, z).with_rotation(forward());
    turret.cylinder(gun(-0.26), 8, 0.024, 0.46, BODY_DARK);
    turret.cylinder(gun(-0.4), 8, 0.036, 0.09, BODY_DARK);
    turret.cylinder(gun(-0.68), 8, 0.032, 0.06, RUBBER);

    Blueprint {
        parts: vec![
            PartBlueprint {
                name: PartName::Body,
                mount: Transform::IDENTITY,
                meshes: body.build(),
            },
            PartBlueprint {
                name: PartName::Turret,
                mount: Transform::from_translation(TANK_TURRET_MOUNT),
                meshes: turret.build(),
            },
        ],
    }
}

/// An ore harvester on six big wheels: intake drum in front, cab, and a round cargo tank in
/// team colour along its back.
fn harvester() -> Blueprint {
    let mut m = MeshBuilder::new();
    for side in [-1.0f32, 1.0] {
        for z in [-0.36, 0.06, 0.4] {
            // Wheel (soft tyre, flat hub) centred on its axle.
            let wheel = Transform::from_xyz(side * 0.37 - 0.07, 0.15, z).with_rotation(sideways());
            m.cylinder(wheel, 12, 0.15, 0.14, RUBBER);
            m.prism(
                Transform::from_xyz(side * 0.37 + side * 0.07 - 0.02, 0.15, z)
                    .with_rotation(sideways()),
                6,
                0.07,
                0.06,
                0.04,
                BODY_DARK,
                Shading::Flat,
            );
        }
        // Mudguards along the wheels in team colour.
        m.bevel_box(
            at(side * 0.37, 0.32, 0.02),
            Vec3::new(0.19, 0.04, 1.02),
            0.015,
            TEAM_DARK,
            Shading::Flat,
        );
    }
    // Chassis.
    m.bevel_box(
        at(0.0, 0.24, 0.02),
        Vec3::new(0.56, 0.14, 1.1),
        0.03,
        BODY_DARK,
        Shading::Flat,
    );
    // Cargo tank: a big horizontal cylinder with domed ends and dark bands.
    let tank_z0 = -0.12;
    let tank_len = 0.66;
    let along =
        |z: f32| Transform::from_xyz(0.0, 0.5, z).with_rotation(Quat::from_rotation_x(FRAC_PI_2));
    m.cylinder(along(tank_z0), 14, 0.26, tank_len, Paint::TEAM);
    m.prism(
        along(tank_z0 + tank_len),
        14,
        0.26,
        0.12,
        0.08,
        Paint::TEAM,
        Shading::Soft,
    );
    for z in [0.04, 0.3] {
        m.cylinder(along(tank_z0 + z), 14, 0.268, 0.035, BODY_DARK);
    }
    // Saddles under the tank and a hatch on top.
    for z in [-0.02, 0.42] {
        m.cuboid(at(0.0, 0.33, z), Vec3::new(0.4, 0.06, 0.06), BODY_DARK);
    }
    m.cylinder(at(0.0, 0.74, 0.2), 10, 0.07, 0.04, BODY_DARK);
    // Cab at the front with a wide window band and a team-coloured roof.
    m.bevel_box(
        at(0.0, 0.44, -0.33),
        Vec3::new(0.56, 0.26, 0.26),
        0.035,
        BODY,
        Shading::Flat,
    );
    m.bevel_box(
        at(0.0, 0.585, -0.33),
        Vec3::new(0.58, 0.04, 0.3),
        0.015,
        Paint::TEAM,
        Shading::Flat,
    );
    m.cuboid(at(0.0, 0.48, -0.462), Vec3::new(0.48, 0.08, 0.01), GLASS);
    for x in [-0.295, 0.295] {
        m.cuboid(at(x, 0.48, -0.36), Vec3::new(0.01, 0.08, 0.16), GLASS);
    }
    // Intake: a housing sloping down to a striped drum across the front.
    m.wedge(
        at(0.0, 0.26, -0.55),
        Vec3::new(0.8, 0.12, 0.14),
        0.04,
        BODY_DARK,
        Shading::Flat,
    );
    m.cylinder(
        Transform::from_xyz(-0.41, 0.12, -0.6).with_rotation(sideways()),
        10,
        0.09,
        0.82,
        HAZARD,
    );
    for x in [-0.3, -0.1, 0.1, 0.3] {
        m.cylinder(
            Transform::from_xyz(x - 0.02, 0.12, -0.6).with_rotation(sideways()),
            10,
            0.094,
            0.04,
            RUBBER,
        );
    }
    // Exhaust stacks behind the cab.
    for x in [-0.2, 0.2] {
        m.cylinder(at(x, 0.5, -0.17), 6, 0.025, 0.3, RUBBER);
    }

    Blueprint {
        parts: vec![PartBlueprint {
            name: PartName::Body,
            mount: Transform::IDENTITY,
            meshes: m.build(),
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(bp: &Blueprint) -> (Vec3, Vec3) {
        bp.parts
            .iter()
            .filter_map(|p| {
                let (lo, hi) = p.meshes.bounds()?;
                // Mounts here are translations only.
                Some((lo + p.mount.translation, hi + p.mount.translation))
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
            .expect("model has geometry")
    }

    #[test]
    fn every_model_has_a_body_and_team_colour() {
        for kind in ModelKind::ALL {
            let bp = blueprint(kind);
            assert_eq!(bp.parts[0].name, PartName::Body, "{kind:?}");
            assert!(
                bp.parts.iter().any(|p| !p.meshes.team.is_empty()),
                "{kind:?}"
            );
            for part in &bp.parts {
                for n in part
                    .meshes
                    .fixed
                    .normals
                    .iter()
                    .chain(&part.meshes.team.normals)
                {
                    assert!((Vec3::from(*n).length() - 1.0).abs() < 1e-4);
                }
            }
        }
    }

    #[test]
    fn models_stand_on_the_ground_and_fit_their_footprint() {
        for kind in ModelKind::ALL {
            let (lo, hi) = bounds(&blueprint(kind));
            assert!(lo.y.abs() < 0.01, "{kind:?} bottom {}", lo.y);
            assert!(hi.y < 1.0, "{kind:?} too tall");
            // Centred left to right; no more than a tile and a half long.
            assert!((lo.x + hi.x).abs() < 0.05, "{kind:?} off centre");
            assert!(hi.x - lo.x < 1.0 && hi.z - lo.z < 1.5, "{kind:?} too big");
        }
    }

    #[test]
    fn the_tank_turret_is_a_separate_part_with_its_gun_forward() {
        let bp = blueprint(ModelKind::Tank);
        let turret = bp
            .parts
            .iter()
            .find(|p| p.name == PartName::Turret)
            .expect("turret");
        let (lo, hi) = turret.meshes.bounds().unwrap();
        // The gun sticks out well forward (-Z), not backwards.
        assert!(lo.z < -0.6 && hi.z < 0.3);
        assert!(!turret.meshes.team.is_empty());
    }

    #[test]
    fn team_colour_covers_a_large_share_of_the_top_view() {
        // Area of upward-facing team triangles projected on the ground, over the footprint.
        for kind in ModelKind::ALL {
            let bp = blueprint(kind);
            let up_area = |m: &super::super::kit::MeshData| -> f32 {
                m.indices
                    .chunks(3)
                    .map(|t| {
                        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
                        (b - a).cross(c - a).y.max(0.0) / 2.0
                    })
                    .sum()
            };
            let team: f32 = bp.parts.iter().map(|p| up_area(&p.meshes.team)).sum();
            let (lo, hi) = bounds(&bp);
            let footprint = (hi.x - lo.x) * (hi.z - lo.z);
            assert!(team / footprint > 0.3, "{kind:?}: {}", team / footprint);
        }
    }
}
