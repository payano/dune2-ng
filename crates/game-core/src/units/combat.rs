//! Combat: health, armour, weapons and projectiles (M3-01), and how armed units pick, chase
//! and fire at targets (M3-02).
//!
//! # Health and armour
//! Every unit and building has hit points ([`Unit::health`], [`Building::health`]), starting
//! at its type's, and an armour type. A hit takes the weapon's damage times its percentage
//! against that armour ([`WeaponType::damage_to`]); at zero the unit or building is
//! destroyed at the end of the tick (see [`destruction`](crate::destruction)).
//!
//! # Weapons
//! An armed unit ([`UnitType::weapon`](crate::UnitType::weapon)) fires at its *aim*
//! ([`Unit::aim`]) whenever the aim is within the weapon's range ([`in_range`]) and the
//! weapon has reloaded: a shot sets [`Unit::cooldown`] to the reload time, and the cooldown
//! counts down by one every tick, so shots are `reload` ticks apart. Range is measured from
//! the shooter's position to a unit's position or the nearest point of a building's
//! footprint ([`World::target_point`]).
//!
//! # Projectiles
//! A shot launches a [`Projectile`] from the shooter's position. It is guided: every tick it
//! re-aims at its target's current point and flies up to its weapon's projectile speed
//! toward it; on reaching it, it hits, and the target takes the damage. If the target is
//! destroyed first, the projectile flies on to the target's last point and vanishes there
//! without effect. Projectiles never hit anything but their target.
//!
//! # Picking targets
//! Each tick, in unit id order, every armed unit settles its aim by its current order:
//! - [`Order::Attack`]: the ordered target, chased until it is in range; the order ends when
//!   the target is destroyed.
//! - [`Order::AttackMove`]: the unit heads for the point, but takes on any enemy within its
//!   range plus [`Rules::chase_range`] of where it is, chasing it until it is destroyed or
//!   gets that far away. Then it carries on to the point. The order ends when the unit stops
//!   there with nothing to fight.
//! - [`Order::Guard`]: like attack-move, but around the guarded point: the unit takes on
//!   enemies within its range plus the chase range of the point, and walks back to it
//!   afterwards. The order lasts until another order is queued after it.
//! - Anything else (idle, moving, a move order): the unit keeps its course and fires at
//!   enemies within range.
//!
//! A unit keeps its aim while that still qualifies, otherwise picks the nearest enemy that
//! does: units before buildings, walls last, ties to the lower id. Enemies are everything of another
//! player; outside an attack order, only those its owner sees qualify (see
//! [`vision`](crate::map::vision)). An attack order needs a target the player sees when it is
//! given, but is then followed out of sight. A unit chasing an aim out of range drives to it (a unit's position, or the
//! passable tile next to a building nearest to the chaser) and asks for a new path when its
//! quarry has moved more than a tile from where it was heading; in range, it stops.
//!
//! # Armed buildings
//! A building whose type has a weapon ([`BuildingType::weapon`](crate::BuildingType::weapon))
//! fights like a unit without orders, from the middle of its footprint ([`muzzle`]): after
//! the units, in id order, it keeps its aim ([`Building::aim`]) while that is an enemy its
//! owner sees within range, else picks the nearest such enemy (units before buildings, walls last, ties
//! to the lower id), and fires when the aim is in range and its cooldown
//! ([`Building::cooldown`]) is zero. Its reload needs power: while its owner is short
//! ([`Power::is_short`](crate::Power::is_short), counted when it aims) the cooldown counts
//! down only on the ticks the owner's production advances ([`Power::advances`]), so it
//! reloads at the production speed, never below
//! [`low_power_min_speed`](crate::Rules::low_power_min_speed) percent. It keeps aiming
//! meanwhile, and a loaded weapon fires at once.

use alloc::vec::Vec;

use crate::base::building::{Building, BuildingId, Footprint};
use crate::base::economy::{self, Threat};
use crate::base::power::Power;
use crate::command::Order;
use crate::fx::{Fx, FxVec};
use crate::rules::WeaponType;
use crate::rules::{PlayerId, Rules, WeaponKind};
use crate::units::crowd;
use crate::world::{Unit, UnitId, World};

/// What a unit aims at or a projectile flies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Target {
    /// A unit.
    Unit(UnitId),
    /// A building.
    Building(BuildingId),
}

/// Identifies a projectile for the lifetime of a world; assigned in increasing order and
/// never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProjectileId(pub u32);

/// A shot in flight (see the module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Projectile {
    /// Stable identity.
    pub id: ProjectileId,
    /// Who fired it.
    pub owner: PlayerId,
    /// The weapon that fired it: its speed and damage.
    pub weapon: WeaponKind,
    /// Where it was fired from, in tile units.
    pub from: FxVec,
    /// Current position in tile units.
    pub pos: FxVec,
    /// Position at the start of the most recent step (where it was launched, in its first).
    pub prev_pos: FxVec,
    /// What it flies to.
    pub target: Target,
    /// Where it flies to: the target's point when last seen.
    pub aim: FxVec,
}

/// Whether `to` is within `range` of `from` (inclusive).
#[must_use]
pub fn in_range(from: FxVec, to: FxVec, range: Fx) -> bool {
    distance_sq(from, to) <= square(range)
}

/// The squared distance in raw units squared. Exact: positions are within a map.
fn distance_sq(a: FxVec, b: FxVec) -> i64 {
    let dx = i64::from(b.x.raw()) - i64::from(a.x.raw());
    let dy = i64::from(b.y.raw()) - i64::from(a.y.raw());
    dx * dx + dy * dy
}

fn square(v: Fx) -> i64 {
    let r = i64::from(v.raw());
    r * r
}

/// The point of `building`'s footprint nearest `from` (on its edge, or `from` itself if
/// inside).
#[must_use]
pub fn nearest_point(building: &Building, from: FxVec) -> FxVec {
    let (x, y) = building.origin;
    let (w, h) = building.size;
    FxVec::new(
        from.x.clamp(Fx::from_int(x), Fx::from_int(x + w)),
        from.y.clamp(Fx::from_int(y), Fx::from_int(y + h)),
    )
}

/// Where an armed building fires from and measures its range from: the middle of its
/// footprint.
#[must_use]
pub fn muzzle(building: &Building) -> FxVec {
    let (x, y) = building.origin;
    let (w, h) = building.size;
    FxVec::new(Fx::from_ratio(2 * x + w, 2), Fx::from_ratio(2 * y + h, 2))
}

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

impl World {
    /// Projectiles in flight, sorted by id.
    #[must_use]
    pub fn projectiles(&self) -> &[Projectile] {
        &self.projectiles
    }

    /// Where `target` is, seen from `from`: a unit's position, or the point of a building's
    /// footprint nearest `from`. `None` if it is gone.
    #[must_use]
    pub fn target_point(&self, target: Target, from: FxVec) -> Option<FxVec> {
        match target {
            Target::Unit(id) => self.unit(id).map(|u| u.pos),
            Target::Building(id) => self.building(id).map(|b| nearest_point(b, from)),
        }
    }

    /// The owner of `target`, if it still exists.
    #[must_use]
    pub fn target_owner(&self, target: Target) -> Option<PlayerId> {
        match target {
            Target::Unit(id) => self.unit(id).map(|u| u.owner),
            Target::Building(id) => self.building(id).map(|b| b.owner),
        }
    }

    /// Whether `target` exists and belongs to someone other than `player`.
    pub(crate) fn is_enemy(&self, player: PlayerId, target: Target) -> bool {
        self.target_owner(target)
            .is_some_and(|owner| owner != player)
    }

    /// The nearest enemy of `player` sees within `reach` of `centre`: units first, then
    /// buildings other than walls, then walls; ties to the lower id.
    fn nearest_enemy(&self, player: PlayerId, centre: FxVec, reach: Fx) -> Option<Target> {
        let limit = square(reach);
        let mut best: Option<(i64, Target)> = None;
        for unit in self
            .units
            .iter()
            .filter(|u| u.owner != player && self.sees(player, Target::Unit(u.id)))
        {
            let d = distance_sq(centre, unit.pos);
            if d <= limit && best.is_none_or(|(b, _)| d < b) {
                best = Some((d, Target::Unit(unit.id)));
            }
        }
        if best.is_some() {
            return best.map(|(_, t)| t);
        }
        for walls in [false, true] {
            if best.is_some() {
                break;
            }
            for building in self.buildings.iter().filter(|b| {
                b.owner != player
                    && self.rules.building(b.kind).is_some_and(|t| t.wall) == walls
                    && self.sees(player, Target::Building(b.id))
            }) {
                let d = distance_sq(centre, nearest_point(building, centre));
                if d <= limit && best.is_none_or(|(b, _)| d < b) {
                    best = Some((d, Target::Building(building.id)));
                }
            }
        }
        best.map(|(_, t)| t)
    }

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

    /// One tick of every armed unit's targeting, chasing and firing, in id order (see the
    /// module docs).
    pub(crate) fn run_combat(&mut self) {
        for i in 0..self.units.len() {
            let unit = &self.units[i];
            let Some((kind, weapon)) = armament(
                &self.rules,
                self.rules.unit(unit.kind).and_then(|t| t.weapon),
            ) else {
                continue;
            };
            let (range, reload) = (weapon.range, weapon.reload);
            let (owner, pos, had_aim) = (unit.owner, unit.pos, unit.aim.is_some());
            let mode = match unit.order {
                Some(Order::Attack(target)) => Mode::Attack(target),
                Some(Order::AttackMove(_)) => Mode::Seek {
                    centre: pos,
                    reach: range + self.rules.chase_range,
                },
                Some(Order::Guard(point)) => Mode::Seek {
                    centre: point,
                    reach: range + self.rules.chase_range,
                },
                _ => Mode::Hold,
            };
            let keep_or_find = |centre: FxVec, reach: Fx| {
                let kept = unit.aim.filter(|&t| {
                    self.is_enemy(owner, t)
                        && self.sees(owner, t)
                        && self
                            .target_point(t, centre)
                            .is_some_and(|p| in_range(centre, p, reach))
                });
                kept.or_else(|| self.nearest_enemy(owner, centre, reach))
            };
            let aim = match mode {
                Mode::Attack(target) => Some(target).filter(|&t| self.is_enemy(owner, t)),
                Mode::Seek { centre, reach } => keep_or_find(centre, reach),
                Mode::Hold => keep_or_find(pos, range),
            };
            let point = aim.and_then(|t| self.target_point(t, pos));
            let in_reach = point.is_some_and(|p| in_range(pos, p, range));

            // Movement: chase or stop for the aim, or go back to the order's point.
            let mut head_for = None;
            match (mode, aim) {
                (Mode::Attack(_) | Mode::Seek { .. }, Some(target)) => {
                    if in_reach {
                        let unit = &mut self.units[i];
                        unit.target = None;
                        unit.path.clear();
                        unit.stall = 0;
                    } else if let Some(goal) = self.chase_point(target, pos) {
                        let far = self.units[i].target.is_none_or(|t| {
                            let ((ax, ay), (bx, by)) = (t.tile(), goal.tile());
                            (ax - bx).abs().max((ay - by).abs()) > 1
                        });
                        if far {
                            head_for = Some(goal);
                        }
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

            // Firing.
            let id = self.next_projectile_id;
            let unit = &mut self.units[i];
            unit.aim = aim;
            unit.cooldown = unit.cooldown.saturating_sub(1);
            if let (Some(target), Some(point), true, 0) = (aim, point, in_reach, unit.cooldown) {
                unit.cooldown = reload;
                self.next_projectile_id += 1;
                self.projectiles.push(Projectile {
                    id: ProjectileId(id),
                    owner,
                    weapon: kind,
                    from: pos,
                    pos,
                    prev_pos: pos,
                    target,
                    aim: point,
                });
            }
        }
    }

    /// One tick of every armed building's targeting and firing, in id order (see the module
    /// docs).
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
            let aim = building
                .aim
                .filter(|&t| {
                    self.is_enemy(owner, t)
                        && self.sees(owner, t)
                        && self
                            .target_point(t, from)
                            .is_some_and(|p| in_range(from, p, range))
                })
                .or_else(|| self.nearest_enemy(owner, from, range));
            let point = aim.and_then(|t| self.target_point(t, from));
            let id = self.next_projectile_id;
            let building = &mut self.buildings[i];
            building.aim = aim;
            if reloading {
                building.cooldown = building.cooldown.saturating_sub(1);
            }
            if let (Some(target), Some(point), 0) = (aim, point, building.cooldown) {
                building.cooldown = reload;
                self.next_projectile_id += 1;
                self.projectiles.push(Projectile {
                    id: ProjectileId(id),
                    owner,
                    weapon: kind,
                    from,
                    pos: from,
                    prev_pos: from,
                    target,
                    aim: point,
                });
            }
        }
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

/// The weapon in a unit or building type's weapon slot, with its type: `None` if the slot is
/// empty or names a weapon the rules lack.
fn armament(rules: &Rules, slot: Option<WeaponKind>) -> Option<(WeaponKind, &WeaponType)> {
    let kind = slot?;
    Some((kind, rules.weapon(kind)?))
}

/// Whether `unit` is armed under `rules`.
pub(crate) fn armed(rules: &Rules, unit: &Unit) -> bool {
    rules.unit(unit.kind).is_some_and(|t| t.weapon.is_some())
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::command::Command;
    use crate::map::{Map, Terrain};
    use crate::rules::tests::{TURRET, rules, with_turret};
    use crate::rules::{BuildingKind, UnitKind};

    const P0: PlayerId = PlayerId(0);
    const P1: PlayerId = PlayerId(1);
    /// The armed unit type of the test rules (gun: 10 damage, 3 tiles, every 5 ticks).
    const GUN: UnitKind = UnitKind(0);
    /// The unarmed, heavily armoured harvester (200 points; the gun does 5 to it).
    const HARVESTER: UnitKind = UnitKind(1);

    fn at(x: i32, y: i32) -> FxVec {
        FxVec::tile_center(x, y)
    }

    fn world(width: i32, height: i32) -> World {
        World::new(rules(), Map::new(width, height), 1)
    }

    fn order(player: PlayerId, units: &[UnitId], order: Order, queue: bool) -> Command {
        Command::Order {
            player,
            units: units.to_vec(),
            order,
            queue,
        }
    }

    fn health(world: &World, id: UnitId) -> Option<u32> {
        world.unit(id).map(|u| u.health)
    }

    /// Steps until `done` holds, at most `limit` ticks; returns the ticks taken.
    fn run_until(world: &mut World, limit: u32, done: impl Fn(&World) -> bool) -> u32 {
        for tick in 0..limit {
            if done(world) {
                return tick;
            }
            world.step(&[]);
        }
        panic!("not done after {limit} ticks");
    }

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
        assert!(in_range(at(1, 1), at(4, 1), Fx::from_int(3)));
        assert!(!in_range(at(1, 1), at(4, 1), Fx::from_int(3) - Fx::EPSILON));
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
        // It drives to the tile beside it nearest to itself.
        assert_eq!(w.unit(gun).expect("alive").target, Some(at(11, 2)));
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

    #[test]
    fn nearest_point_clamps_to_the_footprint() {
        let mut map = Map::new(8, 8);
        for y in 0..8 {
            for x in 0..8 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        let mut w = World::new(rules(), map, 1);
        let id = w
            .spawn_building(P1, BuildingKind(1), (3, 3))
            .expect("on rock");
        let b = w.building(id).expect("placed");
        let p = |x: i32, y: i32| FxVec::new(Fx::from_ratio(x, 2), Fx::from_ratio(y, 2));
        assert_eq!(nearest_point(b, p(1, 1)), p(6, 6));
        assert_eq!(nearest_point(b, p(9, 15)), p(9, 10));
        assert_eq!(nearest_point(b, p(9, 9)), p(9, 9));
        assert_eq!(
            w.target_point(Target::Building(id), p(20, 7)),
            Some(p(10, 7))
        );
        assert_eq!(w.target_owner(Target::Building(id)), Some(P1));
        assert_eq!(w.target_point(Target::Unit(UnitId(0)), p(0, 0)), None);
    }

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
