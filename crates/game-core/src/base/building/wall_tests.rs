//! Walls (M3-17): placing and paying, reach, paths, attacks and defeat.

use alloc::vec::Vec;

use super::*;
use crate::base::production::Item;
use crate::command::{Command, Order};
use crate::fx::FxVec;
use crate::map::{Map, Terrain};
use crate::outcome::Standing;
use crate::rules::UnitKind;
use crate::rules::tests::{WALL, with_wall};
use crate::world::{UnitId, World};

const P0: PlayerId = PlayerId(0);
const P1: PlayerId = PlayerId(1);
const YARD: BuildingKind = BuildingKind(0);
const PLANT: BuildingKind = BuildingKind(1);
const POST: BuildingKind = BuildingKind(2);
const GUN: UnitKind = UnitKind(0);
const HARVESTER: UnitKind = UnitKind(1);

/// A rock world with the wall rules.
fn world(width: i32, height: i32) -> World {
    let mut map = Map::new(width, height);
    for y in 0..height {
        for x in 0..width {
            map.set_terrain(x, y, Terrain::Rock);
        }
    }
    World::new(with_wall(), map, 1)
}

fn wall(owner: PlayerId, origin: (i32, i32)) -> Command {
    Command::PlaceBuilding {
        owner,
        kind: WALL,
        origin,
    }
}

fn walls_at(world: &World) -> Vec<(i32, i32)> {
    (world.buildings().iter())
        .filter(|b| b.kind == WALL)
        .map(|b| b.origin)
        .collect()
}

#[test]
fn a_wall_is_placed_at_once_and_paid_when_placed() {
    let mut world = world(16, 10);
    world.spawn_building(P0, YARD, (2, 2)).expect("rock");
    world.set_credits(P0, 50);
    world.set_credits(P1, 500);
    // Walls are never queued.
    world.step(&[Command::Queue {
        player: P0,
        producer: BuildingId(0),
        item: Item::Building(WALL),
    }]);
    assert_eq!(world.buildings()[0].production.queue, []);
    // A refused site costs nothing.
    world.step(&[wall(P0, (3, 3)), wall(P0, (15, 9))]);
    assert_eq!(world.credits(P0), 50);
    // 20 credits each: the third has too little left, and without a yard nothing.
    world.step(&[wall(P0, (6, 3)), wall(P0, (6, 4)), wall(P0, (6, 5))]);
    assert_eq!(walls_at(&world), [(6, 3), (6, 4)]);
    assert_eq!(world.credits(P0), 10);
    world.step(&[wall(P1, (7, 3))]);
    assert_eq!(world.credits(P1), 500, "player 1 has no yard");
    assert_eq!(walls_at(&world), [(6, 3), (6, 4)]);
    // A wall blocks its tile.
    assert!(world.map().is_blocked(6, 3) && !world.map().is_passable(6, 4));
}

#[test]
fn a_checked_line_of_walls_is_what_the_step_builds() {
    let mut world = world(24, 10);
    world.spawn_building(P0, YARD, (2, 2)).expect("rock");
    world.set_credits(P0, 8 * 20 + 5);
    world.spawn_unit(P0, GUN, FxVec::tile_center(8, 3));
    assert!(world.has_to_place(P0, WALL) && !world.has_to_place(P1, WALL));
    assert!(!world.has_to_place(P0, PLANT), "none is ready");
    // A unit in the way, the base out of reach at the end, and credits for eight.
    let line: Vec<(i32, i32)> = (6..=16).map(|x| (x, 3)).collect();
    let verdicts = world.check_wall_line(P0, WALL, &line);
    assert_eq!(verdicts[2], Err(Refusal::Rule(PlaceError::Unit)));
    assert_eq!(verdicts[8], Ok(()), "carried by the segments before it");
    assert_eq!(verdicts[9], Err(Refusal::Credits));
    let expected: Vec<(i32, i32)> = (line.iter().zip(&verdicts))
        .filter(|(_, verdict)| verdict.is_ok())
        .map(|(&tile, _)| tile)
        .collect();
    let commands: Vec<Command> = line.iter().map(|&tile| wall(P0, tile)).collect();
    world.step(&commands);
    assert_eq!(walls_at(&world), expected);
}

#[test]
fn a_line_of_walls_runs_out_from_the_base_but_carries_no_base() {
    let mut world = world(24, 10);
    world.spawn_building(P0, YARD, (2, 2)).expect("rock");
    world.set_credits(P0, 1000);
    // The yard ends at x = 4: a line from x = 6 to 16, applied in order, each segment
    // within reach of the one before.
    let line: Vec<Command> = (6..=16).map(|x| wall(P0, (x, 3))).collect();
    assert_eq!(world.can_place(P0, WALL, (16, 3)), Err(PlaceError::TooFar));
    world.step(&line);
    assert_eq!(walls_at(&world).len(), 11);
    assert_eq!(world.credits(P0), 1000 - 11 * 20);
    assert_eq!(world.can_place(P0, WALL, (19, 3)), Ok(()));
    // Other buildings still need the base itself.
    assert_eq!(world.can_place(P0, POST, (18, 3)), Err(PlaceError::TooFar));
    assert_eq!(world.can_place(P0, PLANT, (12, 5)), Err(PlaceError::TooFar));
    assert_eq!(world.can_place(P0, POST, (7, 4)), Ok(()));
}

/// Walls of player 0 down column 10 from row 1 to the bottom edge: the only way past is
/// row 0. A post of player 0 east of them.
fn walled_world() -> World {
    let mut world = world(20, 12);
    for y in 1..12 {
        world.spawn_building(P0, WALL, (10, y)).expect("rock");
    }
    world.spawn_building(P0, POST, (15, 8)).expect("rock");
    world
}

fn attack(units: &[UnitId], target: Target) -> Command {
    Command::Order {
        player: P1,
        units: units.to_vec(),
        order: Order::Attack(target),
        queue: false,
    }
}

#[test]
fn units_go_around_walls_and_through_a_gap_shot_in_them() {
    let mut world = walled_world();
    let gun = world.spawn_unit(P1, GUN, FxVec::tile_center(8, 8));
    // A spotter: player 1 sees the post.
    world.spawn_unit(P1, HARVESTER, FxVec::tile_center(16, 5));
    let post = world.building_at(15, 8).expect("the post").id;
    assert!(world.sees(P1, Target::Building(post)));

    // The post is out of reach behind the walls: the gun drives round by row 0.
    world.step(&[attack(&[gun], Target::Building(post))]);
    let mut top = i32::MAX;
    for _ in 0..3000 {
        if world.building(post).is_none() {
            break;
        }
        top = top.min(world.unit(gun).expect("alive").pos.tile().1);
        world.step(&[]);
    }
    assert!(world.building(post).is_none(), "the post was destroyed");
    assert_eq!(top, 0, "the way round");
    // Walls alone keep no one in the game.
    assert!(!walls_at(&world).is_empty());
    assert!(matches!(world.standing(P0), Standing::Defeated { .. }));

    // Ordered to, the gun shoots a segment; its tile opens.
    let segment = world.building_at(10, 8).expect("a wall").id;
    world.step(&[attack(&[gun], Target::Building(segment))]);
    for _ in 0..3000 {
        if world.building(segment).is_none() {
            break;
        }
        world.step(&[]);
    }
    assert!(world.building(segment).is_none());
    assert!(world.map().is_passable(10, 8));

    // Back west through the gap, not round by row 0.
    let goal = FxVec::tile_center(4, 8);
    world.step(&[Command::move_to(P1, alloc::vec![gun], goal)]);
    for _ in 0..600 {
        let unit = world.unit(gun).expect("alive");
        assert!(unit.pos.tile().1 >= 4, "{:?}", unit.pos);
        if unit.pos == goal {
            break;
        }
        world.step(&[]);
    }
    assert_eq!(world.unit(gun).expect("alive").pos, goal);
}

#[test]
fn armed_units_take_on_walls_last() {
    let mut world = walled_world();
    // In range of the post, and nearer still to the walls.
    let gun = world.spawn_unit(P1, GUN, FxVec::tile_center(12, 7));
    world.step(&[]);
    let post = world.building_at(15, 8).expect("the post").id;
    assert_eq!(
        world.unit(gun).expect("alive").aim,
        Some(Target::Building(post))
    );
    // With the post gone, the nearest wall.
    while world.building(post).is_some() {
        world.step(&[]);
    }
    world.step(&[]);
    let aim = world.unit(gun).expect("alive").aim;
    let Some(Target::Building(id)) = aim else {
        panic!("{aim:?}");
    };
    assert_eq!(world.building(id).map(|b| b.kind), Some(WALL));
}
