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

use crate::base::production::Item;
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

/// An armour type: an index into [`Rules::armours`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ArmourKind(pub u16);

/// A weapon type: an index into [`Rules::weapons`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WeaponKind(pub u16);

/// The stats of one weapon type (see [`combat`](crate::units::combat)).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WeaponType {
    /// Identifier used by data files (e.g. `"cannon"`).
    pub name: String,
    /// Hit points a hit takes from a target before armour, `1..=`[`Rules::MAX_HEALTH`].
    pub damage: u32,
    /// The farthest a target may be when the weapon fires, in tiles: from the shooter's
    /// position to a unit's position or the nearest point of a building's footprint.
    /// `(0, `[`Rules::MAX_RANGE`]`]`.
    pub range: Fx,
    /// Ticks from one shot to the next. Positive.
    pub reload: u32,
    /// How far its projectile flies per tick, in tiles. Positive.
    pub projectile_speed: Fx,
    /// Percent of `damage` dealt to each armour type, indexed by [`ArmourKind`]; one entry
    /// per armour type, each at most [`Rules::MAX_VERSUS`].
    pub versus: Vec<u32>,
}

impl WeaponType {
    /// The hit points a hit takes from a target with `armour`.
    #[must_use]
    pub fn damage_to(&self, armour: ArmourKind) -> u32 {
        let pct = self
            .versus
            .get(usize::from(armour.0))
            .copied()
            .unwrap_or(100);
        u32::try_from(u64::from(self.damage) * u64::from(pct) / 100).unwrap_or(u32::MAX)
    }
}

/// The stats of one unit type.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct UnitType {
    /// Identifier used by data files and the client (e.g. `"tank"`).
    pub name: String,
    /// Maximum distance moved per tick, in tiles. Non-negative.
    pub speed: Fx,
    /// Set for units that gather ore and bring it to refineries (see [`economy`](crate::base::economy)).
    pub harvester: Option<HarvesterStats>,
    /// Where and for what the unit is produced; `None` for units only placed at setup.
    pub recipe: Option<Recipe>,
    /// Hit points when new, `1..=`[`Rules::MAX_HEALTH`].
    pub health: u32,
    /// What it is hit as.
    pub armour: ArmourKind,
    /// What it fires, if it is armed. Harvesters are never armed.
    pub weapon: Option<WeaponKind>,
    /// How far it sees, in tiles (see [`vision`](crate::map::vision)). `1..=`[`Rules::MAX_SIGHT`].
    pub sight: i32,
}

/// How a unit or building type is produced (see [`production`](crate::base::production)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Recipe {
    /// The building type whose queue makes it.
    pub made_at: BuildingKind,
    /// Credits, paid a little each tick of production (a wall's all at once when placed).
    pub cost: u32,
    /// Production time in ticks at full speed. Positive, except for walls
    /// ([`BuildingType::wall`]), which are never produced and have `0`.
    pub ticks: u32,
}

/// What a harvesting unit carries and how fast it loads and unloads. Rates are per second of
/// game time; [`economy::per_tick`](crate::base::economy::per_tick) spreads them over the ticks
/// without rounding drift.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HarvesterStats {
    /// Ore units carried when full. Positive.
    pub capacity: u32,
    /// Ore units gathered per second while standing on ore. Positive.
    pub gather_rate: u32,
    /// Ore units unloaded per second at a refinery, each worth one credit. Positive.
    pub unload_rate: u32,
}

/// The stats of one building type.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BuildingType {
    /// Identifier used by data files and the client (e.g. `"construction_yard"`).
    pub name: String,
    /// Footprint width (x) in tiles, `1..=`[`Rules::MAX_FOOTPRINT`].
    pub width: i32,
    /// Footprint height (y) in tiles, `1..=`[`Rules::MAX_FOOTPRINT`].
    pub height: i32,
    /// Harvesters of the owner unload here.
    pub refinery: bool,
    /// Power it supplies (positive) or uses (negative) while it stands (see
    /// [`power`](crate::base::power)). At most [`Rules::MAX_POWER`] either way.
    pub power: i32,
    /// Where and for what the building is produced; `None` for buildings only placed at setup.
    pub recipe: Option<Recipe>,
    /// Hit points when placed, `1..=`[`Rules::MAX_HEALTH`].
    pub health: u32,
    /// What it is hit as.
    pub armour: ArmourKind,
    /// How far it sees from the middle of its footprint, in tiles (see
    /// [`vision`](crate::map::vision)). `1..=`[`Rules::MAX_SIGHT`].
    pub sight: i32,
    /// The weapon it fires, from the middle of its footprint, at enemies in range while its
    /// owner has power to spare (see [`combat`](crate::units::combat)); `None` for unarmed buildings.
    pub weapon: Option<WeaponKind>,
    /// A wall segment: 1×1, never queued, but placed straight away and paid for when placed
    /// (its recipe has `0` ticks; see [`building`](crate::base::building)). Walls count toward
    /// the build distance of walls only, keep no player in the game, and armed units pick
    /// them last.
    pub wall: bool,
}

/// All rule tables.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rules {
    /// Unit types, indexed by [`UnitKind`].
    pub units: Vec<UnitType>,
    /// Building types, indexed by [`BuildingKind`].
    pub buildings: Vec<BuildingType>,
    /// How far a new building may be from the nearest building of its owner: the most tiles
    /// of gap between the two footprints (Chebyshev); `0` means they must touch, edge or
    /// corner.
    pub build_distance: i32,
    /// How fast production and armed buildings' reloads run, in percent of full speed,
    /// however short of power their owner is: they slow to the share of the power use that is
    /// supplied, but never below this. `0..=100`.
    pub low_power_min_speed: u32,
    /// Armour type names, indexed by [`ArmourKind`].
    pub armours: Vec<String>,
    /// Weapon types, indexed by [`WeaponKind`].
    pub weapons: Vec<WeaponType>,
    /// How far beyond its weapon's range a unit on an attack-move or guard order goes after
    /// an enemy, in tiles (see [`combat`](crate::units::combat)). `0..=`[`Rules::MAX_RANGE`].
    pub chase_range: Fx,
    /// Ticks the wreck of a destroyed unit stays on the map; `0` leaves none (see
    /// [`destruction`](crate::destruction)).
    pub wreck_ticks: u32,
    /// Ticks the ruin of a destroyed building stays on the map; `0` leaves none.
    pub ruin_ticks: u32,
    /// How far beyond an armed enemy's weapon range harvesters keep away, in tiles (see
    /// [`economy`](crate::base::economy)). `0..=`[`Rules::MAX_RANGE`].
    pub threat_margin: Fx,
    /// Ticks a player's harvesters remember where they met an armed enemy.
    pub threat_ticks: u32,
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
    /// A unit or building whose sight is outside `1..=MAX_SIGHT`.
    BadSight(String),
    /// A wall that is not 1×1, or not made at a building with a `0`-tick recipe.
    BadWall(String),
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
                 projectile speed, and one versus entry (at most {}%) per armour type",
                Rules::MAX_HEALTH,
                Rules::MAX_RANGE.to_int_floor(),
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
            RulesError::BadSight(name) => {
                write!(f, "`{name}`: sight must be 1..={} tiles", Rules::MAX_SIGHT)
            }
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

/// Why new rules cannot replace the rules of a running world ([`Rules::check_change`]).
///
/// A world holds units, buildings and shots of the old types, so the new tables keep every
/// type the world can hold, and keep what the world built around each one: footprints (the
/// map is blocked under buildings), harvesters (their loads and jobs), arms (their aims and
/// orders), refineries and walls, and what is made where (production queues).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RulesChangeError {
    /// The new rules fail [`Rules::validate`].
    Invalid(RulesError),
    /// The unit or building types differ in names or order, or weapon or armour types were
    /// removed, renamed or reordered (new ones may be added at the end). Names the table.
    Types(&'static str),
    /// A building type's footprint changed.
    Footprint(String),
    /// A unit type became or stopped being a harvester.
    Harvester(String),
    /// A unit or building type became armed or unarmed.
    Armed(String),
    /// A building type became or stopped being a refinery or a wall.
    Role(String),
    /// A type's recipe was added or removed, or is now made at another building.
    MadeAt(String),
}

impl fmt::Display for RulesChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RulesChangeError::Invalid(error) => write!(f, "{error}"),
            RulesChangeError::Types(table) => write!(
                f,
                "the {table} types changed; a running game keeps its types (new weapons and \
                 armours may be added at the end)"
            ),
            RulesChangeError::Footprint(name) => {
                write!(f, "building `{name}`: a running game keeps its footprint")
            }
            RulesChangeError::Harvester(name) => write!(
                f,
                "unit `{name}`: a running game cannot make it a harvester or stop it being one"
            ),
            RulesChangeError::Armed(name) => {
                write!(f, "`{name}`: a running game cannot arm or disarm it")
            }
            RulesChangeError::Role(name) => write!(
                f,
                "building `{name}`: a running game keeps it a refinery or a wall, or neither"
            ),
            RulesChangeError::MadeAt(name) => write!(
                f,
                "`{name}`: a running game keeps whether and where it is made"
            ),
        }
    }
}

impl Rules {
    /// The largest building side, in tiles.
    pub const MAX_FOOTPRINT: i32 = 16;
    /// The largest [`Rules::build_distance`].
    pub const MAX_BUILD_DISTANCE: i32 = 32;
    /// The most power one building supplies or uses.
    pub const MAX_POWER: i32 = 100_000;
    /// The most hit points a unit or building has, and the most damage a weapon deals.
    pub const MAX_HEALTH: u32 = 1_000_000;
    /// The longest weapon range and chase range, in tiles.
    pub const MAX_RANGE: Fx = Fx::from_int(16);
    /// The highest damage percentage against an armour type.
    pub const MAX_VERSUS: u32 = 1000;
    /// The farthest a unit or building sees, in tiles.
    pub const MAX_SIGHT: i32 = 16;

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
        self.validate_combat()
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
                || w.versus.len() != self.armours.len()
                || w.versus.iter().any(|&v| v > Self::MAX_VERSUS)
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
        Ok(())
    }

    /// Whether `new` can replace these rules in a running world ([`Command::SetRules`]):
    /// valid, and keeping every type and what a world builds around it (see
    /// [`RulesChangeError`]). Everything else may change: speeds, health, costs, times,
    /// power, sight, damage, ranges and the global values.
    ///
    /// [`Command::SetRules`]: crate::Command::SetRules
    ///
    /// # Errors
    /// The first difference found, units first, then buildings.
    pub fn check_change(&self, new: &Rules) -> Result<(), RulesChangeError> {
        new.validate().map_err(RulesChangeError::Invalid)?;
        if !self
            .units
            .iter()
            .map(|u| &u.name)
            .eq(new.units.iter().map(|u| &u.name))
        {
            return Err(RulesChangeError::Types("unit"));
        }
        if !(self.buildings.iter().map(|b| &b.name)).eq(new.buildings.iter().map(|b| &b.name)) {
            return Err(RulesChangeError::Types("building"));
        }
        // Weapons and armours only referred to by the new tables may be added at the end.
        let kept = self.weapons.len() <= new.weapons.len()
            && (self.weapons.iter().zip(&new.weapons)).all(|(a, b)| a.name == b.name);
        if !kept {
            return Err(RulesChangeError::Types("weapon"));
        }
        if !new.armours.starts_with(&self.armours) {
            return Err(RulesChangeError::Types("armour"));
        }
        let made_at = |r: &Option<Recipe>| r.map(|r| r.made_at);
        for (old, ty) in self.units.iter().zip(&new.units) {
            let name = || ty.name.clone();
            if old.harvester.is_some() != ty.harvester.is_some() {
                return Err(RulesChangeError::Harvester(name()));
            }
            if old.weapon.is_some() != ty.weapon.is_some() {
                return Err(RulesChangeError::Armed(name()));
            }
            if made_at(&old.recipe) != made_at(&ty.recipe) {
                return Err(RulesChangeError::MadeAt(name()));
            }
        }
        for (old, ty) in self.buildings.iter().zip(&new.buildings) {
            let name = || ty.name.clone();
            if (old.width, old.height) != (ty.width, ty.height) {
                return Err(RulesChangeError::Footprint(name()));
            }
            if old.weapon.is_some() != ty.weapon.is_some() {
                return Err(RulesChangeError::Armed(name()));
            }
            if (old.refinery, old.wall) != (ty.refinery, ty.wall) {
                return Err(RulesChangeError::Role(name()));
            }
            if made_at(&old.recipe) != made_at(&ty.recipe) {
                return Err(RulesChangeError::MadeAt(name()));
            }
        }
        Ok(())
    }

    /// The weapon type of `kind`, if it exists.
    #[must_use]
    pub fn weapon(&self, kind: WeaponKind) -> Option<&WeaponType> {
        self.weapons.get(usize::from(kind.0))
    }

    /// The weapon a `kind` unit fires, if it exists and is armed.
    #[must_use]
    pub fn unit_weapon(&self, kind: UnitKind) -> Option<&WeaponType> {
        self.weapon(self.unit(kind)?.weapon?)
    }

    /// The weapon a `kind` building fires, if it exists and is armed.
    #[must_use]
    pub fn building_weapon(&self, kind: BuildingKind) -> Option<&WeaponType> {
        self.weapon(self.building(kind)?.weapon?)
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

    /// How `item` is produced, if it exists and can be.
    #[must_use]
    pub fn recipe(&self, item: Item) -> Option<Recipe> {
        match item {
            Item::Unit(kind) => self.unit(kind)?.recipe,
            Item::Building(kind) => self.building(kind)?.recipe,
        }
    }

    /// Everything a `producer` building makes, its queue's items: unit types first, then
    /// building types other than walls, each in table order.
    #[must_use]
    pub fn made_at(&self, producer: BuildingKind) -> Vec<Item> {
        let at = |recipe: &Option<Recipe>| recipe.is_some_and(|r| r.made_at == producer);
        let units = (0..self.units.len())
            .filter(|&i| at(&self.units[i].recipe))
            .filter_map(|i| u16::try_from(i).ok().map(|i| Item::Unit(UnitKind(i))));
        let buildings = (0..self.buildings.len())
            .filter(|&i| at(&self.buildings[i].recipe) && !self.buildings[i].wall)
            .filter_map(|i| {
                u16::try_from(i)
                    .ok()
                    .map(|i| Item::Building(BuildingKind(i)))
            });
        units.chain(buildings).collect()
    }

    /// The wall kinds a `producer` building lets its owner place, in table order (walls are
    /// not in [`Rules::made_at`]: they are never queued).
    #[must_use]
    pub fn walls_from(&self, producer: BuildingKind) -> Vec<BuildingKind> {
        self.building_kinds()
            .filter(|&k| {
                self.building(k)
                    .is_some_and(|b| b.wall && b.recipe.is_some_and(|r| r.made_at == producer))
            })
            .collect()
    }

    /// Whether `kind` makes anything (walls do not count: see [`Rules::walls_from`]).
    #[must_use]
    pub fn is_producer(&self, kind: BuildingKind) -> bool {
        let at = |recipe: &Option<Recipe>| recipe.is_some_and(|r| r.made_at == kind);
        self.units.iter().any(|u| at(&u.recipe))
            || self.buildings.iter().any(|b| !b.wall && at(&b.recipe))
    }

    /// Every building kind, in table order.
    pub fn building_kinds(&self) -> impl ExactSizeIterator<Item = BuildingKind> + use<> {
        let n = u16::try_from(self.buildings.len()).unwrap_or(u16::MAX);
        (0..n).map(BuildingKind)
    }

    /// A 64-bit FNV-1a hash of every value in the tables, the same on every platform. Feeds,
    /// as little-endian bytes: the unit count (`u64`), then per unit its name (length as
    /// `u64`, then UTF-8 bytes), speed (raw `i32`) and harvester stats (`u8` `0` for none, or
    /// `1` followed by capacity, gather and unload rate as `u32`), recipe, health (`u32`),
    /// armour (`u16`), weapon (`u8` `0` for none, or `1` and the kind as `u16`) and sight
    /// (`i32`); the building count (`u64`), then per building its name, footprint width and
    /// height (`i32`), refinery flag (`u8`), power (`i32`), recipe, health (`u32`), armour
    /// (`u16`), sight (`i32`), weapon (as a unit's) and wall flag (`u8`); then `build_distance` (`i32`) and `low_power_min_speed` (`u32`); the armour
    /// count (`u64`) and each name; the weapon count (`u64`), then per weapon its name, damage
    /// (`u32`), range, reload (`u32`), projectile speed, the versus count (`u64`) and each
    /// percentage (`u32`); then `chase_range`, `wreck_ticks` and `ruin_ticks` (`u32`), `threat_margin` and
    /// `threat_ticks` (`u32`). A recipe is `u8` `0`
    /// for none, or `1` followed by `made_at` (`u16`), cost and ticks (`u32`).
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
            hash_recipe(&mut hash, unit.recipe);
            hash.u32(unit.health);
            hash.u16(unit.armour.0);
            hash_weapon(&mut hash, unit.weapon);
            hash.i32(unit.sight);
        }
        hash.u64(self.buildings.len() as u64);
        for building in &self.buildings {
            hash.str(&building.name);
            hash.i32(building.width);
            hash.i32(building.height);
            hash.u8(u8::from(building.refinery));
            hash.i32(building.power);
            hash_recipe(&mut hash, building.recipe);
            hash.u32(building.health);
            hash.u16(building.armour.0);
            hash.i32(building.sight);
            hash_weapon(&mut hash, building.weapon);
            hash.u8(u8::from(building.wall));
        }
        hash.i32(self.build_distance);
        hash.u32(self.low_power_min_speed);
        hash.u64(self.armours.len() as u64);
        for armour in &self.armours {
            hash.str(armour);
        }
        hash.u64(self.weapons.len() as u64);
        for weapon in &self.weapons {
            hash.str(&weapon.name);
            hash.u32(weapon.damage);
            hash.fx(weapon.range);
            hash.u32(weapon.reload);
            hash.fx(weapon.projectile_speed);
            hash.u64(weapon.versus.len() as u64);
            for &pct in &weapon.versus {
                hash.u32(pct);
            }
        }
        hash.fx(self.chase_range);
        hash.u32(self.wreck_ticks);
        hash.u32(self.ruin_ticks);
        hash.fx(self.threat_margin);
        hash.u32(self.threat_ticks);
        hash.finish()
    }
}

fn hash_weapon(hash: &mut crate::world::Fnv1a, weapon: Option<WeaponKind>) {
    match weapon {
        None => hash.u8(0),
        Some(w) => {
            hash.u8(1);
            hash.u16(w.0);
        }
    }
}

fn hash_recipe(hash: &mut crate::world::Fnv1a, recipe: Option<Recipe>) {
    match recipe {
        None => hash.u8(0),
        Some(r) => {
            hash.u8(1);
            hash.u16(r.made_at.0);
            hash.u32(r.cost);
            hash.u32(r.ticks);
        }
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
    /// (carries 100 ore, gathers 40/s, unloads 100/s), and three building types (3×3 yard,
    /// 2×2 refinery, 1×1) that may stand at most 2 tiles from their owner's base. The yard
    /// makes everything else: the unit (100 credits, 4 ticks), the harvester (200, 6), the
    /// refinery (300, 5) and the 1×1 (50, 2). Power: the yard supplies 20, the 2×2 uses 10
    /// and the 1×1 supplies 30; short of power, production runs at no less than 25%.
    /// Combat: armour types `light` and `heavy`; the unit (100 hit points, light) carries a
    /// `gun` (10 damage, half against heavy, 3 tiles, every 5 ticks, shells at half a tile
    /// per tick); the harvester has 200 points of heavy armour, buildings 500. Units chase
    /// 2 tiles beyond their range.
    /// The kind of the turret [`with_turret`] adds.
    pub(crate) const TURRET: BuildingKind = BuildingKind(3);

    /// [`rules`] with a fourth building type, an armed `turret`: 1×1, made at the yard (100
    /// credits), uses 10 power, fires the `gun`; sees 4 tiles.
    pub(crate) fn with_turret() -> Rules {
        let mut rules = rules();
        rules.buildings.push(BuildingType {
            name: "turret".to_string(),
            width: 1,
            height: 1,
            refinery: false,
            power: -10,
            recipe: Some(Recipe {
                made_at: BuildingKind(0),
                cost: 100,
                ticks: 4,
            }),
            health: 500,
            armour: ArmourKind(1),
            sight: 4,
            weapon: Some(WeaponKind(0)),
            wall: false,
        });
        rules
    }

    /// The kind of the wall [`with_wall`] adds.
    pub(crate) const WALL: BuildingKind = BuildingKind(3);

    /// [`rules`] with a fourth building type, a `wall`: 1×1, placed from the yard for 20
    /// credits, 200 hit points of heavy armour, sees 1 tile.
    pub(crate) fn with_wall() -> Rules {
        let mut rules = rules();
        rules.buildings.push(BuildingType {
            name: "wall".to_string(),
            width: 1,
            height: 1,
            refinery: false,
            power: 0,
            recipe: Some(Recipe {
                made_at: BuildingKind(0),
                cost: 20,
                ticks: 0,
            }),
            health: 200,
            armour: ArmourKind(1),
            sight: 1,
            weapon: None,
            wall: true,
        });
        rules
    }

    pub(crate) fn rules() -> Rules {
        let at_yard = |cost, ticks| {
            Some(Recipe {
                made_at: BuildingKind(0),
                cost,
                ticks,
            })
        };
        Rules {
            units: vec![
                UnitType {
                    name: "unit".to_string(),
                    speed: Fx::from_ratio(1, 4),
                    harvester: None,
                    recipe: at_yard(100, 4),
                    health: 100,
                    armour: ArmourKind(0),
                    weapon: Some(WeaponKind(0)),
                    sight: 5,
                },
                UnitType {
                    name: "harvester".to_string(),
                    speed: Fx::from_ratio(1, 4),
                    harvester: Some(HarvesterStats {
                        capacity: 100,
                        gather_rate: 40,
                        unload_rate: 100,
                    }),
                    recipe: at_yard(200, 6),
                    health: 200,
                    armour: ArmourKind(1),
                    weapon: None,
                    sight: 4,
                },
            ],
            buildings: vec![
                BuildingType {
                    name: "yard".to_string(),
                    width: 3,
                    height: 3,
                    refinery: false,
                    power: 20,
                    recipe: None,
                    health: 500,
                    armour: ArmourKind(1),
                    sight: 4,
                    weapon: None,
                    wall: false,
                },
                BuildingType {
                    name: "plant".to_string(),
                    width: 2,
                    height: 2,
                    refinery: true,
                    power: -10,
                    recipe: at_yard(300, 5),
                    health: 500,
                    armour: ArmourKind(1),
                    sight: 4,
                    weapon: None,
                    wall: false,
                },
                BuildingType {
                    name: "post".to_string(),
                    width: 1,
                    height: 1,
                    refinery: false,
                    power: 30,
                    recipe: at_yard(50, 2),
                    health: 500,
                    armour: ArmourKind(1),
                    sight: 4,
                    weapon: None,
                    wall: false,
                },
            ],
            build_distance: 2,
            low_power_min_speed: 25,
            armours: vec!["light".to_string(), "heavy".to_string()],
            weapons: vec![WeaponType {
                name: "gun".to_string(),
                damage: 10,
                range: Fx::from_int(3),
                reload: 5,
                projectile_speed: Fx::HALF,
                versus: vec![100, 50],
            }],
            chase_range: Fx::from_int(2),
            wreck_ticks: 100,
            ruin_ticks: 200,
            threat_margin: Fx::ONE,
            threat_ticks: 100,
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
        let yard = BuildingKind(0);
        assert_eq!(
            rules.made_at(yard),
            [
                Item::Unit(UnitKind(0)),
                Item::Unit(UnitKind(1)),
                Item::Building(BuildingKind(1)),
                Item::Building(BuildingKind(2)),
            ]
        );
        assert!(rules.is_producer(yard) && !rules.is_producer(BuildingKind(1)));
        assert!(rules.made_at(BuildingKind(2)).is_empty());
        assert_eq!(rules.recipe(Item::Building(yard)), None);
        assert_eq!(rules.recipe(Item::Unit(UnitKind(1))).unwrap().cost, 200);
        assert_eq!(rules.recipe(Item::Unit(UnitKind(7))), None);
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
        assert!(rules.walls_from(BuildingKind(1)).is_empty());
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
    fn invalid_combat_rules_are_reported() {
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
        assert_eq!(
            weapon(|w| {
                w.versus.pop();
            }),
            bad
        );
        assert_eq!(weapon(|w| w.versus[1] = Rules::MAX_VERSUS + 1), bad);
        assert_eq!(weapon(|w| w.range = Rules::MAX_RANGE), Ok(()));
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
        r.chase_range = -Fx::EPSILON;
        assert_eq!(r.validate(), Err(RulesError::BadChaseRange));
        let mut r = rules();
        r.threat_margin = Rules::MAX_RANGE + Fx::EPSILON;
        assert_eq!(r.validate(), Err(RulesError::BadThreatMargin));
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
    fn damage_follows_the_armour_table() {
        let r = rules();
        let gun = r.unit_weapon(UnitKind(0)).expect("armed");
        assert_eq!(gun.damage_to(ArmourKind(0)), 10);
        assert_eq!(gun.damage_to(ArmourKind(1)), 5);
        assert!(r.unit_weapon(UnitKind(1)).is_none());
        let mut big = gun.clone();
        (big.damage, big.versus[0]) = (Rules::MAX_HEALTH, Rules::MAX_VERSUS);
        assert_eq!(big.damage_to(ArmourKind(0)), 10 * Rules::MAX_HEALTH);
    }

    #[test]
    fn a_running_game_takes_new_values_but_keeps_its_types() {
        let old = rules();
        let mut tuned = old.clone();
        tuned.units[0].speed = Fx::ONE;
        tuned.units[0].health = 300;
        tuned.units[1]
            .harvester
            .as_mut()
            .expect("harvester")
            .capacity = 50;
        tuned.buildings[1].power = -40;
        tuned.weapons[0].damage = 99;
        tuned.build_distance = 4;
        tuned.armours.push("new".into());
        for w in &mut tuned.weapons {
            w.versus.push(100);
        }
        tuned.weapons.push(WeaponType {
            name: "new gun".into(),
            ..tuned.weapons[0].clone()
        });
        tuned.units[0].weapon = Some(WeaponKind(1));
        assert_eq!(old.check_change(&tuned), Ok(()));

        let refused = |change: fn(&mut Rules), want: RulesChangeError| {
            let mut new = old.clone();
            change(&mut new);
            assert_eq!(old.check_change(&new), Err(want));
        };
        let name = |n: &str| n.to_string();
        refused(
            |r| r.units[0].health = 0,
            RulesChangeError::Invalid(RulesError::BadHealth(name("unit"))),
        );
        refused(|r| r.units.swap(0, 1), RulesChangeError::Types("unit"));
        refused(
            |r| r.units[0].name = "tank".into(),
            RulesChangeError::Types("unit"),
        );
        refused(
            |r| {
                r.buildings.pop();
            },
            RulesChangeError::Types("building"),
        );
        refused(
            |r| r.weapons[0].name = "cannon".into(),
            RulesChangeError::Types("weapon"),
        );
        refused(|r| r.armours.swap(0, 1), RulesChangeError::Types("armour"));
        refused(
            |r| r.buildings[1].width = 3,
            RulesChangeError::Footprint(name("plant")),
        );
        refused(
            |r| r.units[1].harvester = None,
            RulesChangeError::Harvester(name("harvester")),
        );
        refused(
            |r| r.units[0].weapon = None,
            RulesChangeError::Armed(name("unit")),
        );
        refused(
            |r| r.buildings[0].weapon = Some(WeaponKind(0)),
            RulesChangeError::Armed(name("yard")),
        );
        refused(
            |r| r.buildings[1].refinery = false,
            RulesChangeError::Role(name("plant")),
        );
        refused(
            |r| r.buildings[2].recipe = None,
            RulesChangeError::MadeAt(name("post")),
        );
        refused(
            |r| r.units[0].recipe.as_mut().expect("made").made_at = BuildingKind(1),
            RulesChangeError::MadeAt(name("unit")),
        );
    }

    #[test]
    fn every_value_changes_the_hash() {
        let base = rules().hash();
        assert_eq!(base, rules().hash());
        let changes: [fn(&mut Rules); 36] = [
            |r| r.units[0].health += 1,
            |r| r.units[0].armour = ArmourKind(1),
            |r| r.units[0].weapon = None,
            |r| r.units[1].weapon = Some(WeaponKind(0)),
            |r| r.buildings[0].health += 1,
            |r| r.buildings[0].armour = ArmourKind(0),
            |r| r.armours[0].push('x'),
            |r| r.weapons[0].damage += 1,
            |r| r.weapons[0].range += Fx::EPSILON,
            |r| r.weapons[0].reload += 1,
            |r| r.weapons[0].projectile_speed += Fx::EPSILON,
            |r| r.weapons[0].versus[1] += 1,
            |r| r.buildings[1].power += 1,
            |r| r.low_power_min_speed += 1,
            |r| r.units[0].recipe = None,
            |r| r.units[0].recipe.as_mut().unwrap().cost += 1,
            |r| r.units[0].recipe.as_mut().unwrap().ticks += 1,
            |r| r.units[0].recipe.as_mut().unwrap().made_at = BuildingKind(1),
            |r| r.buildings[0].recipe = r.buildings[1].recipe,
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
            |r| r.chase_range += Fx::EPSILON,
            |r| r.wreck_ticks += 1,
            |r| r.ruin_ticks += 1,
            |r| r.threat_margin += Fx::EPSILON,
            |r| r.threat_ticks += 1,
            |r| r.weapons.clear(),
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
