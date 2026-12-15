//! How harvesters on the world notice threats and react to fresh ones (see [`economy`]).

use alloc::vec::Vec;

use crate::base::economy::{self, Threat};
use crate::fx::FxVec;
use crate::rules::PlayerId;
use crate::units::combat::{self, Target};
use crate::world::World;

impl World {
    /// Notes a threat for the owner of harvester `i` around every armed enemy unit, then
    /// every armed enemy building (around its [`muzzle`](combat::muzzle)), that they see
    /// and whose weapon range plus the threat margin covers the harvester, in id order (see
    /// [`economy`]).
    pub(super) fn spot_threats(&mut self, i: usize) {
        let (owner, pos) = (self.units[i].owner, self.units[i].pos);
        let margin = self.rules.threat_margin;
        let threat = |centre, range, seen: bool| {
            let threat = Threat {
                owner,
                centre,
                reach: range + margin,
                seen: self.tick(),
            };
            (threat.covers(pos) && seen).then_some(threat)
        };
        let units = (self.units.iter())
            .filter(|u| u.owner != owner)
            .filter_map(|u| {
                let range = self.rules.unit_weapon(u.kind)?.range;
                threat(u.pos, range, self.sees(owner, Target::Unit(u.id)))
            });
        let buildings = (self.buildings.iter())
            .filter(|b| b.owner != owner)
            .filter_map(|b| {
                let range = self.rules.building_weapon(b.kind)?.range;
                let seen = self.sees(owner, Target::Building(b.id));
                threat(combat::muzzle(b), range, seen)
            });
        let spotted: Vec<Threat> = units.chain(buildings).collect();
        for threat in spotted {
            economy::note_threat(&mut self.threats, threat);
        }
    }

    /// Whether harvester `i` stands in a fresh threat ([`World::in_fresh_threat`]) and its way
    /// leads deeper in: the neighbouring tile in the direction of its next waypoint is nearer
    /// that threat's centre than its own tile is (the rule its route search follows).
    pub(super) fn heading_into_fire(&self, i: usize) -> bool {
        let unit = &self.units[i];
        let Some(&next) = unit.path.first() else {
            return false;
        };
        let (x, y) = unit.pos.tile();
        let (nx, ny) = next.tile();
        let step = (x + (nx - x).signum(), y + (ny - y).signum());
        let (here, ahead) = (FxVec::tile_center(x, y), FxVec::tile_center(step.0, step.1));
        self.threats.iter().any(|t| {
            t.owner == unit.owner
                && t.seen + 1 >= self.tick()
                && t.covers(unit.pos)
                && t.centre.distance_sq(ahead) < t.centre.distance_sq(here)
        })
    }

    /// The threats on record to `owner`'s harvesters, in the order they were first noted.
    pub(super) fn threats_to(&self, owner: PlayerId) -> Vec<Threat> {
        self.threats
            .iter()
            .filter(|t| t.owner == owner)
            .copied()
            .collect()
    }

    /// Whether `point` lies in a threat to `owner`'s harvesters noted this tick or the last.
    pub(super) fn in_fresh_threat(&self, owner: PlayerId, point: FxVec) -> bool {
        self.threats
            .iter()
            .any(|t| t.owner == owner && t.seen + 1 >= self.tick() && t.covers(point))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::economy::harvesters::tests::{GUN, P0, P1, field};
    use crate::fx::Fx;
    use crate::world::UnitId;

    /// [`field`] without ore or refinery, with guns at the listed tiles, sight up to date and
    /// no step run: player 0's harvester at tile (6, 4) and its index.
    fn quiet_field(guns: &[(PlayerId, (i32, i32))]) -> (World, UnitId, usize) {
        let (mut world, id) = field(&[], false);
        for &(owner, (x, y)) in guns {
            world.spawn_unit(owner, GUN, FxVec::tile_center(x, y));
        }
        world.update_vision();
        let i = world.unit_index(id).expect("the harvester");
        (world, id, i)
    }

    fn threat(owner: PlayerId, (x, y): (i32, i32), seen: u64) -> Threat {
        Threat {
            owner,
            centre: FxVec::tile_center(x, y),
            reach: Fx::from_int(2),
            seen,
        }
    }

    #[test]
    fn an_armed_enemy_in_sight_and_in_reach_is_noted() {
        // Gun range 3 plus margin 1 reaches the harvester 3 tiles away; it sees 4 tiles.
        let (mut world, _, i) = quiet_field(&[(P1, (9, 4))]);
        world.spot_threats(i);
        let noted = Threat {
            owner: P0,
            centre: FxVec::tile_center(9, 4),
            reach: Fx::from_int(4),
            seen: world.tick(),
        };
        assert_eq!(world.threats_to(P0), [noted]);
    }

    #[test]
    fn enemies_out_of_reach_and_friends_are_not_noted() {
        let (mut world, _, i) = quiet_field(&[(P1, (12, 4)), (P0, (7, 4))]);
        world.spot_threats(i);
        assert_eq!(world.threats_to(P0), []);
    }

    #[test]
    fn only_threats_of_this_tick_or_the_last_are_fresh() {
        let (mut world, _, _) = quiet_field(&[]);
        world.step(&[]);
        world.threats.clear();
        let now = world.tick();
        world.threats.push(threat(P0, (4, 4), now - 1));
        world.threats.push(threat(P1, (14, 4), now));
        assert!(world.in_fresh_threat(P0, FxVec::tile_center(5, 4)));
        // Outside the reach, or another player's.
        assert!(!world.in_fresh_threat(P0, FxVec::tile_center(8, 4)));
        assert!(!world.in_fresh_threat(P0, FxVec::tile_center(14, 4)));
        // Two ticks later it is stale.
        world.step(&[]);
        world.threats.retain(|t| t.owner == P0);
        assert!(!world.in_fresh_threat(P0, FxVec::tile_center(5, 4)));
    }

    #[test]
    fn threats_to_a_player_keep_the_order_they_were_noted_in() {
        let (mut world, _, _) = quiet_field(&[]);
        let (a, b, c) = (
            threat(P0, (2, 2), 0),
            threat(P1, (5, 5), 0),
            threat(P0, (9, 1), 0),
        );
        world.threats.extend([a, b, c]);
        assert_eq!(world.threats_to(P0), [a, c]);
        assert_eq!(world.threats_to(P1), [b]);
    }

    #[test]
    fn a_harvester_heads_into_fire_only_when_its_next_step_nears_the_threat() {
        let (mut world, id, i) = quiet_field(&[]);
        world.threats.push(threat(P0, (8, 4), world.tick()));
        // No way to follow.
        world.unit_mut(id).unwrap().path.clear();
        assert!(!world.heading_into_fire(i));
        // Its next waypoint is east, toward the threat at (8, 4).
        world.unit_mut(id).unwrap().path = alloc::vec![FxVec::tile_center(10, 4)];
        assert!(world.heading_into_fire(i));
        // West, away from it.
        world.unit_mut(id).unwrap().path = alloc::vec![FxVec::tile_center(2, 4)];
        assert!(!world.heading_into_fire(i));
    }
}
