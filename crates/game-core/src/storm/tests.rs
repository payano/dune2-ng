use alloc::vec::Vec;

use super::*;
use crate::base::building::tests::rock_map;
use crate::destruction::Event;
use crate::fx::Fx;
use crate::rules::tests::{rules, with_storm};
use crate::rules::{BuildingKind, PlayerId, Rules, UnitKind};
use crate::world::UnitId;

const P0: PlayerId = PlayerId(0);
const P1: PlayerId = PlayerId(1);
/// Light armour: the test storm deals it all of its 10.
const UNIT: UnitKind = UnitKind(0);
/// Heavy armour: the test storm deals it half.
const HARVESTER: UnitKind = UnitKind(1);
/// The test storm's stats ([`with_storm`]).
const CALM: u64 = 10;
const DURATION: u64 = 40;
const INTERVAL: u64 = 4;

fn world(rules: Rules, seed: u64) -> World {
    World::new(rules, rock_map(20, 16), seed)
}

fn stormy(seed: u64) -> World {
    let mut w = world(with_storm(), seed);
    w.set_storms(true);
    w
}

fn steps(w: &mut World, n: u64) {
    for _ in 0..n {
        w.step(&[]);
    }
}

/// Puts a storm, formed this tick, over `pos` heading for `goal`.
fn storm_at(w: &mut World, pos: FxVec, goal: FxVec) {
    let now = w.tick();
    w.weather.storm = Some(Storm {
        pos,
        prev_pos: pos,
        goal,
        formed: now,
        ends: now + DURATION,
    });
}

fn health(w: &World, id: UnitId) -> u32 {
    w.unit(id).map_or(0, |u| u.health)
}

#[test]
fn a_new_world_has_no_storms() {
    let mut w = world(with_storm(), 1);
    assert!(!w.storms_on());
    steps(&mut w, CALM + DURATION * 3);
    assert_eq!(w.storm(), None);
}

#[test]
fn rules_without_storm_stats_bring_none() {
    let mut w = world(rules(), 1);
    w.set_storms(true);
    assert!(w.storms_on());
    steps(&mut w, 200);
    assert_eq!(w.storm(), None);
}

#[test]
fn a_storm_forms_on_the_edge_after_the_calm_and_lasts_its_duration() {
    let mut w = stormy(7);
    steps(&mut w, CALM);
    assert_eq!(w.storm(), None, "still calm");
    steps(&mut w, 1);
    let storm = w.storm().expect("formed after the calm").clone();
    assert_eq!((storm.formed, storm.ends), (CALM, CALM + DURATION));
    let (x, y) = storm.pos.tile();
    assert!(
        x == 0 || y == 0 || x == 19 || y == 15,
        "on the edge: {x}, {y}"
    );
    assert_eq!(storm.pos, FxVec::tile_center(x, y));
    assert_eq!(storm.prev_pos, storm.pos);

    steps(&mut w, DURATION - 1);
    assert!(w.storm().is_some(), "lasts {DURATION} steps");
    steps(&mut w, 1);
    assert_eq!(w.storm(), None, "blown out");
    steps(&mut w, CALM - 1);
    assert_eq!(w.storm(), None, "calm again");
    steps(&mut w, 1);
    assert_eq!(w.storm().map(|s| s.formed), Some(CALM * 2 + DURATION));
}

#[test]
fn a_storm_drifts_toward_its_goal_then_picks_another() {
    let mut w = stormy(3);
    let (from, goal) = (FxVec::tile_center(2, 2), FxVec::tile_center(2, 4));
    storm_at(&mut w, from, goal);
    w.step(&[]);
    let s = w.storm().unwrap();
    assert_eq!(s.prev_pos, from);
    assert_eq!(s.pos, FxVec::new(from.x, from.y + Fx::from_ratio(1, 4)));
    steps(&mut w, 7);
    assert_eq!(
        w.storm().unwrap().pos,
        goal,
        "two tiles at a quarter a tick"
    );
    w.step(&[]);
    let s = w.storm().unwrap();
    assert_ne!(s.goal, goal, "a new goal (seeded)");
    assert!(s.pos != goal && (s.pos - goal).length() <= Fx::from_ratio(1, 4));
}

#[test]
fn a_storm_hits_everything_in_reach_whoever_owns_it() {
    let mut w = stormy(1);
    let centre = FxVec::tile_center(10, 8);
    let mine = w.spawn_unit(P0, UNIT, FxVec::tile_center(10, 9));
    let theirs = w.spawn_unit(P1, HARVESTER, FxVec::tile_center(9, 8));
    let far = w.spawn_unit(P1, UNIT, FxVec::tile_center(14, 8));
    // A 3×3 whose nearest corner is 1.6 tiles from the centre: in reach though its middle is not.
    let yard = w.spawn_building(P1, BuildingKind(0), (11, 10)).unwrap();
    // Drifting onto `mine`, so it stays in reach for the second hit.
    storm_at(&mut w, centre, FxVec::tile_center(10, 9));

    w.step(&[]);
    assert_eq!(health(&w, mine), 90, "light: all 10");
    assert_eq!(health(&w, theirs), 195, "heavy: half");
    assert_eq!(health(&w, far), 100, "out of reach");
    assert_eq!(w.building(yard).unwrap().health, 495);
    steps(&mut w, INTERVAL - 1);
    assert_eq!(health(&w, mine), 90, "not again before the interval");
    w.step(&[]);
    assert_eq!(health(&w, mine), 80, "and again {INTERVAL} steps on");
}

#[test]
fn what_a_storm_wears_down_is_destroyed() {
    let mut w = stormy(1);
    let pos = FxVec::tile_center(5, 5);
    let unit = w.spawn_unit(P0, UNIT, pos);
    w.units[0].health = 10;
    storm_at(&mut w, pos, pos);
    w.step(&[]);
    assert!(w.unit(unit).is_none());
    assert!(
        w.events()
            .iter()
            .any(|e| matches!(e, Event::UnitDestroyed { unit: u, .. } if *u == unit))
    );
}

#[test]
fn the_same_seed_brings_the_same_storms_and_another_seed_others() {
    let path = |seed| {
        let mut w = stormy(seed);
        (0..CALM + DURATION)
            .map(|_| {
                w.step(&[]);
                w.storm().map(|s| s.pos)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(path(5), path(5));
    assert_ne!(path(5), path(6));
}

#[test]
fn rules_without_storms_blow_out_the_storm_under_way() {
    let mut w = stormy(1);
    steps(&mut w, CALM + 1);
    assert!(w.storm().is_some());
    w.set_rules(rules());
    assert_eq!(w.storm(), None);
    steps(&mut w, 100);
    assert_eq!(w.storm(), None);
}

#[test]
#[should_panic(expected = "set_storms is for setup")]
fn storms_are_switched_at_setup_only() {
    let mut w = stormy(1);
    w.step(&[]);
    w.set_storms(false);
}
