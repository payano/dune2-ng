//! Rules: the balance tables a [`World`](crate::World) is built with (unit and building types).
//!
//! The values come from data files (`assets/data/*.ron`), loaded and converted by the
//! `game-data` crate; this crate only sees the finished, plain tables, so it stays free of
//! parsing and I/O. Every peer must run with identical rules: they are part of
//! [`World::checksum`](crate::World::checksum) (see [`Rules::hash`]), so a peer with a
//! different data file shows up as a desync at the first comparison.
//!
//! Kinds are indices into the tables, in file order: [`UnitKind`]`(0)` is the first unit type.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crate::fx::Fx;

/// A player (owner of units and buildings). Player 0 is the local player in single-player.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlayerId(pub u8);

/// A unit type: an index into [`Rules::units`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnitKind(pub u16);

/// A building type: an index into [`Rules::buildings`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BuildingKind(pub u16);

/// The stats of one unit type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitType {
    /// Identifier used by data files and the client (e.g. `"tank"`).
    pub name: String,
    /// Maximum distance moved per tick, in tiles. Non-negative.
    pub speed: Fx,
    /// Set for units that gather ore and bring it to refineries (see [`economy`](crate::economy)).
    pub harvester: Option<HarvesterStats>,
}

/// What a harvesting unit carries and how fast it loads and unloads. Rates are per second of
/// game time; [`economy::per_tick`](crate::economy::per_tick) spreads them over the ticks
/// without rounding drift.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HarvesterStats {
    /// Ore units carried when full. Positive.
    pub capacity: u32,
    /// Ore units gathered per second while standing on ore. Positive.
    pub gather_rate: u32,
    /// Ore units unloaded per second at a refinery, each worth one credit. Positive.
    pub unload_rate: u32,
}

/// The stats of one building type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildingType {
    /// Identifier used by data files and the client (e.g. `"construction_yard"`).
    pub name: String,
    /// Footprint width (x) in tiles, `1..=`[`Rules::MAX_FOOTPRINT`].
    pub width: i32,
    /// Footprint height (y) in tiles, `1..=`[`Rules::MAX_FOOTPRINT`].
    pub height: i32,
    /// Harvesters of the owner unload here.
    pub refinery: bool,
}

/// All rule tables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    /// Unit types, indexed by [`UnitKind`].
    pub units: Vec<UnitType>,
    /// Building types, indexed by [`BuildingKind`].
    pub buildings: Vec<BuildingType>,
    /// How far a new building may be from the nearest building of its owner: the most tiles
    /// of gap between the two footprints (Chebyshev); `0` means they must touch, edge or
    /// corner.
    pub build_distance: i32,
}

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
            RulesError::BadBuildDistance(d) => write!(
                f,
                "build_distance {d} outside 0..={}",
                Rules::MAX_BUILD_DISTANCE
            ),
        }
    }
}

impl Rules {
    /// The largest building side, in tiles.
    pub const MAX_FOOTPRINT: i32 = 16;
    /// The largest [`Rules::build_distance`].
    pub const MAX_BUILD_DISTANCE: i32 = 32;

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
        Ok(())
    }

    /// The unit type of `kind`, if it exists.
    #[must_use]
    pub fn unit(&self, kind: UnitKind) -> Option<&UnitType> {
        self.units.get(usize::from(kind.0))
    }

    /// The building type of `kind`, if it exists.
    #[must_use]
    pub fn building(&self, kind: BuildingKind) -> Option<&BuildingType> {
        self.buildings.get(usize::from(kind.0))
    }

    /// The unit kind named `name`.
    #[must_use]
    pub fn unit_kind(&self, name: &str) -> Option<UnitKind> {
        position(self.units.iter().map(|u| u.name.as_str()), name).map(UnitKind)
    }

    /// The building kind named `name`.
    #[must_use]
    pub fn building_kind(&self, name: &str) -> Option<BuildingKind> {
        position(self.buildings.iter().map(|b| b.name.as_str()), name).map(BuildingKind)
    }

    /// Every building kind, in table order.
    pub fn building_kinds(&self) -> impl ExactSizeIterator<Item = BuildingKind> + use<> {
        let n = u16::try_from(self.buildings.len()).unwrap_or(u16::MAX);
        (0..n).map(BuildingKind)
    }

    /// A 64-bit FNV-1a hash of every value in the tables, the same on every platform. Feeds,
    /// as little-endian bytes: the unit count (`u64`), then per unit its name (length as
    /// `u64`, then UTF-8 bytes), speed (raw `i32`) and harvester stats (`u8` `0` for none, or
    /// `1` followed by capacity, gather and unload rate as `u32`); the building count (`u64`),
    /// then per building its name, footprint width and height (`i32`) and refinery flag
    /// (`u8`); then `build_distance` (`i32`).
    #[must_use]
    pub fn hash(&self) -> u64 {
        let mut hash = crate::world::Fnv1a::new();
        hash.u64(self.units.len() as u64);
        for unit in &self.units {
            hash.str(&unit.name);
            hash.fx(unit.speed);
            match unit.harvester {
                None => hash.u8(0),
                Some(h) => {
                    hash.u8(1);
                    hash.u32(h.capacity);
                    hash.u32(h.gather_rate);
                    hash.u32(h.unload_rate);
                }
            }
        }
        hash.u64(self.buildings.len() as u64);
        for building in &self.buildings {
            hash.str(&building.name);
            hash.i32(building.width);
            hash.i32(building.height);
            hash.u8(u8::from(building.refinery));
        }
        hash.i32(self.build_distance);
        hash.finish()
    }
}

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

fn position<'a>(mut names: impl Iterator<Item = &'a str>, name: &str) -> Option<u16> {
    names
        .position(|n| n == name)
        .and_then(|i| u16::try_from(i).ok())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use alloc::string::ToString;
    use alloc::vec;

    /// Rules for unit tests: a unit type at a quarter tile per tick, a harvester as fast
    /// (carries 100 ore, gathers 40/s, unloads 100/s), and three building types (3×3, 2×2
    /// refinery, 1×1) that may stand at most 2 tiles from their owner's base.
    pub(crate) fn rules() -> Rules {
        Rules {
            units: vec![
                UnitType {
                    name: "unit".to_string(),
                    speed: Fx::from_ratio(1, 4),
                    harvester: None,
                },
                UnitType {
                    name: "harvester".to_string(),
                    speed: Fx::from_ratio(1, 4),
                    harvester: Some(HarvesterStats {
                        capacity: 100,
                        gather_rate: 40,
                        unload_rate: 100,
                    }),
                },
            ],
            buildings: vec![
                BuildingType {
                    name: "yard".to_string(),
                    width: 3,
                    height: 3,
                    refinery: false,
                },
                BuildingType {
                    name: "plant".to_string(),
                    width: 2,
                    height: 2,
                    refinery: true,
                },
                BuildingType {
                    name: "post".to_string(),
                    width: 1,
                    height: 1,
                    refinery: false,
                },
            ],
            build_distance: 2,
        }
    }

    #[test]
    fn test_rules_are_valid_and_looked_up_by_name() {
        let rules = rules();
        assert_eq!(rules.validate(), Ok(()));
        assert_eq!(rules.unit_kind("unit"), Some(UnitKind(0)));
        assert_eq!(rules.building_kind("post"), Some(BuildingKind(2)));
        assert_eq!(rules.building_kind("nope"), None);
        assert_eq!(rules.building(BuildingKind(1)).unwrap().width, 2);
        assert!(rules.unit(UnitKind(2)).is_none());
        assert_eq!(rules.building_kinds().count(), 3);
        assert!(Rules::default().validate().is_ok());
    }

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
        r.units[0].name.clear();
        assert_eq!(r.validate(), Err(RulesError::EmptyName));
    }

    #[test]
    fn every_value_changes_the_hash() {
        let base = rules().hash();
        assert_eq!(base, rules().hash());
        let changes: [fn(&mut Rules); 11] = [
            |r| r.units[0].speed += Fx::EPSILON,
            |r| r.units[1].harvester = None,
            |r| r.units[1].harvester.as_mut().unwrap().capacity += 1,
            |r| r.units[1].harvester.as_mut().unwrap().gather_rate += 1,
            |r| r.units[1].harvester.as_mut().unwrap().unload_rate += 1,
            |r| r.buildings[1].refinery = false,
            |r| r.units[0].name.push('x'),
            |r| r.buildings[0].width += 1,
            |r| r.buildings[2].height += 1,
            |r| r.build_distance += 1,
            |r| {
                r.buildings.pop();
            },
        ];
        for change in changes {
            let mut r = rules();
            change(&mut r);
            assert_ne!(r.hash(), base, "{r:?}");
        }
        // Names are length-prefixed, so moving a character between names changes the hash.
        let mut a = rules();
        a.buildings[0].name = "yardp".into();
        a.buildings[1].name = "lant".into();
        assert_ne!(a.hash(), base);
    }
}
