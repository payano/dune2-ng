//! Buildings and the rules for placing them.
//!
//! A building covers a rectangle of tiles, its *footprint*, from its origin (north-west tile)
//! over its type's width and height. Its tiles are blocked on the map
//! ([`Map::set_blocked`]), so units neither enter nor path through them.
//!
//! # Placement rules (`check_placement`)
//! In this order, the first failure being the reported [`PlaceError`]:
//! 1. The kind exists.
//! 2. The footprint lies on the map.
//! 3. Every tile is buildable ([`Map::is_buildable`]: rock, flat). Neighbouring tiles share
//!    their edge's corners, so a footprint of flat tiles is all at one height: a building
//!    always stands on one level, never across a cliff or ramp.
//! 4. No tile carries ore.
//! 5. No tile is covered by another building.
//! 6. No unit stands on a tile of the footprint (judged by the tile its position is on).
//! 7. Unless placed at setup, the footprint is within [`Rules::build_distance`] tiles
//!    (Chebyshev gap between rectangles) of a building of the same owner. Walls count only
//!    for walls, so a line of wall can run out from the base but carries no base with it.
//!
//! During play a building is first produced (see [`production`](crate::base::production)), then
//! placed by its owner, and stands complete from then on.
//!
//! # Walls
//! A wall ([`BuildingType::wall`](crate::BuildingType::wall)) is never queued. A
//! [`Command::PlaceBuilding`](crate::Command::PlaceBuilding) for one places it at once if the
//! owner has a building of the kind that makes it and the credits for its cost, which it
//! pays then; the client sends one command per segment of a dragged line. A wall blocks its
//! tile like any building, and once destroyed frees it again.

use core::fmt;

use crate::base::production::Production;
use crate::map::Map;
use crate::rules::{BuildingKind, PlayerId, Rules};
use crate::units::combat::Target;
use crate::world::{Unit, World};

/// Identifies a building for the lifetime of a world. Ids are assigned in increasing order
/// and never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BuildingId(pub u32);

/// A placed building.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Building {
    /// Stable identity.
    pub id: BuildingId,
    /// Who owns it.
    pub owner: PlayerId,
    /// Its type in [`Rules::buildings`].
    pub kind: BuildingKind,
    /// The north-west tile of the footprint.
    pub origin: (i32, i32),
    /// Footprint width and height in tiles, from its type.
    pub size: (i32, i32),
    /// Its production queue and rally point (see [`production`](crate::base::production)).
    pub production: Production,
    /// Hit points left; positive (a building at zero is removed in the step that took them;
    /// see [`combat`](crate::units::combat)).
    pub health: u32,
    /// What an armed building aims at (see [`combat`](crate::units::combat)); always `None` for an
    /// unarmed one.
    pub aim: Option<Target>,
    /// Ticks until an armed building's weapon has reloaded; `0` when ready.
    pub cooldown: u32,
}

impl Building {
    /// Whether tile `(x, y)` is part of the footprint.
    #[must_use]
    pub fn covers(&self, x: i32, y: i32) -> bool {
        Footprint::new(self.origin, self.size).contains(x, y)
    }
}

/// Why a building cannot be placed (see the module docs for the rules).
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

/// A rectangle of tiles: origin (north-west) and size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Footprint {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Footprint {
    pub(crate) const fn new((x, y): (i32, i32), (w, h): (i32, i32)) -> Footprint {
        Footprint { x, y, w, h }
    }

    pub(crate) const fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    /// Every tile, row-major.
    pub(crate) fn tiles(self) -> impl Iterator<Item = (i32, i32)> {
        (self.y..self.y + self.h).flat_map(move |y| (self.x..self.x + self.w).map(move |x| (x, y)))
    }

    /// Tiles of empty space between `self` and `other` (Chebyshev): `0` if they touch at an
    /// edge or corner or overlap.
    pub(crate) fn gap(self, other: Footprint) -> i32 {
        let dx = (other.x - (self.x + self.w)).max(self.x - (other.x + other.w));
        let dy = (other.y - (self.y + self.h)).max(self.y - (other.y + other.h));
        dx.max(dy).max(0)
    }
}

/// Checks the placement rules for a `kind` building of `owner` at `origin` (see the module
/// docs); `need_base` applies rule 7. Returns the footprint size.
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
        self.pathfinder.refresh(&self.map);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_between_footprints() {
        let a = Footprint::new((2, 2), (3, 2));
        assert_eq!(a.gap(Footprint::new((5, 2), (1, 1))), 0, "touching east");
        assert_eq!(a.gap(Footprint::new((5, 4), (1, 1))), 0, "touching corner");
        assert_eq!(a.gap(Footprint::new((6, 2), (1, 1))), 1);
        assert_eq!(a.gap(Footprint::new((0, 0), (1, 1))), 1, "north-west");
        assert_eq!(a.gap(Footprint::new((3, 7), (2, 2))), 3, "south");
        assert_eq!(a.gap(Footprint::new((3, 2), (1, 1))), 0, "overlap");
        assert_eq!(a.gap(Footprint::new((9, 9), (1, 1))), 5);
        assert!(a.contains(4, 3) && !a.contains(5, 3) && !a.contains(2, 4));
        assert_eq!(a.tiles().count(), 6);
        assert_eq!(a.tiles().next(), Some((2, 2)));
    }
}

/// Placement through the world: the rules, the command, and what buildings do to movement.
#[cfg(test)]
mod world_tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::command::Command;
    use crate::fx::{Fx, FxVec};
    use crate::map::Terrain;
    use crate::rules::tests::rules;
    use crate::world::{UnitId, World};

    const P0: PlayerId = PlayerId(0);
    const P1: PlayerId = PlayerId(1);
    /// Kinds of the test rules: 3×3, 2×2 and 1×1.
    const YARD: BuildingKind = BuildingKind(0);
    const PLANT: BuildingKind = BuildingKind(1);
    const POST: BuildingKind = BuildingKind(2);

    fn rock_map(width: i32, height: i32) -> Map {
        let mut map = Map::new(width, height);
        for y in 0..height {
            for x in 0..width {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        map
    }

    /// The yard of [`base_world`].
    const YARD_ID: BuildingId = BuildingId(0);

    /// A rock world with a yard of player 0 at (2, 2), covering (2..5, 2..5).
    fn base_world(width: i32, height: i32) -> World {
        let mut world = World::new(rules(), rock_map(width, height), 1);
        world.spawn_building(P0, YARD, (2, 2)).expect("rock");
        world
    }

    fn place(owner: PlayerId, kind: BuildingKind, origin: (i32, i32)) -> Command {
        Command::PlaceBuilding {
            owner,
            kind,
            origin,
        }
    }

    fn move_to(player: PlayerId, units: &[UnitId], target: FxVec) -> Command {
        Command::move_to(player, units.to_vec(), target)
    }

    /// Steps until every unit is idle; panics past `limit` steps. Checks every tick that no
    /// unit stands on a blocked tile.
    fn run_until_idle(world: &mut World, limit: u32) {
        for _ in 0..limit {
            for unit in world.units() {
                let (x, y) = unit.pos.tile();
                assert!(world.map().is_passable(x, y), "{unit:?}");
            }
            if world.units().iter().all(|u| u.target.is_none()) {
                return;
            }
            world.step(&[]);
        }
        panic!("units still moving after {limit} steps");
    }

    #[test]
    fn placement_needs_a_known_kind_on_the_map() {
        let world = base_world(12, 10);
        assert_eq!(
            world.can_place(P0, BuildingKind(3), (6, 2)),
            Err(PlaceError::UnknownKind)
        );
        assert_eq!(
            world.can_place(P0, POST, (-1, 2)),
            Err(PlaceError::OutOfBounds)
        );
        // A 3×3 whose last column would be x = 12, past the edge.
        assert_eq!(
            world.can_place(P0, YARD, (10, 2)),
            Err(PlaceError::OutOfBounds)
        );
        assert_eq!(
            world.can_place(P0, YARD, (i32::MAX, i32::MAX)),
            Err(PlaceError::OutOfBounds)
        );
        assert_eq!(world.can_place(P0, YARD, (6, 2)), Ok(()));
        assert_eq!(world.can_place(P0, POST, (11, 5)), Err(PlaceError::TooFar));
    }

    #[test]
    fn placement_needs_flat_rock() {
        let mut map = rock_map(12, 10);
        map.set_terrain(7, 3, Terrain::Sand);
        map.set_terrain(8, 6, Terrain::Mountain);
        // A ramp tile: one raised corner.
        map.set_corner_height(3, 7, 1);
        let mut world = World::new(rules(), map, 1);
        world.spawn_building(P0, YARD, (2, 2)).expect("rock");
        assert_eq!(
            world.can_place(P0, PLANT, (6, 2)),
            Err(PlaceError::NotBuildable),
            "sand"
        );
        assert_eq!(
            world.can_place(P0, PLANT, (7, 5)),
            Err(PlaceError::NotBuildable),
            "mountain"
        );
        assert_eq!(
            world.can_place(P0, POST, (2, 6)),
            Err(PlaceError::NotBuildable),
            "ramp"
        );
        assert_eq!(world.can_place(P0, POST, (5, 6)), Ok(()));
    }

    #[test]
    fn a_raised_plateau_is_fine_but_a_cliff_is_not() {
        // Rock everywhere, the east half raised one level: x = 6 is the cliff column.
        let mut map = rock_map(12, 8);
        for cy in 0..=8 {
            for cx in 7..=12 {
                map.set_corner_height(cx, cy, Map::STEPS_PER_LEVEL);
            }
        }
        let mut world = World::new(rules(), map, 1);
        world.spawn_building(P0, YARD, (3, 2)).expect("low ground");
        assert_eq!(
            world.can_place(P0, PLANT, (6, 2)),
            Err(PlaceError::NotBuildable)
        );
        assert_eq!(world.can_place(P0, PLANT, (7, 2)), Ok(()), "on the plateau");
        assert_eq!(world.can_place(P0, PLANT, (4, 5)), Ok(()), "below");
    }

    #[test]
    fn placement_avoids_ore_buildings_and_units() {
        let mut map = rock_map(12, 10);
        map.set_ore(6, 3, 10);
        let mut world = World::new(rules(), map, 1);
        world.spawn_building(P0, YARD, (2, 2)).expect("rock");
        let unit = world.spawn_with_speed(FxVec::tile_center(3, 7), Fx::ONE);
        assert_eq!(world.can_place(P0, POST, (6, 3)), Err(PlaceError::Ore));
        assert_eq!(
            world.can_place(P0, PLANT, (4, 4)),
            Err(PlaceError::Building)
        );
        assert_eq!(world.can_place(P0, POST, (3, 7)), Err(PlaceError::Unit));
        assert_eq!(world.can_place(P0, PLANT, (2, 6)), Err(PlaceError::Unit));
        assert_eq!(world.can_place(P0, PLANT, (4, 6)), Ok(()));
        // Ore and units are checked against the state of the moment.
        assert!(world.unit(unit).is_some());
    }

    #[test]
    fn placement_must_be_near_the_owners_base() {
        let mut world = base_world(16, 12);
        world.spawn_building(P1, YARD, (11, 2)).expect("rock");
        // The yard ends at x = 4: a gap of 2 tiles is allowed, 3 is not.
        assert_eq!(world.can_place(P0, POST, (7, 3)), Ok(()));
        assert_eq!(world.can_place(P0, POST, (8, 3)), Err(PlaceError::TooFar));
        // Diagonal gaps count by the larger axis.
        assert_eq!(world.can_place(P0, POST, (7, 7)), Ok(()));
        assert_eq!(world.can_place(P0, POST, (7, 8)), Err(PlaceError::TooFar));
        // Player 1's yard does not count for player 0, and the other way round.
        assert_eq!(world.can_place(P0, POST, (10, 3)), Err(PlaceError::TooFar));
        assert_eq!(world.can_place(P1, POST, (10, 3)), Ok(()));
        assert_eq!(
            world.can_place(PlayerId(2), POST, (7, 3)),
            Err(PlaceError::TooFar)
        );
        // Setup placement skips the distance rule, nothing else.
        assert!(world.spawn_building(PlayerId(2), POST, (8, 9)).is_ok());
        assert_eq!(
            world.spawn_building(PlayerId(2), POST, (8, 9)),
            Err(PlaceError::Building)
        );
    }

    #[test]
    fn a_base_grows_from_building_to_building() {
        let mut world = base_world(20, 8);
        // Each post extends the reach by its own range.
        for (i, x) in [7, 10, 13, 16].into_iter().enumerate() {
            assert_eq!(
                world.can_place(P0, POST, (x + 3, 3)),
                Err(PlaceError::TooFar)
            );
            world.stock(YARD_ID, POST);
            world.step(&[place(P0, POST, (x, 3))]);
            assert_eq!(world.buildings().len(), i + 2);
        }
    }

    #[test]
    fn the_command_places_valid_buildings_and_ignores_the_rest() {
        let mut world = base_world(12, 10);
        // A second yard in the south-west corner, far from everything tried below.
        let second = world.spawn_building(P0, YARD, (0, 7)).expect("rock");
        let unit = world.spawn_with_speed(FxVec::tile_center(8, 8), Fx::ONE);
        world.stock(YARD_ID, POST);
        let before = world.clone();
        // All invalid: unknown kind, off the map, too far, on the yard, on a unit, wrong
        // owner, and a valid site for a kind that is not ready.
        let invalid = [
            place(P0, BuildingKind(9), (6, 2)),
            place(P0, POST, (12, 0)),
            place(P0, POST, (10, 9)),
            place(P0, POST, (3, 3)),
            place(P0, POST, (8, 8)),
            place(P1, POST, (6, 2)),
            place(P0, PLANT, (6, 2)),
        ];
        for command in &invalid[..6] {
            let Command::PlaceBuilding {
                owner,
                kind,
                origin,
            } = *command
            else {
                unreachable!()
            };
            assert!(world.can_place(owner, kind, origin).is_err(), "{command:?}");
        }
        assert_eq!(world.can_place(P0, PLANT, (6, 2)), Ok(()));
        world.step(&invalid);
        let mut idle = before.clone();
        idle.step(&[]);
        assert_eq!(world.checksum(), idle.checksum(), "nothing changed");
        assert!(world.unit(unit).is_some());

        // Two in one tick, applied in order: the first takes the lowest producer's plant, the
        // second, on top of it, is refused and the second yard keeps its plant.
        world.stock(YARD_ID, PLANT);
        world.stock(second, PLANT);
        world.step(&[place(P0, PLANT, (6, 2)), place(P0, PLANT, (6, 3))]);
        assert!(world.building(YARD_ID).unwrap().production.queue.is_empty());
        let rules = world.rules().clone();
        let kept = &world.building(second).unwrap().production;
        assert_eq!(kept.ready_building(&rules), Some(PLANT));
        world.stock(YARD_ID, POST);
        world.step(&[place(P0, POST, (6, 4))]);
        let placed: Vec<_> = world
            .buildings()
            .iter()
            .map(|b| (b.id, b.owner, b.kind, b.origin, b.size))
            .collect();
        assert_eq!(
            placed,
            [
                (BuildingId(0), P0, YARD, (2, 2), (3, 3)),
                (BuildingId(1), P0, YARD, (0, 7), (3, 3)),
                (BuildingId(2), P0, PLANT, (6, 2), (2, 2)),
                (BuildingId(3), P0, POST, (6, 4), (1, 1)),
            ]
        );
        for (x, y) in [(6, 2), (7, 3), (6, 4), (2, 2), (4, 4)] {
            assert!(world.map().is_blocked(x, y), "({x}, {y})");
            assert!(!world.map().is_passable(x, y));
        }
        assert!(!world.map().is_blocked(7, 4) && !world.map().is_blocked(8, 2));
        assert_eq!(world.building_at(7, 3).map(|b| b.id), Some(BuildingId(2)));
        assert_eq!(world.building_at(7, 4), None);
        assert_eq!(
            world.building(BuildingId(3)).map(|b| b.origin),
            Some((6, 4))
        );
        assert_eq!(world.building(BuildingId(4)), None);
    }

    #[test]
    fn move_targets_on_buildings_are_refused() {
        let mut world = base_world(12, 10);
        let id = world.spawn_with_speed(FxVec::tile_center(8, 8), Fx::ONE);
        world.step(&[move_to(P0, &[id], FxVec::tile_center(3, 3))]);
        assert_eq!(world.unit(id).unwrap().target, None);
    }

    #[test]
    fn only_the_owner_can_order_a_unit() {
        let mut world = base_world(12, 10);
        let mine = world.spawn_with_speed(FxVec::tile_center(8, 8), Fx::ONE);
        let theirs = world.spawn_with_speed(FxVec::tile_center(9, 8), Fx::ONE);
        world.unit_mut(theirs).expect("spawned").owner = P1;
        let target = FxVec::tile_center(10, 6);
        world.step(&[move_to(P0, &[mine, theirs], target)]);
        assert_eq!(world.unit(mine).unwrap().target, Some(target));
        assert_eq!(world.unit(theirs).unwrap().target, None);
        world.step(&[move_to(P1, &[mine, theirs], FxVec::tile_center(6, 8))]);
        assert_eq!(world.unit(mine).unwrap().target, Some(target));
        assert!(world.unit(theirs).unwrap().target.is_some());
    }

    #[test]
    fn a_unit_on_its_way_walks_around_a_new_building() {
        // The yard at (2..5, 2..5); the unit walks along row 6 from west to east.
        let mut world = base_world(20, 12);
        let id = world.spawn_with_speed(FxVec::tile_center(0, 6), Fx::from_ratio(1, 4));
        let target = FxVec::tile_center(18, 6);
        world.step(&[move_to(P0, &[id], target)]);
        assert_eq!(world.unit(id).unwrap().path, [target], "straight line");
        // A 2×2 plant across its line, touching the yard's south-east corner.
        world.stock(YARD_ID, PLANT);
        world.step(&[place(P0, PLANT, (5, 5))]);
        assert_eq!(world.buildings().len(), 2);
        run_until_idle(&mut world, 400);
        assert_eq!(world.unit(id).unwrap().pos, target);
    }

    #[test]
    fn new_orders_path_around_buildings() {
        let mut world = base_world(20, 12);
        let id = world.spawn_with_speed(FxVec::tile_center(1, 8), Fx::from_ratio(1, 3));
        // A wall of posts south of the yard, down to the map's bottom edge but one row:
        // the only way east is through the gap at y = 11.
        for y in 5..11 {
            world.stock(YARD_ID, POST);
            world.step(&[place(P0, POST, (4, y))]);
        }
        assert_eq!(world.buildings().len(), 7);
        let target = FxVec::tile_center(8, 8);
        world.step(&[move_to(P0, &[id], target)]);
        let path = world.unit(id).unwrap().path.clone();
        assert!(path.len() > 1, "{path:?}");
        assert!(path.iter().any(|p| p.tile().1 == 11), "{path:?}");
        run_until_idle(&mut world, 400);
        assert_eq!(world.unit(id).unwrap().pos, target);
    }

    #[test]
    fn a_target_covered_by_a_building_ends_next_to_it() {
        let mut world = base_world(16, 10);
        let id = world.spawn_with_speed(FxVec::tile_center(12, 8), Fx::from_ratio(1, 3));
        // The order and then, in the same tick, a building on its target.
        world.stock(YARD_ID, POST);
        world.step(&[
            move_to(P0, &[id], FxVec::tile_center(6, 3)),
            place(P0, POST, (6, 3)),
        ]);
        assert!(world.map().is_blocked(6, 3));
        run_until_idle(&mut world, 400);
        let (x, y) = world.unit(id).unwrap().pos.tile();
        assert!((x - 6).abs() <= 1 && (y - 3).abs() <= 1, "({x}, {y})");
        assert_ne!((x, y), (6, 3));
    }

    /// A long search on a 128-tile map split by a wall, so it pauses for the node budget,
    /// with a rock patch and a yard far from the route.
    fn paused_search_world() -> (World, UnitId) {
        let mut map = Map::new(128, 128);
        for y in 0..127 {
            map.set_terrain(64, y, Terrain::Mountain);
        }
        for y in 100..110 {
            for x in 10..20 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        let mut world = World::new(rules(), map, 1);
        world.spawn_building(P0, YARD, (10, 100)).expect("rock");
        let id = world.spawn_with_speed(FxVec::tile_center(2, 2), Fx::ONE);
        (world, id)
    }

    #[test]
    fn placing_a_building_restarts_a_paused_search() {
        let order = move_to(P0, &[UnitId(0)], FxVec::tile_center(126, 2));
        let (mut world, id) = paused_search_world();
        world.step(core::slice::from_ref(&order));
        assert!(world.unit(id).unwrap().path.is_empty(), "search paused");
        let before = world.path_queue().collect::<Vec<_>>();
        assert_eq!(before, [id]);
        world.stock(YARD_ID, POST);
        world.step(&[place(P0, POST, (14, 100))]);
        assert_eq!(world.buildings().len(), 2);
        while world.unit(id).unwrap().path.is_empty() {
            world.step(&[]);
        }

        // The same as a world that had the building from the start.
        let (mut reference, _) = paused_search_world();
        reference.spawn_building(P0, POST, (14, 100)).expect("rock");
        reference.step(&[order]);
        while reference.unit(id).unwrap().path.is_empty() {
            reference.step(&[]);
        }
        assert_eq!(
            world.unit(id).unwrap().path,
            reference.unit(id).unwrap().path
        );
    }
}

/// Walls (M3-17): placing and paying, reach, paths, attacks and defeat.
#[cfg(test)]
mod wall_tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::base::production::Item;
    use crate::command::{Command, Order};
    use crate::fx::FxVec;
    use crate::map::Terrain;
    use crate::outcome::Standing;
    use crate::rules::UnitKind;
    use crate::rules::tests::{WALL, with_wall};
    use crate::world::{UnitId, World};

    const P0: PlayerId = PlayerId(0);
    const P1: PlayerId = PlayerId(1);
    const YARD: BuildingKind = BuildingKind(0);
    const PLANT: BuildingKind = BuildingKind(1);
    const POST: BuildingKind = BuildingKind(2);
    const GUN: UnitKind = UnitKind(0);
    const HARVESTER: UnitKind = UnitKind(1);

    /// A rock world with the wall rules.
    fn world(width: i32, height: i32) -> World {
        let mut map = Map::new(width, height);
        for y in 0..height {
            for x in 0..width {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        World::new(with_wall(), map, 1)
    }

    fn wall(owner: PlayerId, origin: (i32, i32)) -> Command {
        Command::PlaceBuilding {
            owner,
            kind: WALL,
            origin,
        }
    }

    fn walls_at(world: &World) -> Vec<(i32, i32)> {
        (world.buildings().iter())
            .filter(|b| b.kind == WALL)
            .map(|b| b.origin)
            .collect()
    }

    #[test]
    fn a_wall_is_placed_at_once_and_paid_when_placed() {
        let mut world = world(16, 10);
        world.spawn_building(P0, YARD, (2, 2)).expect("rock");
        world.set_credits(P0, 50);
        world.set_credits(P1, 500);
        // Walls are never queued.
        world.step(&[Command::Queue {
            player: P0,
            producer: BuildingId(0),
            item: Item::Building(WALL),
        }]);
        assert!(world.buildings()[0].production.queue.is_empty());
        // A refused site costs nothing.
        world.step(&[wall(P0, (3, 3)), wall(P0, (15, 9))]);
        assert_eq!(world.credits(P0), 50);
        // 20 credits each: the third has too little left, and without a yard nothing.
        world.step(&[wall(P0, (6, 3)), wall(P0, (6, 4)), wall(P0, (6, 5))]);
        assert_eq!(walls_at(&world), [(6, 3), (6, 4)]);
        assert_eq!(world.credits(P0), 10);
        world.step(&[wall(P1, (7, 3))]);
        assert_eq!(world.credits(P1), 500, "player 1 has no yard");
        assert_eq!(walls_at(&world), [(6, 3), (6, 4)]);
        // A wall blocks its tile.
        assert!(world.map().is_blocked(6, 3) && !world.map().is_passable(6, 4));
    }

    #[test]
    fn a_line_of_walls_runs_out_from_the_base_but_carries_no_base() {
        let mut world = world(24, 10);
        world.spawn_building(P0, YARD, (2, 2)).expect("rock");
        world.set_credits(P0, 1000);
        // The yard ends at x = 4: a line from x = 6 to 16, applied in order, each segment
        // within reach of the one before.
        let line: Vec<Command> = (6..=16).map(|x| wall(P0, (x, 3))).collect();
        assert_eq!(world.can_place(P0, WALL, (16, 3)), Err(PlaceError::TooFar));
        world.step(&line);
        assert_eq!(walls_at(&world).len(), 11);
        assert_eq!(world.credits(P0), 1000 - 11 * 20);
        assert_eq!(world.can_place(P0, WALL, (19, 3)), Ok(()));
        // Other buildings still need the base itself.
        assert_eq!(world.can_place(P0, POST, (18, 3)), Err(PlaceError::TooFar));
        assert_eq!(world.can_place(P0, PLANT, (12, 5)), Err(PlaceError::TooFar));
        assert_eq!(world.can_place(P0, POST, (7, 4)), Ok(()));
    }

    /// Walls of player 0 down column 10 from row 1 to the bottom edge: the only way past is
    /// row 0. A post of player 0 east of them.
    fn walled_world() -> World {
        let mut world = world(20, 12);
        for y in 1..12 {
            world.spawn_building(P0, WALL, (10, y)).expect("rock");
        }
        world.spawn_building(P0, POST, (15, 8)).expect("rock");
        world
    }

    fn attack(units: &[UnitId], target: Target) -> Command {
        Command::Order {
            player: P1,
            units: units.to_vec(),
            order: Order::Attack(target),
            queue: false,
        }
    }

    #[test]
    fn units_go_around_walls_and_through_a_gap_shot_in_them() {
        let mut world = walled_world();
        let gun = world.spawn_unit(P1, GUN, FxVec::tile_center(8, 8));
        // A spotter: player 1 sees the post.
        world.spawn_unit(P1, HARVESTER, FxVec::tile_center(16, 5));
        let post = world.building_at(15, 8).expect("the post").id;
        assert!(world.sees(P1, Target::Building(post)));

        // The post is out of reach behind the walls: the gun drives round by row 0.
        world.step(&[attack(&[gun], Target::Building(post))]);
        let mut top = i32::MAX;
        for _ in 0..3000 {
            if world.building(post).is_none() {
                break;
            }
            top = top.min(world.unit(gun).expect("alive").pos.tile().1);
            world.step(&[]);
        }
        assert!(world.building(post).is_none(), "the post was destroyed");
        assert_eq!(top, 0, "the way round");
        // Walls alone keep no one in the game.
        assert!(!walls_at(&world).is_empty());
        assert!(matches!(world.standing(P0), Standing::Defeated { .. }));

        // Ordered to, the gun shoots a segment; its tile opens.
        let segment = world.building_at(10, 8).expect("a wall").id;
        world.step(&[attack(&[gun], Target::Building(segment))]);
        for _ in 0..3000 {
            if world.building(segment).is_none() {
                break;
            }
            world.step(&[]);
        }
        assert!(world.building(segment).is_none());
        assert!(world.map().is_passable(10, 8));

        // Back west through the gap, not round by row 0.
        let goal = FxVec::tile_center(4, 8);
        world.step(&[Command::move_to(P1, alloc::vec![gun], goal)]);
        for _ in 0..600 {
            let unit = world.unit(gun).expect("alive");
            assert!(unit.pos.tile().1 >= 4, "{:?}", unit.pos);
            if unit.pos == goal {
                break;
            }
            world.step(&[]);
        }
        assert_eq!(world.unit(gun).expect("alive").pos, goal);
    }

    #[test]
    fn armed_units_take_on_walls_last() {
        let mut world = walled_world();
        // In range of the post, and nearer still to the walls.
        let gun = world.spawn_unit(P1, GUN, FxVec::tile_center(12, 7));
        world.step(&[]);
        let post = world.building_at(15, 8).expect("the post").id;
        assert_eq!(
            world.unit(gun).expect("alive").aim,
            Some(Target::Building(post))
        );
        // With the post gone, the nearest wall.
        while world.building(post).is_some() {
            world.step(&[]);
        }
        world.step(&[]);
        let aim = world.unit(gun).expect("alive").aim;
        let Some(Target::Building(id)) = aim else {
            panic!("{aim:?}");
        };
        assert_eq!(world.building(id).map(|b| b.kind), Some(WALL));
    }
}
