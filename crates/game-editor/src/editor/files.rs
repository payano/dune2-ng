//! The map files on disk: where the editor offers and names them, the list under Open, and
//! saving the edited map (only if it would load again).

use std::path::{Path, PathBuf};

use game_data::{DataError, MapData, MapError};

use super::edit;

/// Where the editor offers map files and names new ones: `assets/maps`, beside the data files.
pub(super) fn maps_dir() -> PathBuf {
    game_data::find_data_dir()
        .and_then(|data| data.parent().map(|assets| assets.join("maps")))
        .unwrap_or_else(|| Path::new("assets").join("maps"))
}

/// Why the edited map was not saved.
#[derive(Debug)]
pub enum MapSaveError {
    /// No file is named.
    NoFile,
    /// The map would not load again from its file.
    Map(MapError),
    /// The file could not be written.
    Write(DataError),
}

impl std::fmt::Display for MapSaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MapSaveError::NoFile => f.write_str("no file named"),
            MapSaveError::Map(error) => error.fmt(f),
            MapSaveError::Write(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for MapSaveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            MapSaveError::NoFile => None,
            MapSaveError::Map(error) => Some(error),
            MapSaveError::Write(error) => Some(error),
        }
    }
}

/// Writes `data` to `path` if it would load again.
pub(super) fn save(data: &MapData, path: &Path) -> Result<(), MapSaveError> {
    if path.as_os_str().is_empty() {
        return Err(MapSaveError::NoFile);
    }
    edit::check(data).map_err(MapSaveError::Map)?;
    game_data::save_map(path, data).map_err(MapSaveError::Write)
}

/// The file name of `path`, for labels.
pub(super) fn file_label(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The map files (`*.ron`) in `dir`, sorted; none if it cannot be read.
pub(super) fn list_maps(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut maps: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "ron"))
        .collect();
    maps.sort();
    maps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::edit::Op;
    use crate::editor::tests::{editor, scratch};

    #[test]
    fn a_map_that_would_not_load_or_has_no_file_is_not_saved() {
        let mut ed = editor();
        ed.doc.apply(Op::Starts(vec![(0, 0)]));
        let path = scratch("refused_directly.ron");
        assert!(matches!(save(ed.data(), &path), Err(MapSaveError::Map(_))));
        assert!(!path.exists());
        assert!(matches!(
            save(ed.data(), Path::new("")),
            Err(MapSaveError::NoFile)
        ));
    }

    #[test]
    fn labels_are_the_file_name() {
        assert_eq!(
            file_label(Path::new("assets/maps/seed_0.ron")),
            "seed_0.ron"
        );
        assert_eq!(file_label(Path::new("/")), "/");
    }

    #[test]
    fn the_shipped_maps_are_listed() {
        let maps = list_maps(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/maps"
        )));
        assert!(maps.iter().any(|p| p.ends_with("seed_0.ron")), "{maps:?}");
        assert!(list_maps(Path::new("/no/such/dir")).is_empty());
    }
}
