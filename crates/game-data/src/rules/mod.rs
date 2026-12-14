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
    BUILDINGS_FILE, BuildingsFile, DataEntry, DataError, Decimal, UNITS_FILE, UnitsFile,
    ValueProblem, WEAPONS_FILE, WeaponsFile, find_data_dir, parse_buildings, parse_units,
    parse_weapons,
};
use levels::base_levels;
use tables::{Names, building_types, distance, storm_type, unit_types, weapon_types};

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
    let in_entry = |entry: DataEntry| move |problem| DataError::Value { entry, problem };
    let combat = |problem| in_entry(DataEntry::Combat)(problem);
    let storm = (weapons.storm.as_ref())
        .map(|def| storm_type(def, &names).map_err(in_entry(DataEntry::Storm)))
        .transpose()?;
    let base_levels = (buildings.base_levels.as_ref())
        .map(|def| base_levels(def, &names).map_err(in_entry(DataEntry::BaseLevels)))
        .transpose()?;
    let rules = Rules {
        units: unit_types(units, &names)?,
        weapons: weapon_types(weapons, &names)?,
        buildings: building_types(buildings, &names)?,
        build_distance: buildings.build_distance,
        low_power_min_speed: buildings.low_power_min_speed,
        armours: weapons.armours.clone(),
        chase_range: distance("chase_range", weapons.chase_range).map_err(combat)?,
        wreck_ticks: lifetime("wreck_time", weapons.wreck_time).map_err(combat)?,
        ruin_ticks: lifetime("ruin_time", weapons.ruin_time).map_err(combat)?,
        threat_margin: distance("threat_margin", weapons.threat_margin).map_err(combat)?,
        threat_ticks: lifetime("threat_time", weapons.threat_time).map_err(combat)?,
        high_ground: HighGround {
            sight: weapons.high_ground_sight,
            range: distance("high_ground_range", weapons.high_ground_range).map_err(combat)?,
        },
        storm,
        base_levels,
    };
    rules
        .validate()
        .map_err(|error| DataError::Rules { error })?;
    Ok(rules)
}

/// `seconds` as ticks ([`lifetime_ticks`]), or the problem with `field`.
fn lifetime(field: &'static str, seconds: Decimal) -> Result<u32, ValueProblem> {
    lifetime_ticks(seconds).ok_or(ValueProblem::OutOfRange {
        field,
        value: seconds,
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
