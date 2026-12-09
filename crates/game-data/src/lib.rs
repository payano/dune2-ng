//! Data files: serde types for the RON files in `assets/data`, loading, validation, and the
//! conversion into the plain rule tables of `game-core` ([`Rules`]).
//!
//! `game-core` never sees a file or a parser: the client (or a tool, or a test) loads the
//! files here and builds the [`World`](game_core::World) with the resulting [`Rules`]. All
//! fixed-point values are converted with integer maths only (see [`decimal`]), so the same
//! files give bit-identical rules on every machine; the rules' hash is part of the world's
//! checksum, so peers with different files notice at once.
//!
//! # Files
//! - `units.ron` ([`UnitsFile`]): unit types; speeds in tiles per second; harvesters' hold and
//!   rates (ore units, per second); how each is produced ([`BuildDef`]).
//! - `buildings.ron` ([`BuildingsFile`]): building types (footprints, which are refineries,
//!   how each is produced) and the build distance.
//! - `weapons.ron` ([`WeaponsFile`]): armour types, weapon types (damage, range, reload,
//!   projectile speed, damage against each armour type) and how far units chase.
//! - `ai.ron` ([`AiFile`]): how computer players play ([`AiConfig`]); names building types,
//!   so it is converted against the rules ([`to_ai`]).
//!
//! - Map files in `assets/maps` ([`map_file`]): terrain, heights, ore and start positions.
//!
//! Units and buildings name their armour type and units their weapon, so all three files
//! are loaded together.
//!
//! The order of the entries is the kind id: the first unit is `UnitKind(0)`.

pub mod decimal;
pub mod map_file;
pub mod ron_edit;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use game_core::{
    AiConfig, ArmourKind, BuildingKind, BuildingType, HarvesterStats, Recipe, Rules, RulesError,
    TICKS_PER_SECOND, UnitType, WeaponKind, WeaponType,
};
use serde::{Deserialize, Serialize};

pub use decimal::Decimal;
pub use map_file::{MapData, MapError, load_map, save_map};

/// File name of the unit types in the data directory.
pub const UNITS_FILE: &str = "units.ron";
/// File name of the building types in the data directory.
pub const BUILDINGS_FILE: &str = "buildings.ron";
/// File name of the armour and weapon types in the data directory.
pub const WEAPONS_FILE: &str = "weapons.ron";
/// File name of the computer players' settings in the data directory.
pub const AI_FILE: &str = "ai.ron";

/// `ai.ron` (see [`AiConfig`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiFile {
    /// Seconds between decisions at 1× game speed; rounded down to whole ticks, at least one.
    pub think_interval: Decimal,
    /// Building type names, in the order they are built.
    pub build_order: Vec<String>,
    pub harvesters_per_refinery: u32,
    pub first_wave: u32,
    pub wave_growth: u32,
    pub max_wave: u32,
    /// Tiles.
    pub defence_radius: i32,
    /// Tiles.
    pub rally_distance: i32,
}

/// `units.ron`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnitsFile {
    pub units: Vec<UnitDef>,
}

/// One unit type in `units.ron`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnitDef {
    /// Identifier used by maps, missions and the client.
    pub name: String,
    /// Top speed in tiles per second at 1× game speed.
    pub speed: Decimal,
    /// Present for units that harvest ore.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harvester: Option<HarvesterDef>,
    /// How it is produced; absent for units only placed by a map or mission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<BuildDef>,
    /// Hit points.
    pub health: u32,
    /// Name of its armour type in `weapons.ron`.
    pub armour: String,
    /// Name of the weapon it fires, from `weapons.ron`; absent for unarmed units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon: Option<String>,
    /// How far it sees, in tiles.
    pub sight: i32,
}

/// How a unit or building type is produced (see [`Recipe`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildDef {
    /// Name of the building type that makes it.
    pub at: String,
    /// Credits.
    pub cost: u32,
    /// Production time in seconds at 1× game speed; rounded down to whole ticks, at least one.
    /// Left out for walls, which are placed at once and never produced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<Decimal>,
}

/// A harvester's hold and rates in `units.ron` (see [`HarvesterStats`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HarvesterDef {
    /// Ore units carried when full.
    pub capacity: u32,
    /// Ore units gathered per second.
    pub gather_rate: u32,
    /// Ore units unloaded per second (one credit each).
    pub unload_rate: u32,
}

/// `buildings.ron`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildingsFile {
    /// The most tiles of gap between a new building and its owner's nearest building.
    pub build_distance: i32,
    /// Production speed in percent that a player short of power never drops below.
    pub low_power_min_speed: u32,
    pub buildings: Vec<BuildingDef>,
}

/// One building type in `buildings.ron`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildingDef {
    /// Identifier used by maps, missions and the client.
    pub name: String,
    /// Footprint `(width, height)` in tiles.
    pub size: (i32, i32),
    /// Harvesters unload here.
    #[serde(default, skip_serializing_if = "is_false")]
    pub refinery: bool,
    /// Power supplied (positive) or used (negative) while it stands.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub power: i32,
    /// How it is produced; absent for buildings only placed by a map or mission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<BuildDef>,
    /// Hit points.
    pub health: u32,
    /// Name of its armour type in `weapons.ron`.
    pub armour: String,
    /// How far it sees from the middle of its footprint, in tiles.
    pub sight: i32,
    /// Name of the weapon it fires, from `weapons.ron`; absent for unarmed buildings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon: Option<String>,
    /// A wall segment: 1×1, placed at once from its `build.at` building and paid then
    /// (`build` without a `time`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub wall: bool,
}

/// `weapons.ron`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeaponsFile {
    /// How far beyond its weapon's range a unit on an attack-move or guard order chases an
    /// enemy, in tiles.
    pub chase_range: Decimal,
    /// Seconds the wreck of a destroyed unit stays, at 1× game speed; rounded down to whole
    /// ticks, `"0"` for none.
    pub wreck_time: Decimal,
    /// Seconds the ruin of a destroyed building stays, like `wreck_time`.
    pub ruin_time: Decimal,
    /// How far beyond an armed enemy's weapon range harvesters keep away, in tiles.
    pub threat_margin: Decimal,
    /// Seconds harvesters remember where they met an armed enemy, like `wreck_time`.
    pub threat_time: Decimal,
    /// Armour type names.
    pub armours: Vec<String>,
    pub weapons: Vec<WeaponDef>,
}

/// One weapon type in `weapons.ron` (see [`WeaponType`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeaponDef {
    /// Identifier units name it by.
    pub name: String,
    /// Hit points a hit takes before armour.
    pub damage: u32,
    /// Range in tiles.
    pub range: Decimal,
    /// Seconds between shots at 1× game speed; rounded down to whole ticks, at least one.
    pub reload: Decimal,
    /// Projectile speed in tiles per second at 1× game speed.
    pub projectile_speed: Decimal,
    /// Percent of `damage` dealt to each armour type, by name; armour types left out take
    /// 100%.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub versus: BTreeMap<String, u32>,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's signature")]
fn is_zero(value: &i32) -> bool {
    *value == 0
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's signature")]
fn is_false(value: &bool) -> bool {
    !*value
}

/// Why the data could not be loaded.
#[derive(Debug)]
pub enum DataError {
    /// No data directory was found (see [`find_data_dir`]).
    NoDataDir,
    /// A file could not be read.
    Io {
        path: PathBuf,
        error: std::io::Error,
    },
    /// A file is not valid RON for its type.
    Parse {
        file: String,
        error: Box<ron::error::SpannedError>,
    },
    /// A value cannot be converted (out of range).
    Value { file: String, message: String },
    /// The tables break a rule of the simulation.
    Rules { error: RulesError },
    /// A map file is refused (see [`map_file`]).
    Map { file: String, error: MapError },
}

impl fmt::Display for DataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DataError::NoDataDir => write!(
                f,
                "no data directory found (looked for assets/data/{UNITS_FILE} in the working \
                 directory, next to the executable and in the source tree)"
            ),
            DataError::Io { path, error } => write!(f, "{}: {error}", path.display()),
            DataError::Parse { file, error } => write!(f, "{file}: {error}"),
            DataError::Value { file, message } => write!(f, "{file}: {message}"),
            DataError::Rules { error } => write!(f, "invalid rules: {error}"),
            DataError::Map { file, error } => write!(f, "{file}: {error}"),
        }
    }
}

impl std::error::Error for DataError {}

/// Parses `units.ron` text.
///
/// # Errors
/// The RON error with its position.
pub fn parse_units(text: &str) -> Result<UnitsFile, DataError> {
    ron::from_str(text).map_err(|error| DataError::Parse {
        file: UNITS_FILE.into(),
        error: Box::new(error),
    })
}

/// Parses `weapons.ron` text.
///
/// # Errors
/// The RON error with its position.
pub fn parse_weapons(text: &str) -> Result<WeaponsFile, DataError> {
    ron::from_str(text).map_err(|error| DataError::Parse {
        file: WEAPONS_FILE.into(),
        error: Box::new(error),
    })
}

/// Seconds at 1× game speed as whole ticks, rounded down; `None` if under one tick or out
/// of range.
fn seconds_to_ticks(seconds: Decimal) -> Option<u32> {
    let (units, scale) = seconds.parts();
    units
        .checked_mul(i64::from(TICKS_PER_SECOND))
        .map(|t| t / 10i64.pow(scale))
        .and_then(|t| u32::try_from(t).ok())
        .filter(|&t| t > 0)
}

/// Parses `buildings.ron` text.
///
/// # Errors
/// The RON error with its position.
pub fn parse_buildings(text: &str) -> Result<BuildingsFile, DataError> {
    ron::from_str(text).map_err(|error| DataError::Parse {
        file: BUILDINGS_FILE.into(),
        error: Box::new(error),
    })
}

/// Seconds at 1× game speed as whole ticks, rounded down, zero allowed; `None` if negative
/// or out of range.
fn lifetime_ticks(seconds: Decimal) -> Option<u32> {
    let (units, scale) = seconds.parts();
    units
        .checked_mul(i64::from(TICKS_PER_SECOND))
        .map(|t| t / 10i64.pow(scale))
        .and_then(|t| u32::try_from(t).ok())
}

/// Converts parsed files into the simulation's rule tables and validates them.
///
/// Speeds (of units and projectiles) go from tiles per second to tiles per tick
/// (÷ [`TICKS_PER_SECOND`]), rounded toward zero to a raw fixed-point unit
/// ([`Decimal::to_fx_per`]). Production, reload, wreck, ruin and threat times go from seconds to
/// ticks, rounded down; `at`, `armour` and `weapon` names, and the armour names in `versus`, are looked up
/// in their tables.
///
/// # Errors
/// A value out of range, an unknown name, or tables [`Rules::validate`] rejects.
pub fn to_rules(
    units: &UnitsFile,
    buildings: &BuildingsFile,
    weapons: &WeaponsFile,
) -> Result<Rules, DataError> {
    let ticks = i32::try_from(TICKS_PER_SECOND).expect("20 ticks per second");
    let armour = |file: &str, name: &str, armour: &str| {
        weapons
            .armours
            .iter()
            .position(|a| a == armour)
            .and_then(|i| u16::try_from(i).ok())
            .map(ArmourKind)
            .ok_or_else(|| DataError::Value {
                file: file.into(),
                message: format!("`{name}`: unknown armour `{armour}`"),
            })
    };
    let weapon_kind = |file: &str, name: &str, weapon: &Option<String>| -> Result<_, DataError> {
        let Some(weapon) = weapon else {
            return Ok(None);
        };
        weapons
            .weapons
            .iter()
            .position(|w| &w.name == weapon)
            .and_then(|i| u16::try_from(i).ok())
            .map(|i| Some(WeaponKind(i)))
            .ok_or_else(|| DataError::Value {
                file: file.into(),
                message: format!("`{name}`: unknown weapon `{weapon}`"),
            })
    };
    let recipe = |file: &str, name: &str, build: &Option<BuildDef>| -> Result<_, DataError> {
        let Some(def) = build else {
            return Ok(None);
        };
        let error = |message: String| DataError::Value {
            file: file.into(),
            message: format!("`{name}`: {message}"),
        };
        let made_at = buildings
            .buildings
            .iter()
            .position(|b| b.name == def.at)
            .and_then(|i| u16::try_from(i).ok())
            .ok_or_else(|| error(format!("built at unknown building `{}`", def.at)))?;
        let ticks = match def.time {
            None => 0,
            Some(time) => seconds_to_ticks(time)
                .ok_or_else(|| error(format!("build time {time} out of range")))?,
        };
        Ok(Some(Recipe {
            made_at: BuildingKind(made_at),
            cost: def.cost,
            ticks,
        }))
    };
    let units = units
        .units
        .iter()
        .map(|def| {
            let speed = def.speed.to_fx_per(ticks).ok_or_else(|| DataError::Value {
                file: UNITS_FILE.into(),
                message: format!("unit `{}`: speed {} out of range", def.name, def.speed),
            })?;
            Ok(UnitType {
                name: def.name.clone(),
                speed,
                harvester: def.harvester.map(|h| HarvesterStats {
                    capacity: h.capacity,
                    gather_rate: h.gather_rate,
                    unload_rate: h.unload_rate,
                }),
                recipe: recipe(UNITS_FILE, &def.name, &def.build)?,
                health: def.health,
                armour: armour(UNITS_FILE, &def.name, &def.armour)?,
                weapon: weapon_kind(UNITS_FILE, &def.name, &def.weapon)?,
                sight: def.sight,
            })
        })
        .collect::<Result<Vec<_>, DataError>>()?;
    let weapon_types = weapons
        .weapons
        .iter()
        .map(|def| {
            let error = |what: &str, value: &Decimal| DataError::Value {
                file: WEAPONS_FILE.into(),
                message: format!("weapon `{}`: {what} {value} out of range", def.name),
            };
            let mut versus = vec![100; weapons.armours.len()];
            for (name, &pct) in &def.versus {
                let ArmourKind(i) = armour(WEAPONS_FILE, &def.name, name)?;
                versus[usize::from(i)] = pct;
            }
            Ok(WeaponType {
                name: def.name.clone(),
                damage: def.damage,
                range: def
                    .range
                    .to_fx()
                    .ok_or_else(|| error("range", &def.range))?,
                reload: seconds_to_ticks(def.reload).ok_or_else(|| error("reload", &def.reload))?,
                projectile_speed: def
                    .projectile_speed
                    .to_fx_per(ticks)
                    .ok_or_else(|| error("projectile speed", &def.projectile_speed))?,
                versus,
            })
        })
        .collect::<Result<Vec<_>, DataError>>()?;
    let rules = Rules {
        units,
        buildings: buildings
            .buildings
            .iter()
            .map(|def| {
                Ok(BuildingType {
                    name: def.name.clone(),
                    width: def.size.0,
                    height: def.size.1,
                    refinery: def.refinery,
                    power: def.power,
                    recipe: recipe(BUILDINGS_FILE, &def.name, &def.build)?,
                    health: def.health,
                    armour: armour(BUILDINGS_FILE, &def.name, &def.armour)?,
                    sight: def.sight,
                    weapon: weapon_kind(BUILDINGS_FILE, &def.name, &def.weapon)?,
                    wall: def.wall,
                })
            })
            .collect::<Result<Vec<_>, DataError>>()?,
        build_distance: buildings.build_distance,
        low_power_min_speed: buildings.low_power_min_speed,
        armours: weapons.armours.clone(),
        weapons: weapon_types,
        chase_range: weapons
            .chase_range
            .to_fx()
            .ok_or_else(|| DataError::Value {
                file: WEAPONS_FILE.into(),
                message: format!("chase_range {} out of range", weapons.chase_range),
            })?,
        wreck_ticks: lifetime(WEAPONS_FILE, "wreck_time", weapons.wreck_time)?,
        ruin_ticks: lifetime(WEAPONS_FILE, "ruin_time", weapons.ruin_time)?,
        threat_margin: weapons
            .threat_margin
            .to_fx()
            .ok_or_else(|| DataError::Value {
                file: WEAPONS_FILE.into(),
                message: format!("threat_margin {} out of range", weapons.threat_margin),
            })?,
        threat_ticks: lifetime(WEAPONS_FILE, "threat_time", weapons.threat_time)?,
    };
    rules
        .validate()
        .map_err(|error| DataError::Rules { error })?;
    Ok(rules)
}

/// `seconds` as ticks ([`lifetime_ticks`]), or an error naming `field` of `file`.
fn lifetime(file: &str, field: &str, seconds: Decimal) -> Result<u32, DataError> {
    lifetime_ticks(seconds).ok_or_else(|| DataError::Value {
        file: file.into(),
        message: format!("{field} {seconds} out of range"),
    })
}

/// Parses the three files' text and converts them ([`to_rules`]).
///
/// # Errors
/// See [`parse_units`], [`parse_buildings`], [`parse_weapons`] and [`to_rules`].
pub fn rules_from_str(units: &str, buildings: &str, weapons: &str) -> Result<Rules, DataError> {
    to_rules(
        &parse_units(units)?,
        &parse_buildings(buildings)?,
        &parse_weapons(weapons)?,
    )
}

/// Parses `ai.ron` text.
///
/// # Errors
/// The RON error with its position.
pub fn parse_ai(text: &str) -> Result<AiFile, DataError> {
    ron::from_str(text).map_err(|error| DataError::Parse {
        file: AI_FILE.into(),
        error: Box::new(error),
    })
}

/// Converts `ai.ron` into an [`AiConfig`] for `rules`: the think interval from seconds to
/// ticks (rounded down), building names to kinds.
///
/// # Errors
/// An interval under one tick, a negative distance, or an unknown or unproducible building
/// name.
pub fn to_ai(file: &AiFile, rules: &Rules) -> Result<AiConfig, DataError> {
    let value = |message: String| DataError::Value {
        file: AI_FILE.into(),
        message,
    };
    let think_interval = seconds_to_ticks(file.think_interval).ok_or_else(|| {
        value(format!(
            "think_interval {} is under one tick",
            file.think_interval
        ))
    })?;
    let build_order = file
        .build_order
        .iter()
        .map(|name| {
            rules
                .building_kind(name)
                .filter(|&k| rules.building(k).is_some_and(|t| t.recipe.is_some()))
                .ok_or_else(|| {
                    value(format!(
                        "build_order: '{name}' is no building type with a recipe"
                    ))
                })
        })
        .collect::<Result<_, _>>()?;
    if file.defence_radius < 0 || file.rally_distance < 0 {
        return Err(value("distances must not be negative".into()));
    }
    Ok(AiConfig {
        think_interval,
        build_order,
        harvesters_per_refinery: file.harvesters_per_refinery,
        first_wave: file.first_wave,
        wave_growth: file.wave_growth,
        max_wave: file.max_wave,
        defence_radius: file.defence_radius,
        rally_distance: file.rally_distance,
    })
}

/// Loads `ai.ron` from `dir` for `rules`.
///
/// # Errors
/// A file that cannot be read, parsed or converted ([`to_ai`]).
pub fn load_ai(dir: &Path, rules: &Rules) -> Result<AiConfig, DataError> {
    let path = dir.join(AI_FILE);
    let text = std::fs::read_to_string(&path).map_err(|error| DataError::Io { path, error })?;
    to_ai(&parse_ai(&text)?, rules)
}

/// Loads the shipped `ai.ron` ([`find_data_dir`], [`load_ai`]).
///
/// # Errors
/// No data directory, or see [`load_ai`].
pub fn load_shipped_ai(rules: &Rules) -> Result<AiConfig, DataError> {
    load_ai(&find_data_dir().ok_or(DataError::NoDataDir)?, rules)
}

/// Loads the rules from the files in `dir`.
///
/// # Errors
/// A file that cannot be read, parsed or converted.
pub fn load_rules(dir: &Path) -> Result<Rules, DataError> {
    let read = |name: &str| {
        let path = dir.join(name);
        std::fs::read_to_string(&path).map_err(|error| DataError::Io { path, error })
    };
    rules_from_str(
        &read(UNITS_FILE)?,
        &read(BUILDINGS_FILE)?,
        &read(WEAPONS_FILE)?,
    )
}

/// The shipped data directory: the first `assets/data` holding [`UNITS_FILE`] in the working
/// directory, next to the executable, or in the source tree this crate was built from (so
/// `cargo run` and `cargo test` work from anywhere in the workspace).
#[must_use]
pub fn find_data_dir() -> Option<PathBuf> {
    let relative = Path::new("assets").join("data");
    let mut candidates = vec![relative.clone()];
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join(&relative));
    }
    candidates.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(&relative),
    );
    candidates
        .into_iter()
        .find(|dir| dir.join(UNITS_FILE).is_file())
}

/// Loads the rules from the shipped data directory ([`find_data_dir`]).
///
/// # Errors
/// No data directory, or see [`load_rules`].
pub fn load_shipped_rules() -> Result<Rules, DataError> {
    load_rules(&find_data_dir().ok_or(DataError::NoDataDir)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::{ArmourKind, BuildingKind, Fx, UnitKind, WeaponKind};

    /// A minimal `weapons.ron` for the inline examples: armour `a`, weapon `w`.
    const WEAPONS: &str = r#"(chase_range: "2", wreck_time: "1.5", ruin_time: "0",
        threat_margin: "1.5", threat_time: "2", armours: ["a"], weapons: [(name: "w",
        damage: 5, range: "3", reload: "1", projectile_speed: "10")])"#;

    fn shipped_dir() -> PathBuf {
        find_data_dir().expect("the source tree has assets/data")
    }

    fn read(name: &str) -> String {
        std::fs::read_to_string(shipped_dir().join(name)).expect("readable")
    }

    #[test]
    fn the_shipped_ai_loads() {
        let rules = load_shipped_rules().unwrap_or_else(|e| panic!("{e}"));
        let ai = load_shipped_ai(&rules).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(ai.think_interval, 10);
        assert!(!ai.build_order.is_empty());
    }

    #[test]
    fn ai_names_must_be_buildable() {
        let rules = load_shipped_rules().expect("shipped");
        let mut file = parse_ai(&read(AI_FILE)).expect("parses");
        file.build_order.push("construction_yard".into());
        assert!(matches!(to_ai(&file, &rules), Err(DataError::Value { .. })));
        file.build_order.pop();
        file.think_interval = "0.01".parse().expect("decimal");
        assert!(matches!(to_ai(&file, &rules), Err(DataError::Value { .. })));
    }

    #[test]
    fn the_shipped_files_load() {
        let rules = load_shipped_rules().unwrap_or_else(|e| panic!("{e}"));
        assert!(rules.validate().is_ok());
        assert!(!rules.units.is_empty() && !rules.buildings.is_empty());
        // The client looks these up by name.
        for name in ["tank", "harvester"] {
            assert!(rules.unit_kind(name).is_some(), "{name}");
        }
        assert_eq!(
            rules.building_kind("construction_yard"),
            Some(BuildingKind(0))
        );
    }

    #[test]
    fn stats_come_from_the_files() {
        let units = parse_units(&read(UNITS_FILE)).expect("parses");
        let buildings = parse_buildings(&read(BUILDINGS_FILE)).expect("parses");
        let weapons = parse_weapons(&read(WEAPONS_FILE)).expect("parses");
        let rules = to_rules(&units, &buildings, &weapons).expect("valid");
        for (def, ty) in units.units.iter().zip(&rules.units) {
            assert_eq!(def.name, ty.name);
            assert_eq!(Some(ty.speed), def.speed.to_fx_per(20));
        }
        for (def, ty) in buildings.buildings.iter().zip(&rules.buildings) {
            assert_eq!(
                (def.name.as_str(), def.size),
                (ty.name.as_str(), (ty.width, ty.height))
            );
        }
        assert_eq!(rules.build_distance, buildings.build_distance);
        assert_eq!(rules.low_power_min_speed, buildings.low_power_min_speed);
        // Power: the yard and refinery balance; the plant supplies, the factory uses.
        let power = |name| {
            rules
                .building(rules.building_kind(name).unwrap())
                .unwrap()
                .power
        };
        assert_eq!(power("construction_yard") + power("refinery"), 0);
        assert!(power("power_plant") > 0 && power("factory") < 0);
        for (def, ty) in buildings.buildings.iter().zip(&rules.buildings) {
            assert_eq!(def.power, ty.power);
            assert_eq!(def.health, ty.health);
            assert_eq!(weapons.armours[usize::from(ty.armour.0)], def.armour);
            let weapon = ty.weapon.map(|w| rules.weapon(w).unwrap().name.clone());
            assert_eq!(weapon, def.weapon, "{}", def.name);
        }
        // The gun turret is armed, uses power and outranges the tank.
        let turret = rules.building_kind("gun_turret").unwrap();
        let range = |w: &WeaponType| w.range;
        assert!(power("gun_turret") < 0);
        assert!(
            rules.building_weapon(turret).map(range)
                > rules
                    .unit_weapon(rules.unit_kind("tank").unwrap())
                    .map(range)
        );
        // The wall: placed from the yard at once, cheap, one tile, and the only wall.
        let walls: Vec<_> = rules.buildings.iter().filter(|b| b.wall).collect();
        assert_eq!(walls.len(), 1);
        let wall = walls[0];
        assert_eq!(wall.name, "wall");
        let recipe = wall.recipe.expect("placed from the yard");
        assert_eq!(recipe.ticks, 0);
        assert_eq!(
            recipe.made_at,
            rules.building_kind("construction_yard").unwrap()
        );
        assert!(recipe.cost < 100 && wall.power == 0);
        // Combat: the tank fires the cannon; the harvester is unarmed; everything has health.
        for (def, ty) in units.units.iter().zip(&rules.units) {
            assert_eq!(def.health, ty.health);
            assert_eq!(weapons.armours[usize::from(ty.armour.0)], def.armour);
        }
        assert_eq!(rules.armours, weapons.armours);
        let cannon_kind = WeaponKind(0);
        assert_eq!(rules.units[0].weapon, Some(cannon_kind));
        assert_eq!(rules.units[1].weapon, None);
        let cannon = rules.weapon(cannon_kind).expect("a weapon");
        let def = &weapons.weapons[0];
        assert_eq!(cannon.name, def.name);
        assert_eq!(cannon.damage, def.damage);
        assert_eq!(Some(cannon.range), def.range.to_fx());
        assert_eq!(
            Some(cannon.projectile_speed),
            def.projectile_speed.to_fx_per(20)
        );
        let (reload, scale) = def.reload.parts();
        assert_eq!(i64::from(cannon.reload), reload * 20 / 10i64.pow(scale));
        for (i, name) in rules.armours.iter().enumerate() {
            let pct = def.versus.get(name).copied().unwrap_or(100);
            let armour = ArmourKind(u16::try_from(i).unwrap());
            assert_eq!(cannon.damage_to(armour), cannon.damage * pct / 100);
        }
        assert_eq!(Some(rules.chase_range), weapons.chase_range.to_fx());
        // The values shipped today, to the raw unit: 2.5 tiles/s is exactly 1/8 tile per
        // tick; 1.5 tiles/s is 0.075, truncated to 4915/65536.
        let tank = rules.unit(rules.unit_kind("tank").unwrap()).unwrap();
        assert_eq!(tank.speed, Fx::from_ratio(1, 8));
        let harvester = rules.unit(UnitKind(1)).unwrap();
        assert_eq!(harvester.speed.raw(), 4915);
        let yard = rules.building(BuildingKind(0)).unwrap();
        assert_eq!((yard.width, yard.height), (3, 3));
        // Harvesters and refineries.
        assert!(tank.harvester.is_none() && !yard.refinery);
        let stats = harvester.harvester.expect("the harvester harvests");
        let def = units.units[1].harvester.expect("in the file");
        assert_eq!(
            (stats.capacity, stats.gather_rate, stats.unload_rate),
            (def.capacity, def.gather_rate, def.unload_rate)
        );
        let refinery = rules.building_kind("refinery").unwrap();
        assert!(rules.building(refinery).unwrap().refinery);
        assert_eq!(rules.buildings.iter().filter(|b| b.refinery).count(), 1);
        // Production: units at the factory, buildings at the yard, which is not produced.
        let factory = rules.building_kind("factory").unwrap();
        let tank_recipe = tank.recipe.expect("tanks are produced");
        assert_eq!(tank_recipe.made_at, factory);
        let def = units.units[0].build.as_ref().expect("in the file");
        assert_eq!(tank_recipe.cost, def.cost);
        let (time, scale) = def.time.expect("tanks take time").parts();
        assert_eq!(i64::from(tank_recipe.ticks), time * 20 / 10i64.pow(scale));
        assert_eq!(yard.recipe, None);
        for kind in [refinery, factory] {
            let recipe = rules.building(kind).unwrap().recipe.expect("produced");
            assert_eq!(recipe.made_at, BuildingKind(0));
        }
    }

    #[test]
    fn files_round_trip_through_ron() {
        let units = parse_units(&read(UNITS_FILE)).expect("parses");
        let buildings = parse_buildings(&read(BUILDINGS_FILE)).expect("parses");
        let weapons = parse_weapons(&read(WEAPONS_FILE)).expect("parses");
        let pretty = ron::ser::PrettyConfig::default();
        let units_text = ron::ser::to_string_pretty(&units, pretty.clone()).expect("writes");
        let buildings_text =
            ron::ser::to_string_pretty(&buildings, pretty.clone()).expect("writes");
        let weapons_text = ron::ser::to_string_pretty(&weapons, pretty).expect("writes");
        // Decimals are written as strings, never as float literals.
        assert!(units_text.contains("speed: \"2.5\""), "{units_text}");
        assert_eq!(parse_units(&units_text).unwrap(), units);
        assert_eq!(parse_buildings(&buildings_text).unwrap(), buildings);
        assert_eq!(parse_weapons(&weapons_text).unwrap(), weapons);
        assert_eq!(
            rules_from_str(&units_text, &buildings_text, &weapons_text).unwrap(),
            load_shipped_rules().unwrap()
        );
    }

    #[test]
    fn the_same_files_give_the_same_rules_hash() {
        let a = load_shipped_rules().unwrap();
        let b = load_shipped_rules().unwrap();
        assert_eq!(a.hash(), b.hash());
        let mut text = read(UNITS_FILE);
        text = text.replace("\"2.5\"", "\"2.4\"");
        let changed = rules_from_str(&text, &read(BUILDINGS_FILE), &read(WEAPONS_FILE)).unwrap();
        assert_ne!(changed.hash(), a.hash());
        let weapons = read(WEAPONS_FILE).replace("damage: 40", "damage: 41");
        let changed = rules_from_str(&read(UNITS_FILE), &read(BUILDINGS_FILE), &weapons).unwrap();
        assert_ne!(changed.hash(), a.hash());
    }

    #[test]
    fn float_literals_are_refused() {
        let error = parse_units(r#"(units: [(name: "tank", speed: 2.5)])"#).unwrap_err();
        assert!(matches!(error, DataError::Parse { .. }), "{error}");
        let error = parse_units(r#"(units: [(name: "tank", speed: "2.5x")])"#).unwrap_err();
        assert!(error.to_string().contains("decimal"), "{error}");
    }

    #[test]
    fn mistakes_are_reported() {
        let buildings = r#"(build_distance: 2, low_power_min_speed: 25, buildings: [(name: "a", size: (2, 2), health: 10, sight: 3, armour: "a")])"#;
        // Unknown and missing fields.
        assert!(parse_units(r#"(units: [(name: "t", speed: "1", colour: 3)])"#).is_err());
        assert!(parse_units(r#"(units: [(name: "t")])"#).is_err());
        // Out of range for the simulation.
        let units = r#"(units: [(name: "t", speed: "-1", health: 10, sight: 3, armour: "a")])"#;
        assert!(matches!(
            rules_from_str(units, buildings, WEAPONS),
            Err(DataError::Rules {
                error: RulesError::NegativeSpeed(_)
            })
        ));
        let units = r#"(units: [(name: "t", speed: "1", health: 10, sight: 3, armour: "a"), (name: "t", speed: "2", health: 10, sight: 3, armour: "a")])"#;
        assert!(matches!(
            rules_from_str(units, buildings, WEAPONS),
            Err(DataError::Rules {
                error: RulesError::DuplicateName(_)
            })
        ));
        let units = r#"(units: [(name: "t", speed: "1", health: 10, sight: 3, armour: "a")])"#;
        let bad = r#"(build_distance: 2, low_power_min_speed: 25, buildings: [(name: "a", size: (0, 2), health: 10, sight: 3, armour: "a")])"#;
        assert!(matches!(
            rules_from_str(units, bad, WEAPONS),
            Err(DataError::Rules {
                error: RulesError::BadFootprint(_)
            })
        ));
        assert!(rules_from_str(units, buildings, WEAPONS).is_ok());
        let idle = r#"#![enable(implicit_some)] (units: [(name: "h", speed: "1", health: 10, sight: 3, armour: "a",
            harvester: (capacity: 10, gather_rate: 0, unload_rate: 5))])"#;
        assert!(matches!(
            rules_from_str(idle, buildings, WEAPONS),
            Err(DataError::Rules {
                error: RulesError::BadHarvester(_)
            })
        ));
        // Production: an unknown producer, a time under one tick.
        let made = |at: &str, time: &str| {
            format!(
                r#"#![enable(implicit_some)] (units: [(name: "t", speed: "1", health: 10, sight: 3, armour: "a",
                    build: (at: "{at}", cost: 5, time: "{time}"))])"#
            )
        };
        let error = rules_from_str(&made("nowhere", "1"), buildings, WEAPONS).unwrap_err();
        assert!(error.to_string().contains("nowhere"), "{error}");
        let error = rules_from_str(&made("a", "0.04"), buildings, WEAPONS).unwrap_err();
        assert!(error.to_string().contains("build time"), "{error}");
        let rules = rules_from_str(&made("a", "0.05"), buildings, WEAPONS).unwrap();
        assert_eq!(rules.units[0].recipe.unwrap().ticks, 1);
        let rules = rules_from_str(&made("a", "2.57"), buildings, WEAPONS).unwrap();
        assert_eq!(rules.units[0].recipe.unwrap().ticks, 51);
        // Power out of range; a missing floor.
        let units = r#"(units: [(name: "t", speed: "1", health: 10, sight: 3, armour: "a")])"#;
        let bad = r#"(build_distance: 2, low_power_min_speed: 25,
            buildings: [(name: "a", size: (2, 2), power: -200000, health: 10, sight: 3, armour: "a")])"#;
        assert!(matches!(
            rules_from_str(units, bad, WEAPONS),
            Err(DataError::Rules {
                error: RulesError::BadPower(_)
            })
        ));
        let bad = r#"(build_distance: 2, low_power_min_speed: 101, buildings: [])"#;
        assert!(matches!(
            rules_from_str(units, bad, WEAPONS),
            Err(DataError::Rules {
                error: RulesError::BadLowPowerSpeed(101)
            })
        ));
        assert!(parse_buildings(r#"(build_distance: 2, buildings: [])"#).is_err());
        let error = load_rules(Path::new("/nonexistent")).unwrap_err();
        assert!(matches!(error, DataError::Io { .. }), "{error}");
    }

    #[test]
    fn combat_mistakes_are_reported() {
        let buildings = r#"(build_distance: 2, low_power_min_speed: 25,
            buildings: [(name: "b", size: (2, 2), health: 10, sight: 3, armour: "a")])"#;
        let unit = |rest: &str| {
            format!(
                r#"#![enable(implicit_some)]
                (units: [(name: "t", speed: "1", health: 10, sight: 3, {rest})])"#
            )
        };
        let ok = unit(r#"armour: "a", weapon: "w""#);
        let rules = rules_from_str(&ok, buildings, WEAPONS).unwrap();
        let gun = rules.unit_weapon(UnitKind(0)).expect("armed");
        // 10 tiles a second is half a tile a tick; one second is 20 ticks.
        assert_eq!((gun.projectile_speed, gun.reload), (Fx::HALF, 20));
        assert_eq!(gun.versus, [100], "left out: full damage");
        assert_eq!(rules.chase_range, Fx::from_int(2));
        assert_eq!((rules.wreck_ticks, rules.ruin_ticks), (30, 0));
        assert_eq!(
            (rules.threat_margin, rules.threat_ticks),
            (Fx::from_ratio(3, 2), 40)
        );
        let negative = WEAPONS.replace(r#"ruin_time: "0""#, r#"ruin_time: "-1""#);
        let error = rules_from_str(&ok, buildings, &negative).unwrap_err();
        assert!(error.to_string().contains("ruin_time"), "{error}");
        // Unknown names.
        let error = rules_from_str(&unit(r#"armour: "z""#), buildings, WEAPONS).unwrap_err();
        assert!(error.to_string().contains("unknown armour `z`"), "{error}");
        let error =
            rules_from_str(&unit(r#"armour: "a", weapon: "v""#), buildings, WEAPONS).unwrap_err();
        assert!(error.to_string().contains("unknown weapon `v`"), "{error}");
        let bad_building = buildings.replace(r#"armour: "a""#, r#"armour: "q""#);
        let error = rules_from_str(&ok, &bad_building, WEAPONS).unwrap_err();
        assert!(error.to_string().contains("unknown armour `q`"), "{error}");
        let weapons = |change: (&str, &str)| WEAPONS.replace(change.0, change.1);
        let versus = weapons((r#"reload: "1""#, r#"reload: "1", versus: {"x": 50}"#));
        let error = rules_from_str(&ok, buildings, &versus).unwrap_err();
        assert!(error.to_string().contains("unknown armour `x`"), "{error}");
        // Out of range.
        let quick = weapons((r#"reload: "1""#, r#"reload: "0.04""#));
        let error = rules_from_str(&ok, buildings, &quick).unwrap_err();
        assert!(error.to_string().contains("reload"), "{error}");
        let far = weapons((r#"range: "3""#, r#"range: "17""#));
        assert!(matches!(
            rules_from_str(&ok, buildings, &far),
            Err(DataError::Rules {
                error: RulesError::BadWeapon(_)
            })
        ));
        let dead = unit(r#"armour: "a""#).replace("health: 10", "health: 0");
        assert!(matches!(
            rules_from_str(&dead, buildings, WEAPONS),
            Err(DataError::Rules {
                error: RulesError::BadHealth(_)
            })
        ));
        let armed_harvester = unit(
            r#"armour: "a", weapon: "w", harvester: (capacity: 1, gather_rate: 1, unload_rate: 1)"#,
        );
        assert!(matches!(
            rules_from_str(&armed_harvester, buildings, WEAPONS),
            Err(DataError::Rules {
                error: RulesError::BadArmament(_)
            })
        ));
        // Health and armour are required.
        assert!(
            parse_units(r#"(units: [(name: "t", speed: "1", sight: 3, armour: "a")])"#).is_err()
        );
        assert!(
            parse_buildings(
                r#"(build_distance: 2, low_power_min_speed: 25,
            buildings: [(name: "b", size: (2, 2), health: 10)])"#
            )
            .is_err()
        );
    }
}
