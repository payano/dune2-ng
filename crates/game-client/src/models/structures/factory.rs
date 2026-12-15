//! The factory.

use bevy::prelude::*;

use super::{
    CONCRETE_DARK, DARK, GLASS, INSET, SLAB, WALL, WALL_DARK, block, slab_line, south_door,
};
use crate::models::kit::{MeshBuilder, Paint, Shading, at};

/// The factory: a tall hall under a saw-tooth roof in team colour with glazed north faces,
/// a big vehicle door to the south over a marked apron, and an annex with a chimney.
pub(super) fn factory(base: &mut MeshBuilder, m: &mut MeshBuilder, w: f32, d: f32) {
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
    let teeth = (d.round() as i32).max(1);
    saw_teeth(m, hall, size, SLAB + height, teeth);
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
    let at_annex = Vec3::new(
        w / 2.0 - INSET - annex_w / 2.0 + 0.04,
        0.0,
        hall.z - size.y * 0.15,
    );
    annex(m, at_annex, Vec2::new(annex_w, size.y * 0.6));
}

/// `teeth` saw teeth across the hall's roof at height `roof`, each rising toward the south, glazed on
/// its steep side (facing the default camera, so the roof reads as stripes, not a flat slab).
fn saw_teeth(m: &mut MeshBuilder, hall: Vec3, size: Vec2, roof: f32, teeth: i32) {
    let tooth = size.y / teeth as f32;
    let tooth_h = 0.28;
    for i in 0..teeth {
        let z = hall.z - size.y / 2.0 + (i as f32 + 0.5) * tooth;
        m.wedge(
            Transform::from_xyz(hall.x, roof + tooth_h / 2.0, z)
                .with_rotation(Quat::from_rotation_y(std::f32::consts::PI)),
            Vec3::new(size.x + 0.04, tooth_h, tooth),
            0.0,
            Paint::TEAM,
            Shading::Flat,
        );
        m.cuboid(
            at(hall.x, roof + tooth_h / 2.0, z + tooth / 2.0 + 0.006),
            Vec3::new(size.x - 0.06, tooth_h * 0.7, 0.012),
            GLASS,
        );
    }
}

/// The annex on the east side, `size` (x, z) large, with a chimney.
fn annex(m: &mut MeshBuilder, centre: Vec3, size: Vec2) {
    let top = block(m, centre, size, 0.42);
    m.cylinder(at(centre.x, top, centre.z - 0.1), 10, 0.08, 0.55, WALL_DARK);
    m.cylinder(
        at(centre.x, top + 0.42, centre.z - 0.1),
        10,
        0.085,
        0.06,
        Paint::TEAM,
    );
    m.cylinder(
        at(centre.x, top + 0.55, centre.z - 0.1),
        10,
        0.06,
        0.005,
        DARK,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Team-coloured triangles of `teeth` saw teeth over a 2 × 2 hall.
    fn team_triangles(teeth: i32) -> usize {
        let mut m = MeshBuilder::new();
        saw_teeth(&mut m, Vec3::ZERO, Vec2::splat(2.0), 0.8, teeth);
        m.build().team.triangles()
    }

    #[test]
    fn the_roof_has_a_tooth_per_tile_of_depth() {
        let per_tooth = team_triangles(1);
        assert!(per_tooth > 0);
        assert_eq!(team_triangles(3), 3 * per_tooth);
        let mut factory_3x3 = MeshBuilder::new();
        factory(&mut MeshBuilder::new(), &mut factory_3x3, 3.0, 3.0);
        let mut annex_only = MeshBuilder::new();
        annex(&mut annex_only, Vec3::ZERO, Vec2::splat(0.5));
        assert_eq!(
            factory_3x3.build().team.triangles(),
            3 * per_tooth + annex_only.build().team.triangles()
        );
    }

    #[test]
    fn the_teeth_sit_on_the_roof_within_the_hall() {
        let mut m = MeshBuilder::new();
        saw_teeth(&mut m, Vec3::ZERO, Vec2::splat(2.0), 0.8, 3);
        let (lo, hi) = m.build().bounds().expect("not empty");
        assert!(lo.y >= 0.8 - 1e-4, "{lo}");
        assert!(lo.z >= -1.0 - 1e-3 && hi.z <= 1.0 + 0.02, "{lo} {hi}");
    }
}
