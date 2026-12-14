//! Why the designer's data files ([`DataDoc`](super::DataDoc)) cannot be read, would not
//! load in the game, cannot be saved, or refuse an edit. Their messages go to the designer's
//! status line; [`CheckError::is_about`] says which entry a check is about, for
//! [`DataDoc::entry_in`](super::DataDoc::entry_in) to select.

use std::fmt;

use game_client::models::recipe::RecipeError;
use game_data::ron_edit::PatchError;
use game_data::{DataEntry, DataError};

use super::Table;

/// Why the data files could not be read.
#[derive(Debug)]
pub enum LoadError {
    /// No data directory was found.
    NoDataDir,
    /// A file could not be read.
    Read {
        file: &'static str,
        error: std::io::Error,
    },
    /// A rule file (units, buildings, weapons, AI) is not valid for its type.
    Data(DataError),
    /// `models.ron` is not a models file.
    Models(RecipeError),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::NoDataDir => f.write_str("no data directory"),
            LoadError::Read { file, error } => write!(f, "{file}: {error}"),
            LoadError::Data(error) => error.fmt(f),
            LoadError::Models(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LoadError::NoDataDir => None,
            LoadError::Read { error, .. } => Some(error),
            LoadError::Data(error) => Some(error),
            LoadError::Models(error) => Some(error),
        }
    }
}

/// What the game would refuse in the files as edited.
#[derive(Debug)]
pub enum CheckError {
    /// The unit, building and weapon tables break a rule.
    Rules(DataError),
    /// `ai.ron` does not fit the rules (a building it names is missing).
    Ai(DataError),
    /// A model is not valid.
    Models(RecipeError),
}

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CheckError::Rules(error) | CheckError::Ai(error) => error.fmt(f),
            CheckError::Models(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for CheckError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CheckError::Rules(error) | CheckError::Ai(error) => Some(error),
            CheckError::Models(error) => Some(error),
        }
    }
}

impl CheckError {
    /// Whether it is about the entry `name` of `table`. A unit's model counts as the unit. A
    /// rule of the simulation names its type without the table, so it matches in each.
    pub fn is_about(&self, table: Table, name: &str) -> bool {
        match self {
            CheckError::Rules(DataError::Value { entry, .. }) => match entry {
                DataEntry::Unit(unit) => table == Table::Units && unit == name,
                DataEntry::Building(building) => table == Table::Buildings && building == name,
                DataEntry::Weapon(weapon) => table == Table::Weapons && weapon == name,
                DataEntry::Combat | DataEntry::Storm | DataEntry::BaseLevels | DataEntry::Ai(_) => {
                    false
                }
            },
            CheckError::Rules(DataError::Rules { error }) => error.type_name() == Some(name),
            CheckError::Models(RecipeError::Invalid { model, .. }) => {
                table == Table::Units && model == name
            }
            CheckError::Rules(_) | CheckError::Ai(_) | CheckError::Models(_) => false,
        }
    }
}

/// Why the files were not saved.
#[derive(Debug)]
pub enum SaveError {
    /// They do not pass the check.
    Check(CheckError),
    /// A file's text could not be patched to its new value.
    Patch {
        file: &'static str,
        error: PatchError,
    },
    /// A file could not be written.
    Write {
        file: &'static str,
        error: std::io::Error,
    },
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveError::Check(error) => error.fmt(f),
            SaveError::Patch { file, error } => write!(f, "{file}: {error}"),
            SaveError::Write { file, error } => write!(f, "{file}: {error}"),
        }
    }
}

impl std::error::Error for SaveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            SaveError::Check(error) => Some(error),
            SaveError::Patch { error, .. } => Some(error),
            SaveError::Write { error, .. } => Some(error),
        }
    }
}

impl From<CheckError> for SaveError {
    fn from(error: CheckError) -> SaveError {
        SaveError::Check(error)
    }
}

/// Why a delete or rename was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditError {
    /// The entry `name` is still named by others: where (see
    /// [`DataDoc::uses`](super::DataDoc::uses)).
    InUse { name: String, uses: Vec<String> },
    /// A rename to an empty name.
    NoName(Table),
    /// A rename to a name another entry of the table has.
    NameTaken { table: Table, name: String },
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::InUse { name, uses } => write!(
                f,
                "`{name}` is still used by {}: change those first",
                uses.join(", ")
            ),
            EditError::NoName(table) => write!(f, "a {} needs a name", table.singular()),
            EditError::NameTaken { table, name } => {
                write!(f, "there is already a {} `{name}`", table.singular())
            }
        }
    }
}

impl std::error::Error for EditError {}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::RulesError;
    use game_data::ValueProblem;

    #[test]
    fn a_check_knows_the_entry_it_is_about() {
        let model = CheckError::Models(RecipeError::Invalid {
            model: "tank".into(),
            problem: "no ring".into(),
        });
        assert!(model.is_about(Table::Units, "tank"));
        assert!(!model.is_about(Table::Units, "jeep"));
        assert!(std::error::Error::source(&model).is_some());

        let value = |entry| {
            CheckError::Rules(DataError::Value {
                entry,
                problem: ValueProblem::UnknownArmour("tin".into()),
            })
        };
        let weapon = value(DataEntry::Weapon("cannon".into()));
        assert!(weapon.is_about(Table::Weapons, "cannon"));
        assert!(!weapon.is_about(Table::Units, "cannon"), "another table");
        assert!(!value(DataEntry::Storm).is_about(Table::Weapons, "cannon"));

        let rule = CheckError::Rules(DataError::Rules {
            error: RulesError::BadHealth("tank".into()),
        });
        assert!(rule.is_about(Table::Units, "tank"));
    }

    #[test]
    fn edit_errors_name_the_entry() {
        let in_use = EditError::InUse {
            name: "cannon".into(),
            uses: vec!["unit `tank` (weapon)".into(), "unit `jeep` (weapon)".into()],
        };
        assert_eq!(
            in_use.to_string(),
            "`cannon` is still used by unit `tank` (weapon), unit `jeep` (weapon): change those \
             first"
        );
        assert_eq!(
            EditError::NoName(Table::Weapons).to_string(),
            "a weapon needs a name"
        );
        let taken = EditError::NameTaken {
            table: Table::Units,
            name: "tank".into(),
        };
        assert_eq!(taken.to_string(), "there is already a unit `tank`");
    }
}
