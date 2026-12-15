//! The placement rules and placing buildings on the world (see [`building`](super)).

use alloc::vec::Vec;
use core::fmt;

use super::{Building, BuildingId, Footprint};
use crate::base::production::Production;
use crate::rules::{BuildingKind, PlayerId};
use crate::world::World;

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

/// Why a building the player wants to put down now would be refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A placement rule forbids it.
    Rule(PlaceError),
    /// Its owner cannot pay for it.
    Credits,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Rule(error) => error.fmt(f),
            Refusal::Credits => f.write_str("not enough credits"),
        }
    }
}

impl core::error::Error for Refusal {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Refusal::Rule(error) => Some(error),
            Refusal::Credits => None,
        }
    }
}

/// Placing buildings: at setup, and by [`Command::PlaceBuilding`](crate::Command::PlaceBuilding).
impl World {
    /// Checks the placement rules for a `kind` building of `owner` at `origin` (see
    /// [`building`](super)); `need_base` applies rule 7. Returns the footprint.
    fn check_placement(
        &self,
        owner: PlayerId,
        kind: BuildingKind,
        origin: (i32, i32),
        need_base: bool,
    ) -> Result<Footprint, PlaceError> {
        let (rules, map) = (&self.rules, &self.map);
        let ty = rules.building(kind).ok_or(PlaceError::UnknownKind)?;
        let (w, h) = (ty.width, ty.height);
        let area = Footprint::new(origin, (w, h));
        // Sides are at most Rules::MAX_FOOTPRINT, so the far corner cannot overflow for origins
        // near the map; far-off origins fail the first bound check.
        let (x, y) = origin;
        if !map.in_bounds(x, y) || !map.in_bounds(x + (w - 1), y + (h - 1)) {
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
        if self.units.iter().any(|u| {
            let (x, y) = u.pos.tile();
            area.contains(x, y)
        }) {
            return Err(PlaceError::Unit);
        }
        let counts = |b: &Building| ty.wall || rules.building(b.kind).is_none_or(|t| !t.wall);
        if need_base
            && !self.buildings.iter().any(|b| {
                b.owner == owner && counts(b) && b.footprint().gap(area) <= rules.build_distance
            })
        {
            return Err(PlaceError::TooFar);
        }
        Ok(area)
    }

    /// Whether `owner` may place a `kind` building with its north-west tile at `origin` now,
    /// or which rule forbids it (see [`building`](super)). A
    /// [`Command::PlaceBuilding`](crate::Command::PlaceBuilding) runs the same check when it
    /// executes, against the state of that moment.
    ///
    /// # Errors
    /// The first placement rule that fails.
    pub fn can_place(
        &self,
        owner: PlayerId,
        kind: BuildingKind,
        origin: (i32, i32),
    ) -> Result<(), PlaceError> {
        self.check_placement(owner, kind, origin, true).map(|_| ())
    }

    /// Whether `owner` has a `kind` building to put down now: a ready one waits in a queue,
    /// or, for a wall, they own a building that makes it.
    #[must_use]
    pub fn has_to_place(&self, owner: PlayerId, kind: BuildingKind) -> bool {
        let Some(ty) = self.rules.building(kind) else {
            return false;
        };
        let mut own = self.buildings.iter().filter(|b| b.owner == owner);
        if ty.wall {
            ty.recipe
                .is_some_and(|recipe| own.any(|b| b.kind == recipe.made_at))
        } else {
            own.any(|b| b.production.ready_building(&self.rules) == Some(kind))
        }
    }

    /// What becomes of a line of `kind` walls that `owner` places on `tiles`, in order, if the
    /// commands run now one after another: a segment too far from the base is fine within the
    /// build distance of one that goes up before it, and each one that goes up spends its cost.
    #[must_use]
    pub fn check_wall_line(
        &self,
        owner: PlayerId,
        kind: BuildingKind,
        tiles: &[(i32, i32)],
    ) -> Vec<Result<(), Refusal>> {
        let cost = (self.rules.building(kind))
            .and_then(|t| t.recipe)
            .map_or(0, |r| r.cost);
        let mut credits = self.credits(owner);
        let mut placed: Vec<Footprint> = Vec::new();
        tiles
            .iter()
            .map(|&tile| {
                // Nearness to the base is the last rule, so a segment too far passes the others.
                let area = match self.check_placement(owner, kind, tile, true) {
                    Err(PlaceError::TooFar) => self
                        .check_placement(owner, kind, tile, false)
                        .ok()
                        .filter(|area| {
                            (placed.iter()).any(|p| p.gap(*area) <= self.rules.build_distance)
                        })
                        .ok_or(PlaceError::TooFar),
                    checked => checked,
                }
                .map_err(Refusal::Rule)?;
                credits = credits.checked_sub(cost).ok_or(Refusal::Credits)?;
                placed.push(area);
                Ok(())
            })
            .collect()
    }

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
        let area = self.check_placement(owner, kind, origin, need_base)?;
        let health = self
            .rules
            .building(kind)
            .ok_or(PlaceError::UnknownKind)?
            .health;
        let id = BuildingId(self.next_building_id);
        self.next_building_id += 1;
        for (x, y) in area.tiles() {
            self.map.set_blocked(x, y, true);
        }
        self.buildings.push(Building {
            id,
            owner,
            kind,
            origin,
            size: area.size,
            production: Production::default(),
            health,
            aim: None,
            cooldown: 0,
        });
        Ok(id)
    }

    /// Applies [`Command::PlaceBuilding`](crate::Command::PlaceBuilding). Invalid placements are
    /// ignored, like any command that no longer applies.
    pub(crate) fn apply_placement(
        &mut self,
        owner: PlayerId,
        kind: BuildingKind,
        origin: (i32, i32),
    ) {
        if let Some(ty) = self.rules.building(kind)
            && ty.wall
        {
            // Walls: paid now, from a building that makes them.
            let Some(recipe) = ty.recipe else {
                return;
            };
            if self.has_to_place(owner, kind)
                && self.credits(owner) >= recipe.cost
                && self.place(owner, kind, origin, true).is_ok()
            {
                *self.credits_mut(owner) -= recipe.cost;
            }
            return;
        }
        let rules = &self.rules;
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

#[cfg(test)]
mod tests {
    use core::error::Error;

    use super::*;
    use crate::base::building::tests::rock_map;
    use crate::rules::tests::rules;

    const P0: PlayerId = PlayerId(0);
    const P1: PlayerId = PlayerId(1);
    /// Kinds of the test rules: 3×3 yard, 2×2 plant (500 hit points), 1×1 post.
    const YARD: BuildingKind = BuildingKind(0);
    const PLANT: BuildingKind = BuildingKind(1);
    const POST: BuildingKind = BuildingKind(2);

    #[test]
    fn a_refusal_by_rule_keeps_the_rule_as_its_cause() {
        let refusal = Refusal::Rule(PlaceError::Ore);
        let cause = refusal
            .source()
            .and_then(|e| e.downcast_ref::<PlaceError>());
        assert_eq!(cause, Some(&PlaceError::Ore));
        assert!(Refusal::Credits.source().is_none());
    }

    #[test]
    fn only_a_ready_building_of_the_owner_waits_to_be_put_down() {
        let mut world = World::new(rules(), rock_map(10, 10), 1);
        let yard = world.spawn_building(P0, YARD, (0, 0)).expect("rock");
        assert!(!world.has_to_place(P0, POST), "nothing made yet");
        world.stock(yard, POST);
        assert!(world.has_to_place(P0, POST));
        assert!(!world.has_to_place(P0, PLANT), "another kind");
        assert!(!world.has_to_place(P1, POST), "another player");
        assert!(!world.has_to_place(P0, BuildingKind(9)), "no such kind");
    }

    #[test]
    fn putting_a_building_numbers_it_and_blocks_its_tiles() {
        let mut world = World::new(rules(), rock_map(10, 10), 1);
        let first = world.put(P0, YARD, (0, 0), false).expect("rock");
        let plant = world.put(P0, PLANT, (5, 5), false).expect("rock");
        assert_eq!((first, plant), (BuildingId(0), BuildingId(1)));
        let building = world.building(plant).expect("placed");
        assert_eq!((building.origin, building.health), ((5, 5), 500));
        let blocked: Vec<(i32, i32)> = Footprint::new((4, 4), (4, 4))
            .tiles()
            .filter(|&(x, y)| world.map().is_blocked(x, y))
            .collect();
        assert_eq!(blocked, [(5, 5), (6, 5), (5, 6), (6, 6)]);
        // A refused one changes nothing and uses up no id.
        let before = world.checksum();
        assert_eq!(
            world.put(P0, POST, (6, 6), false),
            Err(PlaceError::Building)
        );
        assert_eq!(world.checksum(), before);
        assert_eq!(world.put(P0, POST, (9, 9), false), Ok(BuildingId(2)));
    }

    #[test]
    fn a_wall_line_of_an_unknown_kind_is_refused_tile_by_tile() {
        let mut world = World::new(rules(), rock_map(10, 10), 1);
        world.spawn_building(P0, YARD, (0, 0)).expect("rock");
        let unknown = Err(Refusal::Rule(PlaceError::UnknownKind));
        let verdicts = world.check_wall_line(P0, BuildingKind(9), &[(4, 0), (5, 0)]);
        assert_eq!(verdicts, [unknown, unknown]);
    }
}
