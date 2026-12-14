//! The standard base on a map file's start: a construction yard centred on it, a refinery
//! beside it toward its own ore and the starting group (`build_start_bases`,
//! `add_standard_bases`); as a game adds it to a map of [`StartBases::Standard`], and as the
//! map editor places it as ordinary pieces ([`standard_bases`]).

use game_core::{BuildingKind, Footprint, PlaceError, PlayerId, Rules, World, tile_distance_sq};
use game_data::map_file::Placed;
use game_data::{MapData, StartBases};

use crate::pieces::{PieceProblem, spawn_placed_building};
use crate::siting::{footprint, home_tile, place_refinery, spawn_group};
use crate::{Note, START_BUILDING, START_REFINERY, StartError};

/// What `build_start_bases` built.
pub(crate) struct StartSetup {
    /// Per start of the map: the base it was given, if it was to get one and its yard fits.
    pub bases: Vec<Option<StartBase>>,
    /// The starts given a base that is not whole, and why.
    pub problems: Vec<(usize, BaseProblem)>,
    /// The yards it put up, in order.
    pub yards: Vec<Placed>,
    /// The refineries it put up beside the yards, in order.
    pub refineries: Vec<Placed>,
    /// The placed buildings left out: their index in the list given, and why.
    pub left_out: Vec<(usize, PieceProblem)>,
}

/// A standard base set up on a start (`build_start_bases`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StartBase {
    /// The construction yard.
    pub yard: Footprint,
    /// The player's refinery, placed or put up beside the yard; `None` if it has none.
    pub refinery: Option<Footprint>,
}

/// Why a start does not get its whole standard base.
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

/// Builds the standard bases of the starts `based` (indices into `starts`, player `i` on
/// `starts[i]`) with the `placed` buildings: every such yard (`yard`) centred on its start
/// first, then the placed buildings (of players with a start), then a refinery (`refinery`,
/// if the rules have one) beside each such yard toward its own ore (ore nearer its start than
/// any other, as [`place_refinery`] places it at a generated start), unless that player was
/// placed a refinery. A start whose yard does not fit gets no refinery either. Nothing is
/// moved or paved: the map is as its maker left it.
pub(crate) fn build_start_bases(
    world: &mut World,
    starts: &[(i32, i32)],
    based: &[usize],
    placed: &[Placed],
    yard: BuildingKind,
    refinery: Option<BuildingKind>,
) -> StartSetup {
    let mut setup = StartSetup {
        bases: vec![None; starts.len()],
        problems: Vec::new(),
        yards: Vec::new(),
        refineries: Vec::new(),
        left_out: Vec::new(),
    };
    for &i in based {
        setup.put_yard(world, i, starts[i], yard);
    }
    let has_refinery = setup.put_placed(world, placed, refinery);
    if let Some(kind) = refinery {
        for &i in based.iter().filter(|&&i| !has_refinery[i]) {
            setup.put_refinery(world, i, starts, kind);
        }
    }
    setup
}

impl StartSetup {
    /// Puts the yard (type `kind`) of start `i` up, centred on the start at `(x, y)`.
    fn put_yard(&mut self, world: &mut World, i: usize, (x, y): (i32, i32), kind: BuildingKind) {
        let size = footprint(world, kind).expect("a building type");
        let origin = (x - size.0 / 2, y - size.1 / 2);
        let owner = player_of(i);
        // A first building has no base to be near.
        let built = match world.can_place(owner, kind, origin) {
            Ok(()) | Err(PlaceError::TooFar) => world.spawn_building(owner, kind, origin),
            Err(error) => Err(error),
        };
        match built {
            Ok(_) => {
                self.bases[i] = Some(StartBase {
                    yard: Footprint::new(origin, size),
                    refinery: None,
                });
                (self.yards).push(Placed::new(owner.0, START_BUILDING, origin));
            }
            Err(error) => self.problems.push((i, BaseProblem::Yard(error))),
        }
    }

    /// Puts up the `placed` buildings of the players with a start. Gives whether each player
    /// has a building of type `refinery` among them.
    fn put_placed(
        &mut self,
        world: &mut World,
        placed: &[Placed],
        refinery: Option<BuildingKind>,
    ) -> Vec<bool> {
        let mut has_refinery = vec![false; self.bases.len()];
        for (index, building) in placed.iter().enumerate() {
            let player = usize::from(building.player);
            if player >= self.bases.len() {
                continue;
            }
            match spawn_placed_building(world, building) {
                Ok(id) => {
                    let b = world.building(id).expect("just built");
                    if Some(b.kind) == refinery {
                        has_refinery[player] = true;
                        if let Some(base) = &mut self.bases[player] {
                            base.refinery = Some(b.footprint());
                        }
                    }
                }
                Err(problem) => self.left_out.push((index, problem)),
            }
        }
        has_refinery
    }

    /// Puts the refinery (type `kind`) of start `i` up beside its yard, if it has one, by the
    /// ore nearer that start than any other of `starts`.
    fn put_refinery(
        &mut self,
        world: &mut World,
        i: usize,
        starts: &[(i32, i32)],
        kind: BuildingKind,
    ) {
        let Some(base) = &mut self.bases[i] else {
            return;
        };
        let start = starts[i];
        let nearest = |x: i32, y: i32| {
            let own = tile_distance_sq((x, y), start);
            (starts.iter())
                .filter(|&&other| other != start)
                .all(|&other| own < tile_distance_sq((x, y), other))
        };
        let owner = player_of(i);
        match place_refinery(world, owner, kind, base.yard.origin, &nearest) {
            Some(id) => {
                let b = world.building(id).expect("just built");
                base.refinery = Some(b.footprint());
                (self.refineries).push(Placed::new(owner.0, START_REFINERY, b.origin));
            }
            None => self.problems.push((i, BaseProblem::Refinery)),
        }
    }
}

/// The player of start `i`.
///
/// # Panics
/// If `i` is not a player number: map files have at most a handful of starts.
fn player_of(i: usize) -> PlayerId {
    PlayerId(u8::try_from(i).expect("a start index is a player number"))
}

/// A map with standard bases added to some of its starts (`add_standard_bases`).
pub(crate) struct WithBases {
    /// The map with the bases as placed pieces, [`StartBases::Placed`].
    pub data: MapData,
    /// The starts whose base is not whole, and why.
    pub problems: Vec<(usize, BaseProblem)>,
    /// What is worth telling about it.
    pub notes: Vec<Note>,
}

/// `data` with the standard base of each start of `based` added as placed pieces, built as
/// `build_start_bases` builds it on a world seeded with `seed`, and the starting group around
/// it for every such player with a yard and no placed units. The pieces come in the order a
/// game puts them up, so that the map plays as the bases would have been built: the new yards
/// before the placed buildings, the new refineries after them, the groups after the placed
/// units. The placed pieces are kept, those that do not fit too.
///
/// # Errors
/// [`StartError::NoYardType`] if the rules have no construction yard.
pub(crate) fn add_standard_bases(
    data: &MapData,
    based: &[usize],
    seed: u64,
    rules: &Rules,
) -> Result<WithBases, StartError> {
    let yard = rules
        .building_kind(START_BUILDING)
        .ok_or(StartError::NoYardType)?;
    let refinery = rules.building_kind(START_REFINERY);
    let mut world = World::new(rules.clone(), data.map.clone(), seed);
    let setup = build_start_bases(
        &mut world,
        &data.starts,
        based,
        &data.buildings,
        yard,
        refinery,
    );
    let mut notes = Vec::new();
    let mut groups = Vec::new();
    for &i in based {
        let Some(base) = setup.bases[i] else {
            continue;
        };
        let owner = player_of(i);
        if data.units.iter().any(|u| u.player == owner.0) {
            continue;
        }
        // The group gathers by the refinery, or else the yard.
        let gather = base.refinery.unwrap_or(base.yard);
        let home = home_tile(world.map(), gather.origin, gather.size);
        let before = world.units().len();
        if !spawn_group(&mut world, owner, data.starts[i], home) {
            notes.push(Note::NoUnitTile(owner));
        }
        for unit in &world.units()[before..] {
            let name = &rules.unit(unit.kind).expect("a unit type").name;
            groups.push(Placed::new(owner.0, name.clone(), unit.pos.tile()));
        }
    }
    let mut out = data.clone();
    out.bases = StartBases::Placed;
    out.buildings = (setup.yards.into_iter())
        .chain(data.buildings.iter().cloned())
        .chain(setup.refineries)
        .collect();
    out.units.extend(groups);
    Ok(WithBases {
        data: out,
        problems: setup.problems,
        notes,
    })
}

/// `data` with the standard base of each start of `starts` (indices into `data.starts`) added
/// as placed pieces, as a game would set it up with `seed`: a construction yard centred on the
/// start, a refinery beside it toward its own ore unless the player has one, and the starting
/// group unless the player has units. On a map of [`StartBases::Standard`] every start gets
/// its base, as in a game. The map's bases are then [`StartBases::Placed`], so it plays as it
/// is. What does not fit is left out; the placed pieces are kept as they are. The map editor
/// turns a map of standard bases into pieces it edits with this, and gives a start it places
/// its base.
pub fn standard_bases(data: &MapData, starts: &[usize], seed: u64, rules: &Rules) -> MapData {
    let starts: Vec<usize> = match data.bases {
        StartBases::Standard => (0..data.starts.len()).collect(),
        StartBases::Placed => (starts.iter().copied())
            .filter(|&i| i < data.starts.len())
            .collect(),
    };
    match add_standard_bases(data, &starts, seed, rules) {
        Ok(with) => with.data,
        // No yard type: there is no standard base to add.
        Err(_) => MapData {
            bases: StartBases::Placed,
            ..data.clone()
        },
    }
}

/// `data` as a game plays it: its own pieces if its bases are [`StartBases::Placed`], else
/// with the standard base of every start added (`add_standard_bases`).
///
/// # Errors
/// [`StartError::NoYardType`] for standard bases with rules that have no construction yard.
pub(crate) fn placed_bases(
    data: &MapData,
    seed: u64,
    rules: &Rules,
) -> Result<WithBases, StartError> {
    match data.bases {
        StartBases::Placed => Ok(WithBases {
            data: data.clone(),
            problems: Vec::new(),
            notes: Vec::new(),
        }),
        StartBases::Standard => {
            let all: Vec<usize> = (0..data.starts.len()).collect();
            add_standard_bases(data, &all, seed, rules)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::rules;
    use crate::{GROUP, blank};

    fn names(list: &[Placed], player: u8) -> Vec<&str> {
        (list.iter())
            .filter(|p| p.player == player)
            .map(|p| p.kind.as_str())
            .collect()
    }

    #[test]
    fn standard_bases_become_placed_pieces() {
        let data = blank::new_map(64, 64);
        assert_eq!(data.bases, StartBases::Standard);
        let placed = standard_bases(&data, &[0, 1], 1, &rules());
        assert_eq!(placed.bases, StartBases::Placed);
        for player in 0..2 {
            assert_eq!(
                names(&placed.buildings, player),
                [START_BUILDING, START_REFINERY]
            );
            assert_eq!(names(&placed.units, player), GROUP);
        }
        // The yard centred on the start.
        assert_eq!(
            placed.buildings[0],
            Placed::new(0, START_BUILDING, (15, 15))
        );
        // Yards first, refineries after: the order a game puts them up.
        let kinds: Vec<&str> = placed.buildings.iter().map(|b| b.kind.as_str()).collect();
        assert_eq!(
            kinds,
            [
                START_BUILDING,
                START_BUILDING,
                START_REFINERY,
                START_REFINERY
            ]
        );
    }

    #[test]
    fn on_standard_bases_every_start_gets_its_base() {
        let placed = standard_bases(&blank::new_map(64, 64), &[], 1, &rules());
        assert_eq!(placed.bases, StartBases::Placed);
        assert_eq!(placed.buildings.len(), 4);
    }

    #[test]
    fn only_the_starts_named_get_a_base_and_placed_pieces_stay() {
        let mut data = blank::new_map(64, 64);
        data.bases = StartBases::Placed;
        data.buildings = vec![Placed::new(0, "power_plant", (19, 12))];
        data.units = vec![Placed::new(1, "tank", (40, 47))];
        let placed = standard_bases(&data, &[1], 1, &rules());
        assert_eq!(names(&placed.buildings, 0), ["power_plant"]);
        assert_eq!(
            names(&placed.buildings, 1),
            [START_BUILDING, START_REFINERY]
        );
        // Player 1 has units: no group.
        assert_eq!(names(&placed.units, 1), ["tank"]);
        // A start that is not there is passed over.
        assert_eq!(standard_bases(&data, &[5], 1, &rules()).buildings.len(), 1);
    }

    #[test]
    fn a_placed_refinery_stands_for_the_standard_one() {
        let mut data = blank::new_map(64, 64);
        data.buildings = vec![Placed::new(0, START_REFINERY, (12, 19))];
        let placed = standard_bases(&data, &[0, 1], 1, &rules());
        assert_eq!(
            names(&placed.buildings, 0),
            [START_BUILDING, START_REFINERY]
        );
        assert!(
            placed
                .buildings
                .contains(&Placed::new(0, START_REFINERY, (12, 19)))
        );
    }

    #[test]
    fn a_yard_that_does_not_fit_is_left_out_with_its_group() {
        let mut data = blank::new_map(64, 64);
        // Off the pads: sand.
        data.starts[1] = (40, 20);
        let with = add_standard_bases(&data, &[0, 1], 1, &rules()).unwrap();
        assert!(matches!(with.problems[..], [(1, BaseProblem::Yard(_))]));
        assert!(names(&with.data.buildings, 1).is_empty());
        assert!(names(&with.data.units, 1).is_empty());
        assert_eq!(names(&with.data.units, 0), GROUP);
    }
}
