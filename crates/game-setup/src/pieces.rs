//! Buildings and units a map file places: whether each can be, and placing the buildings.

use game_core::{BuildingId, BuildingKind, PlaceError, PlayerId, UnitKind, World};
use game_data::map_file::Placed;

/// Why a building or unit a map places is left out of a game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PieceProblem {
    /// The rules have no building or unit type of this name.
    Unknown,
    /// The building does not fit where it is placed.
    DoesNotFit(PlaceError),
    /// The unit's tile is not open ground: impassable, or under a building.
    NotOpen,
}

impl std::fmt::Display for PieceProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PieceProblem::Unknown => f.write_str("no such type in the data files"),
            PieceProblem::DoesNotFit(error) => write!(f, "does not fit there ({error})"),
            PieceProblem::NotOpen => f.write_str("not on open ground"),
        }
    }
}

impl std::error::Error for PieceProblem {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PieceProblem::DoesNotFit(error) => Some(error),
            PieceProblem::Unknown | PieceProblem::NotOpen => None,
        }
    }
}

/// The type of a unit a map places, if it can stand where it is placed in `world`.
///
/// # Errors
/// An unknown type, or a tile that is not open ground.
pub fn check_placed_unit(world: &World, unit: &Placed) -> Result<UnitKind, PieceProblem> {
    let kind = world
        .rules()
        .unit_kind(&unit.kind)
        .ok_or(PieceProblem::Unknown)?;
    let (x, y) = unit.at;
    if !world.map().is_passable(x, y) || world.map().is_blocked(x, y) {
        return Err(PieceProblem::NotOpen);
    }
    Ok(kind)
}

/// The type of a building a map places, if it fits where it is placed in `world`. Like a
/// first building, it needs no base nearby.
///
/// # Errors
/// An unknown type, or it does not fit.
pub fn check_placed_building(
    world: &World,
    building: &Placed,
) -> Result<BuildingKind, PieceProblem> {
    let kind = world
        .rules()
        .building_kind(&building.kind)
        .ok_or(PieceProblem::Unknown)?;
    match world.can_place(PlayerId(building.player), kind, building.at) {
        Ok(()) | Err(PlaceError::TooFar) => Ok(kind),
        Err(error) => Err(PieceProblem::DoesNotFit(error)),
    }
}

/// Spawns a building a map places, unless its type is unknown or it does not fit.
pub(crate) fn spawn_placed_building(
    world: &mut World,
    building: &Placed,
) -> Result<BuildingId, PieceProblem> {
    let kind = check_placed_building(world, building)?;
    world
        .spawn_building(PlayerId(building.player), kind, building.at)
        .map_err(PieceProblem::DoesNotFit)
}
