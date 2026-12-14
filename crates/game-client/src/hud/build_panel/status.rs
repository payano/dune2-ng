//! The state of an item in its producer's queue, as its button shows it.

use game_core::{Item, Production, Rules};

/// What a production button shows: see [`status`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Not queued.
    Idle,
    /// `count` queued, none in production.
    Queued { count: usize },
    /// In production, `percent` done, with `count` queued in all (it included); `waiting`
    /// when the next tick cannot be paid for, `low_power` when its owner is short of power.
    Building {
        count: usize,
        percent: u32,
        waiting: bool,
        low_power: bool,
    },
    /// A finished building waiting to be placed; `count` queued in all (it included).
    Ready { count: usize },
}

/// What `item`'s button shows, from `production`, the queue of a producer whose owner has
/// `credits` and is short of power when `low_power`.
pub fn status(
    rules: &Rules,
    production: &Production,
    item: Item,
    credits: u32,
    low_power: bool,
) -> Status {
    let count = production.queue.iter().filter(|&&i| i == item).count();
    match production.head(rules) {
        Some((head, recipe)) if head == item => {
            if production.progress >= recipe.ticks {
                if matches!(item, Item::Building(_)) {
                    return Status::Ready { count };
                }
                // A unit waiting for room to roll out.
                return Status::Building {
                    count,
                    percent: 100,
                    waiting: false,
                    low_power: false,
                };
            }
            let percent = production.progress * 100 / recipe.ticks;
            let due =
                game_core::base::production::due(recipe, production.progress, production.spent);
            Status::Building {
                count,
                percent,
                waiting: credits < due,
                low_power,
            }
        }
        _ if count > 0 => Status::Queued { count },
        _ => Status::Idle,
    }
}

impl Status {
    /// The button's status line.
    pub fn text(self) -> String {
        match self {
            Status::Idle => String::new(),
            Status::Queued { count } => format!("queued {count}"),
            Status::Building {
                count,
                percent,
                waiting,
                low_power,
            } => {
                let more = if count > 1 {
                    format!("  +{}", count - 1)
                } else {
                    String::new()
                };
                let note = if waiting {
                    " (no credits)"
                } else if low_power {
                    " (low power)"
                } else {
                    ""
                };
                format!("{percent}%{note}{more}")
            }
            Status::Ready { count } => {
                if count > 1 {
                    format!("READY  +{}", count - 1)
                } else {
                    "READY".into()
                }
            }
        }
    }

    /// Progress bar fill, 0 to 1.
    pub fn fill(self) -> f32 {
        match self {
            #[expect(clippy::cast_precision_loss, reason = "a percentage")]
            Status::Building { percent, .. } => percent as f32 / 100.0,
            Status::Ready { .. } => 1.0,
            _ => 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use game_core::{BaseLevel, BuildingId, BuildingKind, Command, UnitKind, World};

    use super::super::items::{Action, left_click};
    use super::super::tests::{world, yard_with_level_buildings};
    use super::*;
    use crate::sim::LOCAL_PLAYER;

    #[test]
    fn status_follows_the_queue() {
        let mut world = world();
        let rules = world.rules().clone();
        let plant = Item::Building(rules.building_kind("power_plant").unwrap());
        let refinery = Item::Building(rules.building_kind("refinery").unwrap());
        let yard = BuildingId(0);
        let production = |w: &World| w.building(yard).unwrap().production.clone();
        assert_eq!(
            status(&rules, &production(&world), plant, 5000, false),
            Status::Idle
        );
        let queue = |item| Command::Queue {
            player: LOCAL_PLAYER,
            producer: yard,
            item,
        };
        world.step(&[queue(plant), queue(refinery), queue(plant)]);
        let p = production(&world);
        let ticks = rules.recipe(plant).unwrap().ticks;
        let in_production = status(&rules, &p, plant, 5000, false);
        assert_eq!(
            in_production,
            Status::Building {
                count: 2,
                percent: 100 / ticks,
                waiting: false,
                low_power: false,
            }
        );
        assert_eq!(in_production.text(), format!("{}%  +1", 100 / ticks));
        let slowed = status(&rules, &p, plant, 5000, true);
        assert_eq!(slowed.text(), format!("{}% (low power)  +1", 100 / ticks));
        assert_eq!(
            status(&rules, &p, refinery, 5000, false),
            Status::Queued { count: 1 }
        );
        assert!(matches!(
            status(&rules, &p, plant, 0, false),
            Status::Building { waiting: true, .. }
        ));
        for _ in 0..ticks {
            world.step(&[]);
        }
        let ready = status(&rules, &production(&world), plant, 5000, false);
        assert_eq!(ready, Status::Ready { count: 2 });
        assert_eq!(ready.text(), "READY  +1");
        assert!((ready.fill() - 1.0).abs() < f32::EPSILON);

        // A left click on the ready building places it; on anything else it queues.
        let BuildingKind(_) = match left_click(&world, yard, plant) {
            Action::Place(kind) => kind,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            left_click(&world, yard, refinery),
            Action::Send(queue(refinery))
        );
        let tank = Item::Unit(UnitKind(0));
        assert_eq!(left_click(&world, yard, tank), Action::Send(queue(tank)));
    }

    #[test]
    fn a_level_upgrade_shows_its_progress() {
        let mut world = yard_with_level_buildings();
        let rules = world.rules().clone();
        let upgrade = Item::BaseLevel(BaseLevel(2));
        world.step(&[Command::Queue {
            player: LOCAL_PLAYER,
            producer: BuildingId(0),
            item: upgrade,
        }]);
        let ticks = rules.recipe(upgrade).unwrap().ticks;
        let production = &world.building(BuildingId(0)).unwrap().production;
        assert_eq!(
            status(&rules, production, upgrade, 5000, false),
            Status::Building {
                count: 1,
                percent: 100 / ticks,
                waiting: false,
                low_power: false,
            }
        );
    }
}
