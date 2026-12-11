//! Why no starting world could be made ([`StartError`]).

use game_core::map::mapgen::MapGenParams;

use crate::{BaseProblem, PLAYERS, PieceProblem, START_BUILDING};

/// Why no starting world (or starting map) could be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    /// The generator settings are not valid ([`MapGenParams::is_valid`]).
    InvalidParams(MapGenParams),
    /// A generated map has no site for this player's construction yard.
    NoYardSite { seed: u64, player: u8 },
    /// The map has fewer starts than the game has players.
    TooFewStarts { have: usize },
    /// The rules have no [`START_BUILDING`].
    NoYardType,
    /// A start of the map gets no base.
    Base {
        player: u8,
        start: (i32, i32),
        problem: BaseProblem,
    },
    /// A building or unit the map places for a played start cannot be.
    Piece {
        player: u8,
        kind: String,
        at: (i32, i32),
        problem: PieceProblem,
    },
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::InvalidParams(params) => {
                write!(f, "invalid generator settings: {params:?}")
            }
            StartError::NoYardSite { seed, player } => write!(
                f,
                "seed {seed:#x} has no site for player {player}'s {START_BUILDING}"
            ),
            StartError::TooFewStarts { have } => write!(
                f,
                "the map has {have} start positions; this game needs {PLAYERS}"
            ),
            StartError::NoYardType => {
                write!(f, "no building type '{START_BUILDING}' in the rules")
            }
            StartError::Base {
                player,
                start: (x, y),
                problem,
            } => write!(f, "player {player}'s start ({x}, {y}): {problem}"),
            StartError::Piece {
                player,
                kind,
                at,
                problem,
            } => write!(f, "player {player}'s {kind} at {at:?}: {problem}"),
        }
    }
}

impl std::error::Error for StartError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StartError::Base { problem, .. } => Some(problem),
            StartError::Piece { problem, .. } => Some(problem),
            StartError::InvalidParams(_)
            | StartError::NoYardSite { .. }
            | StartError::TooFewStarts { .. }
            | StartError::NoYardType => None,
        }
    }
}
