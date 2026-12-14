//! How strong armed units and buildings are, as the AI weighs a fight: their price in credits,
//! less the share of their health they have lost.

use super::Ai;
use crate::Target;
use crate::base::building::Footprint;
use crate::map::tile_distance_sq;
use crate::map::vision::Remembered;
use crate::rules::{Recipe, Rules};
use crate::world::{Unit, World};

/// The strength of the armed ones among `units`.
pub(super) fn strength<'a>(rules: &Rules, units: impl Iterator<Item = &'a Unit>) -> u64 {
    units
        .filter(|u| rules.unit_weapon(u.kind).is_some())
        .filter_map(|u| rules.unit(u.kind).map(|t| (u, t)))
        .map(|(u, t)| share(price(t.recipe, t.health), u.health, t.health))
        .sum()
}

/// The strength of a building the player remembers: 0 if it is unarmed, its whole price while
/// its health is out of sight.
pub(super) fn turret_strength(rules: &Rules, r: &Remembered) -> u64 {
    match rules.building(r.kind) {
        Some(t) if t.weapon.is_some() => price(t.recipe, t.health),
        _ => 0,
    }
}

/// The price of a type, or its health if it cannot be made.
fn price(recipe: Option<Recipe>, health: u32) -> u64 {
    u64::from(recipe.map_or(health, |r| r.cost))
}

fn share(price: u64, health: u32, full: u32) -> u64 {
    price * u64::from(health) / u64::from(full.max(1))
}

impl Ai {
    /// The strength of the enemies the player knows of within `radius` tiles of one of
    /// `points`: armed units in sight and armed buildings seen.
    pub(super) fn enemy_strength(&self, world: &World, points: &[(i32, i32)], radius: i32) -> u64 {
        let me = self.player;
        let rules = world.rules();
        let near = |t: (i32, i32)| {
            points
                .iter()
                .any(|&p| tile_distance_sq(p, t) <= radius * radius)
        };
        let units = strength(
            rules,
            world
                .units()
                .iter()
                .filter(|u| u.owner != me && near(u.pos.tile()))
                .filter(|u| world.sees(me, Target::Unit(u.id))),
        );
        let turrets: u64 = world.vision(me).map_or(0, |v| {
            (v.remembered().iter())
                .filter(|r| r.owner != me && near(Footprint::new(r.origin, r.size).middle_tile()))
                .map(|r| turret_strength(rules, r))
                .sum()
        });
        units + turrets
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::tests::{HARVESTER, P0, P1, UNIT, config, rock_map, rules};
    use crate::fx::FxVec;

    #[test]
    fn strength_is_the_price_of_the_armed_less_lost_health() {
        let rules = rules();
        let price = u64::from(rules.unit(UNIT).and_then(|t| t.recipe).expect("made").cost);
        let mut world = World::new(rules, rock_map(40, 40), 1);
        let a = world.spawn_unit(P0, UNIT, FxVec::tile_center(5, 5));
        world.spawn_unit(P0, HARVESTER, FxVec::tile_center(6, 5));
        assert_eq!(strength(world.rules(), world.units().iter()), price);
        let full = world.unit(a).expect("spawned").health;
        world.unit_mut(a).expect("spawned").health = full / 2;
        let half = strength(world.rules(), world.units().iter());
        assert!(half * 2 <= price && half * 2 + 2 >= price, "{half}");
    }

    #[test]
    fn only_enemies_in_sight_count() {
        let mut world = World::new(rules(), rock_map(40, 40), 1);
        world.spawn_unit(P0, UNIT, FxVec::tile_center(5, 5));
        world.spawn_unit(P1, UNIT, FxVec::tile_center(8, 5));
        world.spawn_unit(P1, UNIT, FxVec::tile_center(20, 5));
        let ai = Ai::new(P0, config(&[]));
        let one = strength(world.rules(), world.units()[1..2].iter());
        assert_eq!(ai.enemy_strength(&world, &[(5, 5)], 40), one);
        assert_eq!(ai.enemy_strength(&world, &[(5, 5)], 2), 0, "too far");
    }
}
