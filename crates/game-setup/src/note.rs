//! What is worth telling about a setup that still went ahead ([`Note`]).

use game_core::PlayerId;

use crate::{PLAYERS, START_BUILDING, START_REFINERY};

/// Something worth telling about a setup that still went ahead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    /// The map has more starts than the game has players; the first are played.
    StartsUnplayed { starts: usize },
    /// Rock was grown around this player's yard (centred on `at`) for room to build.
    Paved { player: PlayerId, at: (i32, i32) },
    /// The bases were placed again in this order, so every player has ore of its own.
    Reordered(Vec<u8>),
    /// These players have no ore field nearer their base than an enemy's.
    NoOwnOre(Vec<PlayerId>),
    /// The player's yard is centred on this tile.
    Yard { player: PlayerId, at: (i32, i32) },
    /// No site for the player's yard: it starts without a base.
    NoYardSite(PlayerId),
    /// No site for the player's refinery beside its yard.
    NoRefinerySite(PlayerId),
    /// No walkable tile for the player's starting units: it starts without them.
    NoUnitTile(PlayerId),
}

impl Note {
    /// Whether the setup is worse for it: a player went without something it should have.
    pub fn is_warning(&self) -> bool {
        match self {
            Note::StartsUnplayed { .. }
            | Note::Paved { .. }
            | Note::Reordered(_)
            | Note::Yard { .. } => false,
            Note::NoOwnOre(_)
            | Note::NoYardSite(_)
            | Note::NoRefinerySite(_)
            | Note::NoUnitTile(_) => true,
        }
    }
}

impl std::fmt::Display for Note {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Note::StartsUnplayed { starts } => write!(
                f,
                "the map has {starts} start positions; the first {PLAYERS} are played"
            ),
            Note::Paved { player, at } => write!(
                f,
                "rock grown around player {}'s {START_BUILDING} at {at:?} for room to build",
                player.0
            ),
            Note::Reordered(order) => write!(
                f,
                "bases placed again in the order {order:?}, so every player has ore of its own"
            ),
            Note::NoOwnOre(players) => write!(
                f,
                "players {players:?} have no ore field nearer their base than an enemy's"
            ),
            Note::Yard { player, at } => write!(
                f,
                "player {}'s {START_BUILDING} centred on tile {at:?}",
                player.0
            ),
            Note::NoYardSite(player) => {
                write!(f, "no site for player {}'s {START_BUILDING}", player.0)
            }
            Note::NoRefinerySite(player) => {
                write!(f, "no site for player {}'s {START_REFINERY}", player.0)
            }
            Note::NoUnitTile(player) => {
                write!(f, "no walkable tile for player {}'s units", player.0)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_going_without_is_a_warning() {
        assert!(Note::NoUnitTile(PlayerId(1)).is_warning());
        assert!(
            !Note::Yard {
                player: PlayerId(0),
                at: (3, 4)
            }
            .is_warning()
        );
        let told = Note::NoRefinerySite(PlayerId(1)).to_string();
        assert!(
            told.contains("player 1") && told.contains(START_REFINERY),
            "{told}"
        );
    }
}
