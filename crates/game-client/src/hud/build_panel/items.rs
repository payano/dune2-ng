//! What the panel lists and what its buttons say and do: the items each producer shows, their
//! names, the notes of idle and locked buttons, and what a left click does.

use game_core::{BuildingId, Command, Item, Lock, PlayerId, Rules, World};

use super::super::display_name;
use crate::sim::LOCAL_PLAYER;

/// One section of the panel: a producer and the items it makes, in the rules' order.
pub type Layout = Vec<(BuildingId, Vec<Item>)>;

/// The local player's producers, by building id, with what each makes, then the walls it
/// lets them place. Of the base level upgrades only the next one is listed (none at the top
/// level): the ones reached and those beyond it would only fill the panel.
pub fn layout(world: &World, player: PlayerId) -> Layout {
    let rules = world.rules();
    let next = world.base_level(player).next();
    world
        .buildings()
        .iter()
        .filter(|b| b.owner == player)
        .map(|b| {
            let mut items = rules.made_at(b.kind);
            items.retain(|&item| !matches!(item, Item::BaseLevel(level) if level != next));
            items.extend(rules.walls_from(b.kind).into_iter().map(Item::Building));
            (b.id, items)
        })
        .filter(|(_, items)| !items.is_empty())
        .collect()
}

/// Whether `item` is a wall, placed straight from the panel instead of queued.
pub fn is_wall(rules: &Rules, item: Item) -> bool {
    matches!(item, Item::Building(kind) if rules.building(kind).is_some_and(|t| t.wall))
}

/// The name of `item`'s type, or of the upgrade it is.
pub fn item_name(rules: &Rules, item: Item) -> String {
    let name = match item {
        Item::Unit(kind) => rules.unit(kind).map(|t| t.name.as_str()),
        Item::Building(kind) => rules.building(kind).map(|t| t.name.as_str()),
        Item::BaseLevel(level) => return format!("Upgrade to base level {}", level.0),
    };
    display_name(name.unwrap_or("?"))
}

/// What an idle building's button says about its power: `+100 power`, `-30 power`, or nothing.
pub fn power_note(rules: &Rules, item: Item) -> String {
    match item {
        Item::Building(kind) => match rules.building(kind).map_or(0, |t| t.power) {
            0 => String::new(),
            p if p > 0 => format!("+{p} power"),
            p => format!("{p} power"),
        },
        Item::Unit(_) | Item::BaseLevel(_) => String::new(),
    }
}

/// Why `item`'s button at `producer` is greyed out, if it is: the player's [`World::lock`],
/// except that a level upgrade underway at this very producer is not locked here, so its
/// button shows its progress like any queued item.
pub fn shown_lock(
    world: &World,
    player: PlayerId,
    producer: BuildingId,
    item: Item,
) -> Option<Lock> {
    match world.lock(player, item)? {
        Lock::Underway
            if world
                .building(producer)
                .is_some_and(|b| b.production.queue.contains(&item)) =>
        {
            None
        }
        lock => Some(lock),
    }
}

/// What a locked button says instead of its status: `needs base level 2`, `needs a Refinery`.
pub fn lock_note(rules: &Rules, lock: Lock) -> String {
    match lock {
        Lock::NeedsBase(level) => format!("needs base level {}", level.0),
        Lock::NeedsBuilding(kind) => {
            let name = display_name(rules.building(kind).map_or("?", |t| t.name.as_str()));
            format!("needs {} {name}", article(&name))
        }
        Lock::Reached => "reached".into(),
        Lock::Underway => "upgrade under way".into(),
    }
}

/// `an` before a vowel, else `a`.
fn article(word: &str) -> &'static str {
    let vowel = word
        .chars()
        .next()
        .is_some_and(|c| "AEIOUaeiou".contains(c));
    if vowel { "an" } else { "a" }
}

/// What a left click on a production button does: see [`left_click`].
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Start placing this ready building.
    Place(game_core::BuildingKind),
    /// Send this command.
    Send(Command),
    /// Nothing: the item is locked.
    Nothing,
}

/// What a left click on `item`'s button at `producer` does: a wall, or the building that is
/// ready there, starts placing it; a locked item (including a level upgrade already underway)
/// does nothing; anything else is queued for the local player.
pub fn left_click(world: &World, producer: BuildingId, item: Item) -> Action {
    let ready = world
        .building(producer)
        .and_then(|b| b.production.ready_building(world.rules()));
    match item {
        Item::Building(kind) if ready == Some(kind) || is_wall(world.rules(), item) => {
            Action::Place(kind)
        }
        _ if world.lock(LOCAL_PLAYER, item).is_some() => Action::Nothing,
        _ => Action::Send(Command::Queue {
            player: LOCAL_PLAYER,
            producer,
            item,
        }),
    }
}

#[cfg(test)]
mod tests {
    use game_core::{BaseLevel, Power, UnitKind};

    use super::super::tests::{world, yard_with_level_buildings};
    use super::*;

    #[test]
    fn the_layout_lists_the_local_producers_and_their_items() {
        let world = world();
        let rules = world.rules();
        let layout = layout(&world, LOCAL_PLAYER);
        assert_eq!(layout.len(), 1, "the yard; the other player's is not shown");
        assert_eq!(layout[0].0, BuildingId(0));
        let names: Vec<_> = layout[0].1.iter().map(|&i| item_name(rules, i)).collect();
        assert_eq!(
            names,
            [
                "Refinery",
                "Power plant",
                "Factory",
                "Gun turret",
                "Upgrade to base level 2",
                "Wall"
            ]
        );
    }

    #[test]
    fn only_the_next_base_level_is_listed() {
        let mut world = yard_with_level_buildings();
        let levels = |w: &World| -> Vec<Item> {
            let layout = layout(w, LOCAL_PLAYER);
            let yard = layout.iter().find(|(id, _)| *id == BuildingId(0)).unwrap();
            (yard.1.iter().copied())
                .filter(|i| matches!(i, Item::BaseLevel(_)))
                .collect()
        };
        assert_eq!(levels(&world), [Item::BaseLevel(BaseLevel(2))]);
        let top = world.rules().top_base_level();
        let mut level = BaseLevel::FIRST;
        while level < top {
            let next = level.next();
            world.step(&[Command::Queue {
                player: LOCAL_PLAYER,
                producer: BuildingId(0),
                item: Item::BaseLevel(next),
            }]);
            while world.base_level(LOCAL_PLAYER) < next {
                assert_eq!(levels(&world), [Item::BaseLevel(next)], "while underway");
                world.step(&[]);
            }
            level = next;
        }
        assert_eq!(levels(&world), [], "none at the top level");
    }

    #[test]
    fn locked_items_say_why() {
        let world = world();
        let rules = world.rules();
        let yard = BuildingId(0);
        let upgrade = Item::BaseLevel(BaseLevel(2));
        let refinery = rules.building_kind("refinery").unwrap();
        assert_eq!(
            shown_lock(&world, LOCAL_PLAYER, yard, upgrade),
            Some(Lock::NeedsBuilding(refinery))
        );
        assert_eq!(
            lock_note(rules, Lock::NeedsBuilding(refinery)),
            "needs a Refinery"
        );
        assert_eq!(
            lock_note(rules, Lock::NeedsBase(BaseLevel(2))),
            "needs base level 2"
        );
        let plant = rules.building_kind("power_plant").unwrap();
        assert_eq!(
            shown_lock(&world, LOCAL_PLAYER, yard, Item::Building(plant)),
            None
        );
        assert_eq!(article("Ore silo"), "an");
    }

    #[test]
    fn an_upgrade_underway_shows_its_progress_where_it_is_made() {
        let mut world = yard_with_level_buildings();
        let upgrade = Item::BaseLevel(BaseLevel(2));
        world.step(&[Command::Queue {
            player: LOCAL_PLAYER,
            producer: BuildingId(0),
            item: upgrade,
        }]);
        assert_eq!(world.lock(LOCAL_PLAYER, upgrade), Some(Lock::Underway));
        assert_eq!(
            shown_lock(&world, LOCAL_PLAYER, BuildingId(0), upgrade),
            None
        );
        assert_eq!(
            left_click(&world, BuildingId(0), upgrade),
            Action::Nothing,
            "a second one is not queued"
        );
    }

    #[test]
    fn a_left_click_on_a_locked_item_does_nothing() {
        let world = world();
        let upgrade = Item::BaseLevel(BaseLevel(2));
        assert_eq!(left_click(&world, BuildingId(0), upgrade), Action::Nothing);
        let lancer = Item::Unit(world.rules().unit_kind("lancer").unwrap());
        assert_eq!(left_click(&world, BuildingId(0), lancer), Action::Nothing);
    }

    #[test]
    fn the_wall_button_starts_placing_at_once() {
        let world = world();
        let wall = world.rules().building_kind("wall").unwrap();
        assert!(is_wall(world.rules(), Item::Building(wall)));
        assert_eq!(
            left_click(&world, BuildingId(0), Item::Building(wall)),
            Action::Place(wall)
        );
        let plant = world.rules().building_kind("power_plant").unwrap();
        assert!(!is_wall(world.rules(), Item::Building(plant)));
        assert!(matches!(
            left_click(&world, BuildingId(0), Item::Building(plant)),
            Action::Send(Command::Queue { .. })
        ));
    }

    #[test]
    fn idle_buildings_show_their_power() {
        let world = world();
        let rules = world.rules();
        let kind = |name| Item::Building(rules.building_kind(name).unwrap());
        assert_eq!(power_note(rules, kind("power_plant")), "+100 power");
        assert_eq!(power_note(rules, kind("factory")), "-30 power");
        assert_eq!(power_note(rules, Item::Unit(UnitKind(0))), "");
        assert_eq!(power_note(rules, Item::BaseLevel(BaseLevel(2))), "");
        assert_eq!(
            world.power(LOCAL_PLAYER),
            Power {
                supplied: 20,
                used: 0
            }
        );
    }
}
