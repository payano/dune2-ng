//! The serde form of the data files in `assets/data` and their parsing: the files as written,
//! before any name is looked up or value converted (see `rules` and `ai` for that).

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::{ByDifficulty, DataError, Decimal};

/// File name of the unit types in the data directory.
pub const UNITS_FILE: &str = "units.ron";
/// File name of the building types in the data directory.
pub const BUILDINGS_FILE: &str = "buildings.ron";
/// File name of the armour and weapon types in the data directory.
pub const WEAPONS_FILE: &str = "weapons.ron";
/// File name of the computer players' settings in the data directory.
pub const AI_FILE: &str = "ai.ron";

/// `ai.ron`: how computer players of each [`Difficulty`](crate::Difficulty) play.
pub type AiFile = ByDifficulty<AiDef>;

/// How one computer player plays (see [`AiConfig`](game_core::AiConfig)).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiDef {
    /// Seconds between decisions at 1× game speed; rounded down to whole ticks, at least one.
    pub think_interval: Decimal,
    /// Building type names and base levels (`base_level_2`), in the order they are made.
    pub build_order: Vec<String>,
    /// Building type names and base levels, added over and over in this order once the build
    /// order is complete.
    pub expand_order: Vec<String>,
    /// Credits to spare before each of those.
    pub expand_credits: u32,
    pub harvesters_per_refinery: u32,
    pub first_wave: u32,
    pub wave_growth: u32,
    pub max_wave: u32,
    /// Tiles.
    pub muster_radius: i32,
    /// Tiles of driving; 0 for none.
    pub wave_spread: i32,
    /// Percent of the wave's own strength; 0 to never retreat.
    pub retreat_percent: u32,
    /// Tiles.
    pub fight_radius: i32,
    pub targets: TargetsDef,
    /// Tiles.
    pub defence_radius: i32,
    /// Tiles; 0 for none.
    pub harvester_defence_radius: i32,
    /// Percent of the enemies' strength.
    pub engage_percent: u32,
    pub scouts: u32,
    pub scout_guard: u32,
    /// Tiles.
    pub rally_distance: i32,
    /// Tiles; 0 for none.
    pub high_ground_search: i32,
}

/// What attack waves go for, in points (see [`TargetWorth`](game_core::TargetWorth)).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetsDef {
    pub harvester: i32,
    pub refinery: i32,
    /// A building that makes units.
    pub factory: i32,
    /// A building that makes buildings.
    pub builder: i32,
    /// An armed building.
    pub turret: i32,
    pub other: i32,
    /// Points off per tile of driving.
    pub per_tile: i32,
    /// Points off in percent of the price of the armed buildings that cover the target.
    pub defence_percent: i32,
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

/// How a unit or building type is produced (see [`Recipe`](game_core::Recipe)).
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
    /// The base level its owner needs to make it; 1 (every base) when left out.
    #[serde(default = "first_level", skip_serializing_if = "is_first_level")]
    pub needs_base: u8,
}

/// A harvester's hold and rates in `units.ron` (see [`HarvesterStats`](game_core::HarvesterStats)).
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
    /// How bases go up from level 1; absent for rules where every base stays at level 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_levels: Option<BaseLevelsDef>,
}

/// The base levels in `buildings.ron` (see [`BaseLevels`](game_core::BaseLevels)).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaseLevelsDef {
    /// Name of the building type that makes the upgrades.
    pub at: String,
    /// The upgrade to level 2 first, then to level 3, and so on.
    pub upgrades: Vec<LevelUpgradeDef>,
}

/// One upgrade of a base to the next level in `buildings.ron`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LevelUpgradeDef {
    /// Credits.
    pub cost: u32,
    /// Production time in seconds at 1× game speed; rounded down to whole ticks, at least one.
    pub time: Decimal,
    /// Names of the building types that must stand to make it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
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
    /// Extra sight per plateau level a unit or building stands at, in tiles.
    pub high_ground_sight: i32,
    /// Extra weapon range per plateau level a shooter stands above its target, in tiles.
    pub high_ground_range: Decimal,
    /// Armour type names.
    pub armours: Vec<String>,
    pub weapons: Vec<WeaponDef>,
    /// The storms that cross the map in games that have them; absent for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storm: Option<StormDef>,
}

/// How a weapon in `weapons.ron` lobs its shells (see
/// [`Flight::Arc`](game_core::Flight::Arc)).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArcDef {
    /// How high the arc rises over the straight line at its middle, in height steps per tile
    /// of the shot's length.
    pub rise: Decimal,
    /// How near where the shell lands its target must be to take the hit, in tiles.
    pub hit_radius: Decimal,
}

/// The storm in `weapons.ron` (see [`StormType`](game_core::StormType)).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StormDef {
    /// How far from its centre it reaches, in tiles.
    pub radius: Decimal,
    /// Drift speed in tiles per second at 1× game speed.
    pub speed: Decimal,
    /// Hit points each hit takes before armour.
    pub damage: u32,
    /// Seconds between hits at 1× game speed; rounded down to whole ticks, at least one.
    pub interval: Decimal,
    /// Percent of `damage` dealt to each armour type, by name; armour types left out take
    /// 100%.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub versus: BTreeMap<String, u32>,
    /// Seconds a storm lasts, like `interval`.
    pub duration: Decimal,
    /// Seconds of calm before the first storm and after each one, like `interval`.
    pub calm: Decimal,
}

/// One weapon type in `weapons.ron` (see [`WeaponType`](game_core::WeaponType)).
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
    /// Present for a weapon that lobs its shells in an arc; absent for direct fire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arc: Option<ArcDef>,
    /// Percent of `damage` dealt to each armour type, by name; armour types left out take
    /// 100%.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub versus: BTreeMap<String, u32>,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's signature")]
fn is_zero(value: &i32) -> bool {
    *value == 0
}

fn first_level() -> u8 {
    game_core::BaseLevel::FIRST.0
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's signature")]
fn is_first_level(value: &u8) -> bool {
    *value == first_level()
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's signature")]
fn is_false(value: &bool) -> bool {
    !*value
}

/// Parses the RON text of the data file named `file`.
fn parse<T: DeserializeOwned>(file: &str, text: &str) -> Result<T, DataError> {
    ron::from_str(text).map_err(|error| DataError::Parse {
        file: file.into(),
        error: Box::new(error),
    })
}

/// Parses `units.ron` text.
///
/// # Errors
/// The RON error with its position.
pub fn parse_units(text: &str) -> Result<UnitsFile, DataError> {
    parse(UNITS_FILE, text)
}

/// Parses `buildings.ron` text.
///
/// # Errors
/// The RON error with its position.
pub fn parse_buildings(text: &str) -> Result<BuildingsFile, DataError> {
    parse(BUILDINGS_FILE, text)
}

/// Parses `weapons.ron` text.
///
/// # Errors
/// The RON error with its position.
pub fn parse_weapons(text: &str) -> Result<WeaponsFile, DataError> {
    parse(WEAPONS_FILE, text)
}

/// Parses `ai.ron` text.
///
/// # Errors
/// The RON error with its position.
pub fn parse_ai(text: &str) -> Result<AiFile, DataError> {
    parse(AI_FILE, text)
}

/// Parses the text of `file`, which holds the settings of one computer player ([`AiDef`])
/// rather than of every level: a candidate to measure against the shipped ones.
///
/// # Errors
/// The RON error with its position.
pub fn parse_ai_def(file: &str, text: &str) -> Result<AiDef, DataError> {
    parse(file, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_dir::read_shipped;

    #[test]
    fn the_shipped_files_parse() {
        assert!(
            !parse_units(&read_shipped(UNITS_FILE))
                .expect("units")
                .units
                .is_empty()
        );
        let buildings = parse_buildings(&read_shipped(BUILDINGS_FILE)).expect("buildings");
        assert!(!buildings.buildings.is_empty());
        assert!(
            !parse_weapons(&read_shipped(WEAPONS_FILE))
                .expect("weapons")
                .armours
                .is_empty()
        );
        assert!(
            parse_ai(&read_shipped(AI_FILE))
                .expect("ai")
                .iter()
                .all(|ai| !ai.build_order.is_empty())
        );
    }

    #[test]
    fn float_literals_are_refused() {
        let error = parse_units(r#"(units: [(name: "tank", speed: 2.5)])"#).unwrap_err();
        assert!(matches!(error, DataError::Parse { .. }), "{error}");
        let error = parse_units(r#"(units: [(name: "tank", speed: "2.5x")])"#).unwrap_err();
        assert!(error.to_string().contains("decimal"), "{error}");
    }

    #[test]
    fn a_parse_error_names_its_file() {
        let error = parse_weapons("(").unwrap_err();
        assert!(
            matches!(&error, DataError::Parse { file, .. } if file == WEAPONS_FILE),
            "{error}"
        );
        let error = parse_ai("(").unwrap_err();
        assert!(
            matches!(&error, DataError::Parse { file, .. } if file == AI_FILE),
            "{error}"
        );
    }
}
