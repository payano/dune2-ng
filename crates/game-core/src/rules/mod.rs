//! Rules: the balance tables a [`World`](crate::World) is built with (unit and building types).
//!
//! The values come from data files (`assets/data/*.ron`), loaded and converted by the
//! `game-data` crate; this crate only sees the finished, plain tables, so it stays free of
//! parsing and I/O. Every peer must run with identical rules: they are part of
//! [`World::checksum`](crate::World::checksum) (see [`Rules::hash`]), so a peer with a
//! different data file shows up as a desync at the first comparison.
//!
//! Kinds are indices into the tables, in file order: [`UnitKind`]`(0)` is the first unit type.
//!
//! The tables and their lookups live here; [`Rules::validate`] (in `validate`) checks a table
//! before a world uses it, [`Rules::check_change`] (in `change`) checks new tables against a
//! running world's, and [`Rules::hash`] (in `hash`) feeds the world checksum.

mod change;
mod hash;
mod high_ground;
mod levels;
mod validate;

#[cfg(test)]
pub(crate) mod tests;

use alloc::string::String;
use alloc::vec::Vec;

use crate::base::production::Item;
use crate::fx::Fx;

pub use change::RulesChangeError;
pub use high_ground::HighGround;
pub use levels::{BaseLevel, BaseLevels, LevelUpgrade};
pub use validate::RulesError;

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
    /// How far its projectile flies per tick, in tiles (over the ground). Positive.
    pub projectile_speed: Fx,
    /// How its projectiles fly: straight at the target, or in an arc to where it was.
    pub flight: Flight,
    /// Percent of `damage` dealt to each armour type, indexed by [`ArmourKind`]; one entry
    /// per armour type, each at most [`Rules::MAX_VERSUS`].
    pub versus: Vec<u32>,
}

/// How a weapon's projectiles fly (see "Projectiles" in [`combat`](crate::units::combat)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Flight {
    /// Direct fire: a guided shot along the straight line to the target, which terrain in
    /// the way catches.
    Direct,
    /// Indirect fire: a shell lobbed in an arc to where the target was when it fired; it
    /// hits the target only if that is still near where it lands.
    Arc {
        /// How high the arc rises over the straight line at its middle, per tile of the
        /// shot's length over the ground, in height steps. `[0, `[`Rules::MAX_RISE`]`]`.
        rise: Fx,
        /// How near its landing point the target must be to take the hit, in tiles: to a
        /// unit's position or the nearest point of a building's footprint.
        /// `(0, `[`Rules::MAX_RANGE`]`]`.
        hit_radius: Fx,
    },
}

impl WeaponType {
    /// The hit points a hit takes from a target with `armour`.
    #[must_use]
    pub fn damage_to(&self, armour: ArmourKind) -> u32 {
        percent_of(self.damage, &self.versus, armour)
    }
}

/// The stats of the storms that cross the map in a game that has them (see
/// [`storm`](crate::storm)). Storms belong to no one and hit everyone alike.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StormType {
    /// How far from its centre a storm reaches, in tiles: to a unit's position or the nearest
    /// point of a building's footprint. `(0, `[`Rules::MAX_RANGE`]`]`.
    pub radius: Fx,
    /// How far it drifts per tick, in tiles. Positive.
    pub speed: Fx,
    /// Hit points each hit takes from everything in reach, before armour,
    /// `1..=`[`Rules::MAX_HEALTH`].
    pub damage: u32,
    /// Ticks from one hit to the next. Positive.
    pub interval: u32,
    /// Percent of `damage` dealt to each armour type, indexed by [`ArmourKind`]; one entry
    /// per armour type, each at most [`Rules::MAX_VERSUS`].
    pub versus: Vec<u32>,
    /// Ticks a storm lasts. Positive.
    pub duration: u32,
    /// Ticks of calm before the first storm and after each one. Positive.
    pub calm: u32,
}

impl StormType {
    /// The hit points a hit takes from something with `armour`.
    #[must_use]
    pub fn damage_to(&self, armour: ArmourKind) -> u32 {
        percent_of(self.damage, &self.versus, armour)
    }
}

/// `damage` times the percentage `versus` gives `armour` (100 if it has none), rounded down.
fn percent_of(damage: u32, versus: &[u32], armour: ArmourKind) -> u32 {
    let pct = versus.get(usize::from(armour.0)).copied().unwrap_or(100);
    u32::try_from(u64::from(damage) * u64::from(pct) / 100).unwrap_or(u32::MAX)
}

/// The stats of one unit type.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct UnitType {
    /// Identifier used by data files and the client (e.g. `"tank"`).
    pub name: String,
    /// Maximum distance moved per tick, in tiles. Non-negative.
    pub speed: Fx,
    /// Set for units that gather ore and bring it to refineries (see
    /// [`economy`](crate::base::economy)).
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
    /// The base level its owner must have reached to queue it and while it is made (see
    /// [`level`](crate::base::level)); [`BaseLevel::FIRST`] for what every base can make.
    pub needs_base: BaseLevel,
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
    /// owner has power to spare (see [`combat`](crate::units::combat)); `None` for unarmed
    /// buildings.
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
    /// What high ground gives (see [`vision`](crate::map::vision) and
    /// [`combat`](crate::units::combat)).
    pub high_ground: HighGround,
    /// The storms of games that have them on; `None` for rules without storms, which no game
    /// with these rules sees (see [`storm`](crate::storm)).
    pub storm: Option<StormType>,
    /// How bases are raised to higher levels, which unlock what needs them
    /// ([`Recipe::needs_base`]); `None` for rules where every base stays at level 1.
    pub base_levels: Option<BaseLevels>,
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
    /// The steepest arc a weapon may lob shells in ([`Flight::Arc`]'s `rise`): height steps
    /// per tile of the shot's length.
    pub const MAX_RISE: Fx = Fx::from_int(4);
    /// The farthest a unit or building sees, in tiles.
    pub const MAX_SIGHT: i32 = 16;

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
            Item::BaseLevel(level) => self.level_recipe(level),
        }
    }

    /// Everything a `producer` building makes, its queue's items: unit types first, then
    /// building types other than walls, each in table order, then base levels, lowest first.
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
        let levels = self.levels_made_at(producer).map(Item::BaseLevel);
        units.chain(buildings).chain(levels).collect()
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
            || self.levels_made_at(kind).next().is_some()
    }

    /// Whether `kind` is a base's builder (the construction yard): it makes buildings and no
    /// units. A unit producer that can also make a building (the factory, which makes a new
    /// yard) is no builder.
    #[must_use]
    pub fn is_builder(&self, kind: BuildingKind) -> bool {
        let made = self.made_at(kind);
        made.iter().any(|i| matches!(i, Item::Building(_)))
            && !made.iter().any(|i| matches!(i, Item::Unit(_)))
    }

    /// Every building kind, in table order.
    pub fn building_kinds(&self) -> impl ExactSizeIterator<Item = BuildingKind> + use<> {
        let n = u16::try_from(self.buildings.len()).unwrap_or(u16::MAX);
        (0..n).map(BuildingKind)
    }
}

/// The index of `name` among `names`, if it is there and fits a kind.
fn position<'a>(mut names: impl Iterator<Item = &'a str>, name: &str) -> Option<u16> {
    names
        .position(|n| n == name)
        .and_then(|i| u16::try_from(i).ok())
}
