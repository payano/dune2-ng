//! The bases on a map file's starts: as a game sets them up ([`start_on_map`](crate::start_on_map)),
//! and as the editor draws and checks them.

use game_core::{BuildingKind, PlaceError, PlayerId, World};
use game_data::map_file::Placed;

use crate::pieces::{PieceProblem, spawn_placed_building};
use crate::siting::{distance_sq, footprint, place_refinery};
use crate::{START_BUILDING, START_REFINERY};

/// What `build_start_bases` built.
pub(crate) struct StartSetup {
    /// Per start, its base or why it got none.
    pub bases: Vec<Result<StartBase, BaseProblem>>,
    /// The placed buildings left out: their index in the list given, and why.
    pub buildings: Vec<(usize, PieceProblem)>,
}

/// Where a base set up on a start of a map file stands (`build_start_bases`): each building
/// as its origin and size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartBase {
    pub yard: ((i32, i32), (i32, i32)),
    /// `None` if the rules have no refinery.
    pub refinery: Option<((i32, i32), (i32, i32))>,
}

/// Why a start of a map file gets no base (`build_start_bases`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BaseProblem {
    /// The construction yard does not fit centred on the start.
    Yard(PlaceError),
    /// No site for the refinery beside the yard.
    Refinery,
}

impl std::fmt::Display for BaseProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BaseProblem::Yard(error) => {
                write!(f, "the {START_BUILDING} does not fit there ({error})")
            }
            BaseProblem::Refinery => {
                write!(
                    f,
                    "no site for the {START_REFINERY} beside the {START_BUILDING}"
                )
            }
        }
    }
}

impl std::error::Error for BaseProblem {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            BaseProblem::Yard(error) => Some(error),
            BaseProblem::Refinery => None,
        }
    }
}

/// Builds the bases on a map file's `starts`, player `i` on `starts[i]`: every yard (`yard`)
/// centred on its start first, then the `placed` buildings (of players with a start), then a
/// refinery (`refinery`, if the rules have one) beside each yard toward its own ore (ore
/// nearer its start than any other, as [`place_refinery`] places it at a generated start),
/// unless that player was placed a refinery. A start whose yard does not fit gets no refinery
/// either. Nothing is moved or paved: the map is as its maker left it. Shared by
/// [`start_on_map`](crate::start_on_map) and the editor's checks ([`check`](crate::check)).
pub(crate) fn build_start_bases(
    world: &mut World,
    starts: &[(i32, i32)],
    placed: &[Placed],
    yard: BuildingKind,
    refinery: Option<BuildingKind>,
) -> StartSetup {
    let size = footprint(world, yard).expect("a building type");
    let (w, h) = size;
    let mut bases: Vec<Result<StartBase, BaseProblem>> = Vec::new();
    for (player, &(x, y)) in (0..).zip(starts) {
        let origin = (x - w / 2, y - h / 2);
        let owner = PlayerId(player);
        // A first building has no base to be near.
        let placed = match world.can_place(owner, yard, origin) {
            Ok(()) | Err(PlaceError::TooFar) => world.spawn_building(owner, yard, origin),
            Err(error) => Err(error),
        };
        bases.push(
            placed
                .map(|_| StartBase {
                    yard: (origin, size),
                    refinery: None,
                })
                .map_err(BaseProblem::Yard),
        );
    }
    let mut left_out = Vec::new();
    let mut has_refinery = vec![false; starts.len()];
    for (i, building) in placed.iter().enumerate() {
        let player = usize::from(building.player);
        if player >= starts.len() {
            continue;
        }
        match spawn_placed_building(world, building) {
            Ok(id) => {
                let kind = world.building(id).map(|b| b.kind);
                if kind.is_some() && kind == refinery {
                    has_refinery[player] = true;
                    if let Ok(base) = &mut bases[player] {
                        let b = world.building(id).expect("just built");
                        base.refinery = Some((b.origin, b.size));
                    }
                }
            }
            Err(problem) => left_out.push((i, problem)),
        }
    }
    let Some(kind) = refinery else {
        return StartSetup {
            bases,
            buildings: left_out,
        };
    };
    for ((player, &start), base) in (0..).zip(starts).zip(&mut bases) {
        let Ok(at) = base else {
            continue;
        };
        if has_refinery[usize::from(player)] {
            continue;
        }
        let nearest = |tile: (i32, i32)| {
            let own = distance_sq(tile, start);
            starts
                .iter()
                .filter(|&&other| other != start)
                .all(|&other| own < distance_sq(tile, other))
        };
        match place_refinery(world, PlayerId(player), kind, at.yard.0, &|x, y| {
            nearest((x, y))
        }) {
            Some(id) => {
                let b = world.building(id).expect("just built");
                at.refinery = Some((b.origin, b.size));
            }
            None => *base = Err(BaseProblem::Refinery),
        }
    }
    StartSetup {
        bases,
        buildings: left_out,
    }
}
