//! The AI's armed units: those at home defend the base or guard the gather point, and leave
//! as a wave once there are enough; the wave hunts the enemy until it is destroyed.

use alloc::vec::Vec;

use super::Ai;
use super::tiles::{RALLY_SEARCH, centre, dist2, in_field, is_open, isqrt};
use super::tiles::{nearest_open, opposite, ring};
use crate::command::{Command, Order};
use crate::fx::FxVec;
use crate::rules::PlayerId;
use crate::world::{Unit, UnitId, World};

/// A wave's goal moves this many tiles before the wave is sent to the new one.
const REGOAL_TILES: i32 = 3;

/// With the far side explored, the wave seeks unexplored ground on a grid of this pitch,
/// in tiles.
const EXPLORE_STEP: i32 = 4;

/// How far around the point opposite the base an open tile to explore is sought, in tiles.
const EXPLORE_SEARCH: i32 = 6;

impl Ai {
    /// Where units at home gather: the open tile in the `field` region
    /// ([`field_region`](super::tiles::field_region))
    /// nearest the point [`AiConfig::rally_distance`](super::AiConfig::rally_distance) tiles
    /// from `home` toward the map centre, within [`RALLY_SEARCH`] tiles of it.
    pub(super) fn gather_point(
        &self,
        world: &World,
        home: (i32, i32),
        field: Option<u32>,
    ) -> Option<(i32, i32)> {
        let map = world.map();
        let mid = (map.width() / 2, map.height() / 2);
        let (dx, dy) = (mid.0 - home.0, mid.1 - home.1);
        let len = isqrt(dx * dx + dy * dy).max(1);
        let d = self.config.rally_distance;
        let point = (home.0 + dx * d / len, home.1 + dy * d / len);
        (-RALLY_SEARCH..=RALLY_SEARCH)
            .flat_map(|dy| {
                (-RALLY_SEARCH..=RALLY_SEARCH).map(move |dx| (point.0 + dx, point.1 + dy))
            })
            .filter(|&(x, y)| in_field(world, field, x, y))
            .min_by_key(|&t| (dist2(t, point), t.1, t.0))
    }

    /// Defence, waves and the wave's goal.
    pub(super) fn command_army(
        &mut self,
        world: &World,
        home: (i32, i32),
        gather: Option<(i32, i32)>,
        out: &mut Vec<Command>,
    ) {
        let rules = world.rules();
        let armed: Vec<&Unit> = self
            .own_units(world)
            .filter(|u| rules.unit_weapon(u.kind).is_some())
            .collect();
        self.wave
            .retain(|id| armed.binary_search_by_key(id, |u| u.id).is_ok());
        let at_home: Vec<&Unit> = armed
            .iter()
            .copied()
            .filter(|u| self.wave.binary_search(&u.id).is_err())
            .collect();
        self.command_home(world, home, gather, &at_home, out);
        self.lead_wave(world, home, out);
    }

    /// The units `at_home` attack an enemy near the base; with none, idle ones guard the
    /// gather point, and once there are enough they all leave as a wave.
    fn command_home(
        &mut self,
        world: &World,
        home: (i32, i32),
        gather: Option<(i32, i32)>,
        at_home: &[&Unit],
        out: &mut Vec<Command>,
    ) {
        let me = self.player;
        if let Some(enemy) = self.threat(world, home) {
            let units = ids(at_home
                .iter()
                .copied()
                .filter(|u| matches!(u.order, None | Some(Order::Guard(_)))));
            order(out, me, units, Order::AttackMove(enemy));
            return;
        }
        let (gx, gy) = gather.unwrap_or(home);
        let guard = FxVec::tile_center(gx, gy);
        order(
            out,
            me,
            ids(at_home.iter().copied().filter(|u| u.order.is_none())),
            Order::Guard(guard),
        );
        if at_home.len() >= self.next_wave as usize {
            self.wave.extend(at_home.iter().map(|u| u.id));
            self.wave.sort_unstable();
            self.next_wave = (self.next_wave + self.config.wave_growth).min(self.config.max_wave);
            self.goal = None;
            self.waves += 1;
        }
    }

    /// Sends the whole wave to its goal when the goal has moved, else its idle units.
    fn lead_wave(&mut self, world: &World, home: (i32, i32), out: &mut Vec<Command>) {
        let Some(lead) = self.wave.first().and_then(|&id| world.unit(id)) else {
            return;
        };
        let lead = lead.pos.tile();
        let goal = self.wave_goal(world, home, lead);
        let moved = match (self.goal, goal) {
            (Some(a), Some(b)) => dist2(a, b) > REGOAL_TILES * REGOAL_TILES,
            (None, Some(_)) => true,
            _ => false,
        };
        let Some((gx, gy)) = goal else {
            return;
        };
        let target = Order::AttackMove(FxVec::tile_center(gx, gy));
        let units = if moved {
            self.goal = goal;
            self.wave.clone()
        } else {
            ids(self
                .wave
                .iter()
                .filter_map(|&id| world.unit(id))
                .filter(|u| u.order.is_none()))
        };
        order(out, self.player, units, target);
    }

    /// The position of the enemy unit nearest `home` that the player sees within
    /// [`AiConfig::defence_radius`](super::AiConfig::defence_radius) of one of its buildings.
    fn threat(&self, world: &World, home: (i32, i32)) -> Option<FxVec> {
        let me = self.player;
        let r2 = self.config.defence_radius * self.config.defence_radius;
        let bases: Vec<(i32, i32)> = self.own_buildings(world).map(centre).collect();
        world
            .units()
            .iter()
            .filter(|u| u.owner != me && world.sees(me, crate::Target::Unit(u.id)))
            .filter(|u| bases.iter().any(|&b| dist2(b, u.pos.tile()) <= r2))
            .min_by_key(|u| (dist2(home, u.pos.tile()), u.id))
            .map(|u| u.pos)
    }

    /// Where the wave heads (see the module docs): a passable tile.
    fn wave_goal(&self, world: &World, home: (i32, i32), lead: (i32, i32)) -> Option<(i32, i32)> {
        let me = self.player;
        let map = world.map();
        let vision = world.vision(me)?;
        let building = vision
            .remembered()
            .iter()
            .filter(|r| r.owner != me)
            .filter(|r| world.rules().building(r.kind).is_some_and(|t| !t.wall))
            .filter_map(|r| {
                let ring = ring(r.origin, r.size).filter(|&(x, y)| is_open(world, x, y));
                ring.min_by_key(|&t| (dist2(t, lead), t.1, t.0))
            })
            .min_by_key(|&t| (dist2(t, lead), t.1, t.0));
        if building.is_some() {
            return building;
        }
        let unit = world
            .units()
            .iter()
            .filter(|u| u.owner != me && world.sees(me, crate::Target::Unit(u.id)))
            .min_by_key(|u| (dist2(u.pos.tile(), lead), u.id))
            .map(|u| u.pos.tile());
        if unit.is_some() {
            return unit;
        }
        let opposite = opposite(world, home);
        if !vision.is_explored(opposite.0, opposite.1) {
            return nearest_open(world, opposite, EXPLORE_SEARCH);
        }
        let step = EXPLORE_STEP;
        (0..map.height() / step)
            .flat_map(|j| {
                (0..map.width() / step).map(move |i| (i * step + step / 2, j * step + step / 2))
            })
            .filter(|&(x, y)| !vision.is_explored(x, y) && is_open(world, x, y))
            .min_by_key(|&t| (dist2(t, opposite), t.1, t.0))
    }
}

/// Appends an order to `units` unless there are none.
fn order(out: &mut Vec<Command>, player: PlayerId, units: Vec<UnitId>, order: Order) {
    if !units.is_empty() {
        out.push(Command::Order {
            player,
            units,
            order,
            queue: false,
        });
    }
}

/// The ids of `units`, in order.
fn ids<'a>(units: impl Iterator<Item = &'a Unit>) -> Vec<UnitId> {
    units.map(|u| u.id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Target;
    use crate::ai::AiConfig;
    use crate::ai::tests::{P0, P1, POST, UNIT, base, config, orders, rock_map, rules};
    use alloc::vec;

    #[test]
    fn units_at_home_attack_enemies_near_the_base() {
        let mut world = base();
        let a = world.spawn_unit(P0, UNIT, FxVec::tile_center(10, 10));
        let b = world.spawn_unit(P0, UNIT, FxVec::tile_center(11, 10));
        // In the yard's sight (4 tiles from its middle).
        let enemy = world.spawn_unit(P1, UNIT, FxVec::tile_center(5, 1));
        assert!(world.sees(P0, Target::Unit(enemy)));
        let mut ai = Ai::new(P0, config(&[]));
        let at = world.unit(enemy).expect("spawned").pos;
        assert_eq!(
            orders(&ai.think(&world)),
            [(vec![a, b], Order::AttackMove(at))]
        );
        assert_eq!(ai.waves(), 0, "no wave leaves while the base is attacked");
    }

    #[test]
    fn idle_units_at_home_guard_the_gather_point() {
        let mut world = base();
        let a = world.spawn_unit(P0, UNIT, FxVec::tile_center(5, 9));
        let mut ai = Ai::new(P0, config(&[]));
        // 6 tiles from the base centre (5, 5) toward the map centre (20, 20).
        let gather = FxVec::tile_center(9, 9);
        assert_eq!(orders(&ai.think(&world)), [(vec![a], Order::Guard(gather))]);
    }

    #[test]
    fn a_wave_leaves_once_enough_units_are_home_and_heads_for_a_seen_building() {
        let mut world = World::new(rules(), rock_map(40, 40), 1);
        let a = world.spawn_unit(P0, UNIT, FxVec::tile_center(10, 10));
        let b = world.spawn_unit(P0, UNIT, FxVec::tile_center(10, 11));
        world.spawn_building(P1, POST, (14, 10)).expect("rock");
        let mut ai = Ai::new(
            P0,
            AiConfig {
                first_wave: 2,
                ..config(&[])
            },
        );
        world.step(&[]);
        let commands = ai.think(&world);
        assert_eq!(ai.waves(), 1);
        assert_eq!(ai.wave(), [a, b]);
        // The tile beside the post nearest the lead unit `a`.
        let goal = Order::AttackMove(FxVec::tile_center(13, 10));
        assert_eq!(orders(&commands).last(), Some(&(vec![a, b], goal)));
        // The next wave waits for more units.
        assert_eq!(ai.next_wave, 4);
    }

    #[test]
    fn a_wave_that_knows_no_enemy_explores_the_far_side() {
        let mut world = World::new(rules(), rock_map(32, 32), 1);
        let a = world.spawn_unit(P0, UNIT, FxVec::tile_center(3, 3));
        let mut ai = Ai::new(
            P0,
            AiConfig {
                first_wave: 1,
                ..config(&[])
            },
        );
        let commands = ai.think(&world);
        let far = Order::AttackMove(FxVec::tile_center(28, 28));
        assert_eq!(orders(&commands).last(), Some(&(vec![a], far)));
    }
}
