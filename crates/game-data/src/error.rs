//! Why the data could not be loaded ([`DataError`]).

use std::fmt;
use std::path::PathBuf;

use game_core::RulesError;

use crate::{MapError, UNITS_FILE};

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
    /// A value cannot be converted (out of range).
    Value { file: String, message: String },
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
            DataError::Value { file, message } => write!(f, "{file}: {message}"),
            DataError::Rules { error } => write!(f, "invalid rules: {error}"),
            DataError::Map { file, error } => write!(f, "{file}: {error}"),
        }
    }
}

impl std::error::Error for DataError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            DataError::NoDataDir | DataError::Value { .. } => None,
            DataError::Io { error, .. } => Some(error),
            DataError::Parse { error, .. } => Some(error.as_ref()),
            DataError::Rules { error } => Some(error),
            DataError::Map { error, .. } => Some(error),
        }
    }
}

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
        assert!(DataError::NoDataDir.source().is_none());
        assert!(DataError::NoDataDir.to_string().contains(UNITS_FILE));
    }
}
