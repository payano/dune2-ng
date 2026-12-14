//! The AI's attack waves: each picks what it goes for, keeps together on the way, and pulls
//! back from a fight it is clearly losing.

use alloc::vec::Vec;

use super::Ai;
use super::army::{ids, order};
use super::strength::strength;
use super::tiles::in_field;
use crate::Target;
use crate::base::building::BuildingId;
use crate::command::{Command, Order};
use crate::fx::FxVec;
use crate::map::Terrain;
use crate::map::tile_distance_sq;
use crate::units::path::Distances;
use crate::world::{TICKS_PER_SECOND, Unit, UnitId, World};

/// A wave's goal moves this many tiles before the wave is sent to the new one.
const REGOAL_TILES: i32 = 3;

/// How often a wave under way looks for a better target than the one it has, in ticks.
const RETARGET_TICKS: u64 = 10 * TICKS_PER_SECOND as u64;

/// The AI seeks unexplored ground on a grid of this pitch, in tiles.
const EXPLORE_STEP: i32 = 4;

/// What a wave goes for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Aim {
    /// An enemy building the player remembers.
    Building(BuildingId),
    /// An enemy unit in sight.
    Unit(UnitId),
    /// Ground to explore: no enemy is known.
    Explore,
}

/// Where a wave is heading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Goal {
    aim: Aim,
    /// Where it was last sent: an open tile.
    pub(super) tile: (i32, i32),
    /// How far every tile is from there: how far along each unit is.
    drive: Distances,
}

impl Goal {
    /// How many tiles of driving each of `units` is ahead of the wave's rear: the unit with a
    /// quarter of the wave behind it, so one straggler holds up nobody. 0 for a unit the goal
    /// cannot be reached from.
    fn ahead(&self, units: &[&Unit]) -> Vec<i32> {
        let left: Vec<Option<i32>> = (units.iter())
            .map(|u| self.drive.tiles(u.pos.tile()))
            .collect();
        let mut sorted: Vec<i32> = left.iter().flatten().copied().collect();
        sorted.sort_unstable();
        let rear = match sorted.len() {
            0 => 0,
            n => sorted[(n - 1) * 3 / 4],
        };
        left.into_iter()
            .map(|d| d.map_or(0, |d| rear - d))
            .collect()
    }
}

/// An attack wave under way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Wave {
    /// Its units, by id.
    pub(super) units: Vec<UnitId>,
    pub(super) goal: Option<Goal>,
    /// The tick from which it looks for a better target.
    retarget: u64,
}

impl Wave {
    /// A wave of `units` (sorted by id) that has no goal yet.
    pub(super) fn new(units: Vec<UnitId>) -> Wave {
        Wave {
            units,
            goal: None,
            retarget: 0,
        }
    }
}

impl Ai {
    /// Leads every wave: one that is losing goes back to `gather` and is a wave no more, the
    /// others go on.
    pub(super) fn lead_waves(&mut self, world: &World, gather: (i32, i32), out: &mut Vec<Command>) {
        for mut wave in core::mem::take(&mut self.waves) {
            let units: Vec<&Unit> = wave.units.iter().filter_map(|&u| world.unit(u)).collect();
            if units.is_empty() {
                continue;
            }
            if self.is_losing(world, &units) {
                let back = FxVec::tile_center(gather.0, gather.1);
                order(out, self.player, wave.units, Order::Move(back));
                continue;
            }
            self.lead(world, &mut wave, &units, out);
            self.waves.push(wave);
        }
    }

    /// Whether the enemies near `units` are stronger than them by more than
    /// [`AiConfig::retreat_percent`](super::AiConfig::retreat_percent).
    fn is_losing(&self, world: &World, units: &[&Unit]) -> bool {
        let percent = u64::from(self.config.retreat_percent);
        if percent == 0 {
            return false;
        }
        let points: Vec<(i32, i32)> = units.iter().map(|u| u.pos.tile()).collect();
        let theirs = self.enemy_strength(world, &points, self.config.fight_radius);
        let ours = strength(world.rules(), units.iter().copied());
        theirs * 100 > ours * percent
    }

    /// Sends the whole wave to its goal when that has moved; else its idle units and those
    /// that waited long enough, while those too far ahead wait.
    fn lead(&self, world: &World, wave: &mut Wave, units: &[&Unit], out: &mut Vec<Command>) {
        let lead = units[0].pos.tile();
        let Some((aim, tile)) = self.wave_goal(world, wave, lead) else {
            return;
        };
        let moved = (wave.goal.as_ref())
            .is_none_or(|g| tile_distance_sq(g.tile, tile) > REGOAL_TILES * REGOAL_TILES);
        if moved {
            wave.goal = Some(Goal {
                aim,
                tile,
                drive: Distances::from(world.map(), tile),
            });
        }
        let Some(goal) = &mut wave.goal else {
            return;
        };
        goal.aim = aim;
        let ahead = goal.ahead(units);
        let (mut go, mut wait) = (Vec::new(), Vec::new());
        for (&u, ahead) in units.iter().zip(ahead) {
            let waiting = matches!(u.order, Some(Order::Guard(_)));
            // One that waits goes on once the rear is half as far behind, so it does not
            // stop and start at every step.
            let spread = self.config.wave_spread;
            let too_far = spread > 0 && ahead > if waiting { spread / 2 } else { spread };
            if too_far {
                if !waiting {
                    wait.push(u);
                }
            } else if moved || waiting || u.order.is_none() {
                go.push(u);
            }
        }
        for u in wait {
            order(out, self.player, [u.id].to_vec(), Order::Guard(u.pos));
        }
        let target = Order::AttackMove(FxVec::tile_center(goal.tile.0, goal.tile.1));
        order(out, self.player, ids(go.into_iter()), target);
    }

    /// Where `wave` heads, its lead unit at `lead` (see the module docs of [`ai`](super)): an
    /// open tile. It keeps the target it has while that is there, but for a look around every
    /// [`RETARGET_TICKS`].
    fn wave_goal(
        &self,
        world: &World,
        wave: &mut Wave,
        lead: (i32, i32),
    ) -> Option<(Aim, (i32, i32))> {
        let current = wave.goal.as_ref().map(|g| (g.aim, g.tile));
        if world.tick() < wave.retarget
            && let Some((aim, tile)) = current
            && let Some(tile) = self.still_there(world, aim, tile)
        {
            return Some((aim, tile));
        }
        wave.retarget = world.tick() + RETARGET_TICKS;
        if let Some(best) = self.best_target(world, lead, current.map(|(aim, _)| aim)) {
            return Some(best);
        }
        let me = self.player;
        let unit = world
            .units()
            .iter()
            .filter(|u| u.owner != me && world.sees(me, Target::Unit(u.id)))
            .min_by_key(|u| (tile_distance_sq(u.pos.tile(), lead), u.id))
            .map(|u| (Aim::Unit(u.id), u.pos.tile()));
        unit.or_else(|| Some((Aim::Explore, self.unexplored(world, lead)?)))
    }

    /// Where `aim`, last at `tile`, is now; `None` if the player no longer knows of it or, for
    /// ground to explore, once there is something better: ground is sought anew each time.
    fn still_there(&self, world: &World, aim: Aim, tile: (i32, i32)) -> Option<(i32, i32)> {
        match aim {
            Aim::Building(id) => (world.vision(self.player)?.remembered())
                .binary_search_by_key(&id, |r| r.id)
                .ok()
                .map(|_| tile),
            Aim::Unit(id) => (world.sees(self.player, Target::Unit(id)))
                .then(|| world.unit(id).map(|u| u.pos.tile()))
                .flatten(),
            Aim::Explore => None,
        }
    }

    /// The ground to explore next from `from`: the nearest unexplored open tile it can drive
    /// to, rock before other ground, since bases stand on rock. `None` once all it can reach is
    /// explored.
    pub(super) fn unexplored(&self, world: &World, from: (i32, i32)) -> Option<(i32, i32)> {
        let map = world.map();
        let vision = world.vision(self.player)?;
        let region = world.pathfinder.region(from.0, from.1);
        let rock = |(x, y)| map.get(x, y).is_some_and(|t| t.terrain == Terrain::Rock);
        let step = EXPLORE_STEP;
        (0..map.height() / step)
            .flat_map(|j| {
                (0..map.width() / step).map(move |i| (i * step + step / 2, j * step + step / 2))
            })
            .filter(|&(x, y)| !vision.is_explored(x, y) && in_field(world, region, x, y))
            .min_by_key(|&t| (!rock(t), tile_distance_sq(t, from), t.1, t.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::AiConfig;
    use crate::ai::tests::{HARVESTER, P0, P1, POST, UNIT, config, orders, rock_map, rules};

    /// Units of player 0 at `ours`, as a wave of an AI with `settings`, and player 1's
    /// units at `theirs` and building at (30, 10), in sight.
    fn wave_at(
        ours: &[(i32, i32)],
        theirs: &[(i32, i32)],
        settings: AiConfig,
    ) -> (World, Ai, Vec<UnitId>) {
        let mut world = World::new(rules(), rock_map(40, 20), 1);
        let units: Vec<UnitId> = (ours.iter())
            .map(|&(x, y)| world.spawn_unit(P0, UNIT, FxVec::tile_center(x, y)))
            .collect();
        world.spawn_building(P1, POST, (30, 10)).expect("rock");
        for &(x, y) in theirs {
            world.spawn_unit(P1, UNIT, FxVec::tile_center(x, y));
        }
        // Someone who sees the building, and someone who sees the units.
        world.spawn_unit(P0, HARVESTER, FxVec::tile_center(31, 12));
        world.spawn_unit(P0, HARVESTER, FxVec::tile_center(20, 11));
        world.step(&[]);
        let mut ai = Ai::new(P0, settings);
        ai.waves.push(Wave::new(units.clone()));
        (world, ai, units)
    }

    fn led(ai: &mut Ai, world: &World) -> Vec<(Vec<UnitId>, Order)> {
        let mut out = Vec::new();
        ai.lead_waves(world, (3, 10), &mut out);
        orders(&out)
    }

    #[test]
    fn those_far_ahead_wait_until_the_rear_is_close() {
        let settings = AiConfig {
            wave_spread: 6,
            ..config(&[])
        };
        let (mut world, mut ai, u) = wave_at(&[(20, 10), (5, 10), (5, 11), (6, 10)], &[], settings);
        let at = world.unit(u[0]).expect("spawned").pos;
        let given = led(&mut ai, &world);
        assert_eq!(given[0], ([u[0]].to_vec(), Order::Guard(at)));
        assert_eq!(given[1].0, u[1..], "the rest drive on: {given:?}");
        assert!(matches!(given[1].1, Order::AttackMove(_)));
        // Once the rear is near, the one that waited goes on.
        let mut waited = false;
        for _ in 0..200 {
            let mut out = Vec::new();
            ai.lead_waves(&world, (3, 10), &mut out);
            let released = (orders(&out).iter())
                .any(|(units, o)| units.contains(&u[0]) && matches!(o, Order::AttackMove(_)));
            world.step(&out);
            if released {
                waited = true;
                break;
            }
        }
        assert!(waited, "it goes on in the end");
        let rear = world.unit(u[1]).expect("alive").pos.tile().0;
        assert!(rear >= 15, "the rear caught up first: {rear}");
        // Without a spread nobody waits.
        let (world, mut ai, u) = wave_at(&[(20, 10), (5, 10), (5, 11), (6, 10)], &[], config(&[]));
        let given = led(&mut ai, &world);
        assert_eq!(given.len(), 1);
        assert_eq!(given[0].0, u);
    }

    #[test]
    fn a_losing_wave_goes_home_and_is_a_wave_no_more() {
        let settings = AiConfig {
            retreat_percent: 150,
            ..config(&[])
        };
        let ours = [(12, 10), (12, 11)];
        let theirs = [(18, 9), (18, 10), (18, 11), (18, 12)];
        // Three against two is exactly 150%: not more.
        let (world, mut ai, _) = wave_at(&ours, &theirs[..3], settings.clone());
        assert!(matches!(led(&mut ai, &world)[0].1, Order::AttackMove(_)));
        assert_eq!(ai.waves.len(), 1);
        let (world, mut ai, u) = wave_at(&ours, &theirs, settings);
        let back = Order::Move(FxVec::tile_center(3, 10));
        assert_eq!(led(&mut ai, &world), [(u, back)]);
        assert!(ai.waves.is_empty());
    }
}
