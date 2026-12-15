//! Tests of the harvester loop on whole worlds.

use super::*;
use crate::base::economy::{REST_TICKS, Threat, touches};
use crate::command::Command;
use crate::fx::Fx;
use crate::map::{Map, Terrain};
use crate::rules::tests::rules;
use crate::rules::{BuildingKind, Rules, UnitKind};
use crate::units::combat::{self, Target};
use crate::world::UnitId;

pub(super) const P0: PlayerId = PlayerId(0);
const HARVESTER: UnitKind = UnitKind(1);
const REFINERY: BuildingKind = BuildingKind(1);

/// A 20×8 sand map with a rock pad at x 0..4, ore on the listed tiles, and for player 0 a
/// 1×1 building at (0, 0) (a base to build from), a harvester at tile (6, 4) and, if
/// `refinery`, a 2×2 refinery at (1, 3).
pub(super) fn field(ore: &[((i32, i32), u16)], refinery: bool) -> (World, UnitId) {
    let mut map = Map::new(20, 8);
    for y in 0..8 {
        for x in 0..4 {
            map.set_terrain(x, y, Terrain::Rock);
        }
    }
    for &((x, y), amount) in ore {
        map.set_ore(x, y, amount);
    }
    let mut world = World::new(rules(), map, 7);
    world
        .spawn_building(P0, BuildingKind(2), (0, 0))
        .expect("rock pad");
    if refinery {
        world
            .spawn_building(P0, REFINERY, (1, 3))
            .expect("rock pad");
    }
    let id = world.spawn_unit(P0, HARVESTER, FxVec::tile_center(6, 4));
    (world, id)
}

fn harvest(world: &World, id: UnitId) -> Harvest {
    world.unit(id).and_then(|u| u.harvest).expect("a harvester")
}

fn ore(world: &World) -> u32 {
    world.map().ore_layer().iter().map(|&o| u32::from(o)).sum()
}

#[test]
fn harvesters_carry_ore_to_the_refinery_until_the_field_is_empty() {
    let (mut world, id) = field(&[((14, 4), 150), ((15, 4), 120)], true);
    let start = ore(&world);
    let mut unloads = 0;
    for _ in 0..3000 {
        let before = harvest(&world, id).job;
        world.step(&[]);
        let after = harvest(&world, id);
        if let Job::Unload(refinery) = after.job
            && !matches!(before, Job::Unload(_))
        {
            unloads += 1;
            // Unloading starts beside the refinery.
            let unit = world.unit(id).unwrap();
            let refinery = world.building(refinery).unwrap();
            assert!(rules().building(refinery.kind).unwrap().refinery);
            assert!(touches(refinery, unit.pos.tile()), "{unit:?}");
        }
        // Ore is never lost or made: what left the map is in the hold or the bank.
        assert_eq!(start - ore(&world), after.cargo + world.credits(P0));
        assert!(after.cargo <= 100);
    }
    // 270 ore in loads of at most 100: three trips, the last one partial.
    assert_eq!(unloads, 3);
    assert_eq!(ore(&world), 0);
    assert_eq!(world.credits(P0), 270);
    assert_eq!(harvest(&world, id).cargo, 0);
    assert!(matches!(harvest(&world, id).job, Job::Rest(_)));
}

#[test]
fn gathering_and_unloading_follow_the_rates() {
    // The harvester stands on ore: 40 ore/s fills its hold of 100 in 2.5 s (50 ticks).
    let (mut world, id) = field(&[((6, 4), 500)], true);
    for tick in 1..=50 {
        world.step(&[]);
        assert_eq!(harvest(&world, id).cargo, 40 * tick / 20, "tick {tick}");
    }
    assert_eq!(world.map().get(6, 4).unwrap().ore, 400);
    // Then it drives to the refinery and unloads 100 ore/s: a second.
    while !matches!(harvest(&world, id).job, Job::Unload(_)) {
        world.step(&[]);
    }
    for _ in 0..20 {
        world.step(&[]);
    }
    assert_eq!(world.credits(P0), 100);
    assert_eq!(harvest(&world, id).cargo, 0);
    assert_eq!(harvest(&world, id).job, Job::Gather);
}

#[test]
fn a_move_order_interrupts_the_loop_until_the_harvester_stops() {
    let (mut world, id) = field(&[((14, 4), 500), ((17, 1), 500)], true);
    for _ in 0..5 {
        world.step(&[]);
    }
    assert_eq!(
        world.unit(id).unwrap().target,
        Some(FxVec::tile_center(14, 4))
    );
    // Sent to the other ore tile, it obeys, then gathers there.
    let order = Command::move_to(P0, alloc::vec![id], FxVec::tile_center(17, 1));
    world.step(&[order]);
    assert_eq!(harvest(&world, id).job, Job::Manual);
    let mut steps = 0;
    while harvest(&world, id).job == Job::Manual {
        world.step(&[]);
        steps += 1;
        assert!(steps < 200);
    }
    assert_eq!(world.unit(id).unwrap().pos.tile(), (17, 1));
    for _ in 0..20 {
        world.step(&[]);
    }
    assert_eq!(world.map().get(14, 4).unwrap().ore, 500);
    assert!(world.map().get(17, 1).unwrap().ore < 500);
}

fn order(id: UnitId, order: Order, queue: bool) -> Command {
    Command::Order {
        player: P0,
        units: alloc::vec![id],
        order,
        queue,
    }
}

#[test]
fn a_harvest_order_sends_the_harvester_to_that_ore_and_ends_the_queue() {
    use crate::command::Order;
    let (mut world, id) = field(&[((10, 4), 500), ((17, 1), 500)], true);
    world.step(&[
        order(id, Order::Move(FxVec::tile_center(12, 6)), false),
        order(id, Order::Harvest((17, 1)), true),
        order(id, Order::Move(FxVec::tile_center(2, 7)), true),
    ]);
    assert_eq!(world.unit(id).unwrap().queue.len(), 2);
    let mut steps = 0;
    while world.unit(id).unwrap().pos.tile() != (17, 1) {
        world.step(&[]);
        steps += 1;
        assert!(steps < 300);
    }
    // The move queued after the harvest was dropped; it gathers the ordered tile, not
    // the nearer one.
    let unit = world.unit(id).unwrap();
    assert!(unit.queue.is_empty() && unit.order.is_none());
    for _ in 0..20 {
        world.step(&[]);
    }
    assert!(world.map().get(17, 1).unwrap().ore < 500);
    assert_eq!(world.map().get(10, 4).unwrap().ore, 500);
}

#[test]
fn an_unload_order_goes_to_that_refinery_then_takes_the_next_order() {
    use crate::command::Order;
    let mut map = Map::new(24, 8);
    for y in 0..8 {
        for x in (0..4).chain(20..24) {
            map.set_terrain(x, y, Terrain::Rock);
        }
    }
    map.set_ore(8, 4, 500);
    let mut world = World::new(rules(), map, 7);
    world.spawn_building(P0, BuildingKind(2), (0, 0)).unwrap();
    world.spawn_building(P0, REFINERY, (1, 3)).unwrap();
    world.spawn_building(P0, BuildingKind(2), (21, 0)).unwrap();
    let far = world.spawn_building(P0, REFINERY, (21, 3)).unwrap();
    // On ore, nearer the west refinery.
    let id = world.spawn_unit(P0, HARVESTER, FxVec::tile_center(8, 4));
    for _ in 0..20 {
        world.step(&[]);
    }
    let cargo = harvest(&world, id).cargo;
    assert!(cargo > 0);
    let back = FxVec::tile_center(15, 6);
    world.step(&[
        order(id, Order::Unload(far), false),
        order(id, Order::Move(back), true),
    ]);
    assert_eq!(harvest(&world, id).job, Job::Return(far));
    let mut steps = 0;
    while world.unit(id).unwrap().order != Some(Order::Move(back)) {
        world.step(&[]);
        steps += 1;
        assert!(steps < 400);
    }
    // It unloaded everything at the far refinery, then drove on.
    assert!(world.credits(P0) >= cargo);
    assert_eq!(harvest(&world, id).job, Job::Manual);
    assert!(world.unit(id).unwrap().pos.x > Fx::from_int(18));
    // Unloading at a building that is no refinery is ignored.
    world.step(&[order(id, Order::Unload(BuildingId(0)), false)]);
    assert_eq!(world.unit(id).unwrap().order, Some(Order::Move(back)));
}

#[test]
fn without_a_refinery_a_full_harvester_waits_for_one() {
    let (mut world, id) = field(&[((6, 4), 500)], false);
    for _ in 0..200 {
        world.step(&[]);
    }
    assert_eq!(harvest(&world, id).cargo, 100);
    assert!(matches!(harvest(&world, id).job, Job::Rest(_)));
    // A refinery: the harvester finds it after its rest.
    world.stock(BuildingId(0), REFINERY);
    let place = |kind, origin| Command::PlaceBuilding {
        owner: P0,
        kind,
        origin,
    };
    world.step(&[place(REFINERY, (1, 3))]);
    for _ in 0..REST_TICKS + 200 {
        world.step(&[]);
    }
    assert!(world.credits(P0) >= 100);
}

#[test]
fn harvesters_spread_over_a_field() {
    let tiles = [(12, 3), (12, 4), (12, 5), (13, 3), (13, 4), (13, 5)];
    let field_ore: Vec<_> = tiles.iter().map(|&t| (t, 900)).collect();
    let (mut world, _) = field(&field_ore, true);
    // Three more harvesters, four in all.
    for k in 0..3 {
        world.spawn_unit(P0, HARVESTER, FxVec::tile_center(6, 2 + 2 * k));
    }
    // Long enough to start gathering, too short to fill up and leave.
    for _ in 0..70 {
        world.step(&[]);
    }
    let mut gathered_on: Vec<_> = world
        .units()
        .iter()
        .filter(|u| harvest(&world, u.id).cargo > 0)
        .map(|u| u.pos.tile())
        .collect();
    assert_eq!(gathered_on.len(), 4);
    gathered_on.sort_unstable();
    gathered_on.dedup();
    assert_eq!(gathered_on.len(), 4, "two share a tile");
}

#[test]
fn economies_run_in_lockstep() {
    let build = || field(&[((14, 4), 150), ((15, 4), 120), ((12, 1), 300)], true).0;
    let (mut a, mut b) = (build(), build());
    for _ in 0..1500 {
        a.step(&[]);
        b.step(&[]);
        assert_eq!(a.checksum(), b.checksum());
    }
    assert!(a.credits(P0) > 0);
}

pub(super) const GUN: UnitKind = UnitKind(0);
pub(super) const P1: PlayerId = PlayerId(1);

/// A 40×8 sand map with a rock pad at x 10..14 holding player 0's base and a 2×2 refinery
/// at (11, 3); harvesters of player 0 at the listed tiles; ore on the listed tiles.
fn outpost(ore: &[((i32, i32), u16)], harvesters: &[(i32, i32)]) -> (World, Vec<UnitId>) {
    outpost_with(rules(), &[], ore, harvesters)
}

/// [`outpost`] with `rules` and rock on the tiles `rock` too.
fn outpost_with(
    rules: Rules,
    rock: &[(i32, i32)],
    ore: &[((i32, i32), u16)],
    harvesters: &[(i32, i32)],
) -> (World, Vec<UnitId>) {
    let mut map = Map::new(40, 8);
    for y in 0..8 {
        for x in 10..14 {
            map.set_terrain(x, y, Terrain::Rock);
        }
    }
    for &(x, y) in rock {
        map.set_terrain(x, y, Terrain::Rock);
    }
    for &((x, y), amount) in ore {
        map.set_ore(x, y, amount);
    }
    let mut world = World::new(rules, map, 7);
    world
        .spawn_building(P0, BuildingKind(2), (10, 0))
        .expect("rock pad");
    world
        .spawn_building(P0, REFINERY, (11, 3))
        .expect("rock pad");
    let ids = harvesters
        .iter()
        .map(|&(x, y)| world.spawn_unit(P0, HARVESTER, FxVec::tile_center(x, y)))
        .collect();
    (world, ids)
}

#[test]
fn a_harvester_hit_flees_to_the_refinery_then_gathers_away_from_the_shot() {
    // Gathering at (24, 4), nearer than the field at (2, 4).
    let (mut world, ids) = outpost(&[((24, 4), 500), ((2, 4), 500)], &[(24, 4)]);
    let id = ids[0];
    for _ in 0..20 {
        world.step(&[]);
    }
    assert_eq!(
        harvest(&world, id),
        Harvest {
            cargo: 40,
            job: Job::Gather
        }
    );
    // A shell from an unseen gun at (27, 4) lands on it.
    let from = FxVec::tile_center(27, 4);
    world.projectiles.push(combat::Projectile {
        id: combat::ProjectileId(world.next_projectile_id),
        owner: P1,
        weapon: crate::rules::WeaponKind(0),
        from,
        pos: world.unit(id).unwrap().pos,
        prev_pos: from,
        height: combat::HIT_LIFT,
        prev_height: combat::HIT_LIFT,
        target: Target::Unit(id),
        aim: world.unit(id).unwrap().pos,
        course: combat::Course::Guided,
    });
    world.next_projectile_id += 1;
    world.step(&[]);
    assert_eq!(world.unit(id).unwrap().health, 195);
    // The gun's range (3) and the margin (1) from where it fired.
    let threat = Threat {
        owner: P0,
        centre: from,
        reach: Fx::from_int(4),
        seen: 20,
    };
    assert_eq!(world.threats(), [threat]);
    // Next tick it heads home with its part load, and unloads it.
    world.step(&[]);
    assert!(
        matches!(harvest(&world, id).job, Job::Return(_)),
        "{:?}",
        harvest(&world, id)
    );
    assert_eq!(harvest(&world, id).cargo, 42);
    while world.credits(P0) < 42 {
        world.step(&[]);
    }
    // Then it fetches ore from the far field while it remembers the threat (100 ticks).
    for _ in 0..3 {
        world.step(&[]);
    }
    assert_eq!(
        world.unit(id).unwrap().target,
        Some(FxVec::tile_center(2, 4))
    );
    assert!(world.tick() < 20 + 100, "{}", world.tick());
    // Forgotten 100 ticks after it was noted (in the step of tick 20).
    while world.tick() <= 20 + 101 {
        assert_eq!(world.threats(), [threat]);
        world.step(&[]);
    }
    assert_eq!(world.threats(), []);
}

#[test]
fn harvesters_drive_around_threats_both_ways() {
    // Ore at (30, 4) straight east of the refinery's dock, and a threat in the way that
    // stays on record (as if seen every tick).
    let (mut world, ids) = outpost(&[((30, 4), 300)], &[(15, 4)]);
    let id = ids[0];
    let threat = Threat {
        owner: P0,
        centre: FxVec::tile_center(22, 4),
        reach: Fx::from_int(2),
        seen: 0,
    };
    world.threats.push(threat);
    let mut trips = 0;
    for _ in 0..1500 {
        let was = harvest(&world, id).job;
        world.threats[0].seen = world.tick();
        world.step(&[]);
        let unit = world.unit(id).unwrap();
        assert!(
            !threat.covers(unit.pos),
            "{:?} at tick {}",
            unit.pos,
            world.tick()
        );
        if matches!(unit.harvest.unwrap().job, Job::Unload(_)) && !matches!(was, Job::Unload(_)) {
            trips += 1;
        }
    }
    assert!(trips >= 2, "{trips} loads delivered");
}

#[test]
fn a_returning_harvester_turns_away_from_a_gun_in_its_way() {
    // A 40×20 map: the base and a refinery on a rock pad in the west, a full harvester
    // in the east, and an enemy gun (3 tiles' range) on the straight way between.
    let mut map = Map::new(40, 20);
    for y in 0..20 {
        for x in 10..14 {
            map.set_terrain(x, y, Terrain::Rock);
        }
    }
    let mut world = World::new(rules(), map, 7);
    world
        .spawn_building(P0, BuildingKind(2), (10, 0))
        .expect("rock pad");
    world
        .spawn_building(P0, REFINERY, (11, 9))
        .expect("rock pad");
    let id = world.spawn_unit(P0, HARVESTER, FxVec::tile_center(34, 10));
    world.unit_mut(id).unwrap().harvest = Some(Harvest {
        cargo: 100,
        job: Job::Gather,
    });
    let gun = world.spawn_unit(P1, GUN, FxVec::tile_center(23, 10));
    let mut turned = false;
    while world.credits(P0) < 100 {
        assert!(world.tick() < 1000, "never got home");
        let next = world.unit(id).unwrap().path.first().copied();
        world.step(&[]);
        let unit = world.unit(id).unwrap();
        turned |= next.is_some()
            && unit.path.first().copied() != next
            && matches!(unit.harvest.unwrap().job, Job::Return(_));
    }
    // It saw the gun before it was in range, went round, and was never hit.
    assert!(turned);
    assert!(world.unit(gun).is_some());
    assert_eq!(world.unit(id).unwrap().health, 200);
}

#[test]
fn harvesters_keep_earning_when_the_nearest_ore_is_guarded() {
    // The nearest field lies beside an enemy gun (3 tiles' range; with the margin, the
    // threat covers all four tiles), the other one far behind the refinery. Two harvesters start
    // between the refinery and the guarded field.
    let guarded: Vec<_> = (23..27).map(|x| ((x, 4), 500)).collect();
    let safe: Vec<_> = (0..4).map(|x| ((x, 4), 500)).collect();
    let ore_tiles: Vec<_> = guarded.iter().chain(&safe).copied().collect();
    let (mut world, ids) = outpost(&ore_tiles, &[(16, 3), (16, 5)]);
    let gun = world.spawn_unit(P1, GUN, FxVec::tile_center(27, 4));
    let guarded_ore = |w: &World| -> u32 {
        guarded
            .iter()
            .map(|&((x, y), _)| u32::from(w.map().get(x, y).unwrap().ore))
            .sum()
    };
    let mut fled = 0;
    for _ in 0..3000 {
        let before: Vec<Job> = ids.iter().map(|&id| harvest(&world, id).job).collect();
        world.step(&[]);
        for (&id, was) in ids.iter().zip(before) {
            let now = harvest(&world, id);
            if was == Job::Gather && matches!(now.job, Job::Return(_)) && now.cargo < 100 {
                fled += 1;
            }
        }
    }
    // Both harvesters live and bring ore home, from the far field: they turn back from
    // the gun each time they forget it, before or as soon as it opens fire.
    assert!(world.unit(gun).is_some());
    for &id in &ids {
        let health = world.unit(id).map(|u| u.health);
        assert!(health.is_some_and(|h| h >= 150), "{id:?}: {health:?}");
    }
    assert!(fled >= 2, "{fled}");
    assert!(world.credits(P0) >= 1000, "{} credits", world.credits(P0));
    assert!(
        2000 - guarded_ore(&world) <= 200,
        "{} ore taken by the gun",
        2000 - guarded_ore(&world)
    );
}

#[test]
fn harvesters_keep_away_from_an_armed_building_they_see() {
    // As above, but an enemy turret on a rock tile guards the nearest field. Its
    // gun reaches 3 tiles, its threat 4, and harvesters see 4: they spot it before it
    // can fire, so none is ever hit.
    let guarded: Vec<_> = (23..27).map(|x| ((x, 4), 500)).collect();
    let safe: Vec<_> = (0..4).map(|x| ((x, 4), 500)).collect();
    let ore_tiles: Vec<_> = guarded.iter().chain(&safe).copied().collect();
    let rules = crate::rules::tests::with_turret();
    let rock = [(27, 4), (30, 4)];
    let (mut world, ids) = outpost_with(rules, &rock, &ore_tiles, &[(16, 3), (16, 5)]);
    // A turret, and a post to power it.
    let turret = (world.spawn_building(PlayerId(1), crate::rules::tests::TURRET, (27, 4))).unwrap();
    world
        .spawn_building(PlayerId(1), BuildingKind(2), (30, 4))
        .unwrap();
    let mut spotted = 0;
    for _ in 0..3000 {
        world.step(&[]);
        spotted += usize::from(world.threats().iter().any(|t| {
            t.owner == P0 && t.centre == FxVec::tile_center(27, 4) && t.seen == world.tick() - 1
        }));
        for &id in &ids {
            let health = world.unit(id).map(|u| u.health);
            assert_eq!(health, Some(200), "{id:?} hit at tick {}", world.tick());
        }
    }
    assert!(world.building(turret).is_some());
    assert!(spotted > 0, "never spotted");
    assert!(world.credits(P0) >= 1000, "{} credits", world.credits(P0));
}
