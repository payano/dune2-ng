//! Helpers shared by the tests of the world and of the modules that run its phases, and the
//! tests of the step as a whole: ticks, lockstep and retuning.

use super::*;
use crate::map::Terrain;
use crate::rules::BuildingKind;
use crate::rules::tests::rules;
use alloc::boxed::Box;
use alloc::vec;

// ---------------------------------------------------------------------------------------
// Helpers, shared with the tests of the modules that run the step's phases
// ---------------------------------------------------------------------------------------

/// Raw units per tile, for building positions.
pub(crate) const TILE: i32 = 1 << Fx::FRAC_BITS;

pub(crate) fn raw_vec(x: i32, y: i32) -> FxVec {
    FxVec::new(Fx::from_raw(x), Fx::from_raw(y))
}

pub(crate) fn centre(tx: i32, ty: i32) -> FxVec {
    FxVec::tile_center(tx, ty)
}

/// A `width`×`height` sand map with mountains on the listed tiles.
pub(crate) fn map_with_mountains(width: i32, height: i32, mountains: &[(i32, i32)]) -> Map {
    let mut map = Map::new(width, height);
    for &(x, y) in mountains {
        map.set_terrain(x, y, Terrain::Mountain);
    }
    map
}

pub(crate) fn move_to(units: &[UnitId], target: FxVec) -> Command {
    Command::move_to(PlayerId(0), units.to_vec(), target)
}

pub(crate) fn unit(world: &World, id: UnitId) -> &Unit {
    world.unit(id).expect("unit exists")
}

/// Steps until `id` is idle and returns the number of steps taken; panics past `limit`.
pub(crate) fn run_until_idle(world: &mut World, id: UnitId, limit: u64) -> u64 {
    for steps in 0..=limit {
        if unit(world, id).target.is_none() {
            return steps;
        }
        world.step(&[]);
    }
    panic!("unit {id:?} still moving after {limit} steps");
}

#[test]
fn step_increments_the_tick() {
    let mut world = World::new(rules(), Map::new(2, 2), 1);
    assert_eq!(world.tick(), 0);
    for expected in 1..=3 {
        world.step(&[]);
        assert_eq!(world.tick(), expected);
    }
}

// ---------------------------------------------------------------------------------------
// Lockstep
// ---------------------------------------------------------------------------------------

/// A 10×10 map crossed by a broken mountain wall, with four units of different speeds.
fn lockstep_world(seed: u64) -> World {
    let wall: Vec<(i32, i32)> = (1..9).filter(|&y| y != 5).map(|y| (5, y)).collect();
    let mut world = World::new(rules(), map_with_mountains(10, 10, &wall), seed);
    for (i, speed) in [(1, 8), (1, 5), (1, 3), (2, 1)].into_iter().enumerate() {
        let i = i32::try_from(i).expect("four units");
        world.spawn_with_speed(centre(i, 2 * i), Fx::from_ratio(speed.0, speed.1));
    }
    world
}

/// The commands for `tick`: every 7 ticks, one unit (in turn) is sent to a tile chosen by
/// a fixed formula, often through the wall or onto it (an ignored order).
fn script(tick: u64) -> Vec<Command> {
    if !tick.is_multiple_of(7) {
        return Vec::new();
    }
    let n = u32::try_from(tick / 7).expect("short script");
    let tile = i32::try_from(n * 7 % 10).expect("below 10");
    vec![move_to(&[UnitId(n % 4)], centre(tile, 9 - tile))]
}

#[test]
fn clones_step_identically() {
    let mut original = lockstep_world(3);
    for tick in 0..50 {
        original.step(&script(tick));
    }
    let mut copy = original.clone();
    for tick in 50..250 {
        original.step(&script(tick));
        copy.step(&script(tick));
        assert_eq!(copy.units(), original.units(), "tick {tick}");
        assert_eq!(copy.checksum(), original.checksum(), "tick {tick}");
    }
}

#[test]
fn worlds_built_alike_run_in_lockstep() {
    let mut a = lockstep_world(3);
    let mut b = lockstep_world(3);
    let mut other_seed = lockstep_world(4);
    let mut moved = false;
    for tick in 0..250 {
        let commands = script(tick);
        a.step(&commands);
        b.step(&commands);
        other_seed.step(&commands);
        assert_eq!(a.checksum(), b.checksum(), "tick {tick}");
        assert_ne!(a.checksum(), other_seed.checksum(), "tick {tick}");
        moved |= a.units().iter().any(|u| u.pos != u.prev_pos);
    }
    assert!(moved);
}

#[test]
fn new_rules_retune_a_running_world() {
    let mut map = Map::new(16, 16);
    for (x, y) in (1..4).flat_map(|x| (1..4).map(move |y| (x, y))) {
        map.set_terrain(x, y, Terrain::Rock);
    }
    let mut world = World::new(rules(), map, 1);
    let tank = world.spawn_unit(
        PlayerId(0),
        UnitKind(0),
        FxVec::new(Fx::from_int(8), Fx::from_int(8)),
    );
    let harvester = world.spawn_unit(
        PlayerId(0),
        UnitKind(1),
        FxVec::new(Fx::from_int(9), Fx::from_int(9)),
    );
    let yard = world
        .spawn_building(PlayerId(0), BuildingKind(0), (1, 1))
        .expect("placed");
    world.step(&[]);
    world.unit_mut(tank).expect("tank").health = 31;
    world
        .unit_mut(harvester)
        .expect("harvester")
        .harvest
        .as_mut()
        .expect("hold")
        .cargo = 90;
    world.buildings[0].health = 250;
    let before = world.checksum();
    assert!(!world.sees_tile(PlayerId(0), 15, 8));

    let mut tuned = rules();
    tuned.units[0].speed = Fx::ONE;
    tuned.units[0].health = 200;
    tuned.units[1]
        .harvester
        .as_mut()
        .expect("harvester")
        .capacity = 60;
    tuned.buildings[0].health = 100;
    tuned.units[0].sight = 9;
    world.step(&[Command::SetRules(Box::new(tuned.clone()))]);

    assert_eq!(world.rules(), &tuned);
    let unit = world.unit(tank).expect("tank");
    assert_eq!(unit.speed, Fx::ONE);
    // 31 of 100 is 62 of 200; a share rounds up so none dies of it.
    assert_eq!(unit.health, 62);
    let hold = world
        .unit(harvester)
        .expect("harvester")
        .harvest
        .expect("hold");
    assert!(hold.cargo <= 60, "{}", hold.cargo);
    assert_eq!(world.building(yard).expect("yard").health, 50);
    assert_ne!(world.checksum(), before);
    // The new sight is in use: the tank sees 7 tiles away (its old sight was 5).
    assert!(world.sees_tile(PlayerId(0), 15, 8));

    // Rules a running game cannot take are ignored.
    let mut bad = tuned.clone();
    bad.buildings[0].width = 2;
    world.step(&[Command::SetRules(Box::new(bad))]);
    assert_eq!(world.rules(), &tuned);
}
