//! Building models, built from the [kit](super::kit) for any footprint.
//!
//! Every building has three parts:
//! - [`PartName::Foundation`]: the concrete slab the size of its footprint, with markings.
//!   It is there from the moment the building is placed.
//! - [`PartName::Body`]: the building itself, which rises out of the slab while it is under
//!   construction (see [`construction_pose`](super::construction_pose)).
//! - [`PartName::Scaffold`]: poles and rails around the body, shown only while it is built.
//!
//! Each type has a silhouette of its own, readable from above at a few pixels: the yard a
//! tower crane over a long hall, the refinery a row of round silos, the power plant a big
//! cooling tower, the factory a saw-tooth roof, the gun turret a squat armoured drum with a
//! long barrel. The large roofs are in team colour. Unknown types get a plain block. This module
//! holds what the designs share; each design is a module of its own.
//!
//! An armed building has a fourth part, [`PartName::Turret`]: the gun housing and barrel,
//! which turns to its aim like a tank's turret (see [`buildings`](crate::view::buildings)). It
//! faces -Z at yaw 0. Fronts (doors, bays) face south, toward the default camera. The origin is the
//! ground point under the footprint's centre; one world unit is one tile, +X east, +Z south.

mod factory;
mod gun_turret;
mod power_plant;
mod refinery;
mod wall;
mod yard;

pub use wall::wall_join;

use bevy::prelude::*;
use game_core::BuildingType;

use super::kit::{MeshBuilder, Paint, Shading, at};
use super::{Blueprint, PartBlueprint, PartName};

const CONCRETE: Paint = Paint::Fixed(Color::srgb(0.55, 0.54, 0.50));
const CONCRETE_DARK: Paint = Paint::Fixed(Color::srgb(0.42, 0.41, 0.38));
const WALL: Paint = Paint::Fixed(Color::srgb(0.74, 0.72, 0.66));
const WALL_DARK: Paint = Paint::Fixed(Color::srgb(0.56, 0.55, 0.51));
const DARK: Paint = Paint::Fixed(Color::srgb(0.26, 0.26, 0.27));
const METAL: Paint = Paint::Fixed(Color::srgb(0.48, 0.50, 0.52));
const GLASS: Paint = Paint::Fixed(Color::srgb(0.12, 0.20, 0.27));
const HAZARD: Paint = Paint::Fixed(Color::srgb(0.90, 0.66, 0.10));
const TEAM_DARK: Paint = Paint::Team(0.62);

/// Slab height above the ground.
pub const SLAB: f32 = 0.08;
/// Wall inset from the footprint's edge.
const INSET: f32 = 0.22;
/// The scaffold never reaches higher than this, even around a tall crane.
const SCAFFOLD_MAX: f32 = 1.0;

/// The hand-made designs building types are drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Design {
    Yard,
    Refinery,
    PowerPlant,
    Factory,
    GunTurret,
    Wall,
    /// A plain block: for a type with no design of its own.
    Block,
}

impl Design {
    /// The design for `ty`: by what the rules make it (a wall, a refinery, an armed building),
    /// else by its name for the yard, power plant and factory, else [`Design::Block`].
    pub fn of(ty: &BuildingType) -> Design {
        if ty.wall {
            Design::Wall
        } else if ty.refinery {
            Design::Refinery
        } else if ty.weapon.is_some() {
            Design::GunTurret
        } else {
            match ty.name.as_str() {
                "construction_yard" => Design::Yard,
                "power_plant" => Design::PowerPlant,
                "factory" => Design::Factory,
                _ => Design::Block,
            }
        }
    }
}

/// The blueprint of `design` on a `width` × `height` tile footprint.
pub fn blueprint(design: Design, width: i32, height: i32) -> Blueprint {
    let (w, d) = (width as f32, height as f32);
    let mut base = MeshBuilder::new();
    // A wall stands on a footing no wider than its post, so a line reads as one wall.
    let slab = if design == Design::Wall {
        Vec2::splat(wall::POST + 0.08)
    } else {
        Vec2::new(w - 0.04, d - 0.04)
    };
    base.bevel_box(
        at(0.0, SLAB / 2.0, 0.0),
        Vec3::new(slab.x, SLAB, slab.y),
        0.03,
        CONCRETE,
        Shading::Flat,
    );
    let mut body = MeshBuilder::new();
    let mut turret = None;
    match design {
        Design::Yard => yard::yard(&mut base, &mut body, w, d),
        Design::Refinery => refinery::refinery(&mut base, &mut body, w, d),
        Design::PowerPlant => power_plant::power_plant(&mut body, w, d),
        Design::Factory => factory::factory(&mut base, &mut body, w, d),
        Design::GunTurret => turret = Some(gun_turret::gun_turret(&mut body, w, d)),
        Design::Wall => wall::post(&mut body),
        Design::Block => {
            block(&mut body, Vec3::ZERO, Vec2::new(w, d) - 2.0 * INSET, 0.6);
        }
    }
    let body = body.build();
    let top = body.bounds().map_or(0.5, |(_, hi)| hi.y).min(SCAFFOLD_MAX);
    let turret = turret.map(|(mount, meshes)| PartBlueprint {
        name: PartName::Turret,
        mount,
        meshes: meshes.build(),
    });
    Blueprint {
        parts: vec![
            PartBlueprint {
                name: PartName::Foundation,
                mount: Transform::IDENTITY,
                meshes: base.build(),
            },
            PartBlueprint {
                name: PartName::Body,
                mount: Transform::IDENTITY,
                meshes: body,
            },
            PartBlueprint {
                name: PartName::Scaffold,
                mount: Transform::IDENTITY,
                meshes: scaffold(w, d, top),
            },
        ]
        .into_iter()
        .chain(turret)
        .collect(),
        extras: Vec::new(),
    }
}

/// A walled block of `size` (x, z) and wall `height` on the slab at `centre`, with a
/// team-coloured roof and a dark band under its edge. Returns the roof's top height.
fn block(m: &mut MeshBuilder, centre: Vec3, size: Vec2, height: f32) -> f32 {
    m.bevel_box(
        at(centre.x, SLAB + height / 2.0, centre.z),
        Vec3::new(size.x, height, size.y),
        0.03,
        WALL,
        Shading::Flat,
    );
    m.cuboid(
        at(centre.x, SLAB + height - 0.07, centre.z),
        Vec3::new(size.x + 0.02, 0.05, size.y + 0.02),
        DARK,
    );
    let roof = 0.06;
    m.bevel_box(
        at(centre.x, SLAB + height + roof / 2.0, centre.z),
        Vec3::new(size.x + 0.06, roof, size.y + 0.06),
        0.02,
        Paint::TEAM,
        Shading::Flat,
    );
    SLAB + height + roof
}

/// A door of `width` × `height` in the south wall at `z` (the wall's face), centred on `x`,
/// with a hazard-striped lintel.
fn south_door(m: &mut MeshBuilder, x: f32, z: f32, width: f32, height: f32) {
    m.cuboid(
        at(x, SLAB + height / 2.0, z + 0.005),
        Vec3::new(width, height, 0.02),
        DARK,
    );
    // Door panels: thin horizontal ribs.
    let ribs = 4;
    for i in 1..ribs {
        let y = SLAB + height * i as f32 / ribs as f32;
        m.cuboid(
            at(x, y, z + 0.016),
            Vec3::new(width - 0.04, 0.012, 0.01),
            WALL_DARK,
        );
    }
    stripes(
        m,
        at(x, SLAB + height + 0.03, z + 0.012),
        Vec2::new(width + 0.08, 0.06),
        0.024,
    );
}

/// A band of alternating hazard and dark stripes, `size` (x, y) large, in the transform's
/// XY plane, `depth` thick along Z.
fn stripes(m: &mut MeshBuilder, t: Transform, size: Vec2, depth: f32) {
    let n = ((size.x / 0.08).round() as i32).max(2);
    let step = size.x / n as f32;
    for i in 0..n {
        let x = -size.x / 2.0 + (i as f32 + 0.5) * step;
        let paint = if i % 2 == 0 { HAZARD } else { DARK };
        m.cuboid(t * at(x, 0.0, 0.0), Vec3::new(step, size.y, depth), paint);
    }
}

/// Hazard markings painted on the slab: a striped line of `length` along X at `(x, z)`.
fn slab_line(m: &mut MeshBuilder, x: f32, z: f32, length: f32) {
    let t = Transform::from_xyz(x, SLAB + 0.004, z)
        .with_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2));
    stripes(m, t, Vec2::new(length, 0.08), 0.008);
}

/// Scaffolding around a `w` × `d` footprint up to `top`: poles along the edge and rails
/// every storey, with a hazard-coloured top rail.
fn scaffold(w: f32, d: f32, top: f32) -> super::kit::PartMeshes {
    let mut m = MeshBuilder::new();
    let (hx, hz) = (w / 2.0 - 0.12, d / 2.0 - 0.12);
    let pole = 0.022;
    // Poles about every half tile along each side.
    let along = |half: f32| -> Vec<f32> {
        let n = ((2.0 * half / 0.5).round() as i32).max(1);
        (0..=n)
            .map(|i| -half + 2.0 * half * i as f32 / n as f32)
            .collect()
    };
    let xs = along(hx);
    let zs = along(hz);
    let mut feet: Vec<(f32, f32)> = Vec::new();
    for &x in &xs {
        feet.push((x, -hz));
        feet.push((x, hz));
    }
    for &z in &zs[1..zs.len() - 1] {
        feet.push((-hx, z));
        feet.push((hx, z));
    }
    let height = top - SLAB;
    for (x, z) in feet {
        m.cuboid(
            at(x, SLAB + height / 2.0, z),
            Vec3::new(pole, height, pole),
            METAL,
        );
    }
    // Rails (and a plank deck) at each storey.
    let storey = 0.25;
    let mut y = SLAB + storey;
    while y <= top + 1e-3 {
        let last = y + storey > top + 1e-3;
        let paint = if last { HAZARD } else { METAL };
        for z in [-hz, hz] {
            m.cuboid(
                at(0.0, y, z),
                Vec3::new(2.0 * hx + pole, 0.018, 0.018),
                paint,
            );
        }
        for x in [-hx, hx] {
            m.cuboid(
                at(x, y, 0.0),
                Vec3::new(0.018, 0.018, 2.0 * hz + pole),
                paint,
            );
        }
        y += storey;
    }
    m.build()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The designs that stay on their footprint (the gun turret's barrel reaches past it).
    const TYPES: [(Design, i32, i32); 5] = [
        (Design::Yard, 3, 3),
        (Design::Refinery, 3, 2),
        (Design::PowerPlant, 2, 2),
        (Design::Factory, 3, 3),
        (Design::Block, 1, 4),
    ];

    #[test]
    fn every_shipped_building_type_has_a_design_of_its_own() {
        let rules = game_data::load_shipped_rules().expect("shipped data");
        for ty in &rules.buildings {
            let design = Design::of(ty);
            assert_ne!(design, Design::Block, "{}", ty.name);
            assert_eq!(design == Design::Wall, ty.wall, "{}", ty.name);
            assert_eq!(design == Design::Refinery, ty.refinery, "{}", ty.name);
        }
    }

    fn part(bp: &Blueprint, name: PartName) -> &super::super::kit::PartMeshes {
        &bp.parts
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("{name:?}"))
            .meshes
    }

    #[test]
    fn every_design_fits_its_footprint_and_has_team_colour() {
        for (design, w, h) in TYPES {
            let name = format!("{design:?}");
            let bp = blueprint(design, w, h);
            assert!(!part(&bp, PartName::Body).team.is_empty(), "{name}");
            let half = Vec2::new(w as f32, h as f32) / 2.0;
            for p in &bp.parts {
                let (lo, hi) = p.meshes.bounds().expect("not empty");
                let n = p.name;
                assert!(
                    lo.x >= -half.x - 1e-3 && hi.x <= half.x + 1e-3,
                    "{name} {n:?} {lo} {hi}"
                );
                assert!(
                    lo.z >= -half.y - 1e-3 && hi.z <= half.y + 1e-3,
                    "{name} {n:?} {lo} {hi}"
                );
                assert!(lo.y >= -1e-4, "{name} {n:?} {lo}");
                assert!(hi.y < 1.6, "{name} {n:?} too tall: {hi}");
            }
            let (_, hi) = part(&bp, PartName::Body).bounds().unwrap();
            assert!(hi.y > 0.5, "{name} too flat");
        }
    }

    #[test]
    fn the_foundation_is_flat_and_the_scaffold_surrounds_the_body() {
        for (design, w, h) in TYPES {
            let name = format!("{design:?}");
            let bp = blueprint(design, w, h);
            let (_, base_hi) = part(&bp, PartName::Foundation).bounds().unwrap();
            assert!(base_hi.y < SLAB + 0.02, "{name} foundation {base_hi}");
            let (lo, hi) = part(&bp, PartName::Scaffold).bounds().unwrap();
            let (body_lo, body_hi) = part(&bp, PartName::Body).bounds().unwrap();
            assert!(
                lo.y <= SLAB + 0.01 && hi.y >= body_hi.y.min(SCAFFOLD_MAX) - 0.02,
                "{name}"
            );
            // Wider than the walls (the crane jib may reach past the poles).
            assert!(lo.x < body_lo.x + 0.15 && lo.z < body_lo.z + 0.15, "{name}");
        }
    }
}
