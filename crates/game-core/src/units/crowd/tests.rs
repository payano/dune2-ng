//! Tests of the crowd rules, mostly through whole-world runs.

use super::*;
use crate::command::Command;
use crate::map::Terrain;
use crate::rules::PlayerId;
use crate::rules::tests::rules;
use crate::world::{UnitId, World};

fn centre(x: i32, y: i32) -> FxVec {
    FxVec::tile_center(x, y)
}

fn move_to(units: &[UnitId], target: FxVec) -> Command {
    Command::move_to(PlayerId(0), units.to_vec(), target)
}

/// Steps `ticks` times, checking after every step that no unit stands on an impassable
/// tile. Returns the first tick after which every unit was idle, if any.
fn run(world: &mut World, ticks: u32) -> Option<u32> {
    let mut settled = None;
    for tick in 1..=ticks {
        world.step(&[]);
        for unit in world.units() {
            let (x, y) = unit.pos.tile();
            assert!(world.map().is_passable(x, y), "tick {tick}: {unit:?}");
        }
        if settled.is_none() && world.units().iter().all(|u| u.target.is_none()) {
            settled = Some(tick);
        }
    }
    settled
}

/// The smallest distance between two units.
fn min_gap(world: &World) -> Fx {
    let units = world.units();
    let mut gap = Fx::MAX;
    for (i, a) in units.iter().enumerate() {
        for b in &units[i + 1..] {
            gap = gap.min((a.pos - b.pos).length());
        }
    }
    gap
}

fn assert_at_rest(world: &mut World, ticks: u32) {
    for tick in 0..ticks {
        world.step(&[]);
        for unit in world.units() {
            assert_eq!(
                unit.pos, unit.prev_pos,
                "{tick} ticks after settling: {unit:?}"
            );
        }
    }
}

#[test]
fn arrival_radius_grows_with_the_group() {
    assert_eq!(arrival_radius(1), UNIT_SPACING);
    assert_eq!(arrival_radius(4), UNIT_SPACING * 2);
    assert_eq!(arrival_radius(5), UNIT_SPACING * 3);
    assert_eq!(arrival_radius(50), UNIT_SPACING * 8);
}

#[test]
fn stacked_units_spread_out_and_rest() {
    let mut world = World::new(rules(), Map::new(12, 12), 1);
    for _ in 0..10 {
        world.spawn_with_speed(centre(6, 6), Fx::from_ratio(1, 8));
    }
    run(&mut world, 200);
    let gap = min_gap(&world);
    assert!(gap >= UNIT_SPACING - SLOP * 2, "gap {gap}");
    assert_at_rest(&mut world, 40);
}

#[test]
fn a_group_sent_to_one_point_settles_around_it() {
    let mut world = World::new(rules(), Map::new(30, 30), 1);
    let mut ids = Vec::new();
    for y in 0..4 {
        for x in 0..5 {
            ids.push(world.spawn_with_speed(centre(2 + x, 2 + y), Fx::from_ratio(1, 5)));
        }
    }
    let target = centre(20, 20);
    world.step(&[move_to(&ids, target)]);
    let settled = run(&mut world, 400).expect("the group settles");
    assert!(settled < 200, "settled after {settled} ticks");
    let gap = min_gap(&world);
    assert!(gap >= UNIT_SPACING - SLOP * 2, "gap {gap}");
    // Packed around the target: within the arrival radius, plus a little for the push
    // from late arrivals.
    for unit in world.units() {
        let distance = (unit.pos - target).length();
        assert!(
            distance <= arrival_radius(20) + UNIT_SPACING,
            "{unit:?} at {distance}"
        );
    }
    assert_at_rest(&mut world, 60);
}

#[test]
fn groups_crossing_head_on_get_through() {
    let mut world = World::new(rules(), Map::new(32, 12), 1);
    let (mut west, mut east) = (Vec::new(), Vec::new());
    for y in 4..8 {
        west.push(world.spawn_with_speed(centre(3, y), Fx::from_ratio(1, 6)));
        west.push(world.spawn_with_speed(centre(4, y), Fx::from_ratio(1, 6)));
        east.push(world.spawn_with_speed(centre(27, y), Fx::from_ratio(1, 5)));
        east.push(world.spawn_with_speed(centre(28, y), Fx::from_ratio(1, 5)));
    }
    let (west_goal, east_goal) = (centre(28, 6), centre(3, 6));
    world.step(&[move_to(&west, west_goal), move_to(&east, east_goal)]);
    let settled = run(&mut world, 600).expect("both groups settle");
    assert!(settled < 300, "settled after {settled} ticks");
    for (ids, goal) in [(&west, west_goal), (&east, east_goal)] {
        for &id in ids {
            let unit = world.unit(id).expect("exists");
            let distance = (unit.pos - goal).length();
            assert!(
                distance <= arrival_radius(8) + UNIT_SPACING,
                "{unit:?} at {distance}"
            );
        }
    }
    assert_at_rest(&mut world, 40);
}

#[test]
fn two_units_head_on_pass_each_other_and_arrive_exactly() {
    let mut world = World::new(rules(), Map::new(20, 5), 1);
    let a = world.spawn_with_speed(centre(2, 2), Fx::from_ratio(1, 4));
    let b = world.spawn_with_speed(centre(17, 2), Fx::from_ratio(1, 4));
    world.step(&[move_to(&[a], centre(17, 2)), move_to(&[b], centre(2, 2))]);
    let mut closest = Fx::MAX;
    for _ in 0..100 {
        world.step(&[]);
        closest = closest.min(min_gap(&world));
    }
    assert_eq!(world.unit(a).expect("a").pos, centre(17, 2));
    assert_eq!(world.unit(b).expect("b").pos, centre(2, 2));
    // They stepped aside rather than pushing through each other.
    assert!(closest >= UNIT_SPACING / 2, "closest {closest}");
}

#[test]
fn a_moving_unit_shoves_through_a_parked_group() {
    let mut world = World::new(rules(), Map::new(20, 9), 1);
    for y in 2..7 {
        for x in 9..11 {
            world.spawn_with_speed(centre(x, y), Fx::from_ratio(1, 8));
        }
    }
    let mover = world.spawn_with_speed(centre(2, 4), Fx::from_ratio(1, 4));
    world.step(&[move_to(&[mover], centre(17, 4))]);
    run(&mut world, 200);
    assert_eq!(world.unit(mover).expect("mover").pos, centre(17, 4));
}

#[test]
fn crowds_against_walls_stay_on_passable_ground() {
    // A pocket walled by mountains on three sides; twelve units squeeze into it.
    let mut map = Map::new(16, 12);
    for y in 0..12 {
        for x in 0..16 {
            let wall = (x == 8 && y != 6) || (y == 3 && x >= 8) || (y == 9 && x >= 8);
            if wall {
                map.set_terrain(x, y, Terrain::Mountain);
            }
        }
    }
    let mut world = World::new(rules(), map, 1);
    let ids: Vec<_> = (0..12)
        .map(|i| world.spawn_with_speed(centre(1 + i % 4, 4 + i / 4), Fx::from_ratio(1, 3)))
        .collect();
    world.step(&[move_to(&ids, centre(10, 6))]);
    let settled = run(&mut world, 600);
    assert!(settled.is_some(), "{:?}", world.units());
}
