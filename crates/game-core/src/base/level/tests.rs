//! Base levels through the world: locks, upgrades, and the drop when the last yard is lost.

use alloc::vec::Vec;

use super::*;
use crate::base::building::BuildingId;
use crate::command::Command;
use crate::map::{Map, Terrain};
use crate::rules::tests::with_levels;
use crate::rules::{Rules, UnitKind};

const P0: PlayerId = PlayerId(0);
const P1: PlayerId = PlayerId(1);
const YARD_KIND: BuildingKind = BuildingKind(0);
const PLANT_KIND: BuildingKind = BuildingKind(1);
/// The yard spawned first, at (2, 2).
const YARD: BuildingId = BuildingId(0);
/// The plant [`world`] spawns second.
const PLANT: BuildingId = BuildingId(1);
/// Needs base level 2 in [`rules`].
const UNIT: Item = Item::Unit(UnitKind(0));
/// Needs no level.
const HARVESTER: Item = Item::Unit(UnitKind(1));
/// Needs base level 3 in [`rules`].
const POST: Item = Item::Building(BuildingKind(2));
const LEVEL_2: Item = Item::BaseLevel(BaseLevel(2));
const LEVEL_3: Item = Item::BaseLevel(BaseLevel(3));

/// [`with_levels`] (level 2 needs the plant; 10 and 20 ticks) where the unit needs level 2
/// and is made at the plant, and the post needs level 3.
fn rules() -> Rules {
    let mut rules = with_levels();
    if let Some(r) = rules.units[0].recipe.as_mut() {
        r.needs_base = BaseLevel(2);
        r.made_at = PLANT_KIND;
    }
    if let Some(r) = rules.buildings[2].recipe.as_mut() {
        r.needs_base = BaseLevel(3);
    }
    rules
}

/// A 20×12 rock world with player 0's yard at (2, 2) and plenty of credits; with the plant at
/// (6, 2) if `plant`.
fn world(plant: bool) -> World {
    let mut map = Map::new(20, 12);
    for y in 0..12 {
        for x in 0..20 {
            map.set_terrain(x, y, Terrain::Rock);
        }
    }
    let mut world = World::new(rules(), map, 5);
    world.spawn_building(P0, YARD_KIND, (2, 2)).expect("rock");
    if plant {
        world.spawn_building(P0, PLANT_KIND, (6, 2)).expect("rock");
    }
    world.set_credits(P0, 100_000);
    world
}

fn queue(item: Item) -> Command {
    queue_at(YARD, item)
}

fn queue_at(producer: BuildingId, item: Item) -> Command {
    Command::Queue {
        player: P0,
        producer,
        item,
    }
}

fn queued(world: &World) -> Vec<Item> {
    queued_at(world, YARD)
}

fn queued_at(world: &World, producer: BuildingId) -> Vec<Item> {
    let building = world.building(producer).expect("the producer");
    building.production.queue.clone()
}

/// Runs `ticks` steps without commands.
fn run(world: &mut World, ticks: u32) {
    for _ in 0..ticks {
        world.step(&[]);
    }
}

/// Destroys `player`'s buildings of `kind` in the next step.
fn destroy(world: &mut World, player: PlayerId, kind: BuildingKind) {
    for b in &mut world.buildings {
        if b.owner == player && b.kind == kind {
            b.health = 0;
        }
    }
    world.step(&[]);
}

#[test]
fn locked_items_cannot_be_queued() {
    let mut world = world(false);
    assert_eq!(world.base_level(P0), BaseLevel::FIRST);
    assert_eq!(world.lock(P0, UNIT), Some(Lock::NeedsBase(BaseLevel(2))));
    assert_eq!(world.lock(P0, POST), Some(Lock::NeedsBase(BaseLevel(3))));
    assert_eq!(world.lock(P0, HARVESTER), None);
    assert_eq!(
        world.lock(P0, LEVEL_2),
        Some(Lock::NeedsBuilding(PLANT_KIND))
    );
    assert_eq!(world.lock(P0, LEVEL_3), Some(Lock::NeedsBase(BaseLevel(2))));
    let all = [POST, LEVEL_2, LEVEL_3, HARVESTER].map(queue);
    world.step(&all);
    assert_eq!(queued(&world), [HARVESTER]);
}

#[test]
fn the_upgrade_unlocks_what_needs_its_level() {
    let mut world = world(true);
    assert_eq!(world.lock(P0, LEVEL_2), None);
    world.step(&[queue(LEVEL_2)]);
    assert_eq!(
        world.lock(P0, LEVEL_2),
        Some(Lock::Underway),
        "one at a time"
    );
    assert_eq!(queued(&world), [LEVEL_2]);
    let credits = world.credits(P0);
    run(&mut world, 9);
    assert_eq!(world.base_level(P0), BaseLevel(2));
    assert_eq!(
        credits - world.credits(P0),
        90,
        "paid tick by tick like anything else"
    );
    assert_eq!(queued(&world), [], "the upgrade leaves the queue");
    assert_eq!(world.lock(P0, LEVEL_2), Some(Lock::Reached));
    assert_eq!(world.lock(P0, UNIT), None);
    assert_eq!(world.lock(P0, POST), Some(Lock::NeedsBase(BaseLevel(3))));
    world.step(&[queue_at(PLANT, UNIT), queue(LEVEL_3)]);
    assert_eq!(queued_at(&world, PLANT), [UNIT]);
    assert_eq!(queued(&world), [LEVEL_3]);
    run(&mut world, 30);
    assert_eq!(world.base_level(P0), world.rules().top_base_level());
    assert_eq!(world.lock(P0, POST), None);
}

#[test]
fn losing_the_last_yard_locks_them_again_and_leaves_what_stands() {
    let mut world = world(true);
    world.reach_level(P0, BaseLevel(3));
    world.spawn_building(P0, YARD_KIND, (2, 7)).expect("rock");
    let unit = world.add_unit(P0, UnitKind(0), crate::fx::FxVec::tile_center(12, 8));
    world.step(&[queue_at(PLANT, UNIT), queue_at(PLANT, UNIT)]);
    let credits = world.credits(P0);
    let spent = world.building(PLANT).expect("plant").production.spent;
    assert!(spent > 0);

    destroy(&mut world, P0, YARD_KIND);
    assert_eq!(world.base_level(P0), BaseLevel::FIRST);
    assert_eq!(world.lock(P0, UNIT), Some(Lock::NeedsBase(BaseLevel(2))));
    assert_eq!(queued_at(&world, PLANT), [], "locked items leave");
    assert_eq!(world.credits(P0), credits + spent, "and are paid back");
    assert!(world.unit(unit).is_some(), "units stay");
    let kinds: Vec<_> = world.buildings().iter().map(|b| b.kind).collect();
    assert_eq!(kinds, [PLANT_KIND], "buildings stay");
}

#[test]
fn a_second_yard_keeps_the_level() {
    let mut world = world(true);
    world.reach_level(P0, BaseLevel(2));
    world.spawn_building(P0, YARD_KIND, (2, 7)).expect("rock");
    world.buildings[0].health = 0;
    world.step(&[]);
    assert_eq!(world.base_level(P0), BaseLevel(2));
}

#[test]
fn other_players_keep_their_levels() {
    let mut world = world(true);
    world.spawn_building(P1, YARD_KIND, (14, 2)).expect("rock");
    world.reach_level(P0, BaseLevel(2));
    world.reach_level(P1, BaseLevel(3));
    destroy(&mut world, P0, YARD_KIND);
    assert_eq!(world.base_level(P0), BaseLevel::FIRST);
    assert_eq!(world.base_level(P1), BaseLevel(3));
}

#[test]
fn a_queued_item_waits_while_its_level_is_missing() {
    let mut world = world(true);
    world.reach_level(P0, BaseLevel(2));
    world.step(&[queue_at(PLANT, UNIT)]);
    let progress = |w: &World| w.building(PLANT).expect("the plant").production.progress;
    assert_eq!(progress(&world), 1);
    // Not through losing the yard, which takes the unit out of the queue.
    world.base_levels[0] = BaseLevel::FIRST;
    run(&mut world, 3);
    assert_eq!(progress(&world), 1, "it waits for level 2");
    assert_eq!(queued_at(&world, PLANT), [UNIT], "and stays queued");
    world.reach_level(P0, BaseLevel(2));
    run(&mut world, 1);
    assert_eq!(progress(&world), 2);
}

#[test]
fn an_upgrade_waits_while_a_needed_building_is_missing() {
    let mut world = world(true);
    world.step(&[queue(LEVEL_2)]);
    let progress = |w: &World| w.building(YARD).expect("the yard").production.progress;
    destroy(&mut world, P0, PLANT_KIND);
    let stopped = progress(&world);
    run(&mut world, 20);
    assert_eq!(progress(&world), stopped, "it waits for a new plant");
    assert_eq!(world.base_level(P0), BaseLevel::FIRST);
    assert_eq!(queued(&world), [LEVEL_2]);
}
