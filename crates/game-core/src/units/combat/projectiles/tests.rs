use super::super::test_support::{GUN, HARVESTER, P0, P1, at, health, run_until, world};
use super::flight::Point;
use super::*;
use crate::fx::Fx;
use crate::map::Map;
use crate::rules::WeaponType;
use crate::rules::tests::rules;
use crate::world::UnitId;
use alloc::vec::Vec;

/// The test rules' gun: direct fire, 10 damage, half a tile per tick.
const GUN_WEAPON: WeaponKind = WeaponKind(0);
/// The mortar [`with_mortar`] adds: arcs rising a step per tile, 40 damage.
const MORTAR: WeaponKind = WeaponKind(1);
/// Where the tests shoot from and at: 7 tiles apart along row 2.
const SHOOTER: (i32, i32) = (2, 2);
const VICTIM: (i32, i32) = (9, 2);

/// A 12 × 5 world with the mortar, and a ridge `height` steps high along the corners at
/// x = 6, between [`SHOOTER`] and [`VICTIM`] (0 for none).
fn with_mortar(ridge: u8) -> World {
    let mut rules = rules();
    rules.weapons.push(WeaponType {
        name: "mortar".into(),
        damage: 40,
        range: Fx::from_int(8),
        reload: 5,
        projectile_speed: Fx::HALF,
        flight: Flight::Arc {
            rise: Fx::ONE,
            hit_radius: Fx::HALF,
        },
        versus: alloc::vec![100, 100],
    });
    let mut map = Map::new(12, 5);
    for cy in 0..=5 {
        map.set_corner_height(6, cy, ridge);
    }
    World::new(rules, map, 1)
}

/// Fires `weapon` from [`SHOOTER`] at `target`.
fn fire(w: &mut World, weapon: WeaponKind, target: UnitId) {
    let aim = w.unit(target).expect("a target").pos;
    w.launch(
        P0,
        weapon,
        at(SHOOTER.0, SHOOTER.1),
        Target::Unit(target),
        aim,
    );
}

/// Steps until no projectile flies; returns where each came down, in order.
fn landings(w: &mut World) -> Vec<Point> {
    let mut landed = Vec::new();
    for _ in 0..100 {
        if w.projectiles().is_empty() {
            return landed;
        }
        w.step(&[]);
        landed.extend(w.events().iter().filter_map(|e| match *e {
            Event::ShellLanded { pos, height, .. } => Some(Point { pos, height }),
            _ => None,
        }));
    }
    panic!("shells still flying after 100 ticks");
}

#[test]
fn a_ridge_stops_a_direct_shot() {
    for (ridge, damage) in [(0, 10), (4, 0)] {
        let mut w = with_mortar(ridge);
        let victim = w.spawn_unit(P1, GUN, at(VICTIM.0, VICTIM.1));
        fire(&mut w, GUN_WEAPON, victim);
        let landed = landings(&mut w);
        assert_eq!(health(&w, victim), Some(100 - damage), "ridge {ridge}");
        assert_eq!(landed.len(), 1);
        if ridge == 0 {
            assert_eq!(landed[0].pos, at(VICTIM.0, VICTIM.1));
            assert_eq!(landed[0].height, HIT_LIFT);
        } else {
            // On the near slope of the ridge, at the ground there.
            assert!(landed[0].pos.x > Fx::from_int(5) && landed[0].pos.x < Fx::from_int(6));
            assert_eq!(landed[0].height, w.map().height_at(landed[0].pos));
        }
    }
}

#[test]
fn arcs_land_where_computed() {
    let mut w = with_mortar(0);
    let victim = w.spawn_unit(P1, GUN, at(VICTIM.0, VICTIM.1));
    fire(&mut w, MORTAR, victim);
    let p = w.projectiles()[0].clone();
    let Course::Arc(arc) = p.course else {
        panic!("a mortar lobs its shells");
    };
    // 7 tiles at half a tile per tick; the arc peaks 7 steps over the line at the middle.
    assert_eq!((arc.ticks, arc.apex), (14, Fx::from_int(7)));
    assert_eq!((arc.start_height, arc.land_height), (MUZZLE_LIFT, HIT_LIFT));
    for tick in 1..=arc.ticks {
        w.step(&[]);
        let expected = arc.point(p.from, p.aim, tick);
        if tick < arc.ticks {
            let now = &w.projectiles()[0];
            assert_eq!((now.pos, now.height), (expected.pos, expected.height));
        } else {
            assert_eq!(w.projectiles(), []);
            assert_eq!(
                w.events(),
                [Event::ShellLanded {
                    projectile: p.id,
                    pos: at(VICTIM.0, VICTIM.1),
                    height: HIT_LIFT,
                }]
            );
        }
    }
    let middle = arc.point(p.from, p.aim, 7);
    assert_eq!(
        middle.height,
        (MUZZLE_LIFT + HIT_LIFT) / 2 + Fx::from_int(7)
    );
    assert_eq!(health(&w, victim), Some(60));
}

#[test]
fn an_arc_clears_a_ridge_a_mountain_catches_it() {
    for (ridge, damage) in [(4, 40), (20, 0)] {
        let mut w = with_mortar(ridge);
        let victim = w.spawn_unit(P1, GUN, at(VICTIM.0, VICTIM.1));
        fire(&mut w, MORTAR, victim);
        let landed = landings(&mut w);
        assert_eq!(health(&w, victim), Some(100 - damage), "ridge {ridge}");
        let near_side = landed[0].pos.x < Fx::from_int(6);
        assert_eq!(near_side, damage == 0, "ridge {ridge}");
    }
}

#[test]
fn an_arc_hits_only_a_target_still_near_where_it_lands() {
    // Moved a third of a tile: still within the half tile; moved a tile: missed.
    for (moved, damage) in [(Fx::from_ratio(1, 3), 40), (Fx::ONE, 0)] {
        let mut w = with_mortar(0);
        let victim = w.spawn_unit(P1, GUN, at(VICTIM.0, VICTIM.1));
        fire(&mut w, MORTAR, victim);
        w.units[0].pos.y += moved;
        let landed = landings(&mut w);
        assert_eq!(landed[0].pos, at(VICTIM.0, VICTIM.1));
        assert_eq!(health(&w, victim), Some(100 - damage));
    }
}

#[test]
fn shells_fly_at_buildings_higher_than_at_units() {
    let mut w = with_mortar(0);
    for x in 8..10 {
        for y in 1..3 {
            w.map.set_terrain(x, y, crate::map::Terrain::Rock);
        }
    }
    let post = w
        .spawn_building(P1, crate::rules::BuildingKind(2), (VICTIM.0, VICTIM.1))
        .expect("on rock");
    let from = at(SHOOTER.0, SHOOTER.1);
    let edge = w
        .target_point(Target::Building(post), from)
        .expect("standing");
    w.launch(P0, GUN_WEAPON, from, Target::Building(post), edge);
    let landed = landings(&mut w);
    assert_eq!(
        landed,
        [Point {
            pos: edge,
            height: BUILDING_HIT_LIFT
        }]
    );
    assert!(BUILDING_HIT_LIFT > HIT_LIFT);
}

#[test]
fn a_shot_at_a_destroyed_target_lands_harmlessly() {
    let mut w = world(12, 6);
    let gun = w.spawn_unit(P0, GUN, at(1, 1));
    let victim = w.spawn_unit(P1, HARVESTER, at(4, 1));
    // Out of range of (1, 1): sqrt(10) tiles.
    let bystander = w.spawn_unit(P1, HARVESTER, at(4, 2));
    w.step(&[]);
    assert_eq!(w.projectiles().len(), 1);
    w.units[1].health = 0;
    w.step(&[]);
    assert!(w.unit(victim).is_none());
    run_until(&mut w, 20, |w| w.projectiles().is_empty());
    assert!(
        matches!(w.events(), [Event::ShellLanded { pos, .. }] if *pos == at(4, 1)),
        "{:?}",
        w.events()
    );
    assert_eq!(health(&w, bystander), Some(200));
    assert_eq!(w.unit(gun).expect("alive").aim, None);
    assert_eq!(w.next_projectile_id, 1);
}
