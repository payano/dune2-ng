use super::*;
use crate::rules::tests::rules;
use crate::world::World;
use crate::world::tests::{
    TILE, centre, map_with_mountains, move_to, raw_vec, run_until_idle, unit,
};
use alloc::vec;

/// Spawns a unit at `from` on `map`, gives it the single waypoint `to` (no pathfinding)
/// and steps until it has arrived or been blocked, which drops its waypoints. Tests the
/// rule every leg of a path obeys.
pub(super) fn travel(map: Map, from: FxVec, to: FxVec, speed: Fx) -> Unit {
    let mut world = World::new(rules(), map, 0);
    let id = world.spawn_with_speed(from, speed);
    let u = world.unit_mut(id).expect("spawned");
    u.target = Some(to);
    u.path = vec![to];
    for _ in 0..1000 {
        world.step(&[]);
        if unit(&world, id).path.is_empty() {
            return unit(&world, id).clone();
        }
    }
    panic!("still travelling");
}

#[test]
fn units_move_at_most_speed_per_tick_and_land_exactly() {
    let mut world = World::new(rules(), Map::new(8, 3), 1);
    let speed = Fx::from_ratio(3, 10);
    let start = centre(0, 1);
    let target = centre(5, 1);
    let id = world.spawn_with_speed(start, speed);

    // 5 tiles at 0.3 tiles per tick: 16 full steps, then the 17th lands on the target.
    world.step(&[move_to(&[id], target)]);
    for k in 1..17 {
        let u = unit(&world, id);
        assert_eq!(u.pos, FxVec::new(start.x + speed * k, start.y), "tick {k}");
        assert_eq!(u.target, Some(target), "tick {k}");
        world.step(&[]);
    }
    assert_eq!(unit(&world, id).pos, target);
    assert_eq!(unit(&world, id).target, None);

    world.step(&[]);
    assert_eq!(unit(&world, id).pos, target);
}

#[test]
fn diagonal_journeys_stay_within_speed_and_land_exactly() {
    let mut world = World::new(rules(), Map::new(8, 8), 1);
    let speed = Fx::from_ratio(1, 20);
    let target = centre(4, 3);
    let id = world.spawn_with_speed(centre(1, 1), speed);

    world.step(&[move_to(&[id], target)]);
    let mut steps = 1;
    loop {
        let u = unit(&world, id);
        assert!((u.pos - u.prev_pos).length() <= speed, "step {steps}");
        if u.target.is_none() {
            break;
        }
        world.step(&[]);
        steps += 1;
    }
    assert_eq!(unit(&world, id).pos, target);
    // |d| = √13 tiles = 236 293 raw units, and every step is within 4 raw units of the
    // speed of 3276 raw units, so the walk takes exactly 73 steps.
    assert_eq!(steps, 73);
}

#[test]
fn a_target_at_the_current_position_is_reached_at_once() {
    for speed in [Fx::ZERO, Fx::from_ratio(1, 4)] {
        let mut world = World::new(rules(), Map::new(4, 4), 1);
        let pos = raw_vec(TILE + 12_345, 2 * TILE + 1);
        let id = world.spawn_with_speed(pos, speed);
        world.step(&[move_to(&[id], pos)]);
        assert_eq!(unit(&world, id).pos, pos, "speed {speed}");
        assert_eq!(unit(&world, id).target, None, "speed {speed}");
    }
}

#[test]
fn zero_speed_units_keep_their_target_without_moving() {
    let mut world = World::new(rules(), Map::new(4, 4), 1);
    let id = world.spawn_with_speed(centre(0, 0), Fx::ZERO);
    world.step(&[move_to(&[id], centre(3, 3))]);
    for _ in 0..10 {
        world.step(&[]);
    }
    assert_eq!(unit(&world, id).pos, centre(0, 0));
    assert_eq!(unit(&world, id).target, Some(centre(3, 3)));
}

#[test]
fn idle_units_are_unaffected() {
    let mut world = World::new(rules(), Map::new(6, 6), 1);
    let mover = world.spawn_with_speed(centre(0, 0), Fx::ONE);
    let idle = world.spawn_with_speed(centre(2, 3), Fx::ONE);
    let before = unit(&world, idle).clone();
    world.step(&[move_to(&[mover], centre(5, 5))]);
    for _ in 0..10 {
        assert_eq!(unit(&world, idle), &before);
        world.step(&[]);
    }
    assert_eq!(unit(&world, mover).pos, centre(5, 5));
}

// ---------------------------------------------------------------------------------------
// prev_pos
// ---------------------------------------------------------------------------------------

#[test]
fn prev_pos_is_the_position_at_the_start_of_the_step() {
    let mut world = World::new(rules(), Map::new(8, 3), 1);
    let id = world.spawn_with_speed(centre(0, 1), Fx::from_ratio(1, 4));
    assert_eq!(unit(&world, id).prev_pos, centre(0, 1));

    // The order arrives in the same step that first moves the unit.
    world.step(&[move_to(&[id], centre(5, 1))]);
    assert_eq!(unit(&world, id).prev_pos, centre(0, 1));
    for _ in 0..5 {
        let before = unit(&world, id).pos;
        world.step(&[]);
        assert_eq!(unit(&world, id).prev_pos, before);
        assert_ne!(unit(&world, id).pos, before);
    }
}

/// Regression test for interpolation jitter: a unit that stopped used to keep the
/// `prev_pos` of its last move, so the client replayed that move every frame.
#[test]
fn prev_pos_catches_up_with_units_that_stopped() {
    let mut world = World::new(rules(), map_with_mountains(6, 6, &[(3, 4)]), 1);
    let arriving = world.spawn_with_speed(centre(0, 0), Fx::ONE);
    let detour = world.spawn_with_speed(centre(1, 4), Fx::ONE);
    let idle = world.spawn_with_speed(centre(5, 0), Fx::ONE);
    world.step(&[
        move_to(&[arriving], centre(2, 0)),
        move_to(&[detour], centre(5, 4)),
    ]);
    world.step(&[]);

    // `arriving` has just stopped on its target.
    let u = unit(&world, arriving);
    assert_eq!(u.target, None);
    assert_ne!(u.prev_pos, u.pos);
    // `detour` goes around the mountain and stops on its last step.
    let steps = run_until_idle(&mut world, detour, 20);
    assert!(steps > 0);
    let u = unit(&world, detour);
    assert_eq!(u.pos, centre(5, 4));
    assert_ne!(u.prev_pos, u.pos);
    for _ in 0..3 {
        world.step(&[]);
        for id in [arriving, detour, idle] {
            let u = unit(&world, id);
            assert_eq!(u.prev_pos, u.pos, "{id:?}");
        }
    }
}

/// A 12×7 map with a plateau (level 1) east of a cliff in column 5, and a ramp three lanes
/// wide (rows 2..=4) climbing it eastward over columns 2..=5.
fn plateau_with_ramp() -> Map {
    let mut map = Map::new(12, 7);
    let top = Map::STEPS_PER_LEVEL;
    for cy in 0..=7 {
        for cx in 6..=12 {
            map.set_corner_height(cx, cy, top);
        }
    }
    for cy in 2..=5 {
        for (cx, height) in (2..=5).zip(0..) {
            map.set_corner_height(cx, cy, height);
        }
    }
    map
}

#[test]
fn units_climb_plateaus_by_their_ramps() {
    let map = plateau_with_ramp();
    assert!((0..7).all(|y| (y == 2 || y == 3 || y == 4) == map.is_passable(5, y)));
    let mut world = World::new(rules(), map, 0);
    let speed = Fx::from_ratio(1, 3);
    let at_cliff = world.spawn_with_speed(centre(1, 0), speed);
    let on_ramp = world.spawn_with_speed(centre(1, 3), speed);
    let down = world.spawn_with_speed(centre(9, 6), speed);
    let orders = [
        (at_cliff, centre(9, 0)),
        (on_ramp, centre(9, 3)),
        (down, centre(1, 6)),
    ];
    let commands: Vec<_> = orders.iter().map(|&(id, to)| move_to(&[id], to)).collect();
    world.step(&commands);
    for _ in 0..120 {
        world.step(&[]);
        for u in world.units() {
            // Column 5 is a cliff except where the ramp crosses it.
            let (tx, ty) = u.pos.tile();
            assert!(world.map().is_passable(tx, ty), "{u:?}");
            assert!(tx != 5 || (2..=4).contains(&ty), "{u:?}");
        }
    }
    // Everyone got there: the two from the lowland by the ramp, one down it. The one
    // from the north-west and the one from the south-east cross on the ramp.
    for (id, to) in orders {
        let u = unit(&world, id);
        assert_eq!((u.pos, u.target), (to, None), "{id:?}");
    }
    assert_eq!(world.map().height_at(centre(9, 0)), Fx::from_int(4));
    // Halfway up the ramp the ground is halfway up the cliff.
    assert_eq!(
        world
            .map()
            .height_at(FxVec::new(Fx::from_int(4), Fx::from_ratio(7, 2))),
        Fx::from_int(2)
    );
}

#[test]
fn orders_onto_a_cliff_are_ignored() {
    let mut world = World::new(rules(), plateau_with_ramp(), 0);
    let id = world.spawn_with_speed(centre(1, 1), Fx::ONE);
    world.step(&[move_to(&[id], centre(5, 0))]);
    assert_eq!(world.unit(id).expect("spawned").target, None);
    world.step(&[move_to(&[id], centre(5, 2))]);
    assert_eq!(world.unit(id).expect("spawned").target, Some(centre(5, 2)));
}
