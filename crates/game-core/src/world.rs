//! The simulation state and its fixed-tick update.

use alloc::vec::Vec;

use crate::command::Command;
use crate::fx::{Fx, FxVec};
use crate::map::Map;
use crate::rng::Rng;

/// Simulation ticks per second of game time at 1× speed. Game speed changes how many ticks run
/// per real second, never what a tick does.
pub const TICKS_PER_SECOND: u32 = 20;

/// Identifies a unit for the lifetime of a world. Ids are assigned in increasing order and never
/// reused, so sorting by id is a stable, platform-independent iteration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnitId(pub u32);

/// A mobile unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    /// Stable identity.
    pub id: UnitId,
    /// Current position in tile units. Always on a passable tile.
    pub pos: FxVec,
    /// Position at the start of the most recent step; the client interpolates from here to
    /// `pos` between ticks. Equals `pos` before the first step.
    pub prev_pos: FxVec,
    /// Where the unit is heading, or `None` when idle.
    pub target: Option<FxVec>,
    /// Maximum distance moved per tick, in tiles. Non-negative.
    pub speed: Fx,
}

/// The whole simulation state.
///
/// Mutated only by [`World::step`] once play has started. Everything here is deterministic and
/// is covered by [`World::checksum`].
#[derive(Clone, Debug)]
pub struct World {
    tick: u64,
    map: Map,
    #[expect(
        dead_code,
        reason = "drawn by step (M1-06) and hashed by checksum (M1-07)"
    )]
    rng: Rng,
    /// Sorted by id; ids increase monotonically, so pushing keeps it sorted.
    units: Vec<Unit>,
    next_unit_id: u32,
}

impl World {
    /// Creates a world at tick 0 on `map`, with the simulation's random generator seeded from
    /// `seed`. Every peer must use the same map and seed.
    #[must_use]
    pub fn new(map: Map, seed: u64) -> World {
        World {
            tick: 0,
            map,
            rng: Rng::new(seed),
            units: Vec::new(),
            next_unit_id: 0,
        }
    }

    /// Places a new idle unit at `pos` during scenario setup and returns its id.
    ///
    /// Setup is part of the world's initial state, so every peer must perform the same spawns
    /// in the same order. Units appearing during play come from rules inside [`World::step`].
    ///
    /// # Panics
    /// If the world has already stepped, if `pos` is not on a passable tile, or if `speed` is
    /// negative.
    pub fn spawn_unit(&mut self, pos: FxVec, speed: Fx) -> UnitId {
        assert_eq!(
            self.tick, 0,
            "spawn_unit is for setup before the first step"
        );
        let (tx, ty) = pos.tile();
        assert!(
            self.map.is_passable(tx, ty),
            "spawn_unit on impassable tile ({tx}, {ty})"
        );
        assert!(speed >= Fx::ZERO, "spawn_unit with negative speed {speed}");
        let id = UnitId(self.next_unit_id);
        self.next_unit_id += 1;
        self.units.push(Unit {
            id,
            pos,
            prev_pos: pos,
            target: None,
            speed,
        });
        id
    }

    /// Number of completed steps. Tick `n` covers game time `[n, n + 1) / TICKS_PER_SECOND` s.
    #[must_use]
    pub const fn tick(&self) -> u64 {
        self.tick
    }

    /// The map.
    #[must_use]
    pub const fn map(&self) -> &Map {
        &self.map
    }

    /// All units, sorted by id.
    #[must_use]
    pub fn units(&self) -> &[Unit] {
        &self.units
    }

    /// The unit with `id`, if it exists.
    #[must_use]
    pub fn unit(&self, id: UnitId) -> Option<&Unit> {
        self.units
            .binary_search_by_key(&id, |unit| unit.id)
            .ok()
            .map(|i| &self.units[i])
    }

    /// Advances the simulation by exactly one tick.
    ///
    /// 1. Applies `commands` in slice order. The caller supplies them in a canonical order that
    ///    is identical on every peer. A `Move` sets the target of each listed unit that exists.
    /// 2. Moves every unit with a target, in id order: `prev_pos` takes the old position, then the
    ///    unit advances up to `speed` toward its target and becomes idle on arrival. A unit never
    ///    enters an impassable tile: a move that would is cut short so the unit stays on its last
    ///    passable tile, and the unit becomes idle.
    /// 3. Increments [`World::tick`].
    pub fn step(&mut self, commands: &[Command]) {
        let _ = commands;
        todo!("M1-06")
    }

    /// A 64-bit FNV-1a hash of all simulation state: tick, generator state, map layers and every
    /// unit field, fed in a fixed order with integers as little-endian bytes.
    ///
    /// Equal on every platform for equal states; any state change changes it with overwhelming
    /// probability. Peers compare it to detect desyncs. New state must be added here.
    #[must_use]
    pub fn checksum(&self) -> u64 {
        todo!("M1-07")
    }
}
