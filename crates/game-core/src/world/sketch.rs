//! Trying building layouts during setup without the cost of a real world's upkeep
//! ([`Sketch`]).

use alloc::vec::Vec;

use super::World;
use crate::base::building::{BuildingId, Footprint, PlaceError};
use crate::outcome::Standing;
use crate::rules::{BuildingKind, PlayerId};

/// A copy of a world before its first step, for trying where buildings fit: a setup that
/// weighs many layouts builds each on a sketch and keeps only its choice, which it then builds
/// on the real world.
///
/// Buildings put up on a sketch take their tiles as on the world, so the placement rules
/// ([`World::can_place`]) and the map see them; but the sketch's pathfinder regions and
/// player vision stay as they were when it was made. Refreshing both after every building
/// costs a pass over the whole map, which made trying layouts on large maps slow. Anything
/// that reads regions or vision ([`World::vision`], the AI's gathering points) must therefore
/// not be asked of [`Sketch::world`]; tile and building queries, and
/// [`Ai::find_site`](crate::Ai::find_site), may.
///
/// A sketch can go back to an earlier state ([`Sketch::mark`], [`Sketch::rewind`]), so one
/// sketch serves many trials: copying a 512 × 512 world for each took longer than the trial.
#[derive(Clone, Debug)]
pub struct Sketch {
    world: World,
}

/// A state of a [`Sketch`] to [rewind](Sketch::rewind) to: what putting up buildings changes
/// besides their tiles.
#[derive(Clone, Debug)]
pub struct Mark {
    /// How many buildings stood.
    buildings: usize,
    /// The id the next building would get.
    next_building_id: u32,
    /// Who was in the game.
    standings: Vec<Standing>,
}

impl Sketch {
    /// A sketch of `world` as it stands.
    ///
    /// # Panics
    /// If the world has already stepped: layouts are tried during setup.
    #[must_use]
    pub fn new(world: &World) -> Sketch {
        assert_eq!(world.tick, 0, "a sketch is for setup before the first step");
        Sketch {
            world: world.clone(),
        }
    }

    /// The sketched world: its map, buildings and placement rules, but stale regions and
    /// vision (see [`Sketch`]).
    #[must_use]
    pub fn world(&self) -> &World {
        &self.world
    }

    /// [`World::spawn_building`] on the sketch: the same rules and the same ids, without
    /// refreshing regions and vision.
    ///
    /// # Errors
    /// The broken placement rule; the sketch is unchanged then.
    pub fn spawn_building(
        &mut self,
        owner: PlayerId,
        kind: BuildingKind,
        origin: (i32, i32),
    ) -> Result<BuildingId, PlaceError> {
        let placed = self.world.put(owner, kind, origin, false);
        if placed.is_ok() {
            self.world.join(owner);
        }
        placed
    }

    /// The sketch's state now, to come back to with [`Sketch::rewind`].
    #[must_use]
    pub fn mark(&self) -> Mark {
        Mark {
            buildings: self.world.buildings.len(),
            next_building_id: self.world.next_building_id,
            standings: self.world.standings.clone(),
        }
    }

    /// Takes down every building put up since `mark` was made, so the sketch is as it was then.
    ///
    /// # Panics
    /// If `mark` is of a later state than the sketch's (a sketch already rewound past it).
    pub fn rewind(&mut self, mark: &Mark) {
        assert!(
            mark.buildings <= self.world.buildings.len(),
            "rewinding a sketch to a state it has not been in"
        );
        for b in self.world.buildings.drain(mark.buildings..) {
            // Building tiles were free when it went up (a rule of placement).
            for (x, y) in Footprint::new(b.origin, b.size).tiles() {
                self.world.map.set_blocked(x, y, false);
            }
        }
        self.world.next_building_id = mark.next_building_id;
        self.world.standings.clone_from(&mark.standings);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{Map, Terrain};
    use crate::rules::tests::rules;

    /// A 12×12 rock map.
    fn rock() -> World {
        let mut map = Map::new(12, 12);
        for (x, y) in (0..12).flat_map(|x| (0..12).map(move |y| (x, y))) {
            map.set_terrain(x, y, Terrain::Rock);
        }
        World::new(rules(), map, 0)
    }

    #[test]
    fn a_sketched_building_takes_its_tiles_and_id_as_on_the_world() {
        let mut world = rock();
        let mut sketch = Sketch::new(&world);
        let sketched = sketch.spawn_building(PlayerId(0), BuildingKind(0), (2, 2));
        let built = world.spawn_building(PlayerId(0), BuildingKind(0), (2, 2));
        assert_eq!(sketched, built);
        assert_eq!(sketch.world().buildings(), world.buildings());
        assert_eq!(sketch.world().map(), world.map());
        assert_eq!(
            sketch.spawn_building(PlayerId(1), BuildingKind(0), (2, 2)),
            Err(PlaceError::Building)
        );
        assert_eq!(
            sketch.world().buildings().len(),
            1,
            "unchanged by a refusal"
        );
    }

    #[test]
    fn a_rewound_sketch_is_as_it_was_at_the_mark() {
        let world = rock();
        let mut sketch = Sketch::new(&world);
        let start = sketch.mark();
        sketch
            .spawn_building(PlayerId(0), BuildingKind(0), (2, 2))
            .unwrap();
        let one = sketch.mark();
        let before = sketch.world().clone();
        let second = sketch.spawn_building(PlayerId(1), BuildingKind(0), (6, 6));
        sketch.rewind(&one);
        assert_eq!(sketch.world().checksum(), before.checksum());
        assert_eq!(
            sketch.spawn_building(PlayerId(1), BuildingKind(0), (6, 6)),
            second,
            "the same id again"
        );
        sketch.rewind(&start);
        assert_eq!(sketch.world().checksum(), world.checksum());
        assert_eq!(sketch.world().map(), world.map());
        assert_eq!(
            sketch.world().standing(PlayerId(0)),
            world.standing(PlayerId(0))
        );
    }

    #[test]
    fn the_sketch_leaves_the_world_it_copied_alone() {
        let world = rock();
        let mut sketch = Sketch::new(&world);
        sketch
            .spawn_building(PlayerId(0), BuildingKind(0), (2, 2))
            .unwrap();
        assert!(world.buildings().is_empty());
        assert!(!world.map().is_blocked(2, 2));
    }
}
