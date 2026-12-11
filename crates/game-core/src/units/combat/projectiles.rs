//! Shots in flight: launching, guided flight and hits (see "Projectiles" in the module docs
//! of [`combat`](super)).

use super::{Projectile, ProjectileId, Target};
use crate::base::economy::{self, Threat};
use crate::fx::FxVec;
use crate::rules::{PlayerId, Rules, WeaponKind};
use crate::world::World;

impl World {
    /// Fires a shot of `weapon` by `owner` from `from` at `target`, now at `aim`: the next
    /// projectile id.
    pub(super) fn launch(
        &mut self,
        owner: PlayerId,
        weapon: WeaponKind,
        from: FxVec,
        target: Target,
        aim: FxVec,
    ) {
        let id = self.next_projectile_id;
        self.next_projectile_id += 1;
        self.projectiles.push(Projectile {
            id: ProjectileId(id),
            owner,
            weapon,
            from,
            pos: from,
            prev_pos: from,
            target,
            aim,
        });
    }

    /// Moves every projectile one tick, in id order, and applies the hits (see the module
    /// docs).
    pub(crate) fn run_projectiles(&mut self) {
        let mut projectiles = core::mem::take(&mut self.projectiles);
        projectiles.retain_mut(|p| {
            p.prev_pos = p.pos;
            if let Some(point) = self.target_point(p.target, p.pos) {
                p.aim = point;
            }
            // A projectile whose weapon the rules no longer have has nothing to fly with.
            let Some(weapon) = self.rules.weapon(p.weapon) else {
                return false;
            };
            p.pos = p.pos.step_towards(p.aim, weapon.projectile_speed);
            if p.pos != p.aim {
                return true;
            }
            self.hit(p);
            false
        });
        self.projectiles = projectiles;
    }

    /// The target of `projectile`, if it still exists, takes its hit. An enemy harvester hit
    /// notes a threat around the point the shot came from (see
    /// [`economy`](crate::base::economy)).
    fn hit(&mut self, projectile: &Projectile) {
        let target = projectile.target;
        let rules: &Rules = &self.rules;
        let Some(weapon) = rules.weapon(projectile.weapon) else {
            return;
        };
        if let Target::Unit(id) = target
            && let Some(unit) = self.unit(id)
            && unit.harvest.is_some()
            && unit.owner != projectile.owner
        {
            let threat = Threat {
                owner: unit.owner,
                centre: projectile.from,
                reach: weapon.range + rules.threat_margin,
                seen: self.tick(),
            };
            economy::note_threat(&mut self.threats, threat);
        }
        let health = match target {
            Target::Unit(id) => self.unit_index(id).and_then(|i| {
                let unit = &mut self.units[i];
                let armour = rules.unit(unit.kind)?.armour;
                Some((&mut unit.health, armour))
            }),
            Target::Building(id) => self
                .buildings
                .binary_search_by_key(&id, |b| b.id)
                .ok()
                .and_then(|i| {
                    let building = &mut self.buildings[i];
                    let armour = rules.building(building.kind)?.armour;
                    Some((&mut building.health, armour))
                }),
        };
        if let Some((health, armour)) = health {
            *health = health.saturating_sub(weapon.damage_to(armour));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{GUN, HARVESTER, P0, P1, at, health, run_until, world};

    #[test]
    fn a_shot_at_a_destroyed_target_lands_harmlessly() {
        let mut w = world(12, 6);
        let gun = w.spawn_unit(P0, GUN, at(1, 1));
        let victim = w.spawn_unit(P1, HARVESTER, at(4, 1));
        // Out of range of (1, 1): sqrt(10) tiles.
        let bystander = w.spawn_unit(P1, HARVESTER, at(4, 2));
        w.step(&[]);
        assert_eq!(w.projectiles().len(), 1);
        w.units[1].health = 0;
        w.step(&[]);
        assert!(w.unit(victim).is_none());
        run_until(&mut w, 20, |w| w.projectiles().is_empty());
        assert_eq!(health(&w, bystander), Some(200));
        assert_eq!(w.unit(gun).expect("alive").aim, None);
        assert_eq!(w.next_projectile_id, 1);
    }
}
