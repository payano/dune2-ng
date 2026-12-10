//! Why the map generator ([`generator`](super::generator)) made no map: its settings, or the
//! start setup on the map they make.

use std::fmt;

use game_setup::StartError;

use super::edit::NEW_MIN_SIDE;
use super::generator::GEN_MAX_SIDE;

/// Why the generator's settings cannot make a map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadSettings {
    /// A side is outside `NEW_MIN_SIDE..=GEN_MAX_SIDE`.
    Side,
    /// Rock, mountain and dunes cover more than the map: their sum, in percent.
    Cover(u32),
    /// Ore (on sand and dunes) and rock and mountain need more than the map: their sum, in
    /// percent.
    Ore(u32),
}

impl fmt::Display for BadSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BadSettings::Side => {
                write!(
                    f,
                    "each side must be {NEW_MIN_SIDE} to {GEN_MAX_SIDE} tiles"
                )
            }
            BadSettings::Cover(pct) => {
                write!(f, "rock + mountain + dunes is {pct}%: at most 100%")
            }
            BadSettings::Ore(pct) => write!(
                f,
                "ore + rock + mountain is {pct}%: at most 100% (ore lies on sand and dunes)"
            ),
        }
    }
}

impl std::error::Error for BadSettings {}

/// Why no map was made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GenerateError {
    /// The settings are not valid.
    Settings(BadSettings),
    /// The start setup failed (no site for a base).
    Start(StartError),
}

impl fmt::Display for GenerateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GenerateError::Settings(error) => error.fmt(f),
            GenerateError::Start(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for GenerateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            GenerateError::Settings(error) => Some(error),
            GenerateError::Start(error) => Some(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_failure_keeps_its_cause() {
        let error = GenerateError::Start(StartError::NoYardType);
        assert_eq!(error.to_string(), StartError::NoYardType.to_string());
        assert!(std::error::Error::source(&error).is_some());
        assert_eq!(
            GenerateError::Settings(BadSettings::Cover(120)).to_string(),
            "rock + mountain + dunes is 120%: at most 100%"
        );
    }
}
