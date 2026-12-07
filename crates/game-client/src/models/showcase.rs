//! A temporary showcase of the models, until units are drawn from the simulation: a few tanks
//! and harvesters in every team colour on flat ground near the map centre, turrets turned
//! every which way. Remove it by setting [`SHOW_SHOWCASE`] to `false` (or deleting this file
//! and its two lines in `models/mod.rs`).

use bevy::math::IVec2;
use bevy::prelude::*;
use game_core::Map;

use super::{ModelKind, ModelLibrary, TeamColor, TurretYaw, spawn_model};
use crate::sim::{Sim, ground_steps};
use crate::terrain::STEP_HEIGHT;

/// Whether the showcase is spawned at startup.
pub const SHOW_SHOWCASE: bool = true;

/// Size in tiles of the flat area the showcase needs.
const AREA: IVec2 = IVec2::new(10, 5);

/// Turret headings of the tanks, in turn.
const TURRET_YAWS: [f32; 8] = [0.0, 1.1, -0.7, 2.6, -1.9, 0.5, 3.1, -2.8];

pub fn spawn_showcase(mut commands: Commands, sim: Res<Sim>, library: Res<ModelLibrary>) {
    let world = sim.world();
    let Some(corner) = find_flat_area(world.map(), AREA) else {
        warn!("model showcase: no flat area of {AREA} tiles on the map");
        return;
    };
    info!(
        "model showcase: tiles {corner} to {}, centre {}",
        corner + AREA - IVec2::ONE,
        corner + AREA / 2
    );
    let origin = corner.as_vec2();
    let place = |x: f32, y: f32, yaw: f32| {
        let (x, y) = (origin.x + x, origin.y + y);
        let ground = ground_steps(world, x, y) * STEP_HEIGHT;
        Transform::from_xyz(x, ground, y).with_rotation(Quat::from_rotation_y(yaw))
    };
    let mut yaws = TURRET_YAWS.iter().cycle();
    for (i, team) in TeamColor::ALL.into_iter().enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "four teams")]
        let x = 1.4 + i as f32 * 2.4;
        // Harvester at the back, two tanks in front, turned partly towards the camera (south).
        spawn_model(
            &mut commands,
            &library,
            ModelKind::Harvester,
            team,
            place(x, 1.4, 2.7),
        );
        for (dx, yaw) in [(-0.6, 2.7), (0.6, 3.5)] {
            let tank = spawn_model(
                &mut commands,
                &library,
                ModelKind::Tank,
                team,
                place(x + dx, 3.4, yaw),
            );
            commands
                .entity(tank)
                .insert(TurretYaw(*yaws.next().expect("cycle")));
        }
    }
}

/// The north-west tile of a `size` area of flat, passable tiles at one height, as close to
/// the map centre as possible; `None` if the map has none.
fn find_flat_area(map: &Map, size: IVec2) -> Option<IVec2> {
    let centre = IVec2::new(map.width(), map.height()) / 2 - size / 2;
    let mut best: Option<(i32, IVec2)> = None;
    for y in 0..=map.height() - size.y {
        for x in 0..=map.width() - size.x {
            let at = IVec2::new(x, y);
            let distance = (at - centre).length_squared();
            if best.is_some_and(|(d, _)| d <= distance) {
                continue;
            }
            if is_flat(map, at, size) {
                best = Some((distance, at));
            }
        }
    }
    best.map(|(_, at)| at)
}

fn is_flat(map: &Map, corner: IVec2, size: IVec2) -> bool {
    let Some(height) = map.corner_height(corner.x, corner.y) else {
        return false;
    };
    (0..size.y).all(|dy| {
        (0..size.x).all(|dx| {
            let (x, y) = (corner.x + dx, corner.y + dy);
            map.is_passable(x, y) && map.tile_corners(x, y) == Some([height; 4])
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_flat_area_nearest_the_centre() {
        let mut map = Map::new(20, 20);
        // A flat open map: the area sits right in the middle.
        assert_eq!(
            find_flat_area(&map, IVec2::new(4, 2)),
            Some(IVec2::new(8, 9))
        );
        // A bump in the middle pushes it aside.
        map.set_corner_height(10, 10, 1);
        let found = find_flat_area(&map, IVec2::new(4, 2)).unwrap();
        assert!(is_flat(&map, found, IVec2::new(4, 2)));
        assert!(!(found.x <= 10 && 10 <= found.x + 4 && found.y <= 10 && 10 <= found.y + 2));
        assert!((found - IVec2::new(8, 9)).length_squared() <= 4);
    }

    #[test]
    fn a_raised_plateau_counts_as_flat() {
        let mut map = Map::new(6, 6);
        for cy in 0..=6 {
            for cx in 0..=6 {
                map.set_corner_height(cx, cy, 4);
            }
        }
        assert!(is_flat(&map, IVec2::ZERO, IVec2::new(6, 6)));
        assert_eq!(find_flat_area(&map, IVec2::new(7, 1)), None);
    }
}
