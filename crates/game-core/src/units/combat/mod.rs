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
//! A shot launches a [`Projectile`] from the shooter's position, [`MUZZLE_LIFT`] over its
//! ground, and flies in fixed-point 3D: a position over the map and a height in height steps
//! (as [`Map::height_at`](crate::Map::height_at)). Shells fly at a point over the target's
//! ground: [`HIT_LIFT`] over a unit's position, [`BUILDING_HIT_LIFT`] over a building's point
//! nearest the shooter. How they fly depends on the weapon's [`Flight`]:
//! - [`Flight::Direct`]: guided. Every tick the shell re-aims at its target's current point
//!   and flies up to its weapon's projectile speed (over the ground) toward it, along the
//!   straight line from where it is; on reaching it, it hits, and the target takes the
//!   damage. If the target is destroyed first, the shell flies on to the target's last point
//!   and lands there without effect.
//! - [`Flight::Arc`]: unguided. At launch the shell's whole arc is worked out ([`ArcPath`]):
//!   it lands on the target's point at launch after `ceil(length / speed)` ticks (at least
//!   one), moving evenly over the ground, its height the straight line's plus a parabola that
//!   peaks `rise × length` steps over it at the middle. On landing, the target takes the hit
//!   if it still exists and its point is within the arc's hit radius of the landing point.
//!
//! Terrain catches shells: each tick the stretch flown is sampled every [`SAMPLE`] tiles, and
//! a shell whose height there is below the ground lands at the first such sample, without
//! effect. So a ridge between a gun and its target stops a direct shot, while an arc high
//! enough clears it. Every shell that lands records an [`Event::ShellLanded`] where it came
//! down. Projectiles never hit anything but their target.
//!
//! # Clear lines
//! A weapon fires only along a clear line: the path its shell would fly from its muzzle to
//! the target's point, sampled as the shell's flight is, must stay above the ground. For
//! direct fire ([`Flight::Direct`]) that is the straight line; for a lobbed shell
//! ([`Flight::Arc`]) the arc worked out as at launch, tick by tick, so a gun never lobs
//! shells into a mountain taller than its arc. A shooter standing its ground (a unit without
//! an attack, attack-move or guard order, an armed building) takes only targets it has a
//! clear line to; a unit that chases counts a target without one as out of range, and drives
//! to the nearest spot it has one from.
//!
//! # High ground
//! A shooter standing above its target reaches farther: its weapon's range (and the chase
//! range on top of it, when seeking) grows by the rules' high-ground range
//! ([`HighGround::range`](crate::HighGround::range)) per plateau level it stands above the
//! target ([`Map::level_at`](crate::Map::level_at) of the shooter's tile and of the
//! target's: a unit's tile, a building's north-west tile), for at most
//! [`MAX_LEVEL`](crate::map::relief::MAX_LEVEL) levels. Shooting level or uphill, the range is
//! the weapon's own. And no shooter fires blind uphill: at a target on a higher level than
//! the shooter's tile, it fires only while its player sees the target. An attack order on such
//! a target, followed out of sight, makes the unit close in until it sees the target again or
//! reaches a firing spot on the target's level or higher.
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
//! found; `units` runs armed units, `buildings` armed buildings, `projectiles` the shots in
//! flight and `high_ground` what height changes in reach and fire.

mod buildings;
mod high_ground;
mod projectiles;
#[cfg(test)]
mod test_support;
mod units;

pub use buildings::muzzle;
pub use projectiles::{ArcPath, BUILDING_HIT_LIFT, HIT_LIFT, MUZZLE_LIFT, SAMPLE};

use projectiles::Shot;

use crate::base::building::{Building, BuildingId};
#[cfg(doc)]
use crate::destruction::Event;
use crate::fx::{Fx, FxVec};
#[cfg(doc)]
use crate::rules::Flight;
use crate::rules::{PlayerId, Rules, WeaponKind, WeaponType};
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
    /// Current height, in height steps (as [`Map::height_at`](crate::Map::height_at)).
    pub height: Fx,
    /// Height at the start of the most recent step.
    pub prev_height: Fx,
    /// What it flies to.
    pub target: Target,
    /// Where it flies to: for a guided shell the target's point when last seen, for an arc
    /// where it lands.
    pub aim: FxVec,
    /// How it flies.
    pub course: Course,
}

/// How a projectile flies (see the module docs): set at launch from its weapon's [`Flight`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Course {
    /// Guided, straight at its target ([`Flight::Direct`]).
    Guided,
    /// Lobbed along a fixed arc ([`Flight::Arc`]).
    Arc(ArcPath),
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

    /// `aim` while it is an enemy of `player` that `player` sees within `reach` of `centre`
    /// (along a clear line from there, if `line` asks for one), else the nearest such enemy
    /// ([`World::nearest_enemy`]).
    fn keep_or_find(
        &self,
        player: PlayerId,
        aim: Option<Target>,
        centre: FxVec,
        reach: Fx,
        line: Line,
    ) -> Option<Target> {
        aim.filter(|&t| {
            self.is_enemy(player, t)
                && self.sees(player, t)
                && self.target_point(t, centre).is_some_and(|p| {
                    in_range(centre, p, self.reach_to(reach, centre, t))
                        && self.line_allows(line, centre, t, p)
                })
        })
        .or_else(|| self.nearest_enemy(player, centre, reach, line))
    }

    /// Whether `line` lets a shooter at `from` take `target` at its point `point`.
    fn line_allows(&self, line: Line, from: FxVec, target: Target, point: FxVec) -> bool {
        match line {
            Line::Any => true,
            Line::Clear(shot) => self.clear_shot(shot, from, target, point),
        }
    }

    /// The nearest enemy of `player` sees within `reach` of `centre` (along a clear line from
    /// there, if `line` asks for one): units first, then buildings other than walls, then
    /// walls; ties to the lower id.
    fn nearest_enemy(
        &self,
        player: PlayerId,
        centre: FxVec,
        reach: Fx,
        line: Line,
    ) -> Option<Target> {
        let limit = |t: Target| square(self.reach_to(reach, centre, t));
        let mut best: Option<(i64, Target)> = None;
        for unit in self
            .units
            .iter()
            .filter(|u| u.owner != player && self.sees(player, Target::Unit(u.id)))
        {
            let d = distance_sq(centre, unit.pos);
            if best.is_none_or(|(b, _)| d < b)
                && d <= limit(Target::Unit(unit.id))
                && self.line_allows(line, centre, Target::Unit(unit.id), unit.pos)
            {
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
                let point = nearest_point(building, centre);
                let d = distance_sq(centre, point);
                if best.is_none_or(|(b, _)| d < b)
                    && d <= limit(Target::Building(building.id))
                    && self.line_allows(line, centre, Target::Building(building.id), point)
                {
                    best = Some((d, Target::Building(building.id)));
                }
            }
        }
        best.map(|(_, t)| t)
    }
}

/// Whether a shooter needs a clear line to the targets it takes (see "Clear lines" in the
/// module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    /// Any target within reach: a chaser looking for a target, which closes in on it.
    Any,
    /// Only targets this shot reaches without the ground catching it.
    Clear(Shot),
}

impl Line {
    /// What a shooter with `weapon` needs to fire.
    fn of(weapon: &WeaponType) -> Line {
        Line::Clear(Shot::of(weapon))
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
