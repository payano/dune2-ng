//! The AI's buildings: placing the ready ones and queueing the next of its build order, or a
//! power plant first when short of power.

use alloc::vec::Vec;

use super::Ai;
use crate::base::production::Item;
use crate::command::Command;
use crate::rules::{BuildingKind, Rules};
use crate::world::{TICKS_PER_SECOND, World};

/// How long the AI waits before it looks again for room for a building of the expand order when
/// it found none, in ticks: the search is slow, and room comes only with losses.
const EXPAND_RETRY_TICKS: u64 = 30 * TICKS_PER_SECOND as u64;

impl Ai {
    /// Places ready buildings and queues the next one at each building producer.
    pub(super) fn build(&mut self, world: &World, home: (i32, i32), out: &mut Vec<Command>) {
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
                && let Some(kind) = self.next_building(world, home)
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

    /// The next building to queue: a builder (the yard) if it has none, standing or queued;
    /// else the first of the build order it lacks (counting standing and queued ones), once it lacks none the next of the expand order if there are credits
    /// to spare and a site for it; or a power plant if that one, or the player already, would
    /// be short of power. `None` when there is nothing to build and power suffices.
    fn next_building(&mut self, world: &World, home: (i32, i32)) -> Option<BuildingKind> {
        let rules = world.rules();
        let mut have: Vec<(BuildingKind, u32)> = Vec::new();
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
        if !have.iter().any(|&(kind, _)| rules.is_builder(kind))
            && let Some(builder) = (rules.building_kinds())
                .find(|&kind| rules.is_builder(kind) && is_producible(rules, kind))
        {
            return Some(builder);
        }
        let mut wanted: Vec<(BuildingKind, u32)> = Vec::new();
        let want = self.config.build_order.iter().copied().find(|&kind| {
            count(kind, &mut wanted);
            number(kind, &have) < number(kind, &wanted) && is_producible(rules, kind)
        });
        let rich = world.credits(self.player) >= self.config.expand_credits;
        let want = if want.is_none() && rich && world.tick() >= self.expand_from {
            let kind = (self.next_expansion(rules, &have, wanted))
                .filter(|&kind| self.find_site(world, kind, home).is_some());
            if kind.is_none() {
                self.expand_from = world.tick() + EXPAND_RETRY_TICKS;
            }
            kind
        } else {
            want
        };
        let need = want.map_or(0, |kind| power_of(rules, kind));
        if surplus + need < 0 {
            return power_plant(rules).or(want);
        }
        want
    }

    /// The next building of the expand order, taken round and round after the `ordered` ones
    /// of the build order, that the player lacks among those it `have`s.
    fn next_expansion(
        &self,
        rules: &Rules,
        have: &[(BuildingKind, u32)],
        mut ordered: Vec<(BuildingKind, u32)>,
    ) -> Option<BuildingKind> {
        // Every round wants one more of each kind, so past the most it has one is lacking.
        let rounds = 1 + have.iter().map(|&(_, n)| n as usize).max().unwrap_or(0);
        core::iter::repeat_n(&self.config.expand_order, rounds)
            .flatten()
            .copied()
            .filter(|&kind| is_producible(rules, kind))
            .find(|&kind| {
                count(kind, &mut ordered);
                number(kind, have) < number(kind, &ordered)
            })
    }
}

/// Adds one `kind` to the tally `of`.
fn count(kind: BuildingKind, of: &mut Vec<(BuildingKind, u32)>) {
    match of.iter_mut().find(|(k, _)| *k == kind) {
        Some((_, n)) => *n += 1,
        None => of.push((kind, 1)),
    }
}

/// How many of `kind` the tally `of` has.
fn number(kind: BuildingKind, of: &[(BuildingKind, u32)]) -> u32 {
    of.iter().find(|(k, _)| *k == kind).map_or(0, |e| e.1)
}

fn is_producible(rules: &Rules, kind: BuildingKind) -> bool {
    rules.building(kind).is_some_and(|t| t.recipe.is_some())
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
    use crate::ai::AiConfig;
    use crate::ai::tests::{
        FACTORY, P0, POST, REFINERY, UNIT, YARD, base, config, queued, rock_map, rules,
    };
    use crate::world::World;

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

    #[test]
    fn it_expands_past_the_build_order_only_with_credits_to_spare() {
        let expanding = AiConfig {
            expand_order: alloc::vec![POST, REFINERY],
            expand_credits: 5_000,
            ..config(&[REFINERY])
        };
        let built = |credits: u32| {
            let mut world = base();
            let mut ai = Ai::new(P0, expanding.clone());
            for _ in 0..200 {
                *world.credits_mut(P0) = credits;
                let commands = ai.think(&world);
                world.step(&commands);
            }
            let kinds = world.buildings().iter().map(|b| b.kind);
            kinds.take(6).collect::<Vec<_>>()
        };
        assert_eq!(built(4_000), [YARD, REFINERY], "the build order only");
        // The expand order over and over.
        assert_eq!(
            built(9_000),
            [YARD, REFINERY, POST, REFINERY, POST, REFINERY]
        );
    }

    #[test]
    fn it_replaces_a_lost_yard_at_the_factory_first() {
        // The yard is gone; a factory and a refinery are left.
        let mut world = World::new(rules(), rock_map(40, 40), 1);
        world.spawn_building(P0, FACTORY, (4, 4)).expect("rock");
        world.spawn_building(P0, REFINERY, (8, 4)).expect("rock");
        world.set_credits(P0, 100_000);
        let mut ai = Ai::new(P0, config(&[REFINERY, POST]));
        let mut items = Vec::new();
        for _ in 0..200 {
            let commands = ai.think(&world);
            items.extend(queued(&commands));
            world.step(&commands);
        }
        // The yard comes before any unit at the factory, and the build order goes on from it.
        assert_eq!(items[0], Item::Building(YARD), "{items:?}");
        let kinds: Vec<_> = world.buildings().iter().map(|b| b.kind).collect();
        assert_eq!(kinds, [FACTORY, REFINERY, YARD, POST]);
        assert!(
            items.contains(&Item::Unit(UNIT)),
            "units again after it: {items:?}"
        );
    }
}
