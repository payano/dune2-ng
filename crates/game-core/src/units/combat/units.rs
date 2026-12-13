//! Armed units: picking, chasing and firing at targets by their order (see "Picking targets"
//! in the module docs of [`combat`](super)).

use super::{Line, Target, armament, distance_sq, in_range};
use crate::base::building::Footprint;
use crate::command::Order;
use crate::fx::{Fx, FxVec};
use crate::rules::PlayerId;
use crate::units::crowd;
use crate::world::{Unit, World};

/// How an armed unit looks for targets this tick (see the module docs).
#[derive(Clone, Copy)]
enum Mode {
    /// The ordered target only, chased.
    Attack(Target),
    /// Enemies within `reach` of `centre`, chased.
    Seek { centre: FxVec, reach: Fx },
    /// Enemies within weapon range of the unit, not chased.
    Hold,
}

impl Mode {
    /// The mode `unit`'s order puts it in, for a weapon of `range` and the rules'
    /// `chase_range`.
    fn of(unit: &Unit, range: Fx, chase_range: Fx) -> Mode {
        match unit.order {
            Some(Order::Attack(target)) => Mode::Attack(target),
            Some(Order::AttackMove(_)) => Mode::Seek {
                centre: unit.pos,
                reach: range + chase_range,
            },
            Some(Order::Guard(point)) => Mode::Seek {
                centre: point,
                reach: range + chase_range,
            },
            _ => Mode::Hold,
        }
    }
}

/// How far inside its weapon's range a firing spot must have its target, in tiles: a chaser
/// stops within an arrival radius of the spot's centre, not on it.
const SPOT_MARGIN: Fx = Fx::HALF;

/// What a chasing unit fires with: its owner (who must see an uphill target), its weapon's
/// range and what line it needs.
#[derive(Clone, Copy)]
struct Reach {
    owner: PlayerId,
    range: Fx,
    line: Line,
}

impl World {
    /// Where a unit at `from` drives to get at `target`: a unit's position, or the centre of
    /// the passable tile around a building nearest `from` (ties row-major). `None` if the
    /// target is gone or walled in.
    fn chase_point(&self, target: Target, from: FxVec) -> Option<FxVec> {
        match target {
            Target::Unit(id) => self.unit(id).map(|u| u.pos),
            Target::Building(id) => {
                let b = self.building(id)?;
                let (x, y) = (b.origin.0 - 1, b.origin.1 - 1);
                let ring = Footprint::new((x, y), (b.size.0 + 2, b.size.1 + 2));
                ring.tiles()
                    .filter(|&(tx, ty)| !b.covers(tx, ty) && self.map.is_passable(tx, ty))
                    .map(|(tx, ty)| FxVec::tile_center(tx, ty))
                    .min_by_key(|&p| distance_sq(from, p))
            }
        }
    }

    /// Whether a chaser standing at `spot` would fire at `target`: within `reach` (with the
    /// high ground's, less [`SPOT_MARGIN`]), along the line it needs, and not blind uphill.
    fn fires_from(&self, spot: FxVec, target: Target, reach: Reach) -> bool {
        self.target_point(target, spot).is_some_and(|p| {
            in_range(
                spot,
                p,
                self.reach_to(reach.range, spot, target) - SPOT_MARGIN,
            ) && self.line_allows(reach.line, spot, target, p)
                && self.may_fire_at(reach.owner, spot, target)
        })
    }

    /// The firing spot nearest a chaser at `from` (straight-line distance, ties row-major):
    /// the centre of a tile in its own region from which it [`fires_from`](Self::fires_from)
    /// at `target`. `None` if there is none, or the chaser stands on no region.
    fn firing_spot(&self, target: Target, from: FxVec, reach: Reach) -> Option<FxVec> {
        let (fx, fy) = from.tile();
        let region = self.pathfinder.region(fx, fy)?;
        let (cx, cy) = self.target_point(target, from)?.tile();
        // The farthest a spot can be: as high above the target as levels count.
        let farthest =
            (self.rules.high_ground).reach(reach.range, u8::MAX, self.target_level(target)?);
        let r = farthest.to_int_floor() + 1;
        let mut best: Option<(i64, FxVec)> = None;
        for y in (cy - r)..=(cy + r) {
            for x in (cx - r)..=(cx + r) {
                let spot = FxVec::tile_center(x, y);
                let d = distance_sq(from, spot);
                if best.is_none_or(|(b, _)| d < b)
                    && self.pathfinder.region(x, y) == Some(region)
                    && self.fires_from(spot, target, reach)
                {
                    best = Some((d, spot));
                }
            }
        }
        best.map(|(_, spot)| spot)
    }

    /// One tick of every armed unit's targeting, chasing and firing, in id order (see the
    /// module docs).
    pub(crate) fn run_combat(&mut self) {
        self.file_targets();
        for i in 0..self.units.len() {
            let unit = &self.units[i];
            let Some((kind, weapon)) = armament(
                &self.rules,
                self.rules.unit(unit.kind).and_then(|t| t.weapon),
            ) else {
                continue;
            };
            let (range, reload) = (weapon.range, weapon.reload);
            let (owner, pos) = (unit.owner, unit.pos);
            let mode = Mode::of(unit, range, self.rules.chase_range);
            let aim = match mode {
                Mode::Attack(target) => Some(target).filter(|&t| self.is_enemy(owner, t)),
                Mode::Seek { centre, reach } => {
                    self.keep_or_find(owner, unit.aim, centre, reach, Line::Any)
                }
                Mode::Hold => self.keep_or_find(owner, unit.aim, pos, range, Line::of(weapon)),
            };
            let point = aim.and_then(|t| self.target_point(t, pos));
            let reach = Reach {
                owner,
                range,
                line: Line::of(weapon),
            };
            let in_reach = aim.zip(point).is_some_and(|(t, p)| {
                in_range(pos, p, self.reach_to(range, pos, t))
                    && self.line_allows(reach.line, pos, t, p)
                    && self.may_fire_at(owner, pos, t)
            });
            self.steer(i, mode, aim, in_reach, reach);

            let unit = &mut self.units[i];
            unit.aim = aim;
            unit.cooldown = unit.cooldown.saturating_sub(1);
            if let (Some(target), Some(point), true, 0) = (aim, point, in_reach, unit.cooldown) {
                unit.cooldown = reload;
                self.launch(owner, kind, pos, target, point);
            }
        }
    }

    /// Moves the unit at index `i` for its new `aim` (not yet stored): stops when the aim is
    /// `in_reach`, chases it otherwise, or goes back to its order's point when there is
    /// nothing to fight. A chaser drives to the nearest spot it would fire from with `reach`
    /// ([`World::firing_spot`]), else at the target, and plans again once where it is
    /// heading is no such spot any more.
    fn steer(&mut self, i: usize, mode: Mode, aim: Option<Target>, in_reach: bool, reach: Reach) {
        let (pos, had_aim) = (self.units[i].pos, self.units[i].aim.is_some());
        let mut head_for = None;
        match (mode, aim) {
            (Mode::Attack(_) | Mode::Seek { .. }, Some(target)) => {
                if in_reach {
                    let unit = &mut self.units[i];
                    unit.target = None;
                    unit.path.clear();
                    unit.stall = 0;
                } else if self.units[i]
                    .target
                    .is_none_or(|goal| !self.fires_from(goal, target, reach))
                {
                    head_for = self
                        .firing_spot(target, pos, reach)
                        .or_else(|| self.chase_point(target, pos));
                }
            }
            (Mode::Seek { .. }, None) => match self.units[i].order {
                Some(Order::AttackMove(point)) if had_aim => head_for = Some(point),
                Some(Order::Guard(point))
                    if self.units[i].target.is_none() && !in_range(pos, point, Fx::ONE) =>
                {
                    head_for = Some(point);
                }
                _ => {}
            },
            _ => {}
        }
        if let Some(goal) = head_for {
            let unit = &mut self.units[i];
            unit.target = Some(goal);
            unit.path.clear();
            unit.arrive_radius = crowd::arrival_radius(1);
            unit.stall = 0;
            let id = unit.id;
            self.request_path(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::super::test_support::{GUN, HARVESTER, P0, P1, at, health, order, run_until, world};
    use super::*;
    use crate::base::building::BuildingId;
    use crate::destruction::Event;
    use crate::map::{Map, Terrain};
    use crate::rules::BuildingKind;
    use crate::rules::tests::{MORTAR, rules, with_mortar};
    use crate::world::UnitId;

    #[test]
    fn shots_are_a_reload_apart_and_armour_scales_the_damage() {
        let mut w = world(12, 4);
        let gun = w.spawn_unit(P0, GUN, at(1, 1));
        let victim = w.spawn_unit(P1, HARVESTER, at(3, 1));
        let mut hits = Vec::new();
        for tick in 0..30 {
            let before = health(&w, victim).expect("alive");
            w.step(&[]);
            let after = health(&w, victim).expect("alive");
            if after < before {
                assert_eq!(before - after, 5, "half of 10 against heavy armour");
                hits.push(tick);
            }
        }
        // Fired at once, 2 tiles at half a tile per tick: lands in the fourth tick.
        assert_eq!(hits, [3, 8, 13, 18, 23, 28]);
        assert_eq!(w.unit(gun).expect("alive").aim, Some(Target::Unit(victim)));
        // The gun never moved: idle units hold their ground.
        assert_eq!(w.unit(gun).expect("alive").pos, at(1, 1));
    }

    #[test]
    fn a_unit_with_no_health_left_is_removed_and_its_killer_stops_firing() {
        let mut w = world(12, 4);
        let gun = w.spawn_unit(P0, GUN, at(1, 1));
        let victim = w.spawn_unit(P1, HARVESTER, at(3, 1));
        // 40 hits of 5: the last shot leaves at tick 195 and lands at tick 198.
        let ticks = run_until(&mut w, 400, |w| w.unit(victim).is_none());
        assert_eq!(ticks, 199);
        for _ in 0..20 {
            w.step(&[]);
        }
        assert_eq!(w.next_projectile_id, 40, "no shot more than needed");
        assert!(w.projectiles().is_empty());
        assert_eq!(w.unit(gun).expect("alive").aim, None);
    }

    #[test]
    fn idle_units_ignore_enemies_out_of_range() {
        let mut w = world(12, 4);
        let gun = w.spawn_unit(P0, GUN, at(1, 1));
        // 3 tiles is in range (inclusive); just past it is not.
        let far = w.spawn_unit(
            P1,
            HARVESTER,
            FxVec::new(Fx::from_ratio(9, 2), Fx::HALF + Fx::from_ratio(3, 2)),
        );
        for _ in 0..50 {
            w.step(&[]);
        }
        assert!(w.projectiles().is_empty());
        assert_eq!(w.next_projectile_id, 0);
        assert_eq!(health(&w, far), Some(200));
        assert_eq!(w.unit(gun).expect("alive").pos, at(1, 1));
    }

    #[test]
    fn an_attack_order_chases_the_target_until_it_is_destroyed_then_the_queue_goes_on() {
        let mut w = world(24, 5);
        let gun = w.spawn_unit(P0, GUN, at(1, 2));
        let victim = w.spawn_unit(P1, HARVESTER, at(18, 2));
        // An attack order needs a target in sight.
        w.spawn_unit(P0, HARVESTER, at(21, 4));
        w.step(&[
            order(P0, &[gun], Order::Attack(Target::Unit(victim)), false),
            order(P0, &[gun], Order::Move(at(2, 4)), true),
        ]);
        assert!(
            w.unit(gun).expect("alive").target.is_some(),
            "chasing at once"
        );
        run_until(&mut w, 600, |w| {
            w.unit(victim).is_none() || {
                let (g, v) = (w.unit(gun).expect("alive"), w.unit(victim).expect("alive"));
                // Stops in range rather than driving into it.
                assert!(g.target.is_some() || in_range(g.pos, v.pos, Fx::from_int(3)));
                false
            }
        });
        // The order ended and the queued move took over.
        w.step(&[]);
        let g = w.unit(gun).expect("alive");
        assert_eq!(g.order, Some(Order::Move(at(2, 4))));
        run_until(&mut w, 400, |w| w.unit(gun).expect("alive").order.is_none());
        assert_eq!(w.unit(gun).expect("alive").pos, at(2, 4));
    }

    #[test]
    fn a_chased_unit_that_moves_away_is_followed() {
        let mut w = world(30, 5);
        let gun = w.spawn_unit(P0, GUN, at(1, 2));
        let victim = w.spawn_unit(P1, HARVESTER, at(6, 2));
        w.step(&[
            order(P0, &[gun], Order::Attack(Target::Unit(victim)), false),
            order(P1, &[victim], Order::Move(at(28, 2)), false),
        ]);
        // The harvester (0.25 a tick) is as fast as the gun: it keeps its lead, but the gun
        // keeps after it and catches it once it stops at the far end.
        run_until(&mut w, 800, |w| w.unit(victim).is_none());
        assert!(w.unit(gun).expect("alive").pos.x > Fx::from_int(20));
    }

    /// A 12 × 7 world with a ridge a plateau level high along the corners at x = 4, rows 0
    /// to 2: from (2, 1), (5, 1) lies behind it, (2, 4) does not. A harvester of the gun's
    /// owner at (6, 1) sees what is behind it.
    fn behind_a_ridge() -> World {
        let mut map = Map::new(12, 7);
        for cy in 0..=2 {
            map.set_corner_height(4, cy, Map::STEPS_PER_LEVEL);
        }
        let mut w = World::new(rules(), map, 1);
        w.spawn_unit(P0, HARVESTER, at(6, 1));
        w
    }

    #[test]
    fn a_gun_holding_its_ground_takes_only_targets_it_has_a_clear_line_to() {
        let mut w = behind_a_ridge();
        let gun = w.spawn_unit(P0, GUN, at(2, 1));
        // Both 3 tiles away, in range; the hidden one has the lower id and would win a tie.
        let hidden = w.spawn_unit(P1, HARVESTER, at(5, 1));
        let open = w.spawn_unit(P1, HARVESTER, at(2, 4));
        for _ in 0..20 {
            w.step(&[]);
        }
        assert_eq!(w.unit(gun).expect("alive").aim, Some(Target::Unit(open)));
        assert_eq!(health(&w, hidden), Some(200));
        assert!(health(&w, open) < Some(200));
        assert_eq!(
            w.unit(gun).expect("alive").pos,
            at(2, 1),
            "it held its ground"
        );
    }

    #[test]
    fn a_chaser_drives_to_where_it_has_a_clear_line_and_no_shell_is_caught() {
        let mut w = behind_a_ridge();
        let gun = w.spawn_unit(P0, GUN, at(2, 1));
        let hidden = w.spawn_unit(P1, HARVESTER, at(5, 1));
        // Two hits of 5 (heavy armour) are left.
        w.units[2].health = 10;
        w.step(&[order(
            P0,
            &[gun],
            Order::Attack(Target::Unit(hidden)),
            false,
        )]);
        // In range, but the ridge is in the way: it drives round instead of firing.
        let spot = w.unit(gun).expect("alive").target.expect("driving");
        assert!(spot.y > Fx::from_int(3), "south of the ridge: {spot:?}");
        assert!(w.projectiles().is_empty());
        for _ in 0..200 {
            w.step(&[]);
            for event in w.events() {
                if let Event::ShellLanded { pos, height, .. } = *event {
                    assert!(height > w.map().height_at(pos), "caught at {pos:?}");
                }
            }
            if w.unit(hidden).is_none() {
                return;
            }
        }
        panic!("the hidden harvester survived");
    }

    /// A 12 × 7 world with the mortar ([`with_mortar`]) and a peak `height` steps high along
    /// the corners at x = 6, rows 0 to 2; a harvester of player 0 at (8, 4) sees round it.
    /// From (2, 1), the mortar's arc to (9, 1) rises about 8 steps over the peak: a peak of 20
    /// catches it, one of 4 does not.
    fn behind_a_peak(height: u8) -> World {
        let mut map = Map::new(12, 7);
        for cy in 0..=2 {
            map.set_corner_height(6, cy, height);
        }
        let mut w = World::new(with_mortar(), map, 1);
        w.spawn_unit(P0, HARVESTER, at(8, 4));
        w
    }

    #[test]
    fn a_mortar_holds_fire_while_a_peak_would_catch_its_arc_and_fires_once_it_clears() {
        for (peak, catches) in [(4, false), (20, true)] {
            let mut w = behind_a_peak(peak);
            let mortar = w.spawn_unit(P0, MORTAR, at(2, 1));
            let hidden = w.spawn_unit(P1, HARVESTER, at(9, 1));
            for _ in 0..20 {
                w.step(&[]);
            }
            let fired = health(&w, hidden) < Some(200);
            assert_eq!(fired, !catches, "peak {peak}");
            if !catches {
                continue;
            }
            assert!(w.projectiles().is_empty(), "peak {peak}: no shell flies");
            assert_eq!(w.unit(mortar).expect("alive").pos, at(2, 1), "held");
            // Out from behind the peak, the arc clears it.
            w.step(&[order(P1, &[hidden], Order::Move(at(9, 4)), false)]);
            run_until(&mut w, 200, |w| health(w, hidden) < Some(200));
        }
    }

    #[test]
    fn a_mortar_chases_to_where_its_arc_clears_the_peak_and_no_shell_is_caught() {
        let mut w = behind_a_peak(20);
        let mortar = w.spawn_unit(P0, MORTAR, at(2, 1));
        let hidden = w.spawn_unit(P1, HARVESTER, at(9, 1));
        let i = w.unit_index(hidden).expect("spawned");
        // One hit of 40 is left.
        w.units[i].health = 40;
        w.step(&[order(
            P0,
            &[mortar],
            Order::Attack(Target::Unit(hidden)),
            false,
        )]);
        assert!(w.unit(mortar).expect("alive").target.is_some(), "driving");
        assert!(w.projectiles().is_empty());
        for _ in 0..200 {
            w.step(&[]);
            for event in w.events() {
                if let Event::ShellLanded { pos, height, .. } = *event {
                    assert!(height > w.map().height_at(pos), "caught at {pos:?}");
                }
            }
            if w.unit(hidden).is_none() {
                return;
            }
        }
        panic!("the hidden harvester survived");
    }

    #[test]
    fn destroyed_buildings_free_their_tiles() {
        let mut map = Map::new(16, 6);
        for y in 0..6 {
            for x in 10..14 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        let mut w = World::new(rules(), map, 1);
        let gun = w.spawn_unit(P0, GUN, at(1, 2));
        let post = w
            .spawn_building(P1, BuildingKind(2), (12, 2))
            .expect("on rock");
        w.spawn_unit(P0, HARVESTER, at(14, 5));
        assert!(w.map().is_blocked(12, 2));
        // Three hits of 5 (heavy armour) are left.
        w.buildings[0].health = 15;
        w.step(&[order(
            P0,
            &[gun],
            Order::Attack(Target::Building(post)),
            false,
        )]);
        // It drives to the nearest tile it fires from: 2.5 tiles from the building's edge,
        // the gun's range (3) less the half-tile margin.
        assert_eq!(w.unit(gun).expect("alive").target, Some(at(9, 2)));
        run_until(&mut w, 400, |w| w.building(post).is_none());
        assert!(!w.map().is_blocked(12, 2));
        let g = w.unit(gun).expect("alive");
        assert!(g.pos.x < Fx::from_int(12), "stopped in range: {:?}", g.pos);
        w.step(&[]);
        assert_eq!(w.unit(gun).expect("alive").order, None);
        // The tile is open ground again.
        w.step(&[order(P0, &[gun], Order::Move(at(12, 2)), false)]);
        run_until(&mut w, 200, |w| w.unit(gun).expect("alive").order.is_none());
        assert_eq!(w.unit(gun).expect("alive").pos, at(12, 2));
    }

    /// A gun at (1, 1) sent east along row 1 by `order`, past a harvester at (14, 5): 4 tiles
    /// off its line, beyond its range (3) but within range and chase (5).
    fn pass_by(order_to: fn(FxVec) -> Order) -> (World, UnitId, UnitId, Fx) {
        let mut w = world(30, 10);
        let gun = w.spawn_unit(P0, GUN, at(1, 1));
        let victim = w.spawn_unit(P1, HARVESTER, at(14, 5));
        w.units[1].health = 10;
        w.step(&[order(P0, &[gun], order_to(at(28, 1)), false)]);
        let mut deepest = Fx::ZERO;
        for _ in 0..600 {
            w.step(&[]);
            deepest = deepest.max(w.unit(gun).expect("alive").pos.y);
            if w.unit(gun).expect("alive").order.is_none() {
                break;
            }
        }
        (w, gun, victim, deepest)
    }

    #[test]
    fn an_attack_move_takes_on_enemies_near_its_way_then_carries_on() {
        let (w, gun, victim, deepest) = pass_by(Order::AttackMove);
        assert!(w.unit(victim).is_none(), "destroyed on the way");
        assert!(
            deepest > Fx::from_int(2),
            "left its line to chase: {deepest:?}"
        );
        let g = w.unit(gun).expect("alive");
        assert_eq!((g.order, g.pos), (None, at(28, 1)));
    }

    #[test]
    fn a_plain_move_keeps_its_course() {
        let (w, gun, victim, deepest) = pass_by(Order::Move);
        assert_eq!(health(&w, victim), Some(10), "never in range");
        assert_eq!(deepest, Fx::from_ratio(3, 2));
        assert_eq!(w.unit(gun).expect("alive").pos, at(28, 1));
    }

    #[test]
    fn moving_units_fire_at_enemies_in_range_without_stopping() {
        let mut w = world(30, 6);
        let gun = w.spawn_unit(P0, GUN, at(1, 1));
        let victim = w.spawn_unit(P1, HARVESTER, at(14, 3));
        w.step(&[order(P0, &[gun], Order::Move(at(28, 1)), false)]);
        let ticks = run_until(&mut w, 300, |w| w.unit(gun).expect("alive").order.is_none());
        assert!(
            health(&w, victim).expect("alive") < 200,
            "shot at in passing"
        );
        // 27 tiles at a quarter tile per tick: never held up.
        assert!(ticks <= 108, "{ticks}");
    }

    #[test]
    fn guards_chase_enemies_near_their_post_and_return() {
        let mut w = world(24, 8);
        let gun = w.spawn_unit(P0, GUN, at(2, 2));
        let victim = w.spawn_unit(P1, HARVESTER, at(10, 2));
        w.units[1].health = 10;
        w.step(&[order(P0, &[gun], Order::Guard(at(2, 2)), false)]);
        // 8 tiles off: beyond range and chase (5); the guard stays put.
        for _ in 0..30 {
            w.step(&[]);
        }
        assert_eq!(w.unit(gun).expect("alive").pos, at(2, 2));
        assert_eq!(health(&w, victim), Some(10));
        // The harvester comes within 4.5 tiles of the post: chased and destroyed.
        w.step(&[order(
            P1,
            &[victim],
            Order::Move(FxVec::new(Fx::from_int(7), Fx::from_ratio(5, 2))),
            false,
        )]);
        run_until(&mut w, 300, |w| w.unit(victim).is_none());
        // Back to the post, still guarding.
        run_until(&mut w, 300, |w| {
            let g = w.unit(gun).expect("alive");
            g.target.is_none() && in_range(g.pos, at(2, 2), Fx::ONE)
        });
        let g = w.unit(gun).expect("alive");
        assert_eq!(g.order, Some(Order::Guard(at(2, 2))));
        // A queued order ends the guard.
        w.step(&[order(P0, &[gun], Order::Move(at(20, 6)), true)]);
        assert_eq!(
            w.unit(gun).expect("alive").order,
            Some(Order::Move(at(20, 6)))
        );
    }

    #[test]
    fn attack_orders_need_an_armed_unit_and_an_enemy() {
        let mut w = world(12, 4);
        let gun = w.spawn_unit(P0, GUN, at(1, 1));
        let own = w.spawn_unit(P0, HARVESTER, at(5, 1));
        let enemy = w.spawn_unit(P1, HARVESTER, at(9, 1));
        w.step(&[
            order(P0, &[gun], Order::Attack(Target::Unit(own)), false),
            order(P0, &[own], Order::Attack(Target::Unit(enemy)), false),
            order(P0, &[own], Order::AttackMove(at(9, 2)), false),
            order(P0, &[own], Order::Guard(at(9, 2)), false),
            order(P0, &[gun], Order::Attack(Target::Unit(UnitId(99))), false),
            order(
                P0,
                &[gun],
                Order::Attack(Target::Building(BuildingId(0))),
                false,
            ),
            order(P1, &[gun], Order::Attack(Target::Unit(enemy)), false),
        ]);
        for id in [gun, own] {
            assert_eq!(w.unit(id).expect("alive").order, None, "{id:?}");
        }
        assert_eq!(w.unit(gun).expect("alive").pos, at(1, 1));
        w.step(&[order(P0, &[gun], Order::Attack(Target::Unit(enemy)), false)]);
        assert_eq!(
            w.unit(gun).expect("alive").order,
            Some(Order::Attack(Target::Unit(enemy)))
        );
    }
}
