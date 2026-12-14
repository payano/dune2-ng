//! Why the data could not be loaded ([`DataError`]).

use std::fmt;
use std::path::PathBuf;

use game_core::{BaseLevel, RulesError};

use crate::{AI_FILE, BUILDINGS_FILE, Decimal, Difficulty, MapError, UNITS_FILE, WEAPONS_FILE};

/// Why the data could not be loaded.
#[derive(Debug)]
pub enum DataError {
    /// No data directory was found (see [`find_data_dir`](crate::find_data_dir)).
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
    /// A value of the rule files that cannot be used.
    Value {
        entry: DataEntry,
        problem: ValueProblem,
    },
    /// The tables break a rule of the simulation.
    Rules { error: RulesError },
    /// A map file is refused (see [`map_file`](crate::map_file)).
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
            DataError::Value { entry, problem } => {
                write!(f, "{}: {entry}{problem}", entry.file())
            }
            DataError::Rules { error } => write!(f, "invalid rules: {error}"),
            DataError::Map { file, error } => write!(f, "{file}: {error}"),
        }
    }
}

impl std::error::Error for DataError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            DataError::NoDataDir => None,
            DataError::Value { problem, .. } => Some(problem),
            DataError::Io { error, .. } => Some(error),
            DataError::Parse { error, .. } => Some(error.as_ref()),
            DataError::Rules { error } => Some(error),
            DataError::Map { error, .. } => Some(error),
        }
    }
}

/// The part of the rule files a [`DataError::Value`] is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataEntry {
    /// The unit type of this name.
    Unit(String),
    /// The building type of this name.
    Building(String),
    /// The weapon type of this name.
    Weapon(String),
    /// The values of `weapons.ron` that belong to no entry.
    Combat,
    /// The storm of `weapons.ron`.
    Storm,
    /// The base levels of `buildings.ron`.
    BaseLevels,
    /// The computer player of this strength.
    Ai(Difficulty),
}

impl DataEntry {
    /// The name of the file it is in.
    #[must_use]
    pub const fn file(&self) -> &'static str {
        match self {
            DataEntry::Unit(_) => UNITS_FILE,
            DataEntry::Building(_) | DataEntry::BaseLevels => BUILDINGS_FILE,
            DataEntry::Weapon(_) | DataEntry::Combat | DataEntry::Storm => WEAPONS_FILE,
            DataEntry::Ai(_) => AI_FILE,
        }
    }
}

/// As it starts a message about the entry: empty for the file's own values.
impl fmt::Display for DataEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DataEntry::Unit(name) => write!(f, "unit `{name}`: "),
            DataEntry::Building(name) => write!(f, "building `{name}`: "),
            DataEntry::Weapon(name) => write!(f, "weapon `{name}`: "),
            DataEntry::Combat => Ok(()),
            DataEntry::Storm => f.write_str("storm: "),
            DataEntry::BaseLevels => f.write_str("base_levels: "),
            DataEntry::Ai(difficulty) => write!(f, "{difficulty}: "),
        }
    }
}

/// What is wrong with a value of the rule files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValueProblem {
    /// Names an armour type there is none of.
    UnknownArmour(String),
    /// Names a weapon type there is none of.
    UnknownWeapon(String),
    /// Names a building type there is none of.
    UnknownBuilding(String),
    /// `field` is a number the simulation has no room for, or a time under one tick.
    OutOfRange { field: &'static str, value: Decimal },
    /// A step of the order `field` is no building type that can be built.
    NotBuildable { field: &'static str, name: String },
    /// A step of the order `field` is no level the rules raise a base to.
    NoSuchLevel {
        field: &'static str,
        name: String,
        top: BaseLevel,
    },
    /// These values must not be negative.
    Negative(&'static str),
}

impl fmt::Display for ValueProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ValueProblem::UnknownArmour(name) => write!(f, "unknown armour `{name}`"),
            ValueProblem::UnknownWeapon(name) => write!(f, "unknown weapon `{name}`"),
            ValueProblem::UnknownBuilding(name) => write!(f, "unknown building `{name}`"),
            ValueProblem::OutOfRange { field, value } => write!(f, "{field} {value} out of range"),
            ValueProblem::NotBuildable { field, name } => {
                write!(f, "{field}: `{name}` is no building type with a recipe")
            }
            ValueProblem::NoSuchLevel { field, name, top } => write!(
                f,
                "{field}: `{name}` is no level the rules raise a base to (2 to {})",
                top.0
            ),
            ValueProblem::Negative(what) => write!(f, "{what} must not be negative"),
        }
    }
}

impl std::error::Error for ValueProblem {}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use super::*;

    #[test]
    fn errors_keep_their_cause() {
        let io = DataError::Io {
            path: PathBuf::from("units.ron"),
            error: std::io::Error::from(std::io::ErrorKind::NotFound),
        };
        assert!(io.source().is_some());
        assert!(io.to_string().starts_with("units.ron: "), "{io}");
        let map = DataError::Map {
            file: "a.ron".into(),
            error: MapError::StartCount(1),
        };
        assert!(
            map.source()
                .is_some_and(|e| e.to_string().contains("1 start"))
        );
        let value = DataError::Value {
            entry: DataEntry::Unit("tank".into()),
            problem: ValueProblem::UnknownWeapon("laser".into()),
        };
        assert!(value.source().is_some_and(|e| e.is::<ValueProblem>()));
        assert_eq!(
            value.to_string(),
            "units.ron: unit `tank`: unknown weapon `laser`"
        );
        assert!(DataError::NoDataDir.source().is_none());
        assert!(DataError::NoDataDir.to_string().contains(UNITS_FILE));
    }
}
