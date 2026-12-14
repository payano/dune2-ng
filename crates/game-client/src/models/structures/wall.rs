//! Walls: a post per segment and the stretches joining neighbours.

use bevy::prelude::*;

use super::{CONCRETE, CONCRETE_DARK, DARK, SLAB, WALL, WALL_DARK};
use crate::models::kit::{MeshBuilder, Paint, PartMeshes, Shading, at};

/// Side of a wall's post.
pub(super) const POST: f32 = 0.44;
/// Height of a wall's post above the slab; the joins between posts are a little lower.
const POST_HEIGHT: f32 = 0.5;
/// Height and thickness of the stretch of wall between two posts.
const JOIN_HEIGHT: f32 = 0.4;
const JOIN_THICKNESS: f32 = 0.3;

/// A wall segment on its own: a square concrete post with a team-coloured cap. Neighbouring
/// segments are joined by [`wall_join`]s.
pub(super) fn post(m: &mut MeshBuilder) {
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
pub fn wall_join() -> PartMeshes {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::PartName;
    use crate::models::structures::{Design, blueprint};

    #[test]
    fn a_wall_post_fits_its_tile_and_its_join_reaches_the_next_post() {
        let bp = blueprint(Design::Wall, 1, 1);
        let body = &bp
            .parts
            .iter()
            .find(|p| p.name == PartName::Body)
            .unwrap()
            .meshes;
        let (lo, hi) = body.bounds().unwrap();
        assert!(lo.x > -0.5 && hi.x < 0.5 && lo.z > -0.5 && hi.z < 0.5);
        assert!(!body.team.is_empty());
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
}
