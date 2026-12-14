//! Data files: serde types for the RON files in `assets/data`, loading, validation, and the
//! conversion into the plain rule tables of `game-core` ([`Rules`](game_core::Rules)).
//!
//! `game-core` never sees a file or a parser: the client (or a tool, or a test) loads the
//! files here and builds the [`World`](game_core::World) with the resulting
//! [`Rules`](game_core::Rules). All fixed-point values are converted with integer maths only
//! (see [`decimal`]), so the same files give bit-identical rules on every machine; the rules'
//! hash is part of the world's checksum, so peers with different files notice at once.
//!
//! # Files
//! - `units.ron` ([`UnitsFile`]): unit types; speeds in tiles per second; harvesters' hold and
//!   rates (ore units, per second); how each is produced ([`BuildDef`]).
//! - `buildings.ron` ([`BuildingsFile`]): building types (footprints, which are refineries,
//!   how each is produced) and the build distance.
//! - `weapons.ron` ([`WeaponsFile`]): armour types, weapon types (damage, range, reload,
//!   projectile speed, damage against each armour type), how far units chase, and the storm
//!   ([`StormDef`]) of games that have storms.
//! - `ai.ron` ([`AiFile`]): how computer players play ([`AiConfig`](game_core::AiConfig)), one
//!   set of values per [`Difficulty`]; names building types, so it is converted against the
//!   rules ([`to_ai`]).
//!
//! - Map files in `assets/maps` ([`map_file`]): terrain, heights, ore and start positions.
//!
//! Units and buildings name their armour type and units their weapon, so all three files
//! are loaded together.
//!
//! The order of the entries is the kind id: the first unit is `UnitKind(0)`.

mod ai;
mod data_dir;
pub mod decimal;
mod difficulty;
mod error;
mod files;
pub mod map_file;
pub mod ron_edit;
mod rules;
mod ticks;

pub use ai::{AiLevels, level_step, load_ai, load_shipped_ai, to_ai, to_ai_config};
pub use data_dir::find_data_dir;
pub use decimal::Decimal;
pub use difficulty::{ByDifficulty, Difficulty};
pub use error::{DataEntry, DataError, ValueProblem};
pub use files::{
    AI_FILE, AiDef, AiFile, ArcDef, BUILDINGS_FILE, BaseLevelsDef, BuildDef, BuildingDef,
    BuildingsFile, HarvesterDef, LevelUpgradeDef, StormDef, TargetsDef, UNITS_FILE, UnitDef,
    UnitsFile, WEAPONS_FILE, WeaponDef, WeaponsFile, parse_ai, parse_ai_def, parse_buildings,
    parse_units, parse_weapons,
};
pub use map_file::{MapData, MapError, StartBases, load_map, save_map};
pub use rules::{load_rules, load_shipped_rules, rules_from_str, to_rules};
