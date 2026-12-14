//! Production through the world: commands, payment, roll-out, rally points, placement.

use alloc::vec::Vec;

use super::*;
use crate::base::building::BuildingId;
use crate::command::Command;
use crate::map::{Map, Terrain};
use crate::rules::BaseLevel;
use crate::rules::PlayerId;
use crate::rules::tests::rules;
use crate::world::World;

const P0: PlayerId = PlayerId(0);
const P1: PlayerId = PlayerId(1);
const YARD: BuildingId = BuildingId(0);
/// Test rules: the unit costs 100 over 4 ticks, the harvester 200 over 6, the 2×2
/// refinery 300 over 5, the 1×1 post 50 over 2; all made at the yard.
const UNIT: Item = Item::Unit(UnitKind(0));
const HARVESTER: Item = Item::Unit(UnitKind(1));
const PLANT: Item = Item::Building(BuildingKind(1));
const POST: Item = Item::Building(BuildingKind(2));

/// A 16×12 rock world with player 0's yard at (2, 2) (covering 2..5) and `credits`.
fn world(credits: u32) -> World {
    let mut world = World::new(rules(), rock_map(), 3);
    world
        .spawn_building(P0, BuildingKind(0), (2, 2))
        .expect("rock");
    world.set_credits(P0, credits);
    world
}

/// A 16×12 map of rock.
fn rock_map() -> Map {
    let mut map = Map::new(16, 12);
    for y in 0..12 {
        for x in 0..16 {
            map.set_terrain(x, y, Terrain::Rock);
        }
    }
    map
}

fn queue(item: Item) -> Command {
    Command::Queue {
        player: P0,
        producer: YARD,
        item,
    }
}

fn cancel(item: Item) -> Command {
    Command::Cancel {
        player: P0,
        producer: YARD,
        item,
    }
}

fn rally(at: Option<FxVec>) -> Command {
    Command::SetRally {
        player: P0,
        producer: YARD,
        rally: at,
    }
}

fn production(world: &World) -> &Production {
    &world.building(YARD).expect("the yard").production
}

fn run(world: &mut World, ticks: u32) {
    for _ in 0..ticks {
        world.step(&[]);
    }
}

#[test]
fn a_unit_is_paid_for_tick_by_tick_and_rolls_out_south() {
    let mut world = world(1000);
    world.step(&[queue(UNIT), queue(UNIT)]);
    // Production starts in the tick it is queued.
    assert_eq!(
        (production(&world).progress, production(&world).spent),
        (1, 25)
    );
    assert_eq!(world.credits(P0), 975);
    run(&mut world, 2);
    assert_eq!(world.credits(P0), 925);
    assert_eq!(world.units(), []);
    world.step(&[]);
    // Finished on the fourth tick: out on the middle tile below the yard.
    assert_eq!(world.credits(P0), 900);
    let unit = &world.units()[0];
    assert_eq!((unit.owner, unit.kind), (P0, UnitKind(0)));
    assert_eq!(unit.pos, FxVec::tile_center(3, 5));
    assert_eq!(unit.target, None);
    assert_eq!(production(&world).queue, [UNIT]);
    assert_eq!(
        (production(&world).progress, production(&world).spent),
        (0, 0)
    );
    // The second one comes out beside the first, which still stands at the door.
    run(&mut world, 4);
    assert_eq!(world.units().len(), 2);
    assert_ne!(world.units()[1].pos.tile(), (3, 5));
    assert_eq!(production(&world).queue, []);
    assert_eq!(world.credits(P0), 800);
}

#[test]
fn production_waits_for_money_and_a_cancel_refunds_it() {
    let mut world = world(60);
    world.step(&[queue(UNIT)]);
    run(&mut world, 5);
    // 25 a tick: two ticks paid, the third waits.
    assert_eq!(
        (production(&world).progress, production(&world).spent),
        (2, 50)
    );
    assert_eq!(world.credits(P0), 10);
    world.step(&[cancel(UNIT)]);
    assert_eq!(production(&world).queue, []);
    assert_eq!(world.credits(P0), 60);
    assert_eq!(world.units(), []);
}

#[test]
fn the_lower_producer_id_is_paid_first() {
    let mut world = world(30);
    let second = world
        .spawn_building(P0, BuildingKind(0), (8, 2))
        .expect("rock");
    let queue_at = |producer| Command::Queue {
        player: P0,
        producer,
        item: UNIT,
    };
    world.step(&[queue_at(second), queue_at(YARD)]);
    assert_eq!(production(&world).spent, 25);
    assert_eq!(world.building(second).unwrap().production.spent, 0);
}

#[test]
fn only_the_owner_queues_what_the_producer_makes_up_to_the_limit() {
    let mut world = world(0);
    let plant = world
        .spawn_building(P0, BuildingKind(1), (8, 2))
        .expect("rock");
    let before = world.clone();
    world.step(&[
        Command::Queue {
            player: P1,
            producer: YARD,
            item: UNIT,
        },
        Command::Queue {
            player: P0,
            producer: plant,
            item: UNIT,
        },
        Command::Queue {
            player: P0,
            producer: BuildingId(9),
            item: UNIT,
        },
        queue(Item::Unit(UnitKind(5))),
        queue(Item::Building(BuildingKind(0))),
        cancel(UNIT),
        Command::Cancel {
            player: P1,
            producer: YARD,
            item: UNIT,
        },
    ]);
    let mut idle = before;
    idle.step(&[]);
    assert_eq!(world.checksum(), idle.checksum(), "all ignored");

    let six: Vec<_> = [UNIT, POST, UNIT, HARVESTER, PLANT, UNIT]
        .into_iter()
        .map(queue)
        .collect();
    world.step(&six);
    assert_eq!(
        production(&world).queue,
        [UNIT, POST, UNIT, HARVESTER, PLANT]
    );
    // Cancel takes the last copy; a P1 cancel of P0's queue does nothing.
    world.step(&[
        cancel(UNIT),
        Command::Cancel {
            player: P1,
            producer: YARD,
            item: POST,
        },
    ]);
    assert_eq!(production(&world).queue, [UNIT, POST, HARVESTER, PLANT]);
}

#[test]
fn a_ready_building_waits_for_placement_and_holds_up_the_queue() {
    let mut world = world(1000);
    world.step(&[queue(POST), queue(UNIT)]);
    run(&mut world, 10);
    let rules = world.rules().clone();
    assert_eq!(
        production(&world).ready_building(&rules),
        Some(BuildingKind(2))
    );
    assert_eq!(world.credits(P0), 950, "the unit behind it has not started");
    assert_eq!(world.units(), []);
    // A bad site is refused and the post stays ready; a good one takes it.
    let place = |origin| Command::PlaceBuilding {
        owner: P0,
        kind: BuildingKind(2),
        origin,
    };
    world.step(&[place((14, 10))]);
    assert_eq!(world.buildings().len(), 1);
    assert!(production(&world).ready_building(&rules).is_some());
    world.step(&[place((6, 2))]);
    assert_eq!(world.buildings().len(), 2);
    assert_eq!(production(&world).queue, [UNIT]);
    // Placing comes before production in a step: the unit starts in the same tick.
    assert_eq!(production(&world).progress, 1);
    // Cancelling a ready building gives back all it cost.
    world.step(&[cancel(UNIT), queue(POST)]);
    run(&mut world, 3);
    assert!(production(&world).ready_building(&rules).is_some());
    let credits = world.credits(P0);
    world.step(&[cancel(POST)]);
    assert_eq!(world.credits(P0), credits + 50);
}

#[test]
fn units_drive_to_the_rally_point_but_harvesters_go_harvesting() {
    let mut world = world(1000);
    let point = FxVec::tile_center(12, 9);
    world.step(&[rally(Some(point)), queue(UNIT), queue(HARVESTER)]);
    assert_eq!(production(&world).rally, Some(point));
    run(&mut world, 3);
    // Out on the side toward the rally point, and on its way there.
    let unit = world.units()[0].clone();
    assert_eq!(unit.pos.tile(), (5, 5));
    assert_eq!(unit.target, Some(point));
    run(&mut world, 6);
    let harvester = &world.units()[1];
    assert!(harvester.harvest.is_some());
    assert_eq!(harvester.target, None, "no ore on this map: it rests");
    run(&mut world, 200);
    assert_eq!(world.units()[0].pos, point);

    // A rally point on a blocked tile, or for another player's producer, is refused.
    world.step(&[rally(Some(FxVec::tile_center(3, 3)))]);
    assert_eq!(production(&world).rally, Some(point));
    world.step(&[Command::SetRally {
        player: P1,
        producer: YARD,
        rally: None,
    }]);
    assert_eq!(production(&world).rally, Some(point));
    world.step(&[rally(None)]);
    assert_eq!(production(&world).rally, None);
}

/// Ticks from queuing a unit until it rolls out.
fn ticks_to_make_a_unit(world: &mut World) -> u32 {
    let units = world.units().len();
    world.step(&[queue(UNIT)]);
    let mut ticks = 1;
    while world.units().len() == units {
        world.step(&[]);
        ticks += 1;
        assert!(ticks < 100, "never finished");
    }
    ticks
}

/// [`world`] with 10 000 credits and a 2×2 building (using 10 power each) at `sites`.
fn world_using_power(sites: &[(i32, i32)]) -> World {
    let mut world = world(10_000);
    for &site in sites {
        world
            .spawn_building(P0, BuildingKind(1), site)
            .expect("rock");
    }
    world
}

const THREE: [(i32, i32); 3] = [(6, 2), (9, 2), (12, 2)];

#[test]
fn short_power_slows_production_but_not_its_cost() {
    assert_eq!(ticks_to_make_a_unit(&mut world_using_power(&[])), 4);
    // Three use 30; the yard supplies 20: two thirds speed.
    let mut world = world_using_power(&THREE);
    let power = world.power(P0);
    assert_eq!((power.supplied, power.used), (20, 30));
    assert!(power.is_short());
    assert_eq!(ticks_to_make_a_unit(&mut world), 6);
    assert_eq!(world.credits(P0), 10_000 - 100, "the same price");
    // Ten use 100: 20% supplied, but the floor keeps it at 25%.
    let ten = [
        (6, 2),
        (9, 2),
        (12, 2),
        (6, 5),
        (9, 5),
        (12, 5),
        (6, 8),
        (9, 8),
        (12, 8),
        (2, 8),
    ];
    let mut world = world_using_power(&ten);
    assert_eq!(world.power(P0).used, 100);
    assert_eq!(ticks_to_make_a_unit(&mut world), 16);
    // Another player's power is their own.
    assert!(!world.power(P1).is_short());
}

#[test]
fn a_placed_plant_restores_full_speed() {
    let mut world = world_using_power(&THREE);
    // The post supplies 30, but only once placed: while ready in the queue it counts for
    // nothing.
    world.step(&[queue(POST)]);
    let rules = world.rules().clone();
    while production(&world).ready_building(&rules).is_none() {
        world.step(&[]);
    }
    assert!(world.power(P0).is_short());
    world.step(&[Command::PlaceBuilding {
        owner: P0,
        kind: BuildingKind(2),
        origin: (6, 5),
    }]);
    let power = world.power(P0);
    assert_eq!((power.supplied, power.used), (50, 30));
    assert_eq!(ticks_to_make_a_unit(&mut world), 4);
}

#[test]
fn a_walled_in_producer_keeps_its_unit_inside() {
    let mut map = Map::new(9, 9);
    for y in 0..9 {
        for x in 0..9 {
            let ring = (1..=5).contains(&x) && (1..=5).contains(&y);
            map.set_terrain(x, y, if ring { Terrain::Rock } else { Terrain::Sand });
        }
    }
    for i in 1..=5 {
        for (x, y) in [(i, 1), (i, 5), (1, i), (5, i)] {
            map.set_terrain(x, y, Terrain::Mountain);
        }
    }
    let mut world = World::new(rules(), map, 3);
    world
        .spawn_building(P0, BuildingKind(0), (2, 2))
        .expect("rock");
    world.set_credits(P0, 1000);
    world.step(&[queue(UNIT), queue(UNIT)]);
    run(&mut world, 20);
    assert_eq!(world.units(), []);
    assert_eq!(production(&world).queue, [UNIT, UNIT]);
    assert_eq!(world.credits(P0), 900, "only the first is paid for");
}

/// #92: a player whose only building is a factory, the one maker of yards, makes a yard
/// there, places it beside the factory and produces buildings from it again.
#[test]
fn a_player_without_a_yard_makes_one_at_the_factory() {
    use crate::rules::{BuildingType, Recipe};
    let mut rules = rules();
    let yard_kind = BuildingKind(0);
    let factory_kind = BuildingKind(3);
    rules.buildings.push(BuildingType {
        name: "factory".into(),
        power: 0,
        refinery: false,
        ..rules.buildings[1].clone()
    });
    for unit in &mut rules.units {
        unit.recipe = unit.recipe.map(|r| Recipe {
            made_at: factory_kind,
            ..r
        });
    }
    rules.buildings[0].recipe = Some(Recipe {
        made_at: factory_kind,
        cost: 400,
        ticks: 8,
        needs_base: BaseLevel::FIRST,
    });
    assert!(rules.is_builder(yard_kind) && !rules.is_builder(factory_kind));
    let yard = Item::Building(yard_kind);
    // Only a factory (2×2 at (10, 2)) is left.
    let mut world = World::new(rules, rock_map(), 3);
    let factory = world
        .spawn_building(P0, factory_kind, (10, 2))
        .expect("rock");
    world.set_credits(P0, 1000);
    world.step(&[Command::Queue {
        player: P0,
        producer: factory,
        item: yard,
    }]);
    run(&mut world, 10);
    let at_factory = &world.building(factory).expect("the factory").production;
    assert_eq!(at_factory.ready_building(world.rules()), Some(yard_kind));
    assert_eq!(world.credits(P0), 600);
    // Placed like any building: too far from the factory is refused, beside it is taken.
    let place = |origin| Command::PlaceBuilding {
        owner: P0,
        kind: yard_kind,
        origin,
    };
    world.step(&[place((1, 8))]);
    assert_eq!(world.buildings().len(), 1);
    world.step(&[place((6, 2))]);
    let new_yard = world.building_at(6, 2).expect("the new yard").id;
    assert_eq!(world.building(new_yard).expect("placed").kind, yard_kind);
    // The new yard makes buildings again.
    world.step(&[Command::Queue {
        player: P0,
        producer: new_yard,
        item: POST,
    }]);
    run(&mut world, 3);
    let at_yard = &world.building(new_yard).expect("the yard").production;
    assert_eq!(at_yard.ready_building(world.rules()), Some(BuildingKind(2)));
}
