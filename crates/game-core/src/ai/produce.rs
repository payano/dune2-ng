//! The AI's units: each idle unit producer makes harvesters up to the refineries' share,
//! then a scout if one is due, else the armed unit type the player has fewest of, and rallies them on its doorstep.

use alloc::vec::Vec;

use super::Ai;
use super::tiles::{centre, dist2, in_field, ring};
use crate::base::building::Building;
use crate::base::production::Item;
use crate::command::Command;
use crate::fx::FxVec;
use crate::rules::{Rules, UnitKind};
use crate::world::World;

impl Ai {
    /// Queues a unit at each idle unit producer (one that makes no buildings: those are
    /// left to [`Ai::build`]), cancelling an item that blocks a needed harvester (see the
    /// module docs), and keeps each one's rally point on its doorstep ([`door`]).
    pub(super) fn produce(
        &self,
        world: &World,
        field: Option<u32>,
        gather: Option<(i32, i32)>,
        out: &mut Vec<Command>,
    ) {
        let rules = world.rules();
        let me = self.player;
        let refineries = self
            .own_buildings(world)
            .filter(|b| rules.building(b.kind).is_some_and(|t| t.refinery))
            .count();
        let mut harvesters = self.harvesters(world);
        let wanted = refineries * self.config.harvesters_per_refinery as usize;
        let mut scout = self.wanted_scout(world);
        for producer in self.own_buildings(world) {
            let Some(units) = unit_menu(rules, producer.kind) else {
                continue;
            };
            let door = door(world, producer, field, gather).map(|(x, y)| FxVec::tile_center(x, y));
            if door.is_some() && producer.production.rally != door {
                out.push(Command::SetRally {
                    player: me,
                    producer: producer.id,
                    rally: door,
                });
            }
            let harvester = units.iter().copied().find(|&k| is_harvester(rules, k));
            let short = harvester.is_some() && harvesters < wanted;
            if let Some(item) = self.stuck(world, producer, short) {
                out.push(Command::Cancel {
                    player: me,
                    producer: producer.id,
                    item,
                });
            } else if !producer.production.queue.is_empty() {
                continue;
            }
            let armed = units
                .iter()
                .copied()
                .filter(|&k| rules.unit_weapon(k).is_some())
                .min_by_key(|&k| (self.own_units(world).filter(|u| u.kind == k).count(), k));
            let pick = match harvester {
                Some(k) if harvesters < wanted => {
                    harvesters += 1;
                    Some(k)
                }
                _ => scout.take_if(|k| units.contains(k)).or(armed),
            };
            if let Some(kind) = pick {
                out.push(Command::Queue {
                    player: me,
                    producer: producer.id,
                    item: Item::Unit(kind),
                });
            }
        }
    }

    /// The player's harvesters, counting those in production.
    fn harvesters(&self, world: &World) -> usize {
        let rules = world.rules();
        let standing = self
            .own_units(world)
            .filter(|u| is_harvester(rules, u.kind))
            .count();
        let queued = self
            .own_buildings(world)
            .flat_map(|b| &b.production.queue)
            .filter(|item| matches!(item, Item::Unit(k) if is_harvester(rules, *k)))
            .count();
        standing + queued
    }

    /// The item in production at `producer` to cancel for a harvester, when the player is
    /// `short` of harvesters: one that is not a harvester and that the player cannot pay
    /// the rest of. It would never finish, so it is taken back (with what was paid).
    fn stuck(&self, world: &World, producer: &Building, short: bool) -> Option<Item> {
        let rules = world.rules();
        let (item, recipe) = producer.production.head(rules)?;
        let blocks = short
            && !matches!(item, Item::Unit(k) if is_harvester(rules, k))
            && world.credits(self.player) < recipe.cost.saturating_sub(producer.production.spent);
        blocks.then_some(item)
    }
}

/// Whether `kind` units harvest.
fn is_harvester(rules: &Rules, kind: UnitKind) -> bool {
    rules.unit(kind).is_some_and(|t| t.harvester.is_some())
}

/// The unit types a `kind` building makes, if it makes units and no buildings: the unit
/// producers the AI queues units at.
fn unit_menu(rules: &Rules, kind: crate::rules::BuildingKind) -> Option<Vec<UnitKind>> {
    let made = rules.made_at(kind);
    if made.iter().any(|item| matches!(item, Item::Building(_))) {
        return None;
    }
    let units: Vec<UnitKind> = made
        .into_iter()
        .filter_map(|item| match item {
            Item::Unit(kind) => Some(kind),
            Item::Building(_) => None,
        })
        .collect();
    (!units.is_empty()).then_some(units)
}

/// A producer's doorstep: of the open tiles touching it in the `field` region, the one
/// nearest `gather` (ties to the lower row, then column). As its rally point, units roll
/// out there (the touching tile nearest the rally point) rather than into a pocket the
/// base may have walled off.
fn door(
    world: &World,
    producer: &Building,
    field: Option<u32>,
    gather: Option<(i32, i32)>,
) -> Option<(i32, i32)> {
    let to = gather.unwrap_or_else(|| centre(producer.origin, producer.size));
    ring(producer.origin, producer.size)
        .filter(|&(x, y)| in_field(world, field, x, y))
        .min_by_key(|&t| (dist2(t, to), t.1, t.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::tests::{
        FACTORY, HARVESTER, P0, REFINERY, UNIT, YARD, base, config, queued, rules,
    };
    use alloc::vec;

    #[test]
    fn only_unit_producers_get_units() {
        let rules = rules();
        assert_eq!(unit_menu(&rules, YARD), None, "the yard makes buildings");
        assert_eq!(
            unit_menu(&rules, REFINERY),
            None,
            "the refinery makes nothing"
        );
        assert_eq!(unit_menu(&rules, FACTORY), Some(vec![UNIT, HARVESTER]));
    }

    #[test]
    fn factories_make_harvesters_up_to_the_refineries_share_then_armed_units() {
        let mut world = base();
        world.spawn_building(P0, REFINERY, (9, 4)).expect("rock");
        let factory = world.spawn_building(P0, FACTORY, (4, 9)).expect("rock");
        let mut ai = Ai::new(P0, config(&[]));
        let commands = ai.think(&world);
        assert_eq!(queued(&commands), [Item::Unit(HARVESTER)]);
        let rally = commands.iter().find_map(|c| match c {
            Command::SetRally {
                producer, rally, ..
            } if *producer == factory => *rally,
            _ => None,
        });
        // The tile beside the factory nearest the gather point (9, 9).
        assert_eq!(rally, Some(FxVec::tile_center(6, 9)));

        let mut items = Vec::new();
        for _ in 0..200 {
            let commands = ai.think(&world);
            items.extend(queued(&commands));
            world.step(&commands);
        }
        let (h, u) = (Item::Unit(HARVESTER), Item::Unit(UNIT));
        assert_eq!(items[..4], [h, h, u, u]);
        let harvesters = world.units().iter().filter(|u| u.kind == HARVESTER).count();
        assert_eq!(harvesters, 2);
    }

    #[test]
    fn a_broke_factory_drops_what_it_cannot_finish_for_a_harvester() {
        let cost = rules()
            .unit(UNIT)
            .and_then(|t| t.recipe)
            .expect("made")
            .cost;
        // A unit in production at a factory, no harvesters, and `credits` at the start.
        let start = |credits: u32| {
            let mut world = base();
            world.set_credits(P0, credits);
            world.spawn_building(P0, REFINERY, (9, 4)).expect("rock");
            let factory = world.spawn_building(P0, FACTORY, (4, 9)).expect("rock");
            let queue = Command::Queue {
                player: P0,
                producer: factory,
                item: Item::Unit(UNIT),
            };
            world.step(&[queue]);
            (world, factory)
        };
        let cancel = |factory| Command::Cancel {
            player: P0,
            producer: factory,
            item: Item::Unit(UNIT),
        };
        // Able to pay for the rest: it waits.
        let (world, factory) = start(cost);
        let commands = Ai::new(P0, config(&[])).think(&world);
        assert!(!commands.contains(&cancel(factory)), "{commands:?}");
        assert_eq!(queued(&commands), []);
        // Half paid and out of credits: it cancels and makes a harvester.
        let (mut world, factory) = start(cost / 2);
        while world.credits(P0) > 0 {
            world.step(&[]);
        }
        let production = &world.building(factory).expect("built").production;
        assert_eq!(production.spent, cost / 2);
        let commands = Ai::new(P0, config(&[])).think(&world);
        assert!(commands.contains(&cancel(factory)), "{commands:?}");
        assert_eq!(queued(&commands), [Item::Unit(HARVESTER)]);
        world.step(&commands);
        let production = &world.building(factory).expect("built").production;
        assert_eq!(production.queue, [Item::Unit(HARVESTER)]);
        assert!(world.credits(P0) > 0, "the credits paid came back");
    }
}
