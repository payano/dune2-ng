//! The power plant.

use bevy::prelude::*;

use super::{DARK, HAZARD, SLAB, WALL, WALL_DARK, block, south_door};
use crate::models::kit::{MeshBuilder, Paint, Shading, at};

/// The power plant: a big cooling tower and a generator hall with transformers.
pub(super) fn power_plant(m: &mut MeshBuilder, w: f32, d: f32) {
    cooling_tower(m, w, d);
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
    transformers(m, w, d);
}

/// The cooling tower: narrows to a waist, flares a little at the rim, open at the top.
fn cooling_tower(m: &mut MeshBuilder, w: f32, d: f32) {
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
}

/// Transformers: dark boxes with insulators, in the north-east corner.
fn transformers(m: &mut MeshBuilder, w: f32, d: f32) {
    for k in 0..2 {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cooling_tower_rises_over_the_north_west_and_is_the_tallest_part() {
        let mut tower = MeshBuilder::new();
        cooling_tower(&mut tower, 2.0, 2.0);
        let (lo, hi) = tower.build().bounds().expect("not empty");
        let centre = (lo + hi) / 2.0;
        assert!(centre.x < 0.0 && centre.z < 0.0, "{centre}");
        let mut plant = MeshBuilder::new();
        power_plant(&mut plant, 2.0, 2.0);
        let (_, plant_hi) = plant.build().bounds().expect("not empty");
        assert!((plant_hi.y - hi.y).abs() < 1e-4, "{plant_hi} {hi}");
    }

    #[test]
    fn the_tower_is_as_wide_as_the_narrow_side_allows() {
        let width = |w: f32, d: f32| {
            let mut m = MeshBuilder::new();
            cooling_tower(&mut m, w, d);
            let (lo, hi) = m.build().bounds().expect("not empty");
            hi.x - lo.x
        };
        assert!((width(2.0, 3.0) - width(3.0, 2.0)).abs() < 1e-4);
        assert!(width(3.0, 3.0) > width(2.0, 3.0));
    }
}
