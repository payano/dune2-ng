use super::*;
use crate::base::building::BuildingId;
use crate::base::economy::{Harvest, Threat};
use crate::fx::{Fx, FxVec};
use crate::map::Terrain;
use crate::rules::tests::rules;
use crate::rules::{BaseLevel, BuildingKind, PlayerId, UnitKind};
use crate::storm::Storm;
use crate::units::combat::{self, ArcPath};
use crate::world::UnitId;
use crate::world::tests::{TILE, centre, map_with_mountains, move_to, raw_vec};
use alloc::vec;
use alloc::vec::Vec;

/// A 3×2 map with a mountain, rock and ore; one unit two steps into a move, one idle of
/// player 1, and a 1×1 building of player 1 on the rock. The two units are within range
/// of each other, so each has fired a shell at the other, still in flight.
fn small_scenario() -> World {
    let mut map = map_with_mountains(3, 2, &[(1, 0)]);
    map.set_terrain(2, 1, Terrain::Rock);
    map.set_ore(0, 1, 500);
    let mut world = World::new(rules(), map, 42);
    let mover = world.spawn_with_speed(centre(0, 0), Fx::from_ratio(1, 4));
    let idle = world.spawn_with_speed(centre(2, 0), Fx::from_ratio(1, 10));
    world.unit_mut(idle).expect("spawned").owner = PlayerId(1);
    world
        .spawn_building(PlayerId(1), BuildingKind(2), (2, 1))
        .expect("rock");
    world.step(&[move_to(&[mover], centre(0, 1))]);
    world.step(&[]);
    // A wreck, as if a unit had been destroyed (none is in two steps of this setup).
    world.wrecks.push(Wreck {
        id: crate::destruction::WreckId(0),
        owner: PlayerId(1),
        of: Wrecked::Unit(UnitKind(1)),
        pos: centre(1, 1),
        expires: 90,
    });
    world.next_wreck_id = 1;
    // A threat, as if a harvester of player 1 had been shot at (none is in this setup).
    world.threats.push(Threat {
        owner: PlayerId(1),
        centre: centre(0, 0),
        reach: Fx::from_int(4),
        seen: 1,
    });
    // A storm, as if storms were on (these rules have none, so it never moves).
    world.weather = Weather {
        on: true,
        storm: Some(Storm {
            pos: centre(1, 1),
            prev_pos: centre(0, 1),
            goal: centre(2, 0),
            formed: 1,
            ends: 50,
        }),
        next: 7,
    };
    // Player 1 at base level 2, as if they had upgraded (these rules have no levels).
    world.base_levels = vec![BaseLevel::FIRST, BaseLevel(2)];
    world
}

// Frozen: a failure means the hashed state or its order changed. That is intended when new
// state is added to the checksum (update the value), and a desync bug otherwise. The value
// before combat state was cross-checked against an independent Python implementation of
// the documented order; M3-01 updated it from this implementation, with the new state
// pinned field by field above it; M3-08 added the weather.
#[test]
fn checksum_matches_frozen_value() {
    let world = small_scenario();
    let half = TILE / 2;
    assert_eq!(world.tick(), 2);
    assert_eq!(world.rng.state(), 0x1857_06b8_2c2e_03f8);
    assert_eq!(
        world.units(),
        [
            Unit {
                id: UnitId(0),
                owner: PlayerId(0),
                kind: UnitKind(0),
                pos: raw_vec(half, TILE),
                prev_pos: raw_vec(half, 3 * TILE / 4),
                target: Some(raw_vec(half, TILE + half)),
                path: vec![raw_vec(half, TILE + half)],
                speed: Fx::from_raw(TILE / 4),
                arrive_radius: Fx::from_raw(45_875),
                stall: 0,
                harvest: None,
                order: Some(Order::Move(raw_vec(half, TILE + half))),
                queue: Vec::new(),
                health: 100,
                cooldown: 4,
                aim: Some(Target::Unit(UnitId(1))),
            },
            Unit {
                id: UnitId(1),
                owner: PlayerId(1),
                kind: UnitKind(0),
                pos: raw_vec(2 * TILE + half, half),
                prev_pos: raw_vec(2 * TILE + half, half),
                target: None,
                path: Vec::new(),
                speed: Fx::from_raw(TILE / 10),
                arrive_radius: Fx::ZERO,
                stall: 0,
                harvest: None,
                order: None,
                queue: Vec::new(),
                health: 100,
                cooldown: 4,
                aim: Some(Target::Unit(UnitId(0))),
            },
        ]
    );
    assert_eq!(world.projectiles().len(), 2);
    assert_eq!(
        world.projectiles()[0],
        Projectile {
            id: combat::ProjectileId(0),
            owner: PlayerId(0),
            weapon: crate::rules::WeaponKind(0),
            from: raw_vec(half, half),
            pos: raw_vec(TILE + half, half),
            prev_pos: raw_vec(TILE, half),
            // Falling from the muzzle (1.75 steps) to the target (1) over two tiles.
            height: Fx::from_raw(90_112),
            prev_height: Fx::from_raw(102_400),
            target: Target::Unit(UnitId(1)),
            aim: raw_vec(2 * TILE + half, half),
            course: Course::Guided,
        }
    );
    assert_eq!(world.buildings()[0].health, 500);
    assert_eq!(
        world.wrecks(),
        [Wreck {
            id: crate::destruction::WreckId(0),
            owner: PlayerId(1),
            of: Wrecked::Unit(UnitKind(1)),
            pos: raw_vec(TILE + half, TILE + half),
            expires: 90,
        }]
    );
    assert_eq!(world.checksum(), 0x52ab_0b78_56b7_f849);
}

/// Half a tile in raw units.
const fn half() -> i32 {
    TILE / 2
}

/// Gives unit 1 of [`small_scenario`] an empty hold and `job`.
fn set_job(world: &mut World, job: Job) {
    world.units[1].harvest = Some(Harvest { cargo: 0, job });
}

/// The storm of [`small_scenario`], to change.
fn storm(world: &mut World) -> &mut Storm {
    world
        .weather
        .storm
        .as_mut()
        .expect("small_scenario has a storm")
}

#[test]
fn checksum_changes_when_any_piece_of_state_changes() {
    type Mutation = (&'static str, fn(&mut World));
    let base = small_scenario();
    let mutations: [Mutation; 122] = [
        ("storms off", |w| w.weather.on = false),
        ("next storm", |w| w.weather.next += 1),
        ("no storm", |w| w.weather.storm = None),
        ("storm pos", |w| storm(w).pos.x += Fx::EPSILON),
        ("storm prev_pos", |w| storm(w).prev_pos.y += Fx::EPSILON),
        ("storm goal", |w| storm(w).goal.x += Fx::EPSILON),
        ("storm formed", |w| storm(w).formed += 1),
        ("storm ends", |w| storm(w).ends += 1),
        ("health", |w| w.units[0].health -= 1),
        ("cooldown", |w| w.units[0].cooldown += 1),
        ("aim cleared", |w| w.units[0].aim = None),
        ("aim unit", |w| {
            w.units[0].aim = Some(Target::Unit(UnitId(0)));
        }),
        ("aim building", |w| {
            w.units[0].aim = Some(Target::Building(BuildingId(1)));
        }),
        ("order attack", |w| {
            w.units[0].order = Some(Order::Attack(Target::Unit(UnitId(1))));
        }),
        ("attack building", |w| {
            w.units[0].order = Some(Order::Attack(Target::Building(BuildingId(1))));
        }),
        ("order attack-move", |w| {
            w.units[0].order = Some(Order::AttackMove(raw_vec(half(), TILE + half())));
        }),
        ("order guard", |w| {
            w.units[0].order = Some(Order::Guard(raw_vec(half(), TILE + half())));
        }),
        ("building health", |w| w.buildings[0].health -= 1),
        ("building cooldown", |w| w.buildings[0].cooldown += 1),
        ("building aim unit", |w| {
            w.buildings[0].aim = Some(Target::Unit(UnitId(0)));
        }),
        ("building aim building", |w| {
            w.buildings[0].aim = Some(Target::Building(BuildingId(1)));
        }),
        ("standing count", |w| w.standings.push(Standing::Absent)),
        ("standing defeated", |w| {
            w.standings[0] = Standing::Defeated { tick: 0 };
        }),
        ("standing tick", |w| {
            w.standings[0] = Standing::Defeated { tick: 1 };
        }),
        ("standing absent", |w| w.standings[0] = Standing::Absent),
        ("threat count", |w| {
            w.threats.clear();
        }),
        ("threat owner", |w| w.threats[0].owner = PlayerId(0)),
        ("threat centre", |w| w.threats[0].centre.y += Fx::EPSILON),
        ("threat reach", |w| w.threats[0].reach += Fx::EPSILON),
        ("threat seen", |w| w.threats[0].seen += 1),
        ("next wreck id", |w| w.next_wreck_id += 1),
        ("wreck count", |w| {
            w.wrecks.clear();
        }),
        ("wreck id", |w| {
            w.wrecks[0].id = crate::destruction::WreckId(1);
        }),
        ("wreck owner", |w| w.wrecks[0].owner = PlayerId(0)),
        ("wreck kind", |w| {
            w.wrecks[0].of = Wrecked::Unit(UnitKind(0));
        }),
        ("wreck of building", |w| {
            w.wrecks[0].of = Wrecked::Building {
                kind: BuildingKind(1),
                origin: (0, 0),
                size: (1, 1),
            };
        }),
        ("wreck pos", |w| w.wrecks[0].pos.y += Fx::EPSILON),
        ("wreck expires", |w| w.wrecks[0].expires += 1),
        ("next projectile id", |w| w.next_projectile_id += 1),
        ("projectile count", |w| {
            w.projectiles.pop();
        }),
        ("projectile id", |w| {
            w.projectiles[1].id = combat::ProjectileId(2);
        }),
        ("projectile owner", |w| w.projectiles[0].owner = PlayerId(1)),
        ("projectile weapon", |w| {
            w.projectiles[0].weapon = crate::rules::WeaponKind(1);
        }),
        ("projectile from", |w| {
            w.projectiles[0].from.x += Fx::EPSILON;
        }),
        ("projectile pos", |w| w.projectiles[0].pos.x += Fx::EPSILON),
        ("projectile prev_pos", |w| {
            w.projectiles[0].prev_pos.y += Fx::EPSILON;
        }),
        ("projectile target", |w| {
            w.projectiles[0].target = Target::Building(BuildingId(1));
        }),
        ("projectile aim", |w| w.projectiles[0].aim.x += Fx::EPSILON),
        ("projectile height", |w| {
            w.projectiles[0].height += Fx::EPSILON;
        }),
        ("projectile prev_height", |w| {
            w.projectiles[0].prev_height -= Fx::EPSILON;
        }),
        ("projectile course", |w| {
            w.projectiles[0].course = Course::Arc(ArcPath {
                start_height: Fx::ONE,
                land_height: Fx::ONE,
                apex: Fx::ONE,
                ticks: 4,
                flown: 1,
                hit_radius: Fx::HALF,
            });
        }),
        ("vision count", |w| {
            w.visions.pop();
        }),
        ("remembered building", |w| {
            let remembered = &mut w.visions[0].remembered;
            if remembered.pop().is_none() {
                remembered.push(crate::map::vision::Remembered {
                    id: BuildingId(7),
                    owner: PlayerId(1),
                    kind: BuildingKind(0),
                    origin: (0, 0),
                    size: (1, 1),
                });
            }
        }),
        ("explored tile", |w| {
            let tile = &mut w.visions[0].tiles[0];
            *tile = match *tile {
                Sight::Unexplored => Sight::Explored,
                _ => Sight::Unexplored,
            };
        }),
        ("tick", |w| w.tick += 1),
        ("rng", |w| {
            w.rng.next_u32();
        }),
        ("rules", |w| w.rules_hash ^= 1),
        ("terrain", |w| w.map.set_terrain(0, 0, Terrain::Dunes)),
        ("ore", |w| w.map.set_ore(1, 1, 1)),
        ("height", |w| w.map.set_corner_height(3, 2, 1)),
        ("blocked", |w| w.map.set_blocked(0, 0, true)),
        ("next unit id", |w| w.next_unit_id += 1),
        ("unit count", |w| {
            w.units.pop();
        }),
        ("id", |w| w.units[1].id = UnitId(2)),
        ("owner", |w| w.units[0].owner = PlayerId(1)),
        ("kind", |w| w.units[0].kind = UnitKind(1)),
        ("pos.x", |w| w.units[0].pos.x += Fx::EPSILON),
        ("pos.y", |w| w.units[0].pos.y += Fx::EPSILON),
        ("prev_pos.x", |w| w.units[0].prev_pos.x += Fx::EPSILON),
        ("prev_pos.y", |w| w.units[0].prev_pos.y += Fx::EPSILON),
        ("target set", |w| w.units[1].target = Some(w.units[1].pos)),
        ("target cleared", |w| w.units[0].target = None),
        ("target.x", |w| {
            w.units[0].target.as_mut().expect("moving").x += Fx::EPSILON;
        }),
        ("target.y", |w| {
            w.units[0].target.as_mut().expect("moving").y += Fx::EPSILON;
        }),
        ("speed", |w| w.units[1].speed += Fx::EPSILON),
        ("waypoint added", |w| w.units[1].path.push(FxVec::ZERO)),
        ("waypoint dropped", |w| w.units[0].path.clear()),
        ("waypoint.x", |w| w.units[0].path[0].x += Fx::EPSILON),
        ("waypoint.y", |w| w.units[0].path[0].y += Fx::EPSILON),
        ("arrive radius", |w| w.units[0].arrive_radius += Fx::EPSILON),
        ("stall", |w| w.units[0].stall += 1),
        ("harvest", |w| w.units[1].harvest = Some(Harvest::NEW)),
        ("cargo", |w| {
            w.units[1].harvest = Some(Harvest {
                cargo: 1,
                job: Job::Gather,
            });
        }),
        ("job return", |w| set_job(w, Job::Return(BuildingId(0)))),
        ("return to", |w| set_job(w, Job::Return(BuildingId(1)))),
        ("job unload", |w| set_job(w, Job::Unload(BuildingId(0)))),
        ("job rest", |w| set_job(w, Job::Rest(0))),
        ("rest until", |w| set_job(w, Job::Rest(1))),
        ("job manual", |w| set_job(w, Job::Manual)),
        ("order cleared", |w| w.units[0].order = None),
        ("order move", |w| {
            w.units[1].order = Some(Order::Move(FxVec::ZERO));
        }),
        ("move target", |w| {
            w.units[0].order = Some(Order::Move(FxVec::ZERO));
        }),
        ("order harvest", |w| {
            w.units[1].order = Some(Order::Harvest((0, 0)));
        }),
        ("harvest tile", |w| {
            w.units[1].order = Some(Order::Harvest((0, 1)));
        }),
        ("order unload", |w| {
            w.units[1].order = Some(Order::Unload(BuildingId(0)));
        }),
        ("unload at", |w| {
            w.units[1].order = Some(Order::Unload(BuildingId(1)));
        }),
        ("queued", |w| w.units[0].queue.push(Order::Harvest((0, 0)))),
        ("queued order", |w| {
            w.units[0].queue.push(Order::Harvest((0, 0)));
            w.units[0].queue.push(Order::Harvest((1, 0)));
        }),
        ("credits entry", |w| w.credits.push(0)),
        ("credits", |w| *w.credits_mut(PlayerId(0)) = 1),
        ("path queue", |w| w.path_queue.push_back(UnitId(1))),
        ("path turn", |w| w.path_turn = None),
        ("path turn owner", |w| w.path_turn = Some(PlayerId(1))),
        ("search", |w| {
            assert!(w.pathfinder.begin((0, 0), (0, 1), &mut 1).unwrap());
        }),
        ("search nodes", |w| {
            assert!(w.pathfinder.begin((0, 0), (0, 1), &mut 1).unwrap());
            w.pathfinder.advance(&mut 1);
        }),
        ("path nodes", |w| w.path_nodes += 1),
        ("next building id", |w| w.next_building_id += 1),
        ("building count", |w| {
            w.buildings.pop();
        }),
        ("building id", |w| w.buildings[0].id = BuildingId(1)),
        ("building owner", |w| w.buildings[0].owner = PlayerId(0)),
        ("building kind", |w| w.buildings[0].kind = BuildingKind(1)),
        ("building x", |w| w.buildings[0].origin.0 += 1),
        ("building y", |w| w.buildings[0].origin.1 += 1),
        ("building width", |w| w.buildings[0].size.0 += 1),
        ("building height", |w| w.buildings[0].size.1 += 1),
        ("queue", |w| {
            w.buildings[0]
                .production
                .queue
                .push(Item::Unit(UnitKind(0)));
        }),
        ("queued building", |w| {
            w.buildings[0]
                .production
                .queue
                .push(Item::Building(BuildingKind(0)));
        }),
        ("queued kind", |w| {
            w.buildings[0]
                .production
                .queue
                .push(Item::Unit(UnitKind(1)));
        }),
        ("progress", |w| w.buildings[0].production.progress += 1),
        ("spent", |w| w.buildings[0].production.spent += 1),
        ("rally", |w| {
            w.buildings[0].production.rally = Some(FxVec::ZERO);
        }),
        ("rally x", |w| {
            w.buildings[0].production.rally = Some(FxVec::new(Fx::EPSILON, Fx::ZERO));
        }),
    ];
    let mut checksums = vec![base.checksum()];
    for (what, mutate) in mutations {
        let mut world = base.clone();
        mutate(&mut world);
        assert_ne!(world.checksum(), base.checksum(), "{what}");
        checksums.push(world.checksum());
    }
    checksums.sort_unstable();
    checksums.dedup();
    assert_eq!(
        checksums.len(),
        mutations.len() + 1,
        "two mutations collide"
    );
}

#[test]
fn checksum_covers_map_dimensions() {
    // Identical layer contents in different shapes.
    let mut checksums =
        [(3, 2), (2, 3), (6, 1)].map(|(w, h)| World::new(rules(), Map::new(w, h), 1).checksum());
    checksums.sort_unstable();
    assert!(checksums.windows(2).all(|pair| pair[0] != pair[1]));
    // And the rules: the same world with other rules differs.
    let mut other = rules();
    other.build_distance += 1;
    let mut checksums = [rules(), other].map(|r| World::new(r, Map::new(3, 2), 1).checksum());
    checksums.sort_unstable();
    assert!(checksums.windows(2).all(|pair| pair[0] != pair[1]));
}

#[test]
fn equal_states_have_equal_checksums() {
    let a = small_scenario();
    let b = small_scenario();
    assert_eq!(a.checksum(), b.checksum());
    assert_eq!(a.clone().checksum(), a.checksum());
}
