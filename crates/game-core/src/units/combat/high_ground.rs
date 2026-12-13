//! High ground in combat: the longer reach downhill and no blind fire uphill (see "High
//! ground" in the module docs of [`combat`](super)).

use super::Target;
use crate::fx::{Fx, FxVec};
use crate::rules::PlayerId;
use crate::world::World;

impl World {
    /// The plateau level `target` stands at ([`Map::level_at`](crate::Map::level_at)): a
    /// unit's tile, or a building's (built on flat ground) north-west tile. `None` if gone.
    pub(super) fn target_level(&self, target: Target) -> Option<u8> {
        let (x, y) = match target {
            Target::Unit(id) => self.unit(id)?.pos.tile(),
            Target::Building(id) => self.building(id)?.origin,
        };
        Some(self.map.level_at(x, y))
    }

    /// The plateau level of the tile under `pos`.
    fn level_under(&self, pos: FxVec) -> u8 {
        let (x, y) = pos.tile();
        self.map.level_at(x, y)
    }

    /// How far a weapon reaching `reach` from `from` reaches `target`: farther when `from`
    /// stands above it.
    pub(super) fn reach_to(&self, reach: Fx, from: FxVec, target: Target) -> Fx {
        let shooter = self.level_under(from);
        let below = self.target_level(target).unwrap_or(shooter);
        self.rules.high_ground.reach(reach, shooter, below)
    }

    /// The farthest a weapon reaching `reach` from `from` reaches any target: one on the
    /// lowest ground.
    pub(super) fn farthest_reach(&self, reach: Fx, from: FxVec) -> Fx {
        let lowest = 0;
        (self.rules.high_ground).reach(reach, self.level_under(from), lowest)
    }

    /// Whether `player` may fire from `from` at `target`: never blind uphill, so only when
    /// the target stands no higher than `from`, or `player` sees it.
    pub(super) fn may_fire_at(&self, player: PlayerId, from: FxVec, target: Target) -> bool {
        self.target_level(target)
            .is_some_and(|level| level <= self.level_under(from) || self.sees(player, target))
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{GUN, HARVESTER, P0, P1, at, order};
    use super::*;
    use crate::HighGround;
    use crate::command::Order;
    use crate::map::{Map, Terrain};
    use crate::rules::Rules;
    use crate::rules::tests::{MORTAR, TURRET, rules, with_mortar, with_turret};

    /// A `width`×`height` rock map whose tiles from column `x0` to `x1` are raised one level,
    /// all rows; the column beside the raised ones (where there is one) is the cliff.
    fn plateau(width: i32, height: i32, (x0, x1): (i32, i32)) -> Map {
        let mut map = Map::new(width, height);
        for y in 0..height {
            for x in 0..width {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        for cy in 0..=height {
            for cx in x0..=x1 + 1 {
                map.set_corner_height(cx, cy, Map::STEPS_PER_LEVEL);
            }
        }
        map
    }

    /// `rules` with this high ground.
    fn with_high_ground(rules: Rules, sight: i32, range: Fx) -> Rules {
        Rules {
            high_ground: HighGround { sight, range },
            ..rules
        }
    }

    /// Steps `ticks` times; whether any shot was fired.
    fn fires_within(w: &mut World, ticks: u32) -> bool {
        let first = w.next_projectile_id;
        for _ in 0..ticks {
            w.step(&[]);
        }
        w.next_projectile_id > first
    }

    #[test]
    fn a_gun_on_high_ground_reaches_one_level_farther_downhill_only() {
        // Tiles 0 to 4 at level 1, tile 5 the cliff; the gun reaches 3 tiles, the targets
        // stand 4 tiles off.
        for (range, fires) in [(Fx::ZERO, false), (Fx::ONE, true)] {
            let map = plateau(16, 5, (0, 4));
            let mut w = World::new(with_high_ground(rules(), 0, range), map, 1);
            w.spawn_unit(P0, GUN, at(4, 2));
            let below = w.spawn_unit(P1, HARVESTER, at(8, 2));
            assert!(w.sees(P0, Target::Unit(below)));
            assert_eq!(fires_within(&mut w, 10), fires, "extra range {range}");
        }
        // Shooting uphill, the gun reaches its own 3 tiles, though it sees the target.
        let map = plateau(16, 5, (0, 4));
        let mut w = World::new(with_high_ground(rules(), 0, Fx::ONE), map, 1);
        w.spawn_unit(P0, GUN, at(8, 2));
        let above = w.spawn_unit(P1, HARVESTER, at(4, 2));
        assert!(w.sees(P0, Target::Unit(above)));
        assert!(!fires_within(&mut w, 10));
    }

    #[test]
    fn a_turret_on_high_ground_sees_and_reaches_farther() {
        // The turret (sight 4, the gun's 3 tiles) on level 1 at the plateau's edge fires from
        // (3.5, 1.5) at a harvester 5 tiles off below: only with a level's extra sight (1)
        // and extra range (2).
        let cases = [
            (0, Fx::from_int(2), false),
            (1, Fx::ONE, false),
            (1, Fx::from_int(2), true),
        ];
        for (sight, range, fires) in cases {
            let map = plateau(16, 5, (0, 4));
            let mut w = World::new(with_high_ground(with_turret(), sight, range), map, 1);
            w.spawn_building(P0, TURRET, (3, 1)).expect("on flat rock");
            let below = w.spawn_unit(P1, HARVESTER, at(8, 1));
            assert_eq!(w.sees(P0, Target::Unit(below)), sight > 0);
            assert_eq!(
                fires_within(&mut w, 10),
                fires,
                "sight {sight}, range {range}"
            );
        }
    }

    #[test]
    fn an_attack_order_never_fires_blind_uphill_but_fires_blind_on_level_ground() {
        for raised in [false, true] {
            // The target 7 tiles east of the mortar (range 8, sight 5): out of its sight, so
            // seen only while the spotter is near it. Raised, it stands on a plateau from
            // column 14 (the cliff on 13).
            let map = if raised {
                plateau(24, 9, (14, 23))
            } else {
                plateau(24, 9, (24, 23))
            };
            let mut w = World::new(with_mortar(), map, 1);
            let mortar = w.spawn_unit(P0, MORTAR, at(8, 4));
            let target = w.spawn_unit(P1, HARVESTER, at(15, 4));
            let spotter = w.spawn_unit(P0, HARVESTER, at(16, 4));
            w.step(&[
                order(P0, &[mortar], Order::Attack(Target::Unit(target)), false),
                order(P0, &[spotter], Order::Move(at(22, 8)), false),
            ]);
            let (mut blind_ticks, mut blind_shots, mut seen_shots) = (0, 0, 0);
            for _ in 0..400 {
                if w.unit(target).is_none() {
                    break;
                }
                let seen = w.sees(P0, Target::Unit(target));
                let first = w.next_projectile_id;
                w.step(&[]);
                let fired = w.next_projectile_id - first;
                if seen {
                    seen_shots += fired;
                } else {
                    blind_ticks += 1;
                    blind_shots += fired;
                }
            }
            assert!(blind_ticks > 0, "the spotter left");
            if raised {
                assert_eq!(blind_shots, 0, "never blind uphill");
                // It closes in until it sees the target again, and finishes it.
                assert!(seen_shots > 0);
                assert!(w.unit(target).is_none(), "destroyed");
            } else {
                assert!(blind_shots > 0, "blind on level ground");
                let mortar = w.unit(mortar).expect("alive");
                assert_eq!(mortar.pos, at(8, 4), "fired from where it stood");
            }
        }
    }
}
