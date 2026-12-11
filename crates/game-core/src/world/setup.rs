//! Scenario setup: the units, buildings and credits a world starts with, before its first step.

use alloc::vec::Vec;

use super::{Unit, UnitId, World};
use crate::base::building::{self, BuildingId, PlaceError};
use crate::base::economy::Harvest;
use crate::fx::{Fx, FxVec};
use crate::rules::{BuildingKind, PlayerId, UnitKind};

impl World {
    /// Places a new idle `kind` unit of `owner` at `pos` during scenario setup and returns its
    /// id. Its speed comes from the unit type.
    ///
    /// Setup is part of the world's initial state, so every peer must perform the same spawns
    /// in the same order. Units appearing during play come from rules inside [`World::step`].
    ///
    /// # Panics
    /// If the world has already stepped, if `pos` is not on a passable tile, or if `kind` is
    /// not in the rules.
    pub fn spawn_unit(&mut self, owner: PlayerId, kind: UnitKind, pos: FxVec) -> UnitId {
        assert_eq!(
            self.tick, 0,
            "spawn_unit is for setup before the first step"
        );
        let (tx, ty) = pos.tile();
        assert!(
            self.map.is_passable(tx, ty),
            "spawn_unit on impassable tile ({tx}, {ty})"
        );
        assert!(
            self.rules.unit(kind).is_some(),
            "spawn_unit with unknown kind {kind:?}"
        );
        let id = self.add_unit(owner, kind, pos);
        self.join(owner);
        self.update_vision();
        id
    }

    /// Adds an idle `kind` unit of `owner` at `pos`, with its type's speed and health.
    ///
    /// # Panics
    /// If `kind` is not in the rules.
    #[expect(
        clippy::expect_used,
        reason = "callers pass kinds from the rules: spawn_unit checks, and validated recipes \
                  only make unit types that exist"
    )]
    pub(crate) fn add_unit(&mut self, owner: PlayerId, kind: UnitKind, pos: FxVec) -> UnitId {
        let ty = self
            .rules
            .unit(kind)
            .expect("the unit kind is in the rules");
        let (speed, harvest, health) = (ty.speed, ty.harvester.map(|_| Harvest::NEW), ty.health);
        let id = UnitId(self.next_unit_id);
        self.next_unit_id += 1;
        self.units.push(Unit {
            id,
            owner,
            kind,
            pos,
            prev_pos: pos,
            target: None,
            path: Vec::new(),
            speed,
            arrive_radius: Fx::ZERO,
            stall: 0,
            harvest,
            order: None,
            queue: Vec::new(),
            health,
            cooldown: 0,
            aim: None,
        });
        id
    }

    /// Sets `player`'s credits during scenario setup (starting money).
    ///
    /// # Panics
    /// If the world has already stepped.
    pub fn set_credits(&mut self, player: PlayerId, credits: u32) {
        assert_eq!(
            self.tick, 0,
            "set_credits is for setup before the first step"
        );
        *self.credits_mut(player) = credits;
    }

    /// Places a complete `kind` building of `owner` with its north-west tile at `origin`
    /// during scenario setup (a starting construction yard), and returns its id. Checks every
    /// placement rule except nearness to the owner's base ([`World::can_place`]).
    ///
    /// # Errors
    /// The broken placement rule; the world is unchanged then.
    ///
    /// # Panics
    /// If the world has already stepped.
    pub fn spawn_building(
        &mut self,
        owner: PlayerId,
        kind: BuildingKind,
        origin: (i32, i32),
    ) -> Result<BuildingId, PlaceError> {
        assert_eq!(
            self.tick, 0,
            "spawn_building is for setup before the first step"
        );
        let placed = self.place(owner, kind, origin, false);
        if placed.is_ok() {
            self.join(owner);
        }
        self.update_vision();
        placed
    }

    /// Whether `owner` may place a `kind` building with its north-west tile at `origin` now,
    /// or which rule forbids it (see [`building`]). A [`Command::PlaceBuilding`](crate::Command::PlaceBuilding) runs the
    /// same check when it executes, against the state of that moment.
    ///
    /// # Errors
    /// The first placement rule that fails.
    pub fn can_place(
        &self,
        owner: PlayerId,
        kind: BuildingKind,
        origin: (i32, i32),
    ) -> Result<(), PlaceError> {
        building::check_placement(
            &self.rules,
            &self.map,
            &self.units,
            &self.buildings,
            owner,
            kind,
            origin,
            true,
        )
        .map(|_| ())
    }

    /// Spawns a unit of kind 0 for player 0 with `speed` instead of its type's: for tests of
    /// movement at many speeds.
    #[cfg(test)]
    pub(crate) fn spawn_with_speed(&mut self, pos: FxVec, speed: Fx) -> UnitId {
        assert!(speed >= Fx::ZERO);
        let id = self.spawn_unit(PlayerId(0), UnitKind(0), pos);
        self.unit_mut(id).expect("spawned").speed = speed;
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{Map, Terrain};
    use crate::rules::tests::rules;
    use crate::world::tests::centre;

    /// A 12×12 sand map with rock on the north-west 8×8 corner, where buildings may stand.
    fn rock_corner() -> World {
        let mut map = Map::new(12, 12);
        for (x, y) in (0..8).flat_map(|x| (0..8).map(move |y| (x, y))) {
            map.set_terrain(x, y, Terrain::Rock);
        }
        World::new(rules(), map, 1)
    }

    #[test]
    fn spawned_units_take_their_types_values_and_ids_in_order() {
        let mut world = rock_corner();
        let a = world.spawn_unit(PlayerId(0), UnitKind(0), centre(9, 9));
        let b = world.spawn_unit(PlayerId(1), UnitKind(1), centre(10, 9));
        assert_eq!((a, b), (UnitId(0), UnitId(1)));
        for (id, kind) in [(a, UnitKind(0)), (b, UnitKind(1))] {
            let unit = world.unit(id).expect("spawned");
            let ty = world.rules().unit(kind).expect("in the rules");
            assert_eq!((unit.speed, unit.health), (ty.speed, ty.health));
            assert_eq!(unit.harvest.is_some(), ty.harvester.is_some());
            assert_eq!((unit.target, unit.order), (None, None));
        }
    }

    #[test]
    fn a_setup_building_needs_no_base_but_a_placed_one_does() {
        let mut world = rock_corner();
        assert_eq!(
            world.can_place(PlayerId(0), BuildingKind(2), (6, 6)),
            Err(PlaceError::TooFar)
        );
        let id = world
            .spawn_building(PlayerId(0), BuildingKind(2), (6, 6))
            .expect("on rock");
        assert_eq!(world.building(id).map(|b| b.origin), Some((6, 6)));
        assert!(!world.map().is_passable(6, 6));
        assert_eq!(
            world.can_place(PlayerId(0), BuildingKind(2), (4, 6)),
            Ok(())
        );
    }

    #[test]
    fn a_failed_setup_placement_leaves_the_world_unchanged() {
        let mut world = rock_corner();
        let before = world.checksum();
        assert_eq!(
            world.spawn_building(PlayerId(0), BuildingKind(2), (10, 10)),
            Err(PlaceError::NotBuildable)
        );
        assert_eq!(world.checksum(), before);
        assert!(world.buildings().is_empty());
    }

    #[test]
    fn starting_credits_are_set_per_player() {
        let mut world = rock_corner();
        world.set_credits(PlayerId(2), 750);
        assert_eq!(world.credits(PlayerId(2)), 750);
        assert_eq!(world.credits(PlayerId(0)), 0);
        assert_eq!(world.credits(PlayerId(9)), 0);
    }

    #[test]
    #[should_panic(expected = "set_credits is for setup before the first step")]
    fn setup_ends_with_the_first_step() {
        let mut world = rock_corner();
        world.step(&[]);
        world.set_credits(PlayerId(0), 1);
    }
}
