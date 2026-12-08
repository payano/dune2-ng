//! Placeholder building models, built from the [kit](super::kit) for any footprint. Proper
//! building models are M2-11; these only have to read as "a building of this type, this
//! team" at every zoom.
//!
//! Every building stands on a concrete slab the size of its footprint, has a team-coloured
//! roof (the large surface seen from above), and one feature by type: a crane for the
//! construction yard, silos for the refinery, stacks for the power plant, a saw-tooth roof
//! for the factory. Unknown types get the plain block. The origin is the ground point under
//! the footprint's centre; one world unit is one tile, +X east, +Z south.

use bevy::prelude::*;

use super::kit::{MeshBuilder, Paint, Shading, at};
use super::{Blueprint, PartBlueprint, PartName};

const CONCRETE: Paint = Paint::Fixed(Color::srgb(0.55, 0.54, 0.50));
const WALL: Paint = Paint::Fixed(Color::srgb(0.72, 0.70, 0.64));
const DARK: Paint = Paint::Fixed(Color::srgb(0.30, 0.30, 0.30));
const HAZARD: Paint = Paint::Fixed(Color::srgb(0.88, 0.68, 0.12));
const TEAM_DARK: Paint = Paint::Team(0.62);

/// Slab height above the ground.
const SLAB: f32 = 0.08;
/// Wall inset from the footprint's edge.
const INSET: f32 = 0.22;

/// The blueprint of a building type named `name` with a `width` × `height` tile footprint.
pub fn blueprint(name: &str, width: i32, height: i32) -> Blueprint {
    #[expect(clippy::cast_precision_loss, reason = "footprints are a few tiles")]
    let (w, d) = (width as f32, height as f32);
    let mut m = MeshBuilder::new();
    m.bevel_box(
        at(0.0, SLAB / 2.0, 0.0),
        Vec3::new(w - 0.04, SLAB, d - 0.04),
        0.03,
        CONCRETE,
        Shading::Flat,
    );
    match name {
        "construction_yard" => yard(&mut m, w, d),
        "refinery" => refinery(&mut m, w, d),
        "power_plant" => power_plant(&mut m, w, d),
        "factory" => factory(&mut m, w, d),
        _ => {
            block(&mut m, Vec3::ZERO, Vec2::new(w, d) - 2.0 * INSET, 0.6);
        }
    }
    Blueprint {
        parts: vec![PartBlueprint {
            name: PartName::Body,
            mount: Transform::IDENTITY,
            meshes: m.build(),
        }],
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

/// A wide hall with a crane mast and boom over a team-coloured landing pad.
fn yard(m: &mut MeshBuilder, w: f32, d: f32) {
    let hall = Vec2::new(w - 2.0 * INSET, d * 0.55);
    let hall_z = -d / 2.0 + INSET + hall.y / 2.0;
    let top = block(m, Vec3::new(0.0, 0.0, hall_z), hall, 0.55);
    // Landing pad in front of the hall.
    m.cuboid(
        at(0.0, SLAB + 0.01, d / 2.0 - INSET - 0.3),
        Vec3::new(w * 0.5, 0.02, 0.5),
        TEAM_DARK,
    );
    // Crane: a lattice-like mast on the hall's west end, a boom reaching east.
    let mast_x = -w / 2.0 + INSET + 0.3;
    let mast_h = 0.9;
    m.cuboid(
        at(mast_x, top + mast_h / 2.0, hall_z),
        Vec3::new(0.12, mast_h, 0.12),
        HAZARD,
    );
    let boom = w * 0.75;
    m.cuboid(
        at(mast_x + boom / 2.0 - 0.2, top + mast_h, hall_z),
        Vec3::new(boom, 0.08, 0.08),
        HAZARD,
    );
    m.cuboid(
        at(mast_x - 0.25, top + mast_h, hall_z),
        Vec3::new(0.3, 0.16, 0.2),
        DARK,
    );
    // Hook line.
    m.cuboid(
        at(mast_x + boom - 0.35, top + mast_h - 0.3, hall_z),
        Vec3::new(0.02, 0.6, 0.02),
        DARK,
    );
}

/// A low processing block and a row of round silos with team-coloured caps.
fn refinery(m: &mut MeshBuilder, w: f32, d: f32) {
    let block_d = d * 0.45;
    block(
        m,
        Vec3::new(0.0, 0.0, d / 2.0 - INSET - block_d / 2.0),
        Vec2::new(w - 2.0 * INSET, block_d),
        0.4,
    );
    let silos = (w.round() as i32).max(1);
    let r = (d * 0.22).min(0.42);
    for i in 0..silos {
        #[expect(clippy::cast_precision_loss, reason = "a few silos")]
        let x = -w / 2.0 + (i as f32 + 0.5) * w / silos as f32;
        let z = -d / 2.0 + INSET + r;
        m.cylinder(at(x, SLAB, z), 14, r, 0.85, WALL);
        m.prism(
            at(x, SLAB + 0.85, z),
            14,
            r,
            r * 0.3,
            0.18,
            Paint::TEAM,
            Shading::Soft,
        );
        m.cylinder(at(x, SLAB + 0.5, z), 14, r + 0.01, 0.05, DARK);
    }
}

/// A block with two tall stacks banded in team colour.
fn power_plant(m: &mut MeshBuilder, w: f32, d: f32) {
    let top = block(m, Vec3::ZERO, Vec2::new(w, d) - 2.0 * INSET, 0.45);
    for x in [-w * 0.2, w * 0.2] {
        m.prism(at(x, top, 0.0), 12, 0.2, 0.15, 0.9, WALL, Shading::Soft);
        m.cylinder(at(x, top + 0.55, 0.0), 12, 0.175, 0.12, Paint::TEAM);
        m.cylinder(at(x, top + 0.88, 0.0), 12, 0.13, 0.04, DARK);
    }
}

/// A tall hall with a saw-tooth roof in team colour and a big door on its south side.
fn factory(m: &mut MeshBuilder, w: f32, d: f32) {
    let size = Vec2::new(w, d) - 2.0 * INSET;
    let height = 0.7;
    m.bevel_box(
        at(0.0, SLAB + height / 2.0, 0.0),
        Vec3::new(size.x, height, size.y),
        0.03,
        WALL,
        Shading::Flat,
    );
    // Saw teeth across the roof, each rising toward the north.
    let teeth = (d.round() as i32).max(1);
    #[expect(clippy::cast_precision_loss, reason = "a few teeth")]
    let tooth = size.y / teeth as f32;
    for i in 0..teeth {
        #[expect(clippy::cast_precision_loss, reason = "a few teeth")]
        let z = -size.y / 2.0 + (i as f32 + 0.5) * tooth;
        m.wedge(
            at(0.0, SLAB + height + 0.15, z),
            Vec3::new(size.x + 0.04, 0.3, tooth),
            0.0,
            Paint::TEAM,
            Shading::Flat,
        );
    }
    // Door.
    m.cuboid(
        at(0.0, SLAB + 0.25, size.y / 2.0 + 0.005),
        Vec3::new(size.x * 0.45, 0.5, 0.02),
        DARK,
    );
    m.cuboid(
        at(0.0, SLAB + 0.53, size.y / 2.0 + 0.01),
        Vec3::new(size.x * 0.5, 0.05, 0.03),
        HAZARD,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_design_fits_its_footprint_and_has_team_colour() {
        for (name, w, h) in [
            ("construction_yard", 3, 3),
            ("refinery", 3, 2),
            ("power_plant", 2, 2),
            ("factory", 3, 3),
            ("unknown", 1, 4),
        ] {
            let bp = blueprint(name, w, h);
            let meshes = &bp.parts[0].meshes;
            assert!(!meshes.team.is_empty(), "{name}");
            let (lo, hi) = meshes.bounds().expect("not empty");
            #[expect(clippy::cast_precision_loss, reason = "small")]
            let half = Vec2::new(w as f32, h as f32) / 2.0;
            // The crane's counterweight may overhang a little; nothing else does.
            assert!(
                lo.x >= -half.x - 0.05 && hi.x <= half.x + 0.05,
                "{name} {lo} {hi}"
            );
            assert!(
                lo.z >= -half.y - 0.05 && hi.z <= half.y + 0.05,
                "{name} {lo} {hi}"
            );
            assert!(lo.y >= -1e-4 && hi.y > 0.4, "{name} {lo} {hi}");
        }
    }
}
