//! The AI's buildings: placing the ready ones and queueing the next of its build order, or a
//! power plant first when short of power.

use alloc::vec::Vec;

use super::Ai;
use crate::base::production::Item;
use crate::command::Command;
use crate::rules::{BuildingKind, Rules};
use crate::world::World;

impl Ai {
    /// Places ready buildings and queues the next one at each building producer.
    pub(super) fn build(&self, world: &World, home: (i32, i32), out: &mut Vec<Command>) {
        let rules = world.rules();
        let me = self.player;
        for producer in self.own_buildings(world) {
            if let Some(kind) = producer.production.ready_building(rules) {
                let item = Item::Building(kind);
                let site = if rules.building_weapon(kind).is_some() {
                    self.guard_site(world, kind, home)
                } else {
                    self.find_site(world, kind, home)
                };
                out.push(match site {
                    Some(origin) => Command::PlaceBuilding {
                        owner: me,
                        kind,
                        origin,
                    },
                    None => Command::Cancel {
                        player: me,
                        producer: producer.id,
                        item,
                    },
                });
            } else if producer.production.queue.is_empty()
                && let Some(kind) = self.next_building(world)
                && rules.made_at(producer.kind).contains(&Item::Building(kind))
            {
                out.push(Command::Queue {
                    player: me,
                    producer: producer.id,
                    item: Item::Building(kind),
                });
                // One new building a decision: the next choice must see this one planned.
                return;
            }
        }
    }

    /// The next building to queue: the first of the build order it lacks (counting standing
    /// and queued ones), or a power plant if that one, or the player already, would be short
    /// of power. `None` when the order is complete and power suffices.
    fn next_building(&self, world: &World) -> Option<BuildingKind> {
        let rules = world.rules();
        let mut have: Vec<(BuildingKind, u32)> = Vec::new();
        let count = |kind: BuildingKind, have: &mut Vec<(BuildingKind, u32)>| match have
            .iter_mut()
            .find(|(k, _)| *k == kind)
        {
            Some((_, n)) => *n += 1,
            None => have.push((kind, 1)),
        };
        let mut surplus: i64 = 0;
        for b in self.own_buildings(world) {
            count(b.kind, &mut have);
            surplus += power_of(rules, b.kind);
            for item in &b.production.queue {
                if let Item::Building(kind) = *item {
                    count(kind, &mut have);
                    surplus += power_of(rules, kind);
                }
            }
        }
        let mut wanted: Vec<(BuildingKind, u32)> = Vec::new();
        let want = self.config.build_order.iter().copied().find(|&kind| {
            count(kind, &mut wanted);
            let n = wanted.iter().find(|(k, _)| *k == kind).map_or(0, |e| e.1);
            let owned = have.iter().find(|(k, _)| *k == kind).map_or(0, |e| e.1);
            owned < n && rules.building(kind).is_some_and(|t| t.recipe.is_some())
        });
        let need = want.map_or(0, |kind| power_of(rules, kind));
        if surplus + need < 0 {
            return power_plant(rules).or(want);
        }
        want
    }
}

/// The power a `kind` building supplies (positive) or uses (negative).
fn power_of(rules: &Rules, kind: BuildingKind) -> i64 {
    rules.building(kind).map_or(0, |t| i64::from(t.power))
}

/// The producible building type that supplies the most power, if any supplies some.
fn power_plant(rules: &Rules) -> Option<BuildingKind> {
    rules
        .building_kinds()
        .filter(|&k| {
            rules
                .building(k)
                .is_some_and(|t| t.recipe.is_some() && t.power > 0)
        })
        .max_by_key(|&k| (power_of(rules, k), core::cmp::Reverse(k)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::tests::{P0, POST, REFINERY, YARD, base, config, queued};

    #[test]
    fn it_follows_the_build_order_with_power_first_when_short() {
        let mut world = base();
        let mut ai = Ai::new(P0, config(&[REFINERY, REFINERY, REFINERY]));
        let mut items = Vec::new();
        for _ in 0..400 {
            let commands = ai.think(&world);
            items.extend(queued(&commands));
            world.step(&commands);
        }
        // The yard supplies 20 and each refinery uses 10: the third needs a post first.
        let b = |k| Item::Building(k);
        assert_eq!(items, [b(REFINERY), b(REFINERY), b(POST), b(REFINERY)]);
        let kinds: Vec<_> = world.buildings().iter().map(|b| b.kind).collect();
        assert_eq!(kinds, [YARD, REFINERY, REFINERY, POST, REFINERY]);
        assert!(!world.power(P0).is_short());
    }
}
