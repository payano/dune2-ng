//! The path queue: units waiting for a path, served within a node budget per tick, by turns
//! between players. Each player's requests are served in the order they came, but the next
//! search goes to the player after the one whose search began last (in player order, wrapping
//! round) that has a request waiting. First come, first served let one player's whole batch of
//! orders go before another's when both came in the same tick, and the order of a tick's
//! commands (whose AI thought first) then decided whose tanks set off first: that gave one
//! side most AI-vs-AI games (#12).

use super::{PATH_NODES_PER_TICK, UnitId, World};
use crate::fx::FxVec;
use crate::rules::PlayerId;
use crate::units::path;

impl World {
    /// Queues `id` for a path to its target, restarting its search if it is under way.
    pub(crate) fn request_path(&mut self, id: UnitId) {
        if self.path_queue.front() == Some(&id) {
            self.pathfinder.cancel();
        } else if !self.path_queue.contains(&id) {
            self.path_queue.push_back(id);
        }
    }

    /// Takes `id` out of the path queue, abandoning its search if it is under way.
    pub(crate) fn drop_path_request(&mut self, id: UnitId) {
        if self.path_queue.front() == Some(&id) {
            self.pathfinder.cancel();
        }
        self.path_queue.retain(|&queued| queued != id);
    }

    /// Serves the path queue within the tick's budget (see [`World::step`]).
    pub(super) fn find_paths(&mut self) {
        let mut budget = PATH_NODES_PER_TICK;
        while budget > 0 {
            if self.pathfinder.progress().is_none() {
                self.take_turn();
            }
            let Some(&id) = self.path_queue.front() else {
                break;
            };
            let Some(i) = self.unit_index(id) else {
                self.pathfinder.cancel();
                self.path_queue.pop_front();
                continue;
            };
            let unit = &self.units[i];
            let owner = unit.owner;
            let Some(target) = unit.target else {
                self.pathfinder.cancel();
                self.path_queue.pop_front();
                continue;
            };
            if self.pathfinder.progress().is_none() {
                match self
                    .pathfinder
                    .begin(unit.pos.tile(), target.tile(), &mut budget)
                {
                    Ok(true) => self.path_turn = Some(owner),
                    Ok(false) => break,
                    // Units stand on passable tiles and targets are on the map, so this is a
                    // broken invariant; stopping the unit keeps the game running and in step.
                    Err(_) => {
                        self.units[i].target = None;
                        self.path_queue.pop_front();
                        continue;
                    }
                }
            }
            let Some(tiles) = self.pathfinder.advance(&mut budget) else {
                break;
            };
            // A finished search's path holds at least its start.
            let Some(&last) = tiles.last() else {
                self.path_queue.pop_front();
                continue;
            };
            let end = if last == target.tile() {
                target
            } else {
                FxVec::tile_center(last.0, last.1)
            };
            let unit = &mut self.units[i];
            unit.path = path::smooth(&self.map, unit.pos, &tiles, end);
            self.path_queue.pop_front();
        }
        self.path_nodes = PATH_NODES_PER_TICK - budget;
    }

    /// Moves the request whose turn it is to the front of the queue: the oldest request of the
    /// first player after the one whose search began last that has one waiting. Requests of
    /// units that are gone come first, so the queue drops them at once.
    fn take_turn(&mut self) {
        let last = self.path_turn.map_or(u8::MAX, |owner| owner.0);
        // Players after `last` count from 0, wrapping round to `last` itself.
        let turn = |owner: PlayerId| owner.0.wrapping_sub(last).wrapping_sub(1);
        let next = (self.path_queue.iter().enumerate()).min_by_key(|&(at, &id)| {
            let owner = self.unit_index(id).map(|i| self.units[i].owner);
            (owner.map(turn), at)
        });
        if let Some((at, &id)) = next
            && at > 0
        {
            self.path_queue.remove(at);
            self.path_queue.push_front(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;
    use crate::fx::Fx;
    use crate::map::Map;
    use crate::rules::UnitKind;
    use crate::rules::tests::rules;
    use crate::world::tests::{
        TILE, centre, map_with_mountains, move_to, raw_vec, run_until_idle, unit,
    };
    use alloc::vec;
    use alloc::vec::Vec;

    /// A `side`×`side` sand map split by a mountain wall down column `side / 2`, open only in
    /// the bottom row, so crossing it takes a long search.
    fn split_map(side: i32) -> Map {
        let wall: Vec<_> = (0..side - 1).map(|y| (side / 2, y)).collect();
        map_with_mountains(side, side, &wall)
    }

    #[test]
    fn units_follow_paths_around_obstacles() {
        let mut world = World::new(rules(), split_map(12), 1);
        let id = world.spawn_with_speed(centre(2, 2), Fx::from_ratio(1, 3));
        world.step(&[move_to(&[id], centre(9, 2))]);
        let u = unit(&world, id);
        // Down to the gap, through it, and up again; corners only, not every tile.
        assert!((2..=4).contains(&u.path.len()), "{:?}", u.path);
        assert_eq!(u.path.last(), Some(&centre(9, 2)));
        let steps = run_until_idle(&mut world, id, 200);
        assert_eq!(unit(&world, id).pos, centre(9, 2));
        // About 2 × 9.3 + 1 tiles at a third of a tile per tick.
        assert!((55..65).contains(&steps), "{steps}");
    }

    #[test]
    fn unreachable_targets_lead_to_the_nearest_reachable_tile() {
        // A walled pocket around (6, 2).
        let pocket = [
            (5, 1),
            (6, 1),
            (7, 1),
            (5, 2),
            (7, 2),
            (5, 3),
            (6, 3),
            (7, 3),
        ];
        let mut world = World::new(rules(), map_with_mountains(10, 8, &pocket), 1);
        let id = world.spawn_with_speed(centre(1, 6), Fx::from_ratio(1, 2));
        world.step(&[move_to(&[id], centre(6, 2))]);
        run_until_idle(&mut world, id, 100);
        // Four tiles are two away; the lowest index wins.
        let u = unit(&world, id);
        assert_eq!(u.pos, centre(6, 0));
        assert_eq!(u.target, None);
    }

    #[test]
    fn fifty_orders_are_served_within_the_node_budget() {
        let mut world = World::new(rules(), split_map(80), 1);
        // A column of units, far enough apart that the moving ones never touch the waiting.
        let ids: Vec<_> = (0..50)
            .map(|i| world.spawn_with_speed(raw_vec(2 * TILE, TILE + i * 3 * TILE / 2), Fx::ONE))
            .collect();
        let orders: Vec<_> = ids
            .iter()
            .zip(0..)
            .map(|(&id, i)| move_to(&[id], centre(70, 1 + i)))
            .collect();
        world.step(&orders);
        let (mut total, mut ticks) = (0, 1);
        loop {
            let nodes = world.path_nodes_last_step();
            assert!(nodes <= PATH_NODES_PER_TICK, "{nodes}");
            total += nodes;
            let waiting: Vec<_> = world.path_queue().collect();
            for u in world.units() {
                if waiting.contains(&u.id) {
                    assert!(u.path.is_empty(), "{u:?}");
                    assert_eq!(u.pos, u.prev_pos, "{u:?}");
                } else {
                    assert!(!u.path.is_empty() || u.target.is_none(), "{u:?}");
                }
            }
            if waiting.is_empty() {
                break;
            }
            world.step(&[]);
            ticks += 1;
        }
        // Spread over several ticks, each using the full budget but the last.
        assert!(ticks >= 5, "{ticks} ticks");
        assert!(
            total > (ticks - 1) * PATH_NODES_PER_TICK,
            "{total} in {ticks} ticks"
        );
        assert!(world.units().iter().all(|u| u.target.is_some()));
    }

    #[test]
    fn a_reordered_unit_keeps_its_place_and_restarts_its_search() {
        let mut world = World::new(rules(), split_map(128), 1);
        let a = world.spawn_with_speed(centre(2, 2), Fx::ONE);
        let b = world.spawn_with_speed(centre(2, 6), Fx::ONE);
        let c = world.spawn_with_speed(centre(2, 10), Fx::ONE);
        world.step(&[
            move_to(&[a, b], centre(120, 2)),
            move_to(&[c], centre(120, 3)),
        ]);
        assert_eq!(world.path_queue().collect::<Vec<_>>(), [a, b, c]);
        let progress = world
            .pathfinder
            .progress()
            .expect("a's search is under way");
        assert_eq!(progress.nodes, PATH_NODES_PER_TICK);

        // New orders for the searched unit and one behind it.
        world.step(&[move_to(&[b, a], centre(120, 4))]);
        assert_eq!(world.path_queue().collect::<Vec<_>>(), [a, b, c]);
        let restarted = world.pathfinder.progress().expect("still searching");
        assert_eq!(restarted.nodes, PATH_NODES_PER_TICK);
        assert_ne!(restarted.goal, progress.goal);

        // Serving continues in order and ends with every unit on its way.
        let mut served = Vec::new();
        while world.path_queue().len() > 0 {
            world.step(&[]);
            for id in [a, b, c] {
                if !unit(&world, id).path.is_empty() && !served.contains(&id) {
                    served.push(id);
                }
            }
        }
        assert_eq!(served, [a, b, c]);
        assert_eq!(unit(&world, a).path.last(), Some(&centre(120, 4)));
    }

    #[test]
    fn a_unit_pushed_off_its_line_finds_a_new_path() {
        let mut world = World::new(rules(), split_map(12), 1);
        let id = world.spawn_with_speed(centre(2, 2), Fx::from_ratio(1, 4));
        world.step(&[move_to(&[id], centre(9, 2))]);
        // Pretend it was shoved: a straight leg to the target now crosses the wall.
        let u = world.unit_mut(id).expect("spawned");
        u.path = vec![centre(9, 2)];
        for _ in 0..20 {
            world.step(&[]);
            if unit(&world, id).path.is_empty() {
                break;
            }
        }
        // Stopped at the wall, waiting for a path.
        let u = unit(&world, id);
        assert_eq!(u.pos.x, Fx::from_int(6) - Fx::EPSILON);
        assert_eq!(u.target, Some(centre(9, 2)));
        assert!(u.path.is_empty());
        assert_eq!(world.path_queue().collect::<Vec<_>>(), [id]);
        run_until_idle(&mut world, id, 200);
        assert_eq!(unit(&world, id).pos, centre(9, 2));
    }

    /// Each player's units, `n` apiece, ordered across `split_map(128)` in one tick with the
    /// players' commands in `order`; steps until every path is found. Returns the units in the
    /// order they got their paths, and the world then.
    fn serve_two_players(order: [u8; 2], n: i32) -> (Vec<UnitId>, World) {
        let mut world = World::new(rules(), split_map(128), 1);
        let ids: [Vec<UnitId>; 2] = [0, 1].map(|player| {
            (0..n)
                .map(|i| {
                    world.spawn_unit(
                        PlayerId(player),
                        UnitKind(0),
                        centre(2 + 2 * i32::from(player), 2 + 3 * i),
                    )
                })
                .collect()
        });
        let commands: Vec<_> = order
            .iter()
            .map(|&p| {
                let units = &ids[usize::from(p)];
                Command::move_to(PlayerId(p), units.clone(), centre(120, 2))
            })
            .collect();
        world.step(&commands);
        let mut served = Vec::new();
        loop {
            for u in world.units() {
                if !u.path.is_empty() && !served.contains(&u.id) {
                    served.push(u.id);
                }
            }
            if world.path_queue().len() == 0 {
                return (served, world);
            }
            world.step(&[]);
        }
    }

    #[test]
    fn players_take_turns_whatever_the_order_of_their_commands() {
        // Long searches, a few per tick: first come, first served gave the player whose
        // command came first every path before the other's (#12).
        let (served, first) = serve_two_players([0, 1], 3);
        let (reversed, second) = serve_two_players([1, 0], 3);
        assert_eq!(served, reversed);
        assert_eq!(first.checksum(), second.checksum());
        let owners: Vec<u8> = served.iter().map(|&id| unit(&first, id).owner.0).collect();
        assert_eq!(owners, [0, 1, 0, 1, 0, 1]);
        assert!(
            first.tick() > 2,
            "the queue spanned ticks: {}",
            first.tick()
        );
    }
}
