//! Why the designer's data files ([`DataDoc`](super::doc::DataDoc)) cannot be read, would not
//! load in the game, cannot be saved, or refuse an edit. Their messages go to the designer's
//! status line; entries are named in backticks, which
//! [`DataDoc::entry_in`](super::doc::DataDoc::entry_in) looks for to select the entry a
//! check is about.

use std::fmt;

use game_client::models::recipe::{MODELS_FILE, RecipeError};
use game_data::DataError;
use game_data::ron_edit::PatchError;

use super::doc::Table;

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
            // In backticks, as the other checks name entries.
            CheckError::Models(RecipeError::Invalid { model, problem }) => {
                write!(f, "{MODELS_FILE}: model `{model}`: {problem}")
            }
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
    /// [`DataDoc::uses`](super::doc::DataDoc::uses)).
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

    #[test]
    fn an_invalid_model_is_named_in_backticks() {
        let error = CheckError::Models(RecipeError::Invalid {
            model: "tank".into(),
            problem: "no ring".into(),
        });
        assert_eq!(
            error.to_string(),
            format!("{MODELS_FILE}: model `tank`: no ring")
        );
        assert!(std::error::Error::source(&error).is_some());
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
