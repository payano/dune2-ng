//! Where the shipped data files are ([`find_data_dir`]).

use std::path::{Path, PathBuf};

use crate::UNITS_FILE;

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

/// The text of the shipped data file `name`, for tests.
///
/// # Panics
/// If the source tree has no such file: the tests run in it.
#[cfg(test)]
pub(crate) fn read_shipped(name: &str) -> String {
    let dir = find_data_dir().expect("the source tree has assets/data");
    std::fs::read_to_string(dir.join(name)).expect("a shipped data file")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_source_tree_has_the_data() {
        let dir = find_data_dir().expect("found from the source tree");
        assert!(dir.join(UNITS_FILE).is_file());
        assert!(dir.ends_with(Path::new("assets").join("data")));
    }
}
