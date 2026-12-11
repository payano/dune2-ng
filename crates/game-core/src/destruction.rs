//! Destruction (M3-03): what happens when a unit or building runs out of hit points, the
//! wrecks it leaves, and the events that tell the client.
//!
//! # Death
//! A unit or building whose health reached zero during a step (see [`combat`](crate::units::combat))
//! is removed at the end of that step, units first, each in id order. A building's tiles
//! become passable again at once.
//!
//! # Wrecks
//! Each one removed leaves a [`Wreck`] where it stood: a burnt-out hull at the unit's
//! position, or a ruin over the building's footprint. Wrecks are scenery: they block nothing
//! and cannot be targeted. A unit's wreck stays [`Rules::wreck_ticks`], a building's ruin
//! [`Rules::ruin_ticks`]; a lifetime of `0` leaves none. Wrecks whose time is up are cleared at
//! the end of the step, before the step's new wrecks are added, so one lasts exactly its
//! lifetime in steps.
//!
//! # Events
//! Every step starts with an empty event list and records what happened in it, in the order
//! it happened ([`World::events`]). Events are the step's output for the client (explosions,
//! sounds, messages), not state: the next step does not read them, so they are not part of
//! [`World::checksum`]. A client that runs several steps per frame collects them after each.

use alloc::vec::Vec;

use crate::base::building::{BuildingId, Footprint};
use crate::fx::{Fx, FxVec};
#[cfg(doc)]
use crate::rules::Rules;
use crate::rules::{BuildingKind, PlayerId, UnitKind};
use crate::units::combat::ProjectileId;
use crate::world::{UnitId, World};

/// Identifies a wreck for the lifetime of a world; assigned in increasing order and never
/// reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WreckId(pub u32);

/// What a wreck was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrecked {
    /// A unit of this type.
    Unit(UnitKind),
    /// A building of this type, over this footprint (origin, then width and height).
    Building {
        /// Its type.
        kind: BuildingKind,
        /// The footprint's top-left tile.
        origin: (i32, i32),
        /// The footprint's width and height in tiles.
        size: (i32, i32),
    },
}

/// The remains of a destroyed unit or building (see the module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wreck {
    /// Stable identity.
    pub id: WreckId,
    /// Who owned what it was.
    pub owner: PlayerId,
    /// What it was.
    pub of: Wrecked,
    /// Where it lies: the unit's last position, or the centre of the building's footprint.
    pub pos: FxVec,
    /// The tick at which it is cleared away: the step that starts at this tick removes it.
    pub expires: u64,
}

/// Something that happened during a step (see the module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A unit was destroyed.
    UnitDestroyed {
        /// The unit, now gone.
        unit: UnitId,
        /// Its owner.
        owner: PlayerId,
        /// Its type.
        kind: UnitKind,
        /// Where it was.
        pos: FxVec,
        /// The wreck it left, if any.
        wreck: Option<WreckId>,
    },
    /// A building was destroyed.
    BuildingDestroyed {
        /// The building, now gone.
        building: BuildingId,
        /// Its owner.
        owner: PlayerId,
        /// Its type.
        kind: BuildingKind,
        /// Its footprint's top-left tile.
        origin: (i32, i32),
        /// Its footprint's width and height in tiles.
        size: (i32, i32),
        /// The ruin it left, if any.
        wreck: Option<WreckId>,
    },
    /// A shell came down (see [`combat`](crate::units::combat)): on its target, where its
    /// target was, or on terrain in its way. Recorded during the step, before its
    /// destructions.
    ShellLanded {
        /// The projectile, now gone.
        projectile: ProjectileId,
        /// Where it came down, in tile units.
        pos: FxVec,
        /// Its height there, in height steps.
        height: Fx,
    },
    /// A player lost: nothing left that can fight or build (see [`outcome`](crate::outcome)).
    /// Follows the destructions of the same step.
    PlayerDefeated {
        /// Who lost.
        player: PlayerId,
    },
}

/// The centre of the footprint at `origin` of `size`.
#[must_use]
pub fn footprint_centre(origin: (i32, i32), size: (i32, i32)) -> FxVec {
    FxVec::new(
        Fx::from_int(origin.0) + Fx::from_ratio(size.0, 2),
        Fx::from_int(origin.1) + Fx::from_ratio(size.1, 2),
    )
}

impl World {
    /// Wrecks on the map, sorted by id.
    #[must_use]
    pub fn wrecks(&self) -> &[Wreck] {
        &self.wrecks
    }

    /// What happened during the last step, in order; empty before the first.
    #[must_use]
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// Adds a wreck of `of` at `pos` lasting `ticks` from now; `None` for a lifetime of 0.
    fn leave_wreck(
        &mut self,
        owner: PlayerId,
        of: Wrecked,
        pos: FxVec,
        ticks: u32,
    ) -> Option<WreckId> {
        if ticks == 0 {
            return None;
        }
        let id = WreckId(self.next_wreck_id);
        self.next_wreck_id += 1;
        self.wrecks.push(Wreck {
            id,
            owner,
            of,
            pos,
            expires: self.tick() + u64::from(ticks),
        });
        Some(id)
    }

    /// Clears the wrecks whose time is up, then removes the units and buildings with no
    /// health left, leaving their wrecks and recording their events; unblocks the buildings'
    /// tiles and refreshes the pathfinder if any went (its search in progress restarts).
    pub(crate) fn remove_dead(&mut self) {
        let now = self.tick();
        self.wrecks.retain(|w| w.expires > now);

        let dead: Vec<_> = self
            .units
            .iter()
            .filter(|u| u.health == 0)
            .map(|u| (u.id, u.owner, u.kind, u.pos))
            .collect();
        if !dead.is_empty() {
            self.units.retain(|u| u.health > 0);
        }
        for (unit, owner, kind, pos) in dead {
            let ticks = self.rules.wreck_ticks;
            let wreck = self.leave_wreck(owner, Wrecked::Unit(kind), pos, ticks);
            self.events.push(Event::UnitDestroyed {
                unit,
                owner,
                kind,
                pos,
                wreck,
            });
        }

        let dead: Vec<_> = self
            .buildings
            .iter()
            .filter(|b| b.health == 0)
            .map(|b| (b.id, b.owner, b.kind, b.origin, b.size))
            .collect();
        if dead.is_empty() {
            return;
        }
        self.buildings.retain(|b| b.health > 0);
        for (building, owner, kind, origin, size) in dead {
            for (x, y) in Footprint::new(origin, size).tiles() {
                self.map.set_blocked(x, y, false);
            }
            let of = Wrecked::Building { kind, origin, size };
            let ticks = self.rules.ruin_ticks;
            let wreck = self.leave_wreck(owner, of, footprint_centre(origin, size), ticks);
            self.events.push(Event::BuildingDestroyed {
                building,
                owner,
                kind,
                origin,
                size,
                wreck,
            });
        }
        self.pathfinder.refresh(&self.map);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;
    use crate::command::{Command, Order};
    use crate::map::{Map, Terrain};
    use crate::rules::Rules;
    use crate::rules::tests::rules;
    use crate::units::combat::Target;

    const P0: PlayerId = PlayerId(0);
    const P1: PlayerId = PlayerId(1);
    /// The test rules' armed unit (gun: 10 damage, 3 tiles, every 5 ticks; 100 health).
    const GUN: UnitKind = UnitKind(0);
    /// The test rules' 1×1 building.
    const POST: BuildingKind = BuildingKind(2);

    fn at(x: i32, y: i32) -> FxVec {
        FxVec::tile_center(x, y)
    }

    /// A 16×16 world of rock, where buildings can stand.
    fn world_with(rules: Rules) -> World {
        let mut map = Map::new(16, 16);
        for y in 0..16 {
            for x in 0..16 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        World::new(rules, map, 1)
    }

    /// Steps until `done` or `limit` steps, collecting every step's events.
    fn run(world: &mut World, limit: u32, done: impl Fn(&World) -> bool) -> Vec<Event> {
        let mut events = Vec::new();
        for _ in 0..limit {
            world.step(&[]);
            // Defeats are the outcome's and landings combat's (tested there).
            let destructions = world
                .events()
                .iter()
                .filter(|e| !matches!(e, Event::PlayerDefeated { .. } | Event::ShellLanded { .. }));
            events.extend(destructions.cloned());
            if done(world) {
                break;
            }
        }
        events
    }

    #[test]
    fn a_destroyed_unit_leaves_a_wreck_and_an_event() {
        let mut world = world_with(rules());
        let shooter = world.spawn_unit(P0, GUN, at(2, 2));
        let victim = world.spawn_unit(P1, UnitKind(1), at(4, 2));
        // The victim is unarmed; give it a few hits' worth of health.
        world.units[1].health = 12;
        assert!(world.events().is_empty());
        let events = run(&mut world, 200, |w| w.unit(victim).is_none());
        assert!(world.unit(victim).is_none(), "the victim died");
        assert!(world.unit(shooter).is_some());
        let [
            Event::UnitDestroyed {
                unit,
                owner,
                kind,
                pos,
                wreck: Some(wreck),
            },
        ] = events.as_slice()
        else {
            panic!("one destruction event: {events:?}");
        };
        assert_eq!(
            (*unit, *owner, *kind, *pos),
            (victim, P1, UnitKind(1), at(4, 2))
        );
        let w = &world.wrecks()[0];
        assert_eq!(world.wrecks().len(), 1);
        assert_eq!(
            (w.id, w.owner, w.of, w.pos),
            (*wreck, P1, Wrecked::Unit(UnitKind(1)), at(4, 2))
        );
        assert_eq!(w.expires, world.tick() - 1 + 100);
        // The next step's events start empty.
        world.step(&[]);
        assert!(world.events().is_empty());
    }

    #[test]
    fn wrecks_last_their_lifetime_then_clear() {
        let mut world = world_with(rules());
        world.spawn_unit(P0, GUN, at(2, 2));
        let victim = world.spawn_unit(P1, UnitKind(1), at(4, 2));
        world.units[1].health = 1;
        run(&mut world, 100, |w| w.unit(victim).is_none());
        let died = world.tick() - 1;
        // Present through the step that starts at tick `died + 99`, gone in the next.
        while world.tick() < died + 100 {
            assert_eq!(world.wrecks().len(), 1, "tick {}", world.tick());
            world.step(&[]);
        }
        assert_eq!(world.wrecks().len(), 1);
        world.step(&[]);
        assert!(world.wrecks().is_empty());
    }

    #[test]
    fn a_zero_lifetime_leaves_no_wreck() {
        let mut r = rules();
        r.wreck_ticks = 0;
        let mut world = world_with(r);
        world.spawn_unit(P0, GUN, at(2, 2));
        let victim = world.spawn_unit(P1, UnitKind(1), at(4, 2));
        world.units[1].health = 1;
        let events = run(&mut world, 100, |w| w.unit(victim).is_none());
        assert!(world.wrecks().is_empty());
        assert!(matches!(
            events.as_slice(),
            [Event::UnitDestroyed { wreck: None, .. }]
        ));
    }

    #[test]
    fn a_destroyed_building_leaves_a_ruin_and_frees_its_tiles() {
        let mut world = world_with(rules());
        let post = world.spawn_building(P1, POST, (5, 2)).expect("placed");
        world.buildings[0].health = 1;
        let gun = world.spawn_unit(P0, GUN, at(2, 2));
        assert!(!world.map().is_passable(5, 2));
        world.step(&[Command::Order {
            player: P0,
            units: vec![gun],
            order: Order::Attack(Target::Building(post)),
            queue: false,
        }]);
        let events = run(&mut world, 100, |w| w.building(post).is_none());
        assert!(world.building(post).is_none());
        assert!(world.map().is_passable(5, 2));
        let [
            Event::BuildingDestroyed {
                building,
                owner,
                kind,
                origin,
                size,
                wreck: Some(wreck),
            },
        ] = events.as_slice()
        else {
            panic!("one destruction event: {events:?}");
        };
        assert_eq!(
            (*building, *owner, *kind, *origin, *size),
            (post, P1, POST, (5, 2), (1, 1))
        );
        let ruin = &world.wrecks()[0];
        assert_eq!(ruin.id, *wreck);
        assert_eq!(
            ruin.of,
            Wrecked::Building {
                kind: POST,
                origin: (5, 2),
                size: (1, 1)
            }
        );
        assert_eq!(ruin.pos, at(5, 2));
        assert_eq!(ruin.expires, world.tick() - 1 + 200);
    }

    #[test]
    fn events_come_units_first_in_id_order() {
        let mut world = world_with(rules());
        let a = world.spawn_unit(P1, UnitKind(1), at(3, 3));
        let b = world.spawn_unit(P1, UnitKind(1), at(3, 4));
        let post = world.spawn_building(P1, POST, (6, 6)).expect("placed");
        for u in &mut world.units {
            u.health = 0;
        }
        world.buildings[0].health = 0;
        world.step(&[]);
        let order: Vec<_> = world
            .events()
            .iter()
            .map(|e| match e {
                Event::UnitDestroyed { unit, .. } => (0, unit.0),
                Event::BuildingDestroyed { building, .. } => (1, building.0),
                Event::PlayerDefeated { player } => (2, u32::from(player.0)),
                Event::ShellLanded { projectile, .. } => (3, projectile.0),
            })
            .collect();
        assert_eq!(order, [(0, a.0), (0, b.0), (1, post.0)]);
        let ids: Vec<_> = world.wrecks().iter().map(|w| w.id.0).collect();
        assert_eq!(ids, [0, 1, 2]);
    }

    #[test]
    fn footprint_centres() {
        assert_eq!(footprint_centre((5, 2), (1, 1)), at(5, 2));
        assert_eq!(
            footprint_centre((0, 0), (3, 2)),
            FxVec::new(Fx::from_ratio(3, 2), Fx::ONE)
        );
    }
}
