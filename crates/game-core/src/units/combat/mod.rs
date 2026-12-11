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
//! - [`Order::Attack`](crate::command::Order::Attack): the ordered target, chased until it is
//!   in range; the order ends when the target is destroyed.
//! - [`Order::AttackMove`](crate::command::Order::AttackMove): the unit heads for the point,
//!   but takes on any enemy within its range plus [`Rules::chase_range`] of where it is,
//!   chasing it until it is destroyed or gets that far away. Then it carries on to the point.
//!   The order ends when the unit stops there with nothing to fight.
//! - [`Order::Guard`](crate::command::Order::Guard): like attack-move, but around the guarded
//!   point: the unit takes on enemies within its range plus the chase range of the point, and
//!   walks back to it afterwards. The order lasts until another order is queued after it.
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
//! down only on the ticks the owner's production advances
//! ([`Power::advances`](crate::Power::advances)), so it reloads at the production speed, never
//! below [`low_power_min_speed`](crate::Rules::low_power_min_speed) percent. It keeps aiming
//! meanwhile, and a loaded weapon fires at once.
//!
//! # Code
//! This module holds the shared vocabulary (targets, projectiles, ranges) and how targets are
//! found; `units` runs armed units, `buildings` armed buildings and `projectiles` the shots in
//! flight.

mod buildings;
mod projectiles;
#[cfg(test)]
mod test_support;
mod units;

pub use buildings::muzzle;

use crate::base::building::{Building, BuildingId};
use crate::fx::{Fx, FxVec};
use crate::rules::WeaponType;
use crate::rules::{PlayerId, Rules, WeaponKind};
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

    /// `aim` while it is an enemy of `player` that `player` sees within `reach` of `centre`,
    /// else the nearest such enemy ([`World::nearest_enemy`]).
    fn keep_or_find(
        &self,
        player: PlayerId,
        aim: Option<Target>,
        centre: FxVec,
        reach: Fx,
    ) -> Option<Target> {
        aim.filter(|&t| {
            self.is_enemy(player, t)
                && self.sees(player, t)
                && self
                    .target_point(t, centre)
                    .is_some_and(|p| in_range(centre, p, reach))
        })
        .or_else(|| self.nearest_enemy(player, centre, reach))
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
    use super::test_support::{P1, at};
    use super::*;
    use crate::map::{Map, Terrain};
    use crate::rules::BuildingKind;
    use crate::rules::tests::rules;

    #[test]
    fn ranges_are_inclusive() {
        assert!(in_range(at(1, 1), at(4, 1), Fx::from_int(3)));
        assert!(!in_range(at(1, 1), at(4, 1), Fx::from_int(3) - Fx::EPSILON));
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
}
