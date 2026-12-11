//! Shots in flight: launching, flying in fixed-point 3D, terrain, hits and landing (see
//! "Projectiles" in the module docs of [`combat`](super)).

mod flight;
#[cfg(test)]
mod tests;

pub use flight::{ArcPath, BUILDING_HIT_LIFT, HIT_LIFT, MUZZLE_LIFT, SAMPLE};

use flight::Point;

use super::{Course, Projectile, ProjectileId, Target, in_range};
use crate::base::economy::{self, Threat};
use crate::destruction::Event;
use crate::fx::{Fx, FxVec};
use crate::rules::{Flight, PlayerId, Rules, WeaponKind, WeaponType};
use crate::world::World;

/// How a weapon's shells fly: what a launch and a check for a clear shot need of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::units::combat) struct Shot {
    flight: Flight,
    /// Tiles a shell flies per tick, over the ground.
    speed: Fx,
}

impl Shot {
    /// How `weapon`'s shells fly.
    pub(in crate::units::combat) fn of(weapon: &WeaponType) -> Shot {
        Shot {
            flight: weapon.flight,
            speed: weapon.projectile_speed,
        }
    }

    /// The arc a lobbed shell flies from `start` to `land`; `None` for direct fire.
    fn arc(self, start: Point, land: Point) -> Option<ArcPath> {
        match self.flight {
            Flight::Direct => None,
            Flight::Arc { rise, hit_radius } => {
                Some(ArcPath::new(start, land, self.speed, rise, hit_radius))
            }
        }
    }
}

impl World {
    /// Fires a shot of `weapon` by `owner` from `from` at `target`, now at `aim`: the next
    /// projectile id, leaving [`MUZZLE_LIFT`] over the ground. Nothing if the rules lack the
    /// weapon.
    pub(super) fn launch(
        &mut self,
        owner: PlayerId,
        weapon: WeaponKind,
        from: FxVec,
        target: Target,
        aim: FxVec,
    ) {
        let Some(stats) = self.rules.weapon(weapon) else {
            return;
        };
        let start = self.muzzle_point(from);
        let course = match Shot::of(stats).arc(start, self.aim_point(target, aim)) {
            Some(arc) => Course::Arc(arc),
            None => Course::Guided,
        };
        let id = self.next_projectile_id;
        self.next_projectile_id += 1;
        self.projectiles.push(Projectile {
            id: ProjectileId(id),
            owner,
            weapon,
            from,
            pos: from,
            prev_pos: from,
            height: start.height,
            prev_height: start.height,
            target,
            aim,
            course,
        });
    }

    /// Whether `shot` from a muzzle at `from` reaches `target` at its point `point` with the
    /// ground nowhere in the way: the straight line for direct fire, the arc it would fly
    /// for a lobbed shell, sampled as the shell's flight is.
    pub(in crate::units::combat) fn clear_shot(
        &self,
        shot: Shot,
        from: FxVec,
        target: Target,
        point: FxVec,
    ) -> bool {
        let (muzzle, land) = (self.muzzle_point(from), self.aim_point(target, point));
        match shot.arc(muzzle, land) {
            Some(arc) => arc.caught(&self.map, from, point).is_none(),
            None => flight::caught(&self.map, muzzle, land).is_none(),
        }
    }

    /// The point in the air a shot fired from a shooter at `from` leaves: [`MUZZLE_LIFT`]
    /// over the ground.
    fn muzzle_point(&self, from: FxVec) -> Point {
        Point {
            pos: from,
            height: self.map.height_at(from) + MUZZLE_LIFT,
        }
    }

    /// The point in the air shells fly to at `target`'s map point `pos`: [`HIT_LIFT`] over
    /// the ground for a unit, [`BUILDING_HIT_LIFT`] for a building.
    fn aim_point(&self, target: Target, pos: FxVec) -> Point {
        let lift = match target {
            Target::Unit(_) => HIT_LIFT,
            Target::Building(_) => BUILDING_HIT_LIFT,
        };
        Point {
            pos,
            height: self.map.height_at(pos) + lift,
        }
    }

    /// Moves every projectile one tick, in id order: terrain catches it, it arrives (and hits
    /// or misses) or it flies on (see the module docs).
    pub(crate) fn run_projectiles(&mut self) {
        let mut projectiles = core::mem::take(&mut self.projectiles);
        projectiles.retain_mut(|p| {
            p.prev_pos = p.pos;
            p.prev_height = p.height;
            // A projectile whose weapon the rules no longer have has nothing to fly with.
            let Some(speed) = self.rules.weapon(p.weapon).map(|w| w.projectile_speed) else {
                return false;
            };
            let here = Point {
                pos: p.pos,
                height: p.height,
            };
            let (next, arrived) = match &mut p.course {
                Course::Guided => {
                    if let Some(point) = self.target_point(p.target, p.pos) {
                        p.aim = point;
                    }
                    let next = flight::guided_step(here, self.aim_point(p.target, p.aim), speed);
                    (next, next.pos == p.aim)
                }
                Course::Arc(arc) => {
                    arc.flown += 1;
                    (arc.point(p.from, p.aim, arc.flown), arc.flown >= arc.ticks)
                }
            };
            if let Some(ground) = flight::caught(&self.map, here, next) {
                self.land(p.id, ground);
                return false;
            }
            p.pos = next.pos;
            p.height = next.height;
            if !arrived {
                return true;
            }
            if self.strikes(p) {
                self.hit(p);
            }
            self.land(p.id, next);
            false
        });
        self.projectiles = projectiles;
    }

    /// Whether `projectile`, arrived, strikes its target: a guided shell always does, an arc
    /// if its target's point is within the hit radius of where it lands.
    fn strikes(&self, projectile: &Projectile) -> bool {
        match projectile.course {
            Course::Guided => true,
            Course::Arc(arc) => self
                .target_point(projectile.target, projectile.aim)
                .is_some_and(|point| in_range(projectile.aim, point, arc.hit_radius)),
        }
    }

    /// Records that projectile `id` came down at `at`.
    fn land(&mut self, id: ProjectileId, at: Point) {
        self.events.push(Event::ShellLanded {
            projectile: id,
            pos: at.pos,
            height: at.height,
        });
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
