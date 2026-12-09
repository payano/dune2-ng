//! Building models (M2-11), built from the [kit](super::kit) for any footprint.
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
//! long barrel. The large roofs are in team colour. Unknown types get a plain block.
//!
//! An armed building has a fourth part, [`PartName::Turret`]: the gun housing and barrel,
//! which turns to its aim like a tank's turret (see [`buildings`](crate::view::buildings)). It faces -Z at yaw 0. Fronts (doors, bays) face south, toward the default camera.
//! The origin is the ground point under the footprint's centre; one world unit is one tile,
//! +X east, +Z south.

use bevy::prelude::*;

use super::kit::{MeshBuilder, Paint, Shading, at};
use game_core::BuildingType;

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
    #[expect(clippy::cast_precision_loss, reason = "footprints are a few tiles")]
    let (w, d) = (width as f32, height as f32);
    let mut base = MeshBuilder::new();
    // A wall stands on a footing no wider than its post, so a line reads as one wall.
    let slab = if design == Design::Wall {
        Vec2::splat(POST + 0.08)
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
        Design::Yard => yard(&mut base, &mut body, w, d),
        Design::Refinery => refinery(&mut base, &mut body, w, d),
        Design::PowerPlant => power_plant(&mut body, w, d),
        Design::Factory => factory(&mut base, &mut body, w, d),
        Design::GunTurret => turret = Some(gun_turret(&mut body, w, d)),
        Design::Wall => wall_post(&mut body),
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

/// Side of a wall's post.
const POST: f32 = 0.44;
/// Height of a wall's post above the slab; the joins between posts are a little lower.
const POST_HEIGHT: f32 = 0.5;
/// Height and thickness of the stretch of wall between two posts.
const JOIN_HEIGHT: f32 = 0.4;
const JOIN_THICKNESS: f32 = 0.3;

/// A wall segment on its own: a square concrete post with a team-coloured cap. Neighbouring
/// segments are joined by [`wall_join`]s.
fn wall_post(m: &mut MeshBuilder) {
    m.bevel_box(
        at(0.0, SLAB + POST_HEIGHT / 2.0, 0.0),
        Vec3::new(POST, POST_HEIGHT, POST),
        0.03,
        WALL_DARK,
        Shading::Flat,
    );
    m.cuboid(
        at(0.0, SLAB + POST_HEIGHT * 0.45, 0.0),
        Vec3::new(POST + 0.02, 0.04, POST + 0.02),
        DARK,
    );
    m.bevel_box(
        at(0.0, SLAB + POST_HEIGHT + 0.03, 0.0),
        Vec3::new(POST + 0.06, 0.06, POST + 0.06),
        0.02,
        Paint::TEAM,
        Shading::Flat,
    );
}

/// The stretch of wall from a post's centre to the next post one tile east (+X): a
/// footing, the wall with a dark seam, a team stripe and a concrete coping. Turned a quarter, it
/// joins a post to the one south of it.
pub fn wall_join() -> super::kit::PartMeshes {
    let mut m = MeshBuilder::new();
    m.cuboid(
        at(0.5, SLAB / 2.0, 0.0),
        Vec3::new(1.0, SLAB, JOIN_THICKNESS + 0.1),
        CONCRETE_DARK,
    );
    m.bevel_box(
        at(0.5, SLAB + JOIN_HEIGHT / 2.0, 0.0),
        Vec3::new(1.0, JOIN_HEIGHT, JOIN_THICKNESS),
        0.02,
        WALL,
        Shading::Flat,
    );
    m.cuboid(
        at(0.5, SLAB + JOIN_HEIGHT * 0.45, 0.0),
        Vec3::new(1.0, 0.03, JOIN_THICKNESS + 0.01),
        WALL_DARK,
    );
    m.cuboid(
        at(0.5, SLAB + JOIN_HEIGHT + 0.02, 0.0),
        Vec3::new(1.0, 0.04, JOIN_THICKNESS + 0.04),
        CONCRETE,
    );
    // A thin team stripe along the face, so a long wall still shows whose it is.
    m.cuboid(
        at(0.5, SLAB + JOIN_HEIGHT * 0.75, 0.0),
        Vec3::new(1.0, 0.05, JOIN_THICKNESS + 0.012),
        Paint::TEAM,
    );
    m.build()
}

/// Height of a gun turret's drum above the slab; its turret part is mounted on top.
const DRUM: f32 = 0.24;

/// A gun turret: a squat eight-sided armoured drum with a team band and a darker foot.
/// Returns the mount (on top of the drum) and meshes of its turning part: a low armoured
/// housing, team-coloured on top, with a long barrel and a muzzle brake toward -Z, at the
/// height shells fly at.
fn gun_turret(m: &mut MeshBuilder, w: f32, d: f32) -> (Transform, MeshBuilder) {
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
        #[expect(clippy::cast_precision_loss, reason = "four slits")]
        let a = std::f32::consts::FRAC_PI_4 + i as f32 * std::f32::consts::FRAC_PI_2;
        let (x, z) = (a.sin() * r * 0.9, a.cos() * r * 0.9);
        m.cuboid(
            at(x, SLAB + DRUM * 0.3, z).with_rotation(Quat::from_rotation_y(a)),
            Vec3::new(0.12, 0.03, 0.04),
            DARK,
        );
    }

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
    let gun = |z: f32| Transform::from_xyz(0.0, 0.1, z).with_rotation(forward);
    t.cylinder(gun(-0.14), 8, 0.05, 0.12, DARK);
    t.cylinder(gun(-0.2), 8, 0.03, 0.42, METAL);
    t.cylinder(gun(-0.6), 8, 0.042, 0.07, DARK);
    (at(0.0, SLAB + DRUM, 0.0), t)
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
        #[expect(clippy::cast_precision_loss, reason = "a few ribs")]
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
    #[expect(clippy::cast_precision_loss, reason = "a few stripes")]
    let step = size.x / n as f32;
    for i in 0..n {
        #[expect(clippy::cast_precision_loss, reason = "a few stripes")]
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

/// The construction yard: a long hall across the north, a control tower on its east end, a
/// tower crane on its west end swinging its boom over a marked landing pad in front.
fn yard(base: &mut MeshBuilder, m: &mut MeshBuilder, w: f32, d: f32) {
    // Landing pad: a darker square framed by hazard lines.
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

    // Hall.
    let hall = Vec2::new(w - 2.0 * INSET - 0.55, d * 0.46);
    let hall_x = -0.55 / 2.0;
    let hall_z = -d / 2.0 + INSET + hall.y / 2.0;
    let top = block(m, Vec3::new(hall_x, 0.0, hall_z), hall, 0.5);
    // A skylight ridge along the roof.
    m.wedge(
        Transform::from_xyz(hall_x, top + 0.05, hall_z - 0.12),
        Vec3::new(hall.x * 0.7, 0.1, 0.24),
        0.0,
        GLASS,
        Shading::Flat,
    );
    south_door(m, hall_x - 0.2, hall_z + hall.y / 2.0, 0.6, 0.34);

    // Control tower on the east end: taller, with a glass band and a team roof.
    let tower = Vec2::new(0.5, 0.62);
    let tower_x = w / 2.0 - INSET - tower.x / 2.0;
    let tower_z = hall_z + 0.08;
    let tower_top = block(m, Vec3::new(tower_x, 0.0, tower_z), tower, 0.86);
    m.cuboid(
        at(tower_x, tower_top - 0.2, tower_z),
        Vec3::new(tower.x + 0.02, 0.1, tower.y + 0.02),
        GLASS,
    );
    m.cylinder(
        at(tower_x + 0.1, tower_top, tower_z - 0.1),
        6,
        0.012,
        0.28,
        DARK,
    );

    // Tower crane: a braced mast, a jib reaching east over the pad and a counter-jib with
    // its weight to the west.
    let mast = Vec3::new(-w / 2.0 + INSET + 0.22, 0.0, hall_z + hall.y / 2.0 + 0.12);
    let mast_h = 1.15;
    let s = 0.07;
    for (dx, dz) in [(-s, -s), (s, -s), (-s, s), (s, s)] {
        m.cuboid(
            at(mast.x + dx, SLAB + mast_h / 2.0, mast.z + dz),
            Vec3::new(0.025, mast_h, 0.025),
            HAZARD,
        );
    }
    let mut y = SLAB + 0.12;
    while y < SLAB + mast_h - 0.05 {
        m.cuboid(
            at(mast.x, y, mast.z),
            Vec3::new(2.0 * s + 0.03, 0.018, 2.0 * s + 0.03),
            HAZARD,
        );
        y += 0.16;
    }
    let jib_y = SLAB + mast_h;
    let jib = w * 0.72;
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
    // Trolley, hook line and a load over the pad.
    let hook_x = mast.x + jib * 0.62;
    m.cuboid(
        at(hook_x, jib_y - 0.05, mast.z),
        Vec3::new(0.08, 0.04, 0.12),
        DARK,
    );
    m.cuboid(
        at(hook_x, jib_y - 0.3, mast.z),
        Vec3::new(0.012, 0.5, 0.012),
        DARK,
    );
    m.cuboid(
        at(hook_x, jib_y - 0.6, mast.z),
        Vec3::new(0.2, 0.12, 0.2),
        TEAM_DARK,
    );
}

/// The refinery: round silos along the north, pipes over to a processing hall along the
/// south, and an unloading bay in the hall's front for harvesters.
fn refinery(base: &mut MeshBuilder, m: &mut MeshBuilder, w: f32, d: f32) {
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

    let silos = (w.round() as i32).max(1);
    let r = (d * 0.2).min(0.36);
    let silo_h = 0.95;
    let silo_z = -d / 2.0 + INSET + r;
    #[expect(clippy::cast_precision_loss, reason = "a few silos")]
    let silo_x = |i: i32| -w / 2.0 + (i as f32 + 0.5) * w / silos as f32;
    let header_y = SLAB + silo_h - 0.12;
    for i in 0..silos {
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
    // A header pipe across the silos and a slim flare stack on the east end.
    m.cylinder(
        Transform::from_xyz(silo_x(0), header_y, silo_z + r + 0.04)
            .with_rotation(Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2)),
        8,
        0.04,
        silo_x(silos - 1) - silo_x(0),
        METAL,
    );
    let flare = Vec3::new(w / 2.0 - INSET + 0.05, 0.0, hall_z - hall_d / 2.0 - 0.06);
    m.cylinder(at(flare.x, SLAB, flare.z), 8, 0.045, 1.15, METAL);
    m.cylinder(at(flare.x, SLAB + 1.1, flare.z), 8, 0.06, 0.08, HAZARD);
}

/// The power plant: a big cooling tower and a generator hall with transformers.
fn power_plant(m: &mut MeshBuilder, w: f32, d: f32) {
    // Cooling tower: narrows to a waist, flares a little at the rim, open at the top.
    let tower = Vec3::new(-w * 0.18, 0.0, -d * 0.18);
    let r = w.min(d) * 0.3;
    let sides = 20;
    m.prism(
        at(tower.x, SLAB, tower.z),
        sides,
        r,
        r * 0.7,
        0.72,
        WALL,
        Shading::Soft,
    );
    m.prism(
        at(tower.x, SLAB + 0.72, tower.z),
        sides,
        r * 0.7,
        r * 0.78,
        0.3,
        WALL,
        Shading::Soft,
    );
    m.cylinder(
        at(tower.x, SLAB + 0.86, tower.z),
        sides,
        r * 0.76,
        0.1,
        Paint::TEAM,
    );
    // Dark inside seen over the rim, and a ring of support legs at the foot.
    m.cylinder(
        at(tower.x, SLAB + 1.02, tower.z),
        sides,
        r * 0.66,
        0.005,
        DARK,
    );
    m.cylinder(at(tower.x, SLAB, tower.z), sides, r + 0.02, 0.06, WALL_DARK);

    // Generator hall in the south-east corner, with a team roof and a short stack.
    let hall = Vec2::new(w * 0.4, d * 0.36);
    let hall_c = Vec3::new(
        w / 2.0 - 0.14 - hall.x / 2.0,
        0.0,
        d / 2.0 - 0.14 - hall.y / 2.0,
    );
    let top = block(m, hall_c, hall, 0.34);
    south_door(m, hall_c.x, hall_c.z + hall.y / 2.0, 0.3, 0.2);
    m.cylinder(
        at(hall_c.x + hall.x * 0.25, top, hall_c.z - hall.y * 0.2),
        8,
        0.05,
        0.3,
        DARK,
    );
    // Transformers: dark boxes with insulators, in the north-east corner.
    for k in 0..2 {
        #[expect(clippy::cast_precision_loss, reason = "two")]
        let z = -d / 2.0 + 0.3 + k as f32 * 0.32;
        let x = w / 2.0 - 0.32;
        m.bevel_box(
            at(x, SLAB + 0.1, z),
            Vec3::new(0.24, 0.2, 0.2),
            0.02,
            DARK,
            Shading::Flat,
        );
        for dx in [-0.07, 0.0, 0.07] {
            m.cylinder(at(x + dx, SLAB + 0.2, z), 6, 0.018, 0.1, HAZARD);
        }
    }
}

/// The factory: a tall hall under a saw-tooth roof in team colour with glazed north faces,
/// a big vehicle door to the south over a marked apron, and an annex with a chimney.
fn factory(base: &mut MeshBuilder, m: &mut MeshBuilder, w: f32, d: f32) {
    let annex_w = 0.55;
    let size = Vec2::new(w - 2.0 * INSET - annex_w, d - 2.0 * INSET - 0.35);
    let hall = Vec3::new(-annex_w / 2.0, 0.0, -0.35 / 2.0);
    let height = 0.72;
    m.bevel_box(
        at(hall.x, SLAB + height / 2.0, hall.z),
        Vec3::new(size.x, height, size.y),
        0.03,
        WALL,
        Shading::Flat,
    );
    m.cuboid(
        at(hall.x, SLAB + height - 0.06, hall.z),
        Vec3::new(size.x + 0.02, 0.05, size.y + 0.02),
        DARK,
    );
    // Saw teeth across the roof, each rising toward the south, glazed on its steep side
    // (facing the default camera, so the roof reads as stripes, not a flat slab).
    let teeth = (d.round() as i32).max(1);
    #[expect(clippy::cast_precision_loss, reason = "a few teeth")]
    let tooth = size.y / teeth as f32;
    let tooth_h = 0.28;
    for i in 0..teeth {
        #[expect(clippy::cast_precision_loss, reason = "a few teeth")]
        let z = hall.z - size.y / 2.0 + (i as f32 + 0.5) * tooth;
        m.wedge(
            Transform::from_xyz(hall.x, SLAB + height + tooth_h / 2.0, z)
                .with_rotation(Quat::from_rotation_y(std::f32::consts::PI)),
            Vec3::new(size.x + 0.04, tooth_h, tooth),
            0.0,
            Paint::TEAM,
            Shading::Flat,
        );
        m.cuboid(
            at(
                hall.x,
                SLAB + height + tooth_h / 2.0,
                z + tooth / 2.0 + 0.006,
            ),
            Vec3::new(size.x - 0.06, tooth_h * 0.7, 0.012),
            GLASS,
        );
    }
    // Vehicle door and the apron it opens onto.
    let front = hall.z + size.y / 2.0;
    south_door(m, hall.x, front, size.x * 0.55, 0.48);
    for (i, z) in [front + 0.12, d / 2.0 - 0.1].into_iter().enumerate() {
        let length = if i == 0 { size.x * 0.6 } else { size.x * 0.8 };
        slab_line(base, hall.x, z, length);
    }
    base.cuboid(
        at(hall.x, SLAB + 0.002, (front + d / 2.0) / 2.0),
        Vec3::new(size.x * 0.55, 0.004, d / 2.0 - front - 0.18),
        CONCRETE_DARK,
    );
    // Annex on the east side with a chimney.
    let annex = Vec3::new(
        w / 2.0 - INSET - annex_w / 2.0 + 0.04,
        0.0,
        hall.z - size.y * 0.15,
    );
    let annex_top = block(m, annex, Vec2::new(annex_w, size.y * 0.6), 0.42);
    m.cylinder(
        at(annex.x, annex_top, annex.z - 0.1),
        10,
        0.08,
        0.55,
        WALL_DARK,
    );
    m.cylinder(
        at(annex.x, annex_top + 0.42, annex.z - 0.1),
        10,
        0.085,
        0.06,
        Paint::TEAM,
    );
    m.cylinder(
        at(annex.x, annex_top + 0.55, annex.z - 0.1),
        10,
        0.06,
        0.005,
        DARK,
    );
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
        #[expect(clippy::cast_precision_loss, reason = "a few poles")]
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

    #[test]
    fn a_wall_post_fits_its_tile_and_its_join_reaches_the_next_post() {
        let bp = blueprint(Design::Wall, 1, 1);
        let (lo, hi) = part(&bp, PartName::Body).bounds().unwrap();
        assert!(lo.x > -0.5 && hi.x < 0.5 && lo.z > -0.5 && hi.z < 0.5);
        assert!(!part(&bp, PartName::Body).team.is_empty());
        let join = wall_join();
        let (jlo, jhi) = join.bounds().unwrap();
        assert!(
            jlo.x.abs() < 1e-3 && (jhi.x - 1.0).abs() < 1e-3,
            "{jlo} {jhi}"
        );
        assert!(jhi.z - jlo.z < POST, "thinner than the posts");
        assert!(jhi.y < hi.y, "lower than the posts");
        assert!(!join.team.is_empty());
    }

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
            #[expect(clippy::cast_precision_loss, reason = "small")]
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
