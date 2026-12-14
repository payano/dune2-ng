//! The AI's armed units at home: they defend the base and its harvesters or guard the gather
//! point, and leave as a wave once enough are there (see `wave`).

use alloc::vec::Vec;
use core::cmp::Reverse;

use super::Ai;
use super::strength::strength;
use super::tiles::{RALLY_SEARCH, in_field, is_open};
use super::wave::Wave;
use crate::base::building::Footprint;
use crate::command::{Command, Order};
use crate::fx::FxVec;
use crate::map::tile_distance_sq;
use crate::rules::PlayerId;
use crate::units::path::Distances;
use crate::world::{Unit, UnitId, World};

/// High ground counts only if the drive to it from the gather point it would replace is at
/// most this many times as far as it looks: not round the back of the plateau.
const HIGH_GROUND_DETOUR: i32 = 2;

impl Ai {
    /// Where units at home gather: the open tile in the `field` region
    /// ([`field_region`](super::tiles::field_region))
    /// nearest the point [`AiConfig::rally_distance`](super::AiConfig::rally_distance) tiles
    /// from `home` toward the map centre, within [`RALLY_SEARCH`] tiles of it; or the highest
    /// ground there ([`Ai::higher_ground`]).
    pub(super) fn gather_point(
        &self,
        world: &World,
        home: (i32, i32),
        field: Option<u32>,
    ) -> Option<(i32, i32)> {
        let map = world.map();
        let mid = (map.width() / 2, map.height() / 2);
        let (dx, dy) = (mid.0 - home.0, mid.1 - home.1);
        let len = (dx * dx + dy * dy).isqrt().max(1);
        let d = self.config.rally_distance;
        let point = (home.0 + dx * d / len, home.1 + dy * d / len);
        (-RALLY_SEARCH..=RALLY_SEARCH)
            .flat_map(|dy| {
                (-RALLY_SEARCH..=RALLY_SEARCH).map(move |dx| (point.0 + dx, point.1 + dy))
            })
            .filter(|&(x, y)| in_field(world, field, x, y))
            .min_by_key(|&t| (tile_distance_sq(t, point), t.1, t.0))
            .map(|point| self.higher_ground(world, point))
    }

    /// The open tile on the highest level within
    /// [`AiConfig::high_ground_search`](super::AiConfig::high_ground_search) tiles of `point`,
    /// nearest it, that is no long detour away ([`HIGH_GROUND_DETOUR`]); `point` itself if
    /// none is higher.
    fn higher_ground(&self, world: &World, point: (i32, i32)) -> (i32, i32) {
        let map = world.map();
        let radius = self.config.high_ground_search;
        let level = map.level_at(point.0, point.1);
        let mut higher: Vec<(i32, i32)> = (-radius..=radius)
            .flat_map(|dy| (-radius..=radius).map(move |dx| (point.0 + dx, point.1 + dy)))
            .filter(|&t| tile_distance_sq(t, point) <= radius * radius)
            .filter(|&(x, y)| is_open(world, x, y) && map.level_at(x, y) > level)
            .collect();
        if higher.is_empty() {
            return point;
        }
        higher.sort_by_key(|&t| {
            (
                Reverse(map.level_at(t.0, t.1)),
                tile_distance_sq(t, point),
                t.1,
                t.0,
            )
        });
        let drive = Distances::within(map, point, HIGH_GROUND_DETOUR * (radius + 1));
        let near = |&t: &(i32, i32)| {
            (drive.tiles(t))
                .is_some_and(|d| d <= HIGH_GROUND_DETOUR * (tile_distance_sq(t, point).isqrt() + 1))
        };
        higher.into_iter().find(near).unwrap_or(point)
    }

    /// Defence, the scout and the waves.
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
        for wave in &mut self.waves {
            (wave.units).retain(|id| armed.binary_search_by_key(id, |u| u.id).is_ok());
        }
        let in_wave = |ai: &Ai, id| (ai.waves.iter()).any(|w| w.units.binary_search(&id).is_ok());
        let mut at_home: Vec<&Unit> = armed;
        at_home.retain(|u| !in_wave(self, u.id));
        self.scout(world, &at_home, out);
        at_home.retain(|u| !self.is_scout(u.id));
        let gather = gather.unwrap_or(home);
        self.command_home(world, home, gather, &at_home, out);
        self.lead_waves(world, gather, out);
    }

    /// The units `at_home` attack an enemy near the base or a harvester; with none, idle ones
    /// guard the gather point, and once enough are there they leave as a wave.
    fn command_home(
        &mut self,
        world: &World,
        home: (i32, i32),
        gather: (i32, i32),
        at_home: &[&Unit],
        out: &mut Vec<Command>,
    ) {
        let me = self.player;
        if let Some(enemy) = self
            .base_threat(world, home)
            .or_else(|| self.harvester_threat(world, home, at_home))
        {
            let units = ids(at_home
                .iter()
                .copied()
                .filter(|u| matches!(u.order, None | Some(Order::Guard(_)))));
            order(out, me, units, Order::AttackMove(enemy));
            return;
        }
        let guard = Order::Guard(FxVec::tile_center(gather.0, gather.1));
        let idle = at_home.iter().copied().filter(|u| u.order.is_none());
        order(out, me, ids(idle), guard);
        // There: near the point, or as near as the crowd and the ground let it come.
        let r2 = self.config.muster_radius * self.config.muster_radius;
        let there = |u: &&Unit| {
            tile_distance_sq(u.pos.tile(), gather) <= r2
                || (u.order == Some(guard) && u.target.is_none())
        };
        let mustered = ids(at_home.iter().copied().filter(there));
        if !mustered.is_empty() && mustered.len() >= self.next_wave as usize {
            self.waves.push(Wave::new(mustered));
            self.next_wave = (self.next_wave + self.config.wave_growth).min(self.config.max_wave);
            self.waves_sent += 1;
        }
    }

    /// The enemy unit nearest `home` that the player sees within
    /// [`AiConfig::defence_radius`](super::AiConfig::defence_radius) of one of its buildings.
    fn base_threat(&self, world: &World, home: (i32, i32)) -> Option<FxVec> {
        let bases: Vec<(i32, i32)> = (self.own_buildings(world))
            .map(|b| Footprint::new(b.origin, b.size).middle_tile())
            .collect();
        self.enemy_near(world, home, &bases, self.config.defence_radius, false)
    }

    /// The armed enemy unit nearest `home` that the player sees within
    /// [`AiConfig::harvester_defence_radius`](super::AiConfig::harvester_defence_radius) of one
    /// of its harvesters, if the units `at_home` have at least
    /// [`AiConfig::engage_percent`](super::AiConfig::engage_percent) of the strength of the
    /// enemies known around it.
    fn harvester_threat(
        &self,
        world: &World,
        home: (i32, i32),
        at_home: &[&Unit],
    ) -> Option<FxVec> {
        let radius = self.config.harvester_defence_radius;
        if radius == 0 {
            return None;
        }
        let harvesters: Vec<(i32, i32)> = (self.own_units(world))
            .filter(|u| u.harvest.is_some())
            .map(|u| u.pos.tile())
            .collect();
        let enemy = self.enemy_near(world, home, &harvesters, radius, true)?;
        let theirs = self.enemy_strength(world, &[enemy.tile()], self.config.fight_radius);
        let ours = strength(world.rules(), at_home.iter().copied());
        (ours * 100 >= theirs * u64::from(self.config.engage_percent)).then_some(enemy)
    }

    /// The position of the enemy unit nearest `home`, that the player sees within
    /// `radius` tiles of one of `points`; only `armed` ones, if set.
    fn enemy_near(
        &self,
        world: &World,
        home: (i32, i32),
        points: &[(i32, i32)],
        radius: i32,
        armed: bool,
    ) -> Option<FxVec> {
        let me = self.player;
        world
            .units()
            .iter()
            .filter(|u| u.owner != me && world.sees(me, crate::Target::Unit(u.id)))
            .filter(|u| !armed || world.rules().unit_weapon(u.kind).is_some())
            .filter(|u| {
                (points.iter()).any(|&p| tile_distance_sq(p, u.pos.tile()) <= radius * radius)
            })
            .min_by_key(|u| (tile_distance_sq(home, u.pos.tile()), u.id))
            .map(|u| u.pos)
    }
}

/// Appends an order to `units` unless there are none.
pub(super) fn order(out: &mut Vec<Command>, player: PlayerId, units: Vec<UnitId>, order: Order) {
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
pub(super) fn ids<'a>(units: impl Iterator<Item = &'a Unit>) -> Vec<UnitId> {
    units.map(|u| u.id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Target;
    use crate::ai::AiConfig;
    use crate::ai::tests::{
        HARVESTER, P0, P1, POST, UNIT, YARD, base, config, orders, rock_map, rules,
    };
    use crate::map::Map;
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
        assert_eq!(
            ai.waves_sent(),
            0,
            "no wave leaves while the base is attacked"
        );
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
        assert_eq!(ai.waves_sent(), 1);
        assert_eq!(ai.waves[0].units, [a, b]);
        // The tile beside the post nearest the lead unit `a`.
        let goal = Order::AttackMove(FxVec::tile_center(13, 10));
        assert_eq!(orders(&commands).last(), Some(&(vec![a, b], goal)));
        // The next wave waits for more units.
        assert_eq!(ai.next_wave, 4);
    }

    #[test]
    fn a_wave_that_knows_no_enemy_explores_the_nearest_rock() {
        // Sand but for a patch of rock across the map, and one behind mountains.
        let mut map = Map::new(32, 32);
        for (x, y) in [(22, 10), (2, 30)] {
            map.set_terrain(x, y, crate::map::Terrain::Rock);
        }
        for i in 0..8 {
            map.set_terrain(i, 24, crate::map::Terrain::Mountain);
            map.set_terrain(8, 24 + i, crate::map::Terrain::Mountain);
        }
        let mut world = World::new(rules(), map, 1);
        let a = world.spawn_unit(P0, UNIT, FxVec::tile_center(3, 3));
        let mut ai = Ai::new(
            P0,
            AiConfig {
                first_wave: 1,
                ..config(&[])
            },
        );
        let commands = ai.think(&world);
        let rock = Order::AttackMove(FxVec::tile_center(22, 10));
        assert_eq!(orders(&commands).last(), Some(&(vec![a], rock)));
    }

    /// An armed enemy beside a harvester far from the yard, and the orders the units at home,
    /// `guards` of them, get.
    fn harvester_attacked(guards: i32) -> (FxVec, Vec<(Vec<UnitId>, Order)>) {
        let mut world = base();
        for i in 0..guards {
            world.spawn_unit(P0, UNIT, FxVec::tile_center(9 + i, 9));
        }
        world.spawn_unit(P0, HARVESTER, FxVec::tile_center(30, 5));
        let at = FxVec::tile_center(32, 5);
        world.spawn_unit(P1, UNIT, at);
        world.spawn_unit(P1, UNIT, FxVec::tile_center(33, 5));
        let mut ai = Ai::new(
            P0,
            AiConfig {
                harvester_defence_radius: 8,
                engage_percent: 100,
                ..config(&[])
            },
        );
        (at, orders(&ai.think(&world)))
    }

    #[test]
    fn units_at_home_protect_a_harvester_if_they_are_strong_enough() {
        let (at, orders) = harvester_attacked(2);
        assert_eq!(orders.len(), 1, "{orders:?}");
        assert_eq!(orders[0].1, Order::AttackMove(at));
        let (_, orders) = harvester_attacked(1);
        assert!(
            orders.iter().all(|(_, o)| matches!(o, Order::Guard(_))),
            "one stays home against two: {orders:?}"
        );
    }

    #[test]
    fn units_gather_on_high_ground_near_by() {
        // A ramp from x = 9 up to a plateau from x = 13; the gather point (9, 9) is at its foot.
        let mut map = rock_map(40, 40);
        for cy in 0..=40 {
            for cx in 10..=40 {
                let steps = u8::try_from(cx - 9).expect("small");
                map.set_corner_height(cx, cy, steps.min(Map::STEPS_PER_LEVEL));
            }
        }
        let mut world = World::new(rules(), map, 1);
        world.spawn_building(P0, YARD, (4, 4)).expect("rock");
        let gather = |high_ground_search| {
            let settings = AiConfig {
                high_ground_search,
                ..config(&[])
            };
            (Ai::new(P0, settings).gather_point(&world, (5, 5), None)).expect("open ground")
        };
        assert_eq!(gather(0), (9, 9));
        let (x, y) = gather(6);
        assert_eq!(world.map().level_at(x, y), 1, "({x}, {y})");
    }

    #[test]
    fn only_units_at_the_gather_point_leave_with_a_wave() {
        let mut world = base();
        let a = world.spawn_unit(P0, UNIT, FxVec::tile_center(9, 9));
        let b = world.spawn_unit(P0, UNIT, FxVec::tile_center(10, 9));
        world.spawn_unit(P0, UNIT, FxVec::tile_center(30, 30));
        let waves = |first_wave| {
            let settings = AiConfig {
                first_wave,
                ..config(&[])
            };
            let mut ai = Ai::new(P0, settings);
            let _ = ai.think(&world);
            ai.waves.into_iter().map(|w| w.units).collect::<Vec<_>>()
        };
        assert!(waves(3).is_empty(), "the third is far off");
        assert_eq!(waves(2), [[a, b]]);
    }

    #[test]
    fn units_gather_by_the_base_when_the_far_side_is_a_pocket() {
        // Mountains all round the far corner (34, 34), opposite the yard's middle.
        let mut map = rock_map(40, 40);
        for i in 20..40 {
            map.set_terrain(i, 20, crate::map::Terrain::Mountain);
            map.set_terrain(20, i, crate::map::Terrain::Mountain);
        }
        let mut world = World::new(rules(), map, 1);
        world.spawn_building(P0, YARD, (4, 4)).expect("rock");
        let a = world.spawn_unit(P0, UNIT, FxVec::tile_center(8, 9));
        let mut ai = Ai::new(
            P0,
            AiConfig {
                first_wave: 1,
                ..config(&[])
            },
        );
        let given = orders(&ai.think(&world));
        let gather = Order::Guard(FxVec::tile_center(9, 9));
        assert_eq!(given[0], ([a].to_vec(), gather), "not inside the yard");
        assert_eq!(ai.waves_sent(), 1);
    }
}
