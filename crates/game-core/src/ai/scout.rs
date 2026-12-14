//! The AI's scout: one unit of its fastest armed type, sent out early to find the enemy before
//! the first wave leaves.

use alloc::vec::Vec;

use super::Ai;
use super::army::order;
use crate::base::production::Item;
use crate::command::{Command, Order};
use crate::fx::FxVec;
use crate::rules::{PlayerId, UnitKind};
use crate::world::{Unit, UnitId, World};

/// The unit type that scouts for `player`: the fastest armed one they can make at their base
/// level, the cheapest of those as fast.
fn scout_kind(world: &World, player: PlayerId) -> Option<UnitKind> {
    let rules = world.rules();
    (0..rules.units.len())
        .filter_map(|i| u16::try_from(i).ok().map(UnitKind))
        .filter(|&k| rules.unit_weapon(k).is_some())
        .filter(|&k| world.lock(player, Item::Unit(k)).is_none())
        .filter_map(|k| rules.unit(k).map(|t| (k, t)))
        .filter_map(|(k, t)| t.recipe.map(|r| (k, t.speed, r.cost)))
        .max_by_key(|&(k, speed, cost)| (speed, core::cmp::Reverse((cost, k))))
        .map(|(k, _, _)| k)
}

impl Ai {
    /// Picks the next scout among the units `at_home` if one is due, and keeps the one under
    /// way driving to unexplored ground. With nothing left to explore it is a unit at home
    /// again, and no other is sent.
    pub(super) fn scout(&mut self, world: &World, at_home: &[&Unit], out: &mut Vec<Command>) {
        self.scout = self.scout.filter(|&id| world.unit(id).is_some());
        let due = self.scouts_sent < self.config.scouts
            && at_home.len() > self.config.scout_guard as usize;
        if self.scout.is_none() && due {
            let kind = scout_kind(world, self.player);
            self.scout = (at_home.iter().find(|u| Some(u.kind) == kind)).map(|u| u.id);
            self.scouts_sent += u32::from(self.scout.is_some());
        }
        let Some(scout) = self.scout.and_then(|id| world.unit(id)) else {
            return;
        };
        let Some((x, y)) = self.unexplored(world, scout.pos.tile()) else {
            self.scout = None;
            self.scouts_sent = self.config.scouts;
            return;
        };
        let target = Order::Move(FxVec::tile_center(x, y));
        if scout.order != Some(target) {
            order(out, self.player, [scout.id].to_vec(), target);
        }
    }

    /// The type to make next for a scout that is due and has no unit yet, at home or queued.
    pub(super) fn wanted_scout(&self, world: &World) -> Option<UnitKind> {
        if self.scout.is_some() || self.scouts_sent >= self.config.scouts {
            return None;
        }
        let kind = scout_kind(world, self.player)?;
        if self.own_units(world).count() < self.config.scout_guard as usize {
            return None;
        }
        let has = self.own_units(world).any(|u| u.kind == kind)
            || (self.own_buildings(world)).any(|b| b.production.queue.contains(&Item::Unit(kind)));
        (!has).then_some(kind)
    }

    /// Whether `unit` is away scouting.
    pub(super) fn is_scout(&self, unit: UnitId) -> bool {
        self.scout == Some(unit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::AiConfig;
    use crate::ai::tests::{FACTORY, P0, UNIT, YARD, config, orders, queued, rock_map, rules};
    use crate::fx::Fx;
    use crate::rules::{Rules, UnitType};
    use alloc::string::ToString;

    /// The test rules with a faster armed unit (kind 2) made at the factory.
    fn rules_with_scout() -> Rules {
        let mut rules = rules();
        rules.units.push(UnitType {
            name: "runner".to_string(),
            speed: Fx::HALF,
            ..rules.units[0].clone()
        });
        rules
    }

    const RUNNER: UnitKind = UnitKind(2);

    fn settings() -> AiConfig {
        AiConfig {
            scouts: 1,
            scout_guard: 2,
            ..config(&[])
        }
    }

    #[test]
    fn the_fastest_unit_explores_once_home_is_guarded() {
        // A yard, two runners and `guards` other units.
        let start = |guards: i32| {
            let mut world = World::new(rules_with_scout(), rock_map(40, 40), 1);
            world.spawn_building(P0, YARD, (4, 4)).expect("rock");
            let runner = world.spawn_unit(P0, RUNNER, FxVec::tile_center(9, 9));
            world.spawn_unit(P0, RUNNER, FxVec::tile_center(9, 10));
            for i in 0..guards {
                world.spawn_unit(P0, UNIT, FxVec::tile_center(10 + i, 9));
            }
            (world, runner)
        };
        let sent = |ai: &mut Ai, world: &World| {
            let given = orders(&ai.think(world));
            (given.into_iter()).find(|(_, o)| matches!(o, Order::Move(_)))
        };
        let (world, _) = start(0);
        let mut ai = Ai::new(P0, settings());
        assert_eq!(sent(&mut ai, &world), None, "one guard is too few");
        let (mut world, runner) = start(2);
        let (units, order) = sent(&mut ai, &world).expect("guarded");
        assert_eq!(units, [runner]);
        let (x, y) = order.point(&world).expect("a point").tile();
        assert!(!world.vision(P0).expect("plays").is_explored(x, y));
        // It is lost: no second one goes.
        world.unit_mut(runner).expect("alive").health = 0;
        world.step(&[]);
        assert!(world.unit(runner).is_none());
        assert_eq!(sent(&mut ai, &world), None);
    }

    #[test]
    fn a_factory_makes_the_scout_first() {
        let mut world = World::new(rules_with_scout(), rock_map(40, 40), 1);
        world.spawn_building(P0, YARD, (4, 4)).expect("rock");
        world.spawn_building(P0, FACTORY, (4, 9)).expect("rock");
        world.set_credits(P0, 10_000);
        for x in 0..2 {
            world.spawn_unit(P0, UNIT, FxVec::tile_center(9 + x, 9));
        }
        assert_eq!(
            queued(&Ai::new(P0, settings()).think(&world)),
            [Item::Unit(RUNNER)]
        );
    }
}
