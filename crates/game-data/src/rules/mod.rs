//! The data files converted into the simulation's rule tables ([`to_rules`]), and loading
//! them from a directory.

mod levels;
mod tables;
#[cfg(test)]
mod tests;

use std::path::Path;

use game_core::{HighGround, Rules};

use crate::ticks::lifetime_ticks;
use crate::{
    BUILDINGS_FILE, BuildingsFile, DataError, Decimal, UNITS_FILE, UnitsFile, WEAPONS_FILE,
    WeaponsFile, find_data_dir, parse_buildings, parse_units, parse_weapons,
};
use levels::base_levels;
use tables::{Names, building_types, storm_type, unit_types, weapon_types};

/// Converts parsed files into the simulation's rule tables and validates them.
///
/// Speeds (of units, projectiles and the storm) go from tiles per second to tiles per tick
/// (÷ [`TICKS_PER_SECOND`](game_core::TICKS_PER_SECOND)), rounded toward zero to a raw fixed-point unit
/// ([`Decimal::to_fx_per`]). Production, reload, wreck, ruin and threat times, and the storm's
/// interval, duration and calm, and the base level upgrades' times, go from seconds to ticks,
/// rounded down; `at`, `armour`, `weapon` and `needs` names, and the armour names in
/// `versus`, are looked up in their tables.
///
/// # Errors
/// A value out of range, an unknown name, or tables [`Rules::validate`] rejects.
pub fn to_rules(
    units: &UnitsFile,
    buildings: &BuildingsFile,
    weapons: &WeaponsFile,
) -> Result<Rules, DataError> {
    let names = Names { buildings, weapons };
    let rules = Rules {
        // Converted in this order, so the first error reported is the same as ever.
        units: unit_types(units, &names)?,
        weapons: weapon_types(weapons, &names)?,
        buildings: building_types(buildings, &names)?,
        build_distance: buildings.build_distance,
        low_power_min_speed: buildings.low_power_min_speed,
        armours: weapons.armours.clone(),
        chase_range: distance("chase_range", weapons.chase_range)?,
        wreck_ticks: lifetime(WEAPONS_FILE, "wreck_time", weapons.wreck_time)?,
        ruin_ticks: lifetime(WEAPONS_FILE, "ruin_time", weapons.ruin_time)?,
        threat_margin: distance("threat_margin", weapons.threat_margin)?,
        threat_ticks: lifetime(WEAPONS_FILE, "threat_time", weapons.threat_time)?,
        high_ground: HighGround {
            sight: weapons.high_ground_sight,
            range: distance("high_ground_range", weapons.high_ground_range)?,
        },
        storm: storm_type(weapons, &names)?,
        base_levels: base_levels(buildings.base_levels.as_ref(), &names)?,
    };
    rules
        .validate()
        .map_err(|error| DataError::Rules { error })?;
    Ok(rules)
}

/// `tiles` as a distance, or an error naming `field` of `weapons.ron`.
fn distance(field: &str, tiles: Decimal) -> Result<game_core::Fx, DataError> {
    tiles.to_fx().ok_or_else(|| DataError::Value {
        file: WEAPONS_FILE.into(),
        message: format!("{field} {tiles} out of range"),
    })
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

/// Loads the rules from the shipped data directory ([`find_data_dir`]).
///
/// # Errors
/// No data directory, or see [`load_rules`].
pub fn load_shipped_rules() -> Result<Rules, DataError> {
    load_rules(&find_data_dir().ok_or(DataError::NoDataDir)?)
}
