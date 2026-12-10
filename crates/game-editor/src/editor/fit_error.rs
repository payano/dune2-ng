//! Why the Start and Place tools refuse a spot ([`start_fits`](super::tools::start::start_fits),
//! [`piece_fits`](super::tools::place::piece_fits)), for the status line.

use std::fmt;

use game_core::PlaceError;
use game_setup::{PieceProblem, START_BUILDING};

/// Why a start position cannot go on a tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartSpotError {
    /// The rules have no `START_BUILDING`, so there is no yard to fit.
    NoYardType,
    /// Its yard would overlap this player's (index into the starts).
    TooClose(usize),
    /// Its yard would stand on a ramp or slope, which a rock pad cannot make flat.
    NotFlat,
    /// Its yard does not fit on the map there.
    DoesNotFit(PlaceError),
}

impl fmt::Display for StartSpotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StartSpotError::NoYardType => {
                write!(f, "no building type '{START_BUILDING}' in the rules")
            }
            StartSpotError::TooClose(i) => write!(f, "too close to player {}'s start", i + 1),
            StartSpotError::NotFlat => {
                write!(
                    f,
                    "the {START_BUILDING} needs flat ground, not a ramp or slope"
                )
            }
            StartSpotError::DoesNotFit(error) => {
                write!(f, "the {START_BUILDING} does not fit ({error})")
            }
        }
    }
}

impl std::error::Error for StartSpotError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StartSpotError::DoesNotFit(error) => Some(error),
            StartSpotError::NoYardType | StartSpotError::TooClose(_) | StartSpotError::NotFlat => {
                None
            }
        }
    }
}

/// Why a building or unit cannot be placed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PieceError {
    /// Its player (index into the starts) has no start yet.
    NoStart(u8),
    /// It does not fit there, by the game's own rules.
    Problem(PieceProblem),
}

impl fmt::Display for PieceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PieceError::NoStart(player) => {
                write!(f, "player {} has no start: place one first", player + 1)
            }
            PieceError::Problem(problem) => problem.fmt(f),
        }
    }
}

impl std::error::Error for PieceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PieceError::NoStart(_) => None,
            PieceError::Problem(problem) => Some(problem),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn players_are_counted_from_one() {
        assert_eq!(
            StartSpotError::TooClose(0).to_string(),
            "too close to player 1's start"
        );
        assert_eq!(
            PieceError::NoStart(1).to_string(),
            "player 2 has no start: place one first"
        );
    }
}
