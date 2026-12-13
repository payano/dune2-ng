//! Armed buildings: aiming and firing from the footprint's middle, reloading at the
//! production speed while short of power (see "Armed buildings" in the module docs of
//! [`combat`](super)).

use alloc::vec::Vec;

use super::{Line, armament};
use crate::base::building::Building;
use crate::base::power::Power;
use crate::fx::{Fx, FxVec};
use crate::rules::PlayerId;
use crate::world::World;

/// Where an armed building fires from and measures its range from: the middle of its
/// footprint.
#[must_use]
pub fn muzzle(building: &Building) -> FxVec {
    let (x, y) = building.origin;
    let (w, h) = building.size;
    FxVec::new(Fx::from_ratio(2 * x + w, 2), Fx::from_ratio(2 * y + h, 2))
}

impl World {
    /// One tick of every armed building's targeting and firing, in id order (see the module
    /// docs). Runs right after [`World::run_combat`], whose filed targets it searches.
    pub(crate) fn run_building_combat(&mut self) {
        // Whether each owner's weapons reload this tick, counted once per owner per tick.
        let mut reloads: Vec<(PlayerId, bool)> = Vec::new();
        for i in 0..self.buildings.len() {
            let building = &self.buildings[i];
            let Some((kind, weapon)) = armament(
                &self.rules,
                self.rules.building(building.kind).and_then(|t| t.weapon),
            ) else {
                continue;
            };
            let (range, reload) = (weapon.range, weapon.reload);
            let (owner, from) = (building.owner, muzzle(building));
            let reloading = if let Some(&(_, r)) = reloads.iter().find(|(p, _)| *p == owner) {
                r
            } else {
                let r = Power::of(&self.rules, &self.buildings, owner)
                    .advances(self.rules.low_power_min_speed, self.tick());
                reloads.push((owner, r));
                r
            };
            let aim = self.keep_or_find(owner, building.aim, from, range, Line::of(weapon));
            let point = aim.and_then(|t| self.target_point(t, from));
            let building = &mut self.buildings[i];
            building.aim = aim;
            if reloading {
                building.cooldown = building.cooldown.saturating_sub(1);
            }
            if let (Some(target), Some(point), 0) = (aim, point, building.cooldown) {
                building.cooldown = reload;
                self.launch(owner, kind, from, target, point);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::super::Target;
    use super::super::test_support::{HARVESTER, P0, P1, at, health, order, run_until};
    use super::*;
    use crate::base::building::BuildingId;
    use crate::command::Order;
    use crate::map::{Map, Terrain};
    use crate::rules::BuildingKind;
    use crate::rules::tests::{TURRET, with_turret};

    /// A `width`×`height` rock map with the test turret type ([`with_turret`]).
    fn turret_world(width: i32, height: i32) -> World {
        let mut map = Map::new(width, height);
        for y in 0..height {
            for x in 0..width {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        World::new(with_turret(), map, 1)
    }

    /// The 1×1 building of the test rules that supplies 30 power.
    const POST: BuildingKind = BuildingKind(2);

    #[test]
    fn an_armed_building_fires_at_enemies_in_range_only() {
        let mut w = turret_world(12, 6);
        let turret = w.spawn_building(P0, TURRET, (1, 1)).unwrap();
        w.spawn_building(P0, POST, (8, 4)).unwrap();
        // From the middle of (1, 1): exactly 3 tiles (in range), just past 3 tiles, and an
        // own unit nearer still.
        let near = w.spawn_unit(P1, HARVESTER, at(4, 1));
        let far = w.spawn_unit(
            P1,
            HARVESTER,
            FxVec::new(Fx::from_ratio(3, 2), Fx::from_ratio(9, 2) + Fx::EPSILON),
        );
        let own = w.spawn_unit(P0, HARVESTER, at(2, 1));
        let mut hits = Vec::new();
        for tick in 0..30 {
            let before = health(&w, near).expect("alive");
            w.step(&[]);
            if health(&w, near).expect("alive") < before {
                hits.push(tick);
            }
        }
        // Fired at once and every 5 ticks, 3 tiles at half a tile per tick.
        assert_eq!(hits, [5, 10, 15, 20, 25]);
        let b = w.building(turret).unwrap();
        assert_eq!(b.aim, Some(Target::Unit(near)));
        assert_eq!(health(&w, far), Some(200));
        assert_eq!(health(&w, own), Some(200));
        assert!(w.projectiles().iter().all(|p| p.from == muzzle(b)));
        assert_eq!(
            muzzle(b),
            FxVec::new(Fx::from_ratio(3, 2), Fx::from_ratio(3, 2))
        );
    }

    #[test]
    fn an_armed_building_turns_to_buildings_with_no_unit_in_range() {
        let mut w = turret_world(12, 6);
        let turret = w.spawn_building(P0, TURRET, (1, 1)).unwrap();
        w.spawn_building(P0, POST, (1, 4)).unwrap();
        // A tile's gap: 2 tiles from the turret's middle to the post's nearest edge.
        let post = w.spawn_building(P1, POST, (4, 1)).unwrap();
        let unit = w.spawn_unit(P1, HARVESTER, at(9, 1));
        w.step(&[]);
        assert_eq!(
            w.building(turret).unwrap().aim,
            Some(Target::Building(post))
        );
        // Like a unit's, a kept aim stays while it qualifies, even with a unit now in range.
        w.step(&[order(P1, &[unit], Order::Move(at(5, 2)), false)]);
        run_until(&mut w, 100, |w| {
            w.unit(unit).is_some_and(|u| u.pos == at(5, 2))
        });
        assert_eq!(
            w.building(turret).unwrap().aim,
            Some(Target::Building(post))
        );
    }

    /// The ticks, from 0, in which `turret` fires during the next `ticks` steps.
    fn shots_of(w: &mut World, turret: BuildingId, ticks: u64) -> Vec<u64> {
        let from = muzzle(w.building(turret).expect("standing"));
        let mut seen = w.next_projectile_id;
        let mut shots = Vec::new();
        for tick in 0..ticks {
            w.step(&[]);
            if w.projectiles()
                .iter()
                .any(|p| p.id.0 >= seen && p.from == from)
            {
                shots.push(tick);
            }
            seen = w.next_projectile_id;
        }
        shots
    }

    #[test]
    fn an_armed_building_reloads_at_the_production_speed_while_short_of_power() {
        // Three turrets use 30. With the yard (20) they run at two thirds; with nothing
        // supplied, at the floor (25%); a post (30) more ends the shortage.
        let short_world = |supply: bool| {
            let mut w = turret_world(12, 6);
            if supply {
                w.spawn_building(P0, BuildingKind(0), (8, 0)).unwrap();
            }
            let turret = w.spawn_building(P0, TURRET, (1, 1)).unwrap();
            w.spawn_building(P0, TURRET, (1, 4)).unwrap();
            w.spawn_building(P0, TURRET, (4, 4)).unwrap();
            // Only the first turret reaches it; 200 hp outlasts every run below.
            let near = w.spawn_unit(P1, HARVESTER, at(3, 1));
            (w, turret, near)
        };
        let (mut w, turret, near) = short_world(true);
        assert!(w.power(P0).is_short());
        let (num, den) = w.power(P0).speed(25);
        assert_eq!(num * 3, den * 2);
        let shots = shots_of(&mut w, turret, 60);
        // Fires at once (loaded), then 5 ticks of reload take 7 or 8 (every 7.5 on average).
        assert_eq!(shots, [0, 7, 14, 22, 29, 37, 44, 52, 59]);
        assert_eq!(w.building(turret).unwrap().aim, Some(Target::Unit(near)));
        assert!(health(&w, near).is_some());

        let (mut w, turret, _) = short_world(false);
        assert_eq!(shots_of(&mut w, turret, 60), [0, 19, 39, 59]);

        // A post ends the shortage: full speed, a shot every 5 ticks.
        let (mut w, turret, _) = short_world(true);
        w.spawn_building(P0, POST, (8, 4)).unwrap();
        assert!(!w.power(P0).is_short());
        assert_eq!(shots_of(&mut w, turret, 20), [0, 5, 10, 15]);
    }
}
