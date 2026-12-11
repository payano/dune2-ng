//! The placement rules and placing buildings on the world (see [`building`](super)).

use core::fmt;

use super::{Building, BuildingId, Footprint};
use crate::base::production::Production;
use crate::map::Map;
use crate::rules::{BuildingKind, PlayerId, Rules};
use crate::world::{Unit, World};

/// Why a building cannot be placed (see [`building`](super) for the rules).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceError {
    /// The building kind does not exist in the rules.
    UnknownKind,
    /// Part of the footprint is off the map.
    OutOfBounds,
    /// A tile is not flat rock.
    NotBuildable,
    /// A tile carries ore.
    Ore,
    /// A tile is covered by another building.
    Building,
    /// A unit stands on the footprint.
    Unit,
    /// No building of the owner is within the build distance.
    TooFar,
}

impl fmt::Display for PlaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PlaceError::UnknownKind => "unknown building kind",
            PlaceError::OutOfBounds => "off the map",
            PlaceError::NotBuildable => "needs flat rock",
            PlaceError::Ore => "ore in the way",
            PlaceError::Building => "another building in the way",
            PlaceError::Unit => "units in the way",
            PlaceError::TooFar => "too far from the base",
        })
    }
}

impl core::error::Error for PlaceError {}

/// Checks the placement rules for a `kind` building of `owner` at `origin` (see
/// [`building`](super)); `need_base` applies rule 7. Returns the footprint size.
#[expect(
    clippy::too_many_arguments,
    reason = "the parts of the world the rules read"
)]
pub(crate) fn check_placement(
    rules: &Rules,
    map: &Map,
    units: &[Unit],
    buildings: &[Building],
    owner: PlayerId,
    kind: BuildingKind,
    origin: (i32, i32),
    need_base: bool,
) -> Result<(i32, i32), PlaceError> {
    let ty = rules.building(kind).ok_or(PlaceError::UnknownKind)?;
    let size = (ty.width, ty.height);
    let area = Footprint::new(origin, size);
    // Sides are at most Rules::MAX_FOOTPRINT, so the far corner cannot overflow for origins
    // near the map; far-off origins fail the first bound check.
    if !map.in_bounds(area.x, area.y)
        || !map.in_bounds(area.x + (area.w - 1), area.y + (area.h - 1))
    {
        return Err(PlaceError::OutOfBounds);
    }
    if area.tiles().any(|(x, y)| !map.is_buildable(x, y)) {
        return Err(PlaceError::NotBuildable);
    }
    if area
        .tiles()
        .any(|(x, y)| map.get(x, y).is_some_and(|t| t.ore > 0))
    {
        return Err(PlaceError::Ore);
    }
    if area.tiles().any(|(x, y)| map.is_blocked(x, y)) {
        return Err(PlaceError::Building);
    }
    if units.iter().any(|u| {
        let (x, y) = u.pos.tile();
        area.contains(x, y)
    }) {
        return Err(PlaceError::Unit);
    }
    let counts = |b: &Building| ty.wall || rules.building(b.kind).is_none_or(|t| !t.wall);
    if need_base
        && !buildings.iter().any(|b| {
            b.owner == owner
                && counts(b)
                && Footprint::new(b.origin, b.size).gap(area) <= rules.build_distance
        })
    {
        return Err(PlaceError::TooFar);
    }
    Ok(size)
}

/// Placing buildings: at setup, and by [`Command::PlaceBuilding`](crate::Command::PlaceBuilding).
impl World {
    /// Checks the placement rules and, if they pass, adds the building, blocks its tiles and
    /// refreshes the pathfinder (abandoning the search in progress, which the path queue
    /// restarts from scratch).
    pub(crate) fn place(
        &mut self,
        owner: PlayerId,
        kind: BuildingKind,
        origin: (i32, i32),
        need_base: bool,
    ) -> Result<BuildingId, PlaceError> {
        let id = self.put(owner, kind, origin, need_base)?;
        self.pathfinder.refresh(&self.map);
        Ok(id)
    }

    /// [`World::place`] without refreshing the pathfinder: its regions and weights are left
    /// as they were.
    pub(crate) fn put(
        &mut self,
        owner: PlayerId,
        kind: BuildingKind,
        origin: (i32, i32),
        need_base: bool,
    ) -> Result<BuildingId, PlaceError> {
        let size = check_placement(
            &self.rules,
            &self.map,
            &self.units,
            &self.buildings,
            owner,
            kind,
            origin,
            need_base,
        )?;
        let health = self
            .rules
            .building(kind)
            .ok_or(PlaceError::UnknownKind)?
            .health;
        let id = BuildingId(self.next_building_id);
        self.next_building_id += 1;
        for (x, y) in Footprint::new(origin, size).tiles() {
            self.map.set_blocked(x, y, true);
        }
        self.buildings.push(Building {
            id,
            owner,
            kind,
            origin,
            size,
            production: Production::default(),
            health,
            aim: None,
            cooldown: 0,
        });
        Ok(id)
    }

    /// Applies [`Command::PlaceBuilding`](crate::Command::PlaceBuilding). Invalid placements are ignored, like any command
    /// that no longer applies.
    pub(crate) fn apply_placement(
        &mut self,
        owner: PlayerId,
        kind: BuildingKind,
        origin: (i32, i32),
    ) {
        let rules = &self.rules;
        if let Some(ty) = rules.building(kind)
            && ty.wall
        {
            // Walls: paid now, from a building that makes them.
            let Some(recipe) = ty.recipe else {
                return;
            };
            let maker = self
                .buildings
                .iter()
                .any(|b| b.owner == owner && b.kind == recipe.made_at);
            if maker
                && self.credits(owner) >= recipe.cost
                && self.place(owner, kind, origin, true).is_ok()
            {
                *self.credits_mut(owner) -= recipe.cost;
            }
            return;
        }
        let Some(producer) = self
            .buildings
            .iter()
            .position(|b| b.owner == owner && b.production.ready_building(rules) == Some(kind))
        else {
            return;
        };
        if self.place(owner, kind, origin, true).is_ok() {
            self.buildings[producer].production.pop();
        }
    }
}
