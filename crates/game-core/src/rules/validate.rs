//! Checking rule tables for values the simulation cannot work with ([`Rules::validate`]).

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use super::{ArmourKind, Flight, HighGround, Recipe, Rules};
use crate::fx::Fx;

/// Why a [`Rules`] table is unusable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RulesError {
    /// More than `u16::MAX` types in one table.
    TooManyTypes,
    /// Two types in one table share a name.
    DuplicateName(String),
    /// A type has an empty name.
    EmptyName,
    /// A unit type with a negative speed.
    NegativeSpeed(String),
    /// A building footprint outside `1..=MAX_FOOTPRINT` on a side.
    BadFootprint(String),
    /// `build_distance` outside `0..=MAX_BUILD_DISTANCE`.
    BadBuildDistance(i32),
    /// A harvester with a zero capacity or rate.
    BadHarvester(String),
    /// A recipe with zero ticks, or made at a building kind that does not exist.
    BadRecipe(String),
    /// A building whose power is beyond [`Rules::MAX_POWER`] either way.
    BadPower(String),
    /// `low_power_min_speed` above 100.
    BadLowPowerSpeed(u32),
    /// A unit or building whose health is zero or above [`Rules::MAX_HEALTH`].
    BadHealth(String),
    /// A unit or building with an armour type that does not exist.
    BadArmour(String),
    /// A unit or building with a weapon that does not exist, or an armed harvester.
    BadArmament(String),
    /// A weapon with a value out of range, or not one `versus` entry per armour type.
    BadWeapon(String),
    /// `chase_range` outside `0..=MAX_RANGE`.
    BadChaseRange,
    /// `threat_margin` outside `0..=MAX_RANGE`.
    BadThreatMargin,
    /// The high ground's sight outside `0..=MAX_SIGHT` or range outside
    /// `0..=HighGround::MAX_RANGE`.
    BadHighGround,
    /// The storm has a value out of range, or not one `versus` entry per armour type.
    BadStorm,
    /// A unit or building whose sight is outside `1..=MAX_SIGHT`.
    BadSight(String),
    /// A wall that is not 1×1, or not made at a building with a `0`-tick recipe.
    BadWall(String),
    /// Base levels made at a building that does not exist or is a wall, an upgrade without
    /// time or needing such a building, 255 levels or more, or a recipe that needs a level the
    /// rules do not have.
    BadBaseLevels,
}

impl fmt::Display for RulesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RulesError::TooManyTypes => write!(f, "more than {} types in a table", u16::MAX),
            RulesError::DuplicateName(name) => write!(f, "type name `{name}` used twice"),
            RulesError::EmptyName => write!(f, "a type has an empty name"),
            RulesError::NegativeSpeed(name) => write!(f, "unit `{name}` has a negative speed"),
            RulesError::BadFootprint(name) => write!(
                f,
                "building `{name}` footprint must be 1..={} tiles a side",
                Rules::MAX_FOOTPRINT
            ),
            RulesError::BadHarvester(name) => write!(
                f,
                "unit `{name}`: harvester capacity and rates must be positive"
            ),
            RulesError::BadRecipe(name) => write!(
                f,
                "`{name}`: production time must be positive and made_at an existing building"
            ),
            RulesError::BadPower(name) => write!(
                f,
                "building `{name}`: power must be within ±{}",
                Rules::MAX_POWER
            ),
            RulesError::BadLowPowerSpeed(pct) => {
                write!(f, "low_power_min_speed {pct} is more than 100 (percent)")
            }
            RulesError::BadHealth(name) => {
                write!(f, "`{name}`: health must be 1..={}", Rules::MAX_HEALTH)
            }
            RulesError::BadArmour(name) => write!(f, "`{name}`: unknown armour type"),
            RulesError::BadArmament(name) => {
                write!(f, "`{name}`: unknown weapon, or a harvester with a weapon")
            }
            RulesError::BadWeapon(name) => write!(
                f,
                "weapon `{name}`: damage 1..={}, range up to {} tiles, positive reload and \
                 projectile speed, an arc's rise up to {} and hit radius up to the range limit, \
                 and one versus entry (at most {}%) per armour type",
                Rules::MAX_HEALTH,
                Rules::MAX_RANGE.to_int_floor(),
                Rules::MAX_RISE.to_int_floor(),
                Rules::MAX_VERSUS
            ),
            RulesError::BadChaseRange => write!(
                f,
                "chase_range must be 0..={} tiles",
                Rules::MAX_RANGE.to_int_floor()
            ),
            RulesError::BadThreatMargin => write!(
                f,
                "threat_margin must be 0..={} tiles",
                Rules::MAX_RANGE.to_int_floor()
            ),
            RulesError::BadHighGround => write!(
                f,
                "high ground: sight 0..={} and range 0..={} tiles per level",
                Rules::MAX_SIGHT,
                HighGround::MAX_RANGE.to_int_floor()
            ),
            RulesError::BadStorm => write!(
                f,
                "storm: radius up to {} tiles, positive speed, damage 1..={}, positive interval, \
                 duration and calm, and one versus entry (at most {}%) per armour type",
                Rules::MAX_RANGE.to_int_floor(),
                Rules::MAX_HEALTH,
                Rules::MAX_VERSUS
            ),
            RulesError::BadSight(name) => {
                write!(f, "`{name}`: sight must be 1..={} tiles", Rules::MAX_SIGHT)
            }
            RulesError::BadBaseLevels => write!(
                f,
                "base levels: upgrades must take time, be made at and need existing buildings \
                 that are no walls, and every `needs_base` must be a level the rules have"
            ),
            RulesError::BadWall(name) => write!(
                f,
                "wall `{name}`: must be 1x1 with a build recipe and no build time"
            ),
            RulesError::BadBuildDistance(d) => write!(
                f,
                "build_distance {d} outside 0..={}",
                Rules::MAX_BUILD_DISTANCE
            ),
        }
    }
}

impl core::error::Error for RulesError {}

impl RulesError {
    /// The name of the unit, building or weapon type it is about, if it is about one.
    #[must_use]
    pub fn type_name(&self) -> Option<&str> {
        match self {
            RulesError::DuplicateName(name)
            | RulesError::NegativeSpeed(name)
            | RulesError::BadFootprint(name)
            | RulesError::BadHarvester(name)
            | RulesError::BadRecipe(name)
            | RulesError::BadPower(name)
            | RulesError::BadHealth(name)
            | RulesError::BadArmour(name)
            | RulesError::BadArmament(name)
            | RulesError::BadWeapon(name)
            | RulesError::BadSight(name)
            | RulesError::BadWall(name) => Some(name),
            RulesError::TooManyTypes
            | RulesError::EmptyName
            | RulesError::BadBuildDistance(_)
            | RulesError::BadLowPowerSpeed(_)
            | RulesError::BadChaseRange
            | RulesError::BadThreatMargin
            | RulesError::BadHighGround
            | RulesError::BadStorm
            | RulesError::BadBaseLevels => None,
        }
    }
}

impl Rules {
    /// Checks the tables for values the simulation cannot work with.
    ///
    /// # Errors
    /// The first problem found, in table order.
    pub fn validate(&self) -> Result<(), RulesError> {
        if self.units.len() > usize::from(u16::MAX) || self.buildings.len() > usize::from(u16::MAX)
        {
            return Err(RulesError::TooManyTypes);
        }
        check_names(self.units.iter().map(|u| u.name.as_str()))?;
        check_names(self.buildings.iter().map(|b| b.name.as_str()))?;
        if let Some(unit) = self.units.iter().find(|u| u.speed < Fx::ZERO) {
            return Err(RulesError::NegativeSpeed(unit.name.clone()));
        }
        if let Some(unit) = self.units.iter().find(|u| {
            u.harvester
                .is_some_and(|h| h.capacity == 0 || h.gather_rate == 0 || h.unload_rate == 0)
        }) {
            return Err(RulesError::BadHarvester(unit.name.clone()));
        }
        self.validate_production()?;
        self.validate_buildings()?;
        let sight = 1..=Self::MAX_SIGHT;
        if let Some(name) = self
            .units
            .iter()
            .map(|u| (&u.name, u.sight))
            .chain(self.buildings.iter().map(|b| (&b.name, b.sight)))
            .find_map(|(name, s)| (!sight.contains(&s)).then_some(name))
        {
            return Err(RulesError::BadSight(name.clone()));
        }
        self.validate_combat()?;
        self.validate_storm()
    }

    /// The production part of [`Rules::validate`]: walls, recipes and base levels.
    fn validate_production(&self) -> Result<(), RulesError> {
        let bad_recipe = |recipe: &Option<Recipe>, wall: bool| {
            recipe.is_some_and(|r| (r.ticks == 0) != wall || self.building(r.made_at).is_none())
        };
        if let Some(b) = self.buildings.iter().find(|b| {
            b.wall && (b.width != 1 || b.height != 1 || b.recipe.is_none_or(|r| r.ticks != 0))
        }) {
            return Err(RulesError::BadWall(b.name.clone()));
        }
        if let Some(unit) = self.units.iter().find(|u| bad_recipe(&u.recipe, false)) {
            return Err(RulesError::BadRecipe(unit.name.clone()));
        }
        if let Some(b) = self
            .buildings
            .iter()
            .find(|b| bad_recipe(&b.recipe, b.wall))
        {
            return Err(RulesError::BadRecipe(b.name.clone()));
        }
        if !self.base_levels_fit() {
            return Err(RulesError::BadBaseLevels);
        }
        Ok(())
    }

    /// The building and base part of [`Rules::validate`]: footprints, build distance and power.
    fn validate_buildings(&self) -> Result<(), RulesError> {
        let side = 1..=Self::MAX_FOOTPRINT;
        if let Some(b) = self
            .buildings
            .iter()
            .find(|b| !side.contains(&b.width) || !side.contains(&b.height))
        {
            return Err(RulesError::BadFootprint(b.name.clone()));
        }
        if !(0..=Self::MAX_BUILD_DISTANCE).contains(&self.build_distance) {
            return Err(RulesError::BadBuildDistance(self.build_distance));
        }
        if let Some(b) = self
            .buildings
            .iter()
            .find(|b| b.power.unsigned_abs() > Self::MAX_POWER.unsigned_abs())
        {
            return Err(RulesError::BadPower(b.name.clone()));
        }
        if self.low_power_min_speed > 100 {
            return Err(RulesError::BadLowPowerSpeed(self.low_power_min_speed));
        }
        Ok(())
    }

    /// Whether `versus` has one percentage, at most [`Rules::MAX_VERSUS`], per armour type.
    fn versus_fits(&self, versus: &[u32]) -> bool {
        versus.len() == self.armours.len() && versus.iter().all(|&v| v <= Self::MAX_VERSUS)
    }

    /// The combat part of [`Rules::validate`].
    fn validate_combat(&self) -> Result<(), RulesError> {
        if self.armours.len() > usize::from(u16::MAX) || self.weapons.len() > usize::from(u16::MAX)
        {
            return Err(RulesError::TooManyTypes);
        }
        check_names(self.armours.iter().map(String::as_str))?;
        check_names(self.weapons.iter().map(|w| w.name.as_str()))?;
        let health = 1..=Self::MAX_HEALTH;
        let range = |r: Fx| r > Fx::ZERO && r <= Self::MAX_RANGE;
        if let Some(w) = self.weapons.iter().find(|w| {
            !health.contains(&w.damage)
                || !range(w.range)
                || w.reload == 0
                || w.projectile_speed <= Fx::ZERO
                || !flight_fits(w.flight)
                || !self.versus_fits(&w.versus)
        }) {
            return Err(RulesError::BadWeapon(w.name.clone()));
        }
        let armour = |a: ArmourKind| usize::from(a.0) < self.armours.len();
        for (name, hp, kind) in self
            .units
            .iter()
            .map(|u| (&u.name, u.health, u.armour))
            .chain(self.buildings.iter().map(|b| (&b.name, b.health, b.armour)))
        {
            if !health.contains(&hp) {
                return Err(RulesError::BadHealth(name.clone()));
            }
            if !armour(kind) {
                return Err(RulesError::BadArmour(name.clone()));
            }
        }
        if let Some(unit) = self.units.iter().find(|u| {
            u.weapon
                .is_some_and(|w| u.harvester.is_some() || usize::from(w.0) >= self.weapons.len())
        }) {
            return Err(RulesError::BadArmament(unit.name.clone()));
        }
        if let Some(building) = (self.buildings.iter()).find(|b| {
            b.weapon
                .is_some_and(|w| usize::from(w.0) >= self.weapons.len())
        }) {
            return Err(RulesError::BadArmament(building.name.clone()));
        }
        if self.chase_range < Fx::ZERO || self.chase_range > Self::MAX_RANGE {
            return Err(RulesError::BadChaseRange);
        }
        if self.threat_margin < Fx::ZERO || self.threat_margin > Self::MAX_RANGE {
            return Err(RulesError::BadThreatMargin);
        }
        let HighGround { sight, range } = self.high_ground;
        if !(0..=Self::MAX_SIGHT).contains(&sight)
            || range < Fx::ZERO
            || range > HighGround::MAX_RANGE
        {
            return Err(RulesError::BadHighGround);
        }
        Ok(())
    }

    /// The storm part of [`Rules::validate`].
    fn validate_storm(&self) -> Result<(), RulesError> {
        let Some(s) = &self.storm else {
            return Ok(());
        };
        let fits = s.radius > Fx::ZERO
            && s.radius <= Self::MAX_RANGE
            && s.speed > Fx::ZERO
            && (1..=Self::MAX_HEALTH).contains(&s.damage)
            && s.interval > 0
            && s.duration > 0
            && s.calm > 0
            && self.versus_fits(&s.versus);
        if fits {
            Ok(())
        } else {
            Err(RulesError::BadStorm)
        }
    }
}

/// Whether `flight`'s numbers are within their bounds (see [`Flight`]).
fn flight_fits(flight: Flight) -> bool {
    match flight {
        Flight::Direct => true,
        Flight::Arc { rise, hit_radius } => {
            rise >= Fx::ZERO
                && rise <= Rules::MAX_RISE
                && hit_radius > Fx::ZERO
                && hit_radius <= Rules::MAX_RANGE
        }
    }
}

/// Checks that the names of one table are all non-empty and different from each other.
fn check_names<'a>(names: impl Iterator<Item = &'a str>) -> Result<(), RulesError> {
    let mut seen: Vec<&str> = Vec::new();
    for name in names {
        if name.is_empty() {
            return Err(RulesError::EmptyName);
        }
        if seen.contains(&name) {
            return Err(RulesError::DuplicateName(name.into()));
        }
        seen.push(name);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::tests::{WALL, rules, with_storm, with_wall};
    use crate::rules::{BuildingKind, BuildingType, Item, StormType, WeaponKind, WeaponType};

    #[test]
    fn invalid_rules_are_reported() {
        let mut r = rules();
        r.units[0].speed = Fx::from_int(-1);
        assert_eq!(r.validate(), Err(RulesError::NegativeSpeed("unit".into())));
        let mut r = rules();
        r.buildings[1].name = "yard".into();
        assert_eq!(r.validate(), Err(RulesError::DuplicateName("yard".into())));
        let mut r = rules();
        r.buildings[0].width = 0;
        assert_eq!(r.validate(), Err(RulesError::BadFootprint("yard".into())));
        let mut r = rules();
        r.build_distance = -1;
        assert_eq!(r.validate(), Err(RulesError::BadBuildDistance(-1)));
        let mut r = rules();
        r.units[1].harvester.as_mut().unwrap().unload_rate = 0;
        assert_eq!(
            r.validate(),
            Err(RulesError::BadHarvester("harvester".into()))
        );
        let mut r = rules();
        r.units[0].recipe.as_mut().unwrap().ticks = 0;
        assert_eq!(r.validate(), Err(RulesError::BadRecipe("unit".into())));
        let mut r = rules();
        r.buildings[2].recipe.as_mut().unwrap().made_at = BuildingKind(3);
        assert_eq!(r.validate(), Err(RulesError::BadRecipe("post".into())));
        let mut r = rules();
        r.buildings[1].power = -Rules::MAX_POWER - 1;
        assert_eq!(r.validate(), Err(RulesError::BadPower("plant".into())));
        let mut r = rules();
        r.low_power_min_speed = 101;
        assert_eq!(r.validate(), Err(RulesError::BadLowPowerSpeed(101)));
        let mut r = rules();
        r.units[0].name.clear();
        assert_eq!(r.validate(), Err(RulesError::EmptyName));
    }

    #[test]
    fn walls_are_one_tile_and_placed_at_once() {
        assert_eq!(with_wall().validate(), Ok(()));
        let wall = |f: fn(&mut BuildingType)| {
            let mut r = with_wall();
            f(&mut r.buildings[usize::from(WALL.0)]);
            r.validate()
        };
        let bad = Err(RulesError::BadWall("wall".into()));
        assert_eq!(wall(|w| w.width = 2), bad);
        assert_eq!(wall(|w| w.recipe = None), bad);
        assert_eq!(wall(|w| w.recipe.as_mut().unwrap().ticks = 3), bad);
        // A building that is not a wall still needs a production time.
        assert_eq!(
            wall(|w| w.wall = false),
            Err(RulesError::BadRecipe("wall".into()))
        );
        let rules = with_wall();
        assert_eq!(rules.walls_from(BuildingKind(0)), [WALL]);
        assert_eq!(rules.walls_from(BuildingKind(1)), []);
        assert!(
            !rules
                .made_at(BuildingKind(0))
                .contains(&Item::Building(WALL))
        );
        assert_ne!(with_wall().hash(), {
            let mut r = with_wall();
            r.buildings[usize::from(WALL.0)].wall = false;
            r.hash()
        });
    }

    #[test]
    fn invalid_weapons_are_reported() {
        fn arc(rise: Fx, hit_radius: Fx) -> Flight {
            Flight::Arc { rise, hit_radius }
        }
        let weapon = |f: fn(&mut WeaponType)| {
            let mut r = rules();
            f(&mut r.weapons[0]);
            r.validate()
        };
        let bad = Err(RulesError::BadWeapon("gun".into()));
        assert_eq!(weapon(|w| w.damage = 0), bad);
        assert_eq!(weapon(|w| w.range = Fx::ZERO), bad);
        assert_eq!(weapon(|w| w.range = Rules::MAX_RANGE + Fx::EPSILON), bad);
        assert_eq!(weapon(|w| w.reload = 0), bad);
        assert_eq!(weapon(|w| w.projectile_speed = Fx::ZERO), bad);
        assert_eq!(weapon(|w| w.flight = arc(-Fx::EPSILON, Fx::ONE)), bad);
        assert_eq!(
            weapon(|w| w.flight = arc(Rules::MAX_RISE + Fx::EPSILON, Fx::ONE)),
            bad
        );
        assert_eq!(weapon(|w| w.flight = arc(Fx::ONE, Fx::ZERO)), bad);
        assert_eq!(
            weapon(|w| w.flight = arc(Fx::ONE, Rules::MAX_RANGE + Fx::EPSILON)),
            bad
        );
        assert_eq!(
            weapon(|w| w.flight = arc(Rules::MAX_RISE, Rules::MAX_RANGE)),
            Ok(())
        );
        assert_eq!(weapon(|w| w.flight = arc(Fx::ZERO, Fx::HALF)), Ok(()));
        assert_eq!(
            weapon(|w| {
                w.versus.pop();
            }),
            bad
        );
        assert_eq!(weapon(|w| w.versus[1] = Rules::MAX_VERSUS + 1), bad);
        assert_eq!(weapon(|w| w.range = Rules::MAX_RANGE), Ok(()));
    }

    #[test]
    fn invalid_units_and_buildings_are_reported() {
        let mut r = rules();
        r.units[1].health = 0;
        assert_eq!(r.validate(), Err(RulesError::BadHealth("harvester".into())));
        let mut r = rules();
        r.buildings[2].health = Rules::MAX_HEALTH + 1;
        assert_eq!(r.validate(), Err(RulesError::BadHealth("post".into())));
        let mut r = rules();
        r.buildings[0].armour = ArmourKind(2);
        assert_eq!(r.validate(), Err(RulesError::BadArmour("yard".into())));
        let mut r = rules();
        r.units[0].weapon = Some(WeaponKind(1));
        assert_eq!(r.validate(), Err(RulesError::BadArmament("unit".into())));
        let mut r = rules();
        r.units[1].weapon = Some(WeaponKind(0));
        assert_eq!(
            r.validate(),
            Err(RulesError::BadArmament("harvester".into()))
        );
        let mut r = rules();
        r.armours[1] = "light".into();
        assert_eq!(r.validate(), Err(RulesError::DuplicateName("light".into())));
        let mut r = rules();
        r.units[1].sight = 0;
        assert_eq!(r.validate(), Err(RulesError::BadSight("harvester".into())));
        let mut r = rules();
        r.buildings[2].sight = Rules::MAX_SIGHT + 1;
        assert_eq!(r.validate(), Err(RulesError::BadSight("post".into())));
    }

    #[test]
    fn invalid_world_settings_are_reported() {
        let mut r = rules();
        r.chase_range = -Fx::EPSILON;
        assert_eq!(r.validate(), Err(RulesError::BadChaseRange));
        let mut r = rules();
        r.threat_margin = Rules::MAX_RANGE + Fx::EPSILON;
        assert_eq!(r.validate(), Err(RulesError::BadThreatMargin));
        let high_ground = |f: fn(&mut HighGround)| {
            let mut r = rules();
            f(&mut r.high_ground);
            r.validate()
        };
        let bad = Err(RulesError::BadHighGround);
        assert_eq!(high_ground(|h| h.sight = -1), bad);
        assert_eq!(high_ground(|h| h.sight = Rules::MAX_SIGHT + 1), bad);
        assert_eq!(high_ground(|h| h.range = -Fx::EPSILON), bad);
        assert_eq!(
            high_ground(|h| h.range = HighGround::MAX_RANGE + Fx::EPSILON),
            bad
        );
        let storm = |f: fn(&mut StormType)| {
            let mut r = with_storm();
            f(r.storm.as_mut().unwrap());
            r.validate()
        };
        let bad = Err(RulesError::BadStorm);
        assert_eq!(storm(|_| ()), Ok(()));
        assert_eq!(storm(|s| s.radius = Fx::ZERO), bad);
        assert_eq!(storm(|s| s.radius = Rules::MAX_RANGE + Fx::EPSILON), bad);
        assert_eq!(storm(|s| s.speed = Fx::ZERO), bad);
        assert_eq!(storm(|s| s.damage = 0), bad);
        assert_eq!(storm(|s| s.damage = Rules::MAX_HEALTH + 1), bad);
        assert_eq!(storm(|s| s.interval = 0), bad);
        assert_eq!(storm(|s| s.duration = 0), bad);
        assert_eq!(storm(|s| s.calm = 0), bad);
        assert_eq!(storm(|s| s.versus.push(100)), bad);
        assert_eq!(storm(|s| s.versus[0] = Rules::MAX_VERSUS + 1), bad);
        assert_eq!(storm(|s| s.radius = Rules::MAX_RANGE), Ok(()));
    }

    #[test]
    fn names_must_be_filled_in_and_different() {
        assert_eq!(check_names(["a", "b"].into_iter()), Ok(()));
        assert_eq!(check_names([].into_iter()), Ok(()));
        assert_eq!(
            check_names(["a", ""].into_iter()),
            Err(RulesError::EmptyName)
        );
        assert_eq!(
            check_names(["a", "b", "a"].into_iter()),
            Err(RulesError::DuplicateName("a".into()))
        );
        // The same name in two different tables is fine.
        let mut r = rules();
        r.buildings[0].name = "unit".into();
        assert_eq!(r.validate(), Ok(()));
        let mut r = rules();
        r.weapons[0].name.clear();
        assert_eq!(r.validate(), Err(RulesError::EmptyName));
    }

    #[test]
    fn a_table_holds_at_most_one_kind_per_u16() {
        let mut r = rules();
        let armour = r.armours[0].clone();
        r.armours.resize(usize::from(u16::MAX) + 1, armour);
        assert_eq!(r.validate(), Err(RulesError::TooManyTypes));
        let mut r = rules();
        let unit = r.units[0].clone();
        r.units.resize(usize::from(u16::MAX) + 1, unit);
        assert_eq!(r.validate(), Err(RulesError::TooManyTypes));
    }

    #[test]
    fn limits_themselves_are_allowed() {
        let mut r = rules();
        r.build_distance = Rules::MAX_BUILD_DISTANCE;
        r.low_power_min_speed = 100;
        r.buildings[0].power = Rules::MAX_POWER;
        r.buildings[1].power = -Rules::MAX_POWER;
        r.buildings[2].width = Rules::MAX_FOOTPRINT;
        r.units[0].health = Rules::MAX_HEALTH;
        r.units[0].sight = Rules::MAX_SIGHT;
        r.units[0].speed = Fx::ZERO;
        r.chase_range = Rules::MAX_RANGE;
        r.threat_margin = Fx::ZERO;
        r.high_ground = HighGround {
            sight: Rules::MAX_SIGHT,
            range: HighGround::MAX_RANGE,
        };
        r.weapons[0].versus[0] = Rules::MAX_VERSUS;
        assert_eq!(r.validate(), Ok(()));
        r.build_distance = Rules::MAX_BUILD_DISTANCE + 1;
        assert_eq!(
            r.validate(),
            Err(RulesError::BadBuildDistance(Rules::MAX_BUILD_DISTANCE + 1))
        );
    }

    #[test]
    fn a_building_with_an_unknown_weapon_is_refused() {
        let mut r = rules();
        r.buildings[2].weapon = Some(WeaponKind(1));
        assert_eq!(r.validate(), Err(RulesError::BadArmament("post".into())));
        r.buildings[2].weapon = Some(WeaponKind(0));
        assert_eq!(r.validate(), Ok(()));
    }

    #[test]
    fn the_first_problem_in_table_order_is_reported() {
        let mut r = rules();
        r.units[1].speed = Fx::from_int(-1);
        r.units[0].speed = Fx::from_int(-1);
        assert_eq!(r.validate(), Err(RulesError::NegativeSpeed("unit".into())));
        // Unit checks come before building checks, and those before combat checks.
        let mut r = rules();
        r.weapons[0].damage = 0;
        r.buildings[0].width = 0;
        r.units[1].harvester.as_mut().expect("harvester").capacity = 0;
        assert_eq!(
            r.validate(),
            Err(RulesError::BadHarvester("harvester".into()))
        );
        r.units[1].harvester.as_mut().expect("harvester").capacity = 1;
        assert_eq!(r.validate(), Err(RulesError::BadFootprint("yard".into())));
        r.buildings[0].width = 1;
        assert_eq!(r.validate(), Err(RulesError::BadWeapon("gun".into())));
    }
}
