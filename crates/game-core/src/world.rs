//! The simulation state and its fixed-tick update.

use alloc::vec::Vec;
use core::cmp::Ordering;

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
    /// Position at the start of the most recent step, for every unit whether it moved or not;
    /// the client interpolates from here to `pos` between ticks, so a unit that did not move
    /// during the last step is drawn standing still. Equals `pos` before the first step.
    pub prev_pos: FxVec,
    /// Where the unit is heading, or `None` when idle. Always on a passable tile.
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
    /// 1. Sets every unit's `prev_pos` to its `pos`, idle units included.
    /// 2. Applies `commands` in slice order. The caller supplies them in a canonical order that
    ///    is identical on every peer. A `Move` whose target is on an impassable or off-map tile
    ///    is ignored as a whole, so the listed units keep their current orders; otherwise it
    ///    sets the target of each listed unit that exists, replacing any earlier target.
    /// 3. Moves every unit with a target, in id order, by [`FxVec::step_towards`] with its
    ///    `speed`; a unit that lands exactly on its target becomes idle. A unit with zero speed
    ///    keeps its target without moving, unless it already stands on it.
    /// 4. Increments [`World::tick`].
    ///
    /// # Blocked moves
    /// A unit never enters an impassable tile ([`Map::is_passable`]: mountains and cliffs) or
    /// leaves the map. Ramps are passable, so units climb plateaus only by ramps. Each tick's straight move is
    /// checked against every tile it crosses, however long it is. A move that would enter a
    /// blocked tile is cut short where it reaches that tile, rounded back into the last
    /// passable tile (so the unit stands within one raw unit of the obstacle), and the unit
    /// becomes idle. A move through the exact corner where four tiles meet touches all of them:
    /// it is blocked if either tile beside the diagonal step is impassable, so units never
    /// clip a mountain's corner or squeeze between diagonally touching mountains.
    pub fn step(&mut self, commands: &[Command]) {
        for unit in &mut self.units {
            unit.prev_pos = unit.pos;
        }
        for command in commands {
            self.apply(command);
        }
        for unit in &mut self.units {
            advance(&self.map, unit);
        }
        self.tick += 1;
    }

    /// A 64-bit FNV-1a hash of all simulation state.
    ///
    /// Equal on every platform for equal states; any state change changes it with overwhelming
    /// probability. Peers compare it to detect desyncs. Integers are fed as little-endian
    /// bytes and [`Fx`] values as their raw `i32`, in this order:
    ///
    /// 1. The tick (`u64`), then the generator state (`u64`).
    /// 2. The map: width and height (`i32`), the terrain layer row-major (one `u8` discriminant
    ///    per tile), the ore layer row-major (`u16` per tile), then the height layer row-major
    ///    over corners (`u8` per corner).
    /// 3. The next unit id (`u32`), then the unit count (`u64`).
    /// 4. Every unit in id order: id (`u32`), `pos` and `prev_pos` (x then y), `target` (`u8`
    ///    `0` for `None`, or `1` followed by x and y), then `speed`.
    ///
    /// New state must be added here, which intentionally changes every checksum.
    #[must_use]
    pub fn checksum(&self) -> u64 {
        let mut hash = Fnv1a::new();
        hash.u64(self.tick);
        hash.u64(self.rng.state());
        hash_map(&mut hash, &self.map);
        hash.u32(self.next_unit_id);
        hash.u64(self.units.len() as u64);
        for unit in &self.units {
            hash_unit(&mut hash, unit);
        }
        hash.finish()
    }

    /// Applies one command (see [`World::step`]).
    fn apply(&mut self, command: &Command) {
        match command {
            Command::Move { units, target } => {
                let (tx, ty) = target.tile();
                if !self.map.is_passable(tx, ty) {
                    return;
                }
                for &id in units {
                    if let Some(unit) = self.unit_mut(id) {
                        unit.target = Some(*target);
                    }
                }
            }
        }
    }

    fn unit_mut(&mut self, id: UnitId) -> Option<&mut Unit> {
        self.units
            .binary_search_by_key(&id, |unit| unit.id)
            .ok()
            .map(|i| &mut self.units[i])
    }
}

/// Moves `unit` one tick toward its target, if it has one (see [`World::step`]).
fn advance(map: &Map, unit: &mut Unit) {
    let Some(target) = unit.target else {
        return;
    };
    let next = unit.pos.step_towards(target, unit.speed);
    if let Some(stop) = blocked_stop(map, unit.pos, next) {
        unit.pos = stop;
        unit.target = None;
    } else {
        unit.pos = next;
        if next == target {
            unit.target = None;
        }
    }
}

/// Where a straight move from `from` to `to` must stop because it would enter an impassable or
/// off-map tile, or `None` if every tile the segment touches is passable.
///
/// `from` must be on a passable tile, and both points within a few tiles of the map, so every
/// coordinate and product below fits its type with room to spare.
///
/// # Geometry
/// The segment is traced tile by tile in exact integer arithmetic (a grid traversal), so a move
/// of any length is checked against every tile it crosses. It crosses a tile boundary where the
/// line meets it, and enters the tile beyond once it reaches a position that floors to that
/// tile ([`FxVec::tile`]): at the boundary itself when moving in the positive direction, one
/// raw unit past it when moving in the negative direction. If the line meets a column boundary
/// and a row boundary at the same point, it passes through their corner, which counts as
/// touching both tiles beside the diagonal step: the step is open only if those two and the
/// diagonal tile are all passable. This holds for all four diagonal directions alike.
///
/// # Stop point
/// When blocked, the result is the point where the line meets the blocked tile's boundary,
/// rounded toward `from` on each axis and then clamped into the last passable tile. It is on
/// that tile, within one raw unit of the obstacle and of the segment, and never behind `from`
/// on either axis.
pub(crate) fn blocked_stop(map: &Map, from: FxVec, to: FxVec) -> Option<FxVec> {
    let (ax, ay) = (Axis::of(from.x, to.x), Axis::of(from.y, to.y));
    let (x0, y0) = (ax.raw(from.x), ay.raw(from.y));
    let (x1, y1) = (ax.raw(to.x), ay.raw(to.y));
    let (dx, dy) = (x1 - x0, y1 - y0);
    let passable = |tx: i32, ty: i32| map.is_passable(ax.tile(tx), ay.tile(ty));

    let (from_tx, from_ty) = from.tile();
    let (mut tx, mut ty) = (ax.tile(from_tx), ay.tile(from_ty));
    loop {
        // The boundaries ahead: the far edges of the current column and row.
        let bx = (tx + 1) << Fx::FRAC_BITS;
        let by = (ty + 1) << Fx::FRAC_BITS;
        let order = match (x1 >= ax.first(tx + 1), y1 >= ay.first(ty + 1)) {
            (false, false) => return None,
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            // Compares the line parameters `(bx - x0) / dx` and `(by - y0) / dy`.
            (true, true) => {
                (i64::from(bx - x0) * i64::from(dy)).cmp(&(i64::from(by - y0) * i64::from(dx)))
            }
        };
        let (ahead, open) = match order {
            Ordering::Less => ((tx + 1, ty), passable(tx + 1, ty)),
            Ordering::Greater => ((tx, ty + 1), passable(tx, ty + 1)),
            Ordering::Equal => (
                (tx + 1, ty + 1),
                passable(tx + 1, ty) && passable(tx, ty + 1) && passable(tx + 1, ty + 1),
            ),
        };
        if !open {
            let (num, den) = if order == Ordering::Greater {
                (by - y0, dy)
            } else {
                (bx - x0, dx)
            };
            let x = lerp_floor(x0, dx, num, den).clamp(ax.first(tx), ax.first(tx + 1) - 1);
            let y = lerp_floor(y0, dy, num, den).clamp(ay.first(ty), ay.first(ty + 1) - 1);
            return Some(FxVec::new(ax.pos(x), ay.pos(y)));
        }
        (tx, ty) = ahead;
    }
}

/// `start + delta * num / den`, rounded toward `start`, for `0 <= num <= den` and `delta >= 0`.
fn lerp_floor(start: i32, delta: i32, num: i32, den: i32) -> i32 {
    let offset = i64::from(delta) * i64::from(num) / i64::from(den);
    start + i32::try_from(offset).expect("the offset is at most delta")
}

/// One axis of a move, seen in a frame where the move runs in the non-negative direction, so
/// [`blocked_stop`] only has to trace that direction.
///
/// A negative axis is negated: an exact reflection of the line, which maps tile boundaries and
/// corners onto boundaries and corners. Negation turns the raw points `[t·2¹⁶, (t+1)·2¹⁶)` of
/// tile `t` into `(t'·2¹⁶, (t'+1)·2¹⁶]` with `t' = !t`, so in such a frame every tile owns the
/// raw points one higher; [`Axis::first`] accounts for that.
#[derive(Clone, Copy)]
struct Axis {
    negated: bool,
}

impl Axis {
    /// The frame for a move from `from` to `to`.
    fn of(from: Fx, to: Fx) -> Axis {
        Axis { negated: to < from }
    }

    /// A position's raw value in this frame.
    fn raw(self, v: Fx) -> i32 {
        if self.negated { -v.raw() } else { v.raw() }
    }

    /// The position with raw value `raw` in this frame.
    fn pos(self, raw: i32) -> Fx {
        Fx::from_raw(if self.negated { -raw } else { raw })
    }

    /// Maps a tile index to this frame and back.
    fn tile(self, t: i32) -> i32 {
        if self.negated { !t } else { t }
    }

    /// The smallest raw value in this frame that lies in tile `t` of this frame.
    fn first(self, t: i32) -> i32 {
        (t << Fx::FRAC_BITS) + i32::from(self.negated)
    }
}

/// Feeds `map` into `hash` (see [`World::checksum`]).
fn hash_map(hash: &mut Fnv1a, map: &Map) {
    hash.i32(map.width());
    hash.i32(map.height());
    for &terrain in map.terrain_layer() {
        hash.u8(terrain as u8);
    }
    for &ore in map.ore_layer() {
        hash.u16(ore);
    }
    hash.bytes(map.height_layer());
}

/// Feeds `unit` into `hash` (see [`World::checksum`]).
fn hash_unit(hash: &mut Fnv1a, unit: &Unit) {
    hash.u32(unit.id.0);
    hash.fx_vec(unit.pos);
    hash.fx_vec(unit.prev_pos);
    match unit.target {
        None => hash.u8(0),
        Some(target) => {
            hash.u8(1);
            hash.fx_vec(target);
        }
    }
    hash.fx(unit.speed);
}

/// The 64-bit FNV-1a hash of a byte stream, with helpers that feed values as little-endian
/// bytes.
///
/// Written out by hand rather than built on `core::hash::Hash`, whose derived output is not
/// guaranteed to stay the same across Rust versions.
struct Fnv1a(u64);

impl Fnv1a {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    const fn new() -> Fnv1a {
        Fnv1a(Self::OFFSET_BASIS)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(Self::PRIME);
        }
    }

    fn u8(&mut self, value: u8) {
        self.bytes(&[value]);
    }

    fn u16(&mut self, value: u16) {
        self.bytes(&value.to_le_bytes());
    }

    fn u32(&mut self, value: u32) {
        self.bytes(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.bytes(&value.to_le_bytes());
    }

    fn i32(&mut self, value: i32) {
        self.bytes(&value.to_le_bytes());
    }

    fn fx(&mut self, value: Fx) {
        self.i32(value.raw());
    }

    fn fx_vec(&mut self, value: FxVec) {
        self.fx(value.x);
        self.fx(value.y);
    }

    const fn finish(&self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Terrain;
    use alloc::{format, vec};

    // ---------------------------------------------------------------------------------------
    // Helpers
    // ---------------------------------------------------------------------------------------

    /// Raw units per tile, for building positions.
    const TILE: i32 = 1 << Fx::FRAC_BITS;

    fn raw_vec(x: i32, y: i32) -> FxVec {
        FxVec::new(Fx::from_raw(x), Fx::from_raw(y))
    }

    fn centre(tx: i32, ty: i32) -> FxVec {
        FxVec::tile_center(tx, ty)
    }

    /// A `width`×`height` sand map with mountains on the listed tiles.
    fn map_with_mountains(width: i32, height: i32, mountains: &[(i32, i32)]) -> Map {
        let mut map = Map::new(width, height);
        for &(x, y) in mountains {
            map.set_terrain(x, y, Terrain::Mountain);
        }
        map
    }

    fn move_to(units: &[UnitId], target: FxVec) -> Command {
        Command::Move {
            units: units.to_vec(),
            target,
        }
    }

    fn unit(world: &World, id: UnitId) -> &Unit {
        world.unit(id).expect("unit exists")
    }

    /// Steps until `id` is idle and returns the number of steps taken; panics past `limit`.
    fn run_until_idle(world: &mut World, id: UnitId, limit: u64) -> u64 {
        for steps in 0..=limit {
            if unit(world, id).target.is_none() {
                return steps;
            }
            world.step(&[]);
        }
        panic!("unit {id:?} still moving after {limit} steps");
    }

    /// Spawns a unit at `from` on `map`, orders it to `to` and runs until it is idle.
    fn travel(map: Map, from: FxVec, to: FxVec, speed: Fx) -> Unit {
        let mut world = World::new(map, 0);
        let id = world.spawn_unit(from, speed);
        world.step(&[move_to(&[id], to)]);
        run_until_idle(&mut world, id, 1000);
        unit(&world, id).clone()
    }

    // ---------------------------------------------------------------------------------------
    // Ticks and commands
    // ---------------------------------------------------------------------------------------

    #[test]
    fn step_increments_the_tick() {
        let mut world = World::new(Map::new(2, 2), 1);
        assert_eq!(world.tick(), 0);
        for expected in 1..=3 {
            world.step(&[]);
            assert_eq!(world.tick(), expected);
        }
    }

    // Zero-speed units below keep their targets, so the effect of each command stays visible.

    #[test]
    fn move_sets_the_target_of_listed_units_only() {
        let mut world = World::new(Map::new(8, 8), 1);
        let a = world.spawn_unit(centre(1, 1), Fx::ZERO);
        let b = world.spawn_unit(centre(2, 1), Fx::ZERO);
        let c = world.spawn_unit(centre(3, 1), Fx::ZERO);
        let target = centre(6, 6);
        world.step(&[move_to(&[c, a], target)]);
        assert_eq!(unit(&world, a).target, Some(target));
        assert_eq!(unit(&world, b).target, None);
        assert_eq!(unit(&world, c).target, Some(target));
    }

    #[test]
    fn later_moves_override_earlier_ones_in_the_same_step() {
        let mut world = World::new(Map::new(8, 8), 1);
        let a = world.spawn_unit(centre(1, 1), Fx::ZERO);
        let b = world.spawn_unit(centre(2, 1), Fx::ZERO);
        world.step(&[move_to(&[a, b], centre(5, 5)), move_to(&[a], centre(6, 2))]);
        assert_eq!(unit(&world, a).target, Some(centre(6, 2)));
        assert_eq!(unit(&world, b).target, Some(centre(5, 5)));

        world.step(&[move_to(&[b], centre(0, 7))]);
        assert_eq!(unit(&world, a).target, Some(centre(6, 2)));
        assert_eq!(unit(&world, b).target, Some(centre(0, 7)));
    }

    #[test]
    fn unknown_ids_and_duplicates_are_harmless() {
        let build = || {
            let mut world = World::new(Map::new(8, 8), 1);
            let a = world.spawn_unit(centre(1, 1), Fx::from_ratio(1, 4));
            let b = world.spawn_unit(centre(2, 1), Fx::from_ratio(1, 4));
            (world, a, b)
        };
        let (mut clean, a, _) = build();
        clean.step(&[move_to(&[a], centre(5, 5))]);

        let (mut noisy, a, b) = build();
        noisy.step(&[move_to(
            &[UnitId(7), a, a, UnitId(u32::MAX), a],
            centre(5, 5),
        )]);
        assert_eq!(noisy.units().len(), 2);
        assert_eq!(unit(&noisy, b).target, None);
        assert_eq!(noisy.units(), clean.units());
        assert_eq!(noisy.checksum(), clean.checksum());
    }

    #[test]
    fn moves_to_impassable_or_off_map_targets_are_ignored() {
        let mut world = World::new(map_with_mountains(4, 4, &[(2, 2)]), 1);
        let id = world.spawn_unit(centre(0, 0), Fx::ZERO);
        let order = centre(3, 3);
        world.step(&[move_to(&[id], order)]);

        let side = 4 * TILE;
        let rejected = [
            centre(2, 2),
            raw_vec(-1, 0),
            raw_vec(0, -1),
            raw_vec(side, 0),
            raw_vec(0, side),
            raw_vec(side - 1, side),
            raw_vec(i32::MIN, i32::MIN),
            raw_vec(i32::MAX, i32::MAX),
        ];
        for target in rejected {
            world.step(&[move_to(&[id], target)]);
            assert_eq!(unit(&world, id).target, Some(order), "{target:?}");
        }

        for target in [raw_vec(0, 0), raw_vec(side - 1, side - 1)] {
            world.step(&[move_to(&[id], target)]);
            assert_eq!(unit(&world, id).target, Some(target), "{target:?}");
        }
    }

    // ---------------------------------------------------------------------------------------
    // Movement
    // ---------------------------------------------------------------------------------------

    #[test]
    fn units_move_at_most_speed_per_tick_and_land_exactly() {
        let mut world = World::new(Map::new(8, 3), 1);
        let speed = Fx::from_ratio(3, 10);
        let start = centre(0, 1);
        let target = centre(5, 1);
        let id = world.spawn_unit(start, speed);

        // 5 tiles at 0.3 tiles per tick: 16 full steps, then the 17th lands on the target.
        world.step(&[move_to(&[id], target)]);
        for k in 1..17 {
            let u = unit(&world, id);
            assert_eq!(u.pos, FxVec::new(start.x + speed * k, start.y), "tick {k}");
            assert_eq!(u.target, Some(target), "tick {k}");
            world.step(&[]);
        }
        assert_eq!(unit(&world, id).pos, target);
        assert_eq!(unit(&world, id).target, None);

        world.step(&[]);
        assert_eq!(unit(&world, id).pos, target);
    }

    #[test]
    fn diagonal_journeys_stay_within_speed_and_land_exactly() {
        let mut world = World::new(Map::new(8, 8), 1);
        let speed = Fx::from_ratio(1, 20);
        let target = centre(4, 3);
        let id = world.spawn_unit(centre(1, 1), speed);

        world.step(&[move_to(&[id], target)]);
        let mut steps = 1;
        loop {
            let u = unit(&world, id);
            assert!((u.pos - u.prev_pos).length() <= speed, "step {steps}");
            if u.target.is_none() {
                break;
            }
            world.step(&[]);
            steps += 1;
        }
        assert_eq!(unit(&world, id).pos, target);
        // |d| = √13 tiles = 236 293 raw units, and every step is within 4 raw units of the
        // speed of 3276 raw units, so the walk takes exactly 73 steps.
        assert_eq!(steps, 73);
    }

    #[test]
    fn a_target_at_the_current_position_is_reached_at_once() {
        for speed in [Fx::ZERO, Fx::from_ratio(1, 4)] {
            let mut world = World::new(Map::new(4, 4), 1);
            let pos = raw_vec(TILE + 12_345, 2 * TILE + 1);
            let id = world.spawn_unit(pos, speed);
            world.step(&[move_to(&[id], pos)]);
            assert_eq!(unit(&world, id).pos, pos, "speed {speed}");
            assert_eq!(unit(&world, id).target, None, "speed {speed}");
        }
    }

    #[test]
    fn zero_speed_units_keep_their_target_without_moving() {
        let mut world = World::new(Map::new(4, 4), 1);
        let id = world.spawn_unit(centre(0, 0), Fx::ZERO);
        world.step(&[move_to(&[id], centre(3, 3))]);
        for _ in 0..10 {
            world.step(&[]);
        }
        assert_eq!(unit(&world, id).pos, centre(0, 0));
        assert_eq!(unit(&world, id).target, Some(centre(3, 3)));
    }

    #[test]
    fn idle_units_are_unaffected() {
        let mut world = World::new(Map::new(6, 6), 1);
        let mover = world.spawn_unit(centre(0, 0), Fx::ONE);
        let idle = world.spawn_unit(centre(2, 3), Fx::ONE);
        let before = unit(&world, idle).clone();
        world.step(&[move_to(&[mover], centre(5, 5))]);
        for _ in 0..10 {
            assert_eq!(unit(&world, idle), &before);
            world.step(&[]);
        }
        assert_eq!(unit(&world, mover).pos, centre(5, 5));
    }

    // ---------------------------------------------------------------------------------------
    // prev_pos
    // ---------------------------------------------------------------------------------------

    #[test]
    fn prev_pos_is_the_position_at_the_start_of_the_step() {
        let mut world = World::new(Map::new(8, 3), 1);
        let id = world.spawn_unit(centre(0, 1), Fx::from_ratio(1, 4));
        assert_eq!(unit(&world, id).prev_pos, centre(0, 1));

        // The order arrives in the same step that first moves the unit.
        world.step(&[move_to(&[id], centre(5, 1))]);
        assert_eq!(unit(&world, id).prev_pos, centre(0, 1));
        for _ in 0..5 {
            let before = unit(&world, id).pos;
            world.step(&[]);
            assert_eq!(unit(&world, id).prev_pos, before);
            assert_ne!(unit(&world, id).pos, before);
        }
    }

    /// Regression test for interpolation jitter: a unit that stopped used to keep the
    /// `prev_pos` of its last move, so the client replayed that move every frame.
    #[test]
    fn prev_pos_catches_up_with_units_that_stopped() {
        let mut world = World::new(map_with_mountains(6, 6, &[(3, 4)]), 1);
        let arriving = world.spawn_unit(centre(0, 0), Fx::ONE);
        let blocked = world.spawn_unit(centre(1, 4), Fx::ONE);
        let idle = world.spawn_unit(centre(5, 0), Fx::ONE);
        world.step(&[
            move_to(&[arriving], centre(2, 0)),
            move_to(&[blocked], centre(5, 4)),
        ]);
        world.step(&[]);

        // Both have just stopped: `arriving` on its target, `blocked` against the mountain.
        for id in [arriving, blocked] {
            let u = unit(&world, id);
            assert_eq!(u.target, None, "{id:?}");
            assert_ne!(u.prev_pos, u.pos, "{id:?}");
        }
        for _ in 0..3 {
            world.step(&[]);
            for id in [arriving, blocked, idle] {
                let u = unit(&world, id);
                assert_eq!(u.prev_pos, u.pos, "{id:?}");
            }
        }
    }

    // ---------------------------------------------------------------------------------------
    // Blocking
    // ---------------------------------------------------------------------------------------

    const DIRECTIONS: [(i32, i32); 8] = [
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
        (-1, 0),
        (-1, -1),
        (0, -1),
        (1, -1),
    ];

    #[test]
    fn blocked_moves_stop_on_the_last_passable_tile_in_every_direction() {
        // From the centre of tile 3, a mountain on tile 3 + 2d stops the unit at the far edge
        // of tile 3 + d: the edge's last raw point moving up, the tile's first one moving down.
        let stop = |d: i32| match d {
            1 => 5 * TILE - 1,
            0 => 3 * TILE + TILE / 2,
            _ => 2 * TILE,
        };
        for (dx, dy) in DIRECTIONS {
            for speed in [Fx::from_ratio(1, 8), Fx::ONE, Fx::from_int(10)] {
                let map = map_with_mountains(7, 7, &[(3 + 2 * dx, 3 + 2 * dy)]);
                let u = travel(map, centre(3, 3), centre(3 + 3 * dx, 3 + 3 * dy), speed);
                let ctx = format!("direction ({dx}, {dy}), speed {speed}");
                assert_eq!(u.pos, raw_vec(stop(dx), stop(dy)), "{ctx}");
                assert_eq!(u.pos.tile(), (3 + dx, 3 + dy), "{ctx}");
                assert_eq!(u.target, None, "{ctx}");
            }
        }
    }

    #[test]
    fn fast_units_cannot_tunnel_through_a_thin_wall() {
        let wall = [(4, 0), (4, 1), (4, 2)];
        for speed in [
            Fx::ONE,
            Fx::from_int(3),
            Fx::from_int(10),
            Fx::from_int(1000),
        ] {
            let east = travel(
                map_with_mountains(9, 3, &wall),
                centre(1, 1),
                centre(7, 1),
                speed,
            );
            assert_eq!(east.pos, raw_vec(4 * TILE - 1, centre(1, 1).y.raw()));

            let west = travel(
                map_with_mountains(9, 3, &wall),
                centre(7, 1),
                centre(1, 1),
                speed,
            );
            assert_eq!(west.pos, raw_vec(5 * TILE, centre(7, 1).y.raw()));

            let slanted = travel(
                map_with_mountains(9, 3, &wall),
                centre(1, 0),
                centre(7, 2),
                speed,
            );
            assert_eq!(slanted.pos.x.raw(), 4 * TILE - 1, "speed {speed}");
            assert_eq!(slanted.pos.tile(), (3, 1), "speed {speed}");
            assert_eq!(slanted.target, None, "speed {speed}");
        }
    }

    #[test]
    fn diagonally_touching_mountains_block_the_gap_between_them() {
        let falling = [(2, 1), (1, 2)];
        let rising = [(1, 1), (2, 2)];
        let cases = [
            (falling, (1, 1), (2, 2), raw_vec(2 * TILE - 1, 2 * TILE - 1)),
            (falling, (2, 2), (1, 1), raw_vec(2 * TILE, 2 * TILE)),
            (rising, (2, 1), (1, 2), raw_vec(2 * TILE, 2 * TILE - 1)),
            (rising, (1, 2), (2, 1), raw_vec(2 * TILE - 1, 2 * TILE)),
        ];
        for (mountains, (fx, fy), (tx, ty), stop) in cases {
            for speed in [Fx::from_ratio(1, 8), Fx::from_int(10)] {
                let map = map_with_mountains(4, 4, &mountains);
                let u = travel(map, centre(fx, fy), centre(tx, ty), speed);
                let ctx = format!("({fx}, {fy}) -> ({tx}, {ty}), speed {speed}");
                assert_eq!(u.pos, stop, "{ctx}");
                assert_eq!(u.pos.tile(), (fx, fy), "{ctx}");
            }
        }
    }

    #[test]
    fn a_single_mountain_beside_a_diagonal_step_blocks_it() {
        // From the centre of (2, 2) diagonally into each neighbouring corner tile, with a
        // mountain on either tile beside the step: the unit stops at the shared corner.
        let corner = |d: i32| if d > 0 { 3 * TILE - 1 } else { 2 * TILE };
        for (dx, dy) in DIRECTIONS
            .into_iter()
            .filter(|&(dx, dy)| dx != 0 && dy != 0)
        {
            for mountain in [(2 + dx, 2), (2, 2 + dy)] {
                for speed in [Fx::from_ratio(1, 8), Fx::from_int(10)] {
                    let map = map_with_mountains(5, 5, &[mountain]);
                    let u = travel(map, centre(2, 2), centre(2 + dx, 2 + dy), speed);
                    let ctx = format!("direction ({dx}, {dy}), mountain {mountain:?}");
                    assert_eq!(u.pos, raw_vec(corner(dx), corner(dy)), "{ctx}");
                }
            }
        }
    }

    #[test]
    fn a_mountain_corner_blocks_moves_through_it_but_not_past_it() {
        let map = || map_with_mountains(4, 4, &[(2, 1)]);
        let fast = Fx::from_int(10);
        let corner = raw_vec(2 * TILE - 1, 2 * TILE - 1);

        // Exactly through the corner of (2, 1), from (1, 1) into (2, 2).
        let through = travel(map(), centre(1, 1), centre(2, 2), fast);
        assert_eq!(through.pos, corner);

        // One raw unit lower, the line crosses the open tile (1, 2) instead.
        let below = raw_vec(TILE + TILE / 2, TILE + TILE / 2 + 1);
        let below_target = raw_vec(2 * TILE + TILE / 2, 2 * TILE + TILE / 2 + 1);
        assert_eq!(travel(map(), below, below_target, fast).pos, below_target);

        // One raw unit higher, it clips the mountain itself.
        let above = raw_vec(TILE + TILE / 2, TILE + TILE / 2 - 1);
        let above_target = raw_vec(2 * TILE + TILE / 2, 2 * TILE + TILE / 2 - 1);
        assert_eq!(travel(map(), above, above_target, fast).pos, corner);
    }

    #[test]
    fn blocked_stop_follows_floor_semantics_at_tile_boundaries() {
        // Tile 1 is the only passable one; its raw x range is TILE..=2 * TILE - 1.
        let map = map_with_mountains(3, 1, &[(0, 0), (2, 0)]);
        let y = TILE / 2;
        let at = |x: i32| raw_vec(x, y);
        let cases = [
            // Eastward: reaching 2 * TILE enters tile 2.
            (at(TILE + 100), at(2 * TILE - 1), None),
            (at(TILE + 100), at(2 * TILE), Some(at(2 * TILE - 1))),
            (at(2 * TILE - 1), at(2 * TILE), Some(at(2 * TILE - 1))),
            // Westward: TILE still floors to tile 1; one raw unit less is tile 0.
            (at(TILE + 100), at(TILE), None),
            (at(TILE + 100), at(TILE - 1), Some(at(TILE))),
            (at(TILE), at(TILE - 1), Some(at(TILE))),
            // Standing still.
            (at(TILE), at(TILE), None),
        ];
        for (from, to, expected) in cases {
            assert_eq!(blocked_stop(&map, from, to), expected, "{from:?} -> {to:?}");
        }
    }

    #[test]
    fn moves_off_the_map_are_blocked_at_its_edge() {
        // Orders cannot target off-map positions, so this checks the traversal directly.
        let map = Map::new(3, 3);
        let (half, end) = (TILE / 2, 3 * TILE);
        let mid = TILE + half;
        let cases = [
            (centre(0, 1), raw_vec(-half, mid), raw_vec(0, mid)),
            (
                centre(2, 1),
                raw_vec(end + half, mid),
                raw_vec(end - 1, mid),
            ),
            (centre(1, 0), raw_vec(mid, -half), raw_vec(mid, 0)),
            (
                centre(1, 2),
                raw_vec(mid, end + half),
                raw_vec(mid, end - 1),
            ),
            (centre(0, 0), raw_vec(-half, -half), raw_vec(0, 0)),
            (
                centre(2, 2),
                raw_vec(end + half, end + half),
                raw_vec(end - 1, end - 1),
            ),
            (
                centre(0, 2),
                raw_vec(-half, end + half),
                raw_vec(0, end - 1),
            ),
        ];
        for (from, to, stop) in cases {
            assert_eq!(
                blocked_stop(&map, from, to),
                Some(stop),
                "{from:?} -> {to:?}"
            );
        }
    }

    #[test]
    fn units_reach_the_outermost_positions_of_the_map() {
        let mut world = World::new(Map::new(3, 3), 1);
        let id = world.spawn_unit(centre(1, 1), Fx::from_int(10));
        for target in [raw_vec(0, 0), raw_vec(3 * TILE - 1, 3 * TILE - 1)] {
            world.step(&[move_to(&[id], target)]);
            assert_eq!(unit(&world, id).pos, target);
            assert_eq!(unit(&world, id).target, None);
        }
    }

    const SIDE: i32 = 12;

    /// A symmetry of a `SIDE`×`SIDE` map, applied alike to tiles and positions.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Symmetry {
        MirrorX,
        MirrorY,
        Transpose,
    }

    impl Symmetry {
        fn tile(self, (x, y): (i32, i32)) -> (i32, i32) {
            match self {
                Symmetry::MirrorX => (SIDE - 1 - x, y),
                Symmetry::MirrorY => (x, SIDE - 1 - y),
                Symmetry::Transpose => (y, x),
            }
        }

        /// The exact image of a point. A mirror maps tile `t` to `SIDE - 1 - t` for every
        /// point that is not on a tile boundary; points on one change sides, because a
        /// boundary belongs to the tile on its positive side.
        fn pos(self, p: FxVec) -> FxVec {
            let (x, y) = (p.x.raw(), p.y.raw());
            match self {
                Symmetry::MirrorX => raw_vec(SIDE * TILE - x, y),
                Symmetry::MirrorY => raw_vec(x, SIDE * TILE - y),
                Symmetry::Transpose => raw_vec(y, x),
            }
        }

        fn map(self, map: &Map) -> Map {
            let mut image = Map::new(SIDE, SIDE);
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let terrain = map.get(x, y).expect("in bounds").terrain;
                    let (ix, iy) = self.tile((x, y));
                    image.set_terrain(ix, iy, terrain);
                }
            }
            image
        }
    }

    /// A raw coordinate in `lo..hi` that is a multiple of `grain` but not on a tile boundary.
    fn interior_coord(rng: &mut Rng, lo: i32, hi: i32, grain: i32) -> i32 {
        loop {
            let v = rng.range(lo / grain, hi / grain) * grain;
            if v % TILE != 0 {
                return v;
            }
        }
    }

    #[test]
    fn blocked_stop_is_symmetric_and_self_consistent_on_random_maps() {
        let mut rng = Rng::new(0x5eed);
        let mut blocked = 0;
        for _ in 0..200 {
            let mut map = Map::new(SIDE, SIDE);
            for y in 0..SIDE {
                for x in 0..SIDE {
                    if rng.range(0, 10) < 3 {
                        map.set_terrain(x, y, Terrain::Mountain);
                    }
                }
            }
            let images = [Symmetry::MirrorX, Symmetry::MirrorY, Symmetry::Transpose]
                .map(|symmetry| (symmetry, symmetry.map(&map)));

            for case in 0..50 {
                // Every other case uses quarter tiles, so lines through exact corners are
                // common rather than vanishingly rare.
                let grain = if case % 2 == 0 { 1 } else { TILE / 4 };
                let from = loop {
                    let p = raw_vec(
                        interior_coord(&mut rng, 0, SIDE * TILE, grain),
                        interior_coord(&mut rng, 0, SIDE * TILE, grain),
                    );
                    let (tx, ty) = p.tile();
                    if map.is_passable(tx, ty) {
                        break p;
                    }
                };
                let near = |rng: &mut Rng, v: Fx| {
                    interior_coord(rng, v.raw() - 3 * TILE, v.raw() + 3 * TILE, grain)
                };
                let to = raw_vec(near(&mut rng, from.x), near(&mut rng, from.y));
                let ctx = format!("{from:?} -> {to:?}");
                let result = blocked_stop(&map, from, to);

                // Symmetric outcomes; mirrored stops may differ by the one raw unit that
                // decides which side of a boundary they are on.
                for (symmetry, image) in &images {
                    let actual = blocked_stop(image, symmetry.pos(from), symmetry.pos(to));
                    let expected = result.map(|stop| symmetry.pos(stop));
                    let ctx = format!("{symmetry:?}: {actual:?} vs {expected:?}: {ctx}");
                    match (actual, expected) {
                        (None, None) => {}
                        (Some(a), Some(b)) if *symmetry == Symmetry::Transpose => {
                            assert_eq!(a, b, "{ctx}");
                        }
                        (Some(a), Some(b)) => {
                            let gap = a - b;
                            assert!(gap.x.abs() <= Fx::EPSILON, "{ctx}");
                            assert!(gap.y.abs() <= Fx::EPSILON, "{ctx}");
                        }
                        _ => panic!("{ctx}"),
                    }
                }

                let Some(stop) = result else {
                    let (tx, ty) = to.tile();
                    assert!(
                        map.is_passable(tx, ty),
                        "clear path to a blocked tile: {ctx}"
                    );
                    continue;
                };
                blocked += 1;
                let (sx, sy) = stop.tile();
                assert!(map.is_passable(sx, sy), "stopped on a blocked tile: {ctx}");
                assert_eq!(blocked_stop(&map, from, stop), None, "path to stop: {ctx}");
                for (s, a, b) in [(stop.x, from.x, to.x), (stop.y, from.y, to.y)] {
                    assert!(
                        a.min(b) <= s && s <= a.max(b),
                        "stop off the segment box: {ctx}"
                    );
                }
                // Distance from the line = |d × (stop - from)| / |d| <= 2 raw units.
                let (d, s) = (to - from, stop - from);
                let cross = i128::from(d.x.raw()) * i128::from(s.y.raw())
                    - i128::from(d.y.raw()) * i128::from(s.x.raw());
                let len_sq = i128::from(d.x.raw()).pow(2) + i128::from(d.y.raw()).pow(2);
                assert!(cross * cross <= 4 * len_sq, "stop off the line: {ctx}");
            }
        }
        // Both outcomes must be well represented for the checks above to mean anything.
        assert!(
            (3_000..7_000).contains(&blocked),
            "{blocked} of 10 000 blocked"
        );
    }

    // ---------------------------------------------------------------------------------------
    // Checksum
    // ---------------------------------------------------------------------------------------

    fn fnv1a(bytes: &[u8]) -> u64 {
        let mut hash = Fnv1a::new();
        hash.bytes(bytes);
        hash.finish()
    }

    #[test]
    fn fnv1a_matches_the_published_test_vectors() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn fnv1a_feeds_values_as_little_endian_bytes() {
        let feed = |f: fn(&mut Fnv1a)| {
            let mut hash = Fnv1a::new();
            f(&mut hash);
            hash.finish()
        };
        assert_eq!(feed(|h| h.u8(0x61)), fnv1a(b"a"));
        assert_eq!(feed(|h| h.u16(0x6261)), fnv1a(b"ab"));
        assert_eq!(feed(|h| h.u32(0x6463_6261)), fnv1a(b"abcd"));
        assert_eq!(feed(|h| h.u64(0x6867_6665_6463_6261)), fnv1a(b"abcdefgh"));
        assert_eq!(feed(|h| h.i32(-2)), fnv1a(&[0xfe, 0xff, 0xff, 0xff]));
        assert_eq!(
            feed(|h| h.fx(Fx::from_raw(-2))),
            fnv1a(&[0xfe, 0xff, 0xff, 0xff])
        );
        assert_eq!(
            feed(|h| h.fx_vec(raw_vec(0x6463_6261, 0x6867_6665))),
            fnv1a(b"abcdefgh")
        );
    }

    /// A 3×2 map with a mountain, rock and ore; one unit two steps into a move, one idle.
    fn small_scenario() -> World {
        let mut map = map_with_mountains(3, 2, &[(1, 0)]);
        map.set_terrain(2, 1, Terrain::Rock);
        map.set_ore(0, 1, 500);
        let mut world = World::new(map, 42);
        let mover = world.spawn_unit(centre(0, 0), Fx::from_ratio(1, 4));
        world.spawn_unit(centre(2, 0), Fx::from_ratio(1, 10));
        world.step(&[move_to(&[mover], centre(0, 1))]);
        world.step(&[]);
        world
    }

    // Frozen: a failure means the hashed state or its order changed. That is intended when new
    // state is added to the checksum (update the value), and a desync bug otherwise. The value
    // was cross-checked against an independent Python implementation of the documented order.
    #[test]
    fn checksum_matches_frozen_value() {
        let world = small_scenario();
        let half = TILE / 2;
        assert_eq!(world.tick(), 2);
        assert_eq!(world.rng.state(), 0x1857_06b8_2c2e_03f8);
        assert_eq!(
            world.units(),
            [
                Unit {
                    id: UnitId(0),
                    pos: raw_vec(half, TILE),
                    prev_pos: raw_vec(half, 3 * TILE / 4),
                    target: Some(raw_vec(half, TILE + half)),
                    speed: Fx::from_raw(TILE / 4),
                },
                Unit {
                    id: UnitId(1),
                    pos: raw_vec(2 * TILE + half, half),
                    prev_pos: raw_vec(2 * TILE + half, half),
                    target: None,
                    speed: Fx::from_raw(TILE / 10),
                },
            ]
        );
        assert_eq!(world.checksum(), 0x49c7_d846_6764_56ee);
    }

    #[test]
    fn checksum_changes_when_any_piece_of_state_changes() {
        type Mutation = (&'static str, fn(&mut World));
        let base = small_scenario();
        let mutations: [Mutation; 17] = [
            ("tick", |w| w.tick += 1),
            ("rng", |w| {
                w.rng.next_u32();
            }),
            ("terrain", |w| w.map.set_terrain(0, 0, Terrain::Dunes)),
            ("ore", |w| w.map.set_ore(1, 1, 1)),
            ("height", |w| w.map.set_corner_height(3, 2, 1)),
            ("next unit id", |w| w.next_unit_id += 1),
            ("unit count", |w| {
                w.units.pop();
            }),
            ("id", |w| w.units[1].id = UnitId(2)),
            ("pos.x", |w| w.units[0].pos.x += Fx::EPSILON),
            ("pos.y", |w| w.units[0].pos.y += Fx::EPSILON),
            ("prev_pos.x", |w| w.units[0].prev_pos.x += Fx::EPSILON),
            ("prev_pos.y", |w| w.units[0].prev_pos.y += Fx::EPSILON),
            ("target set", |w| w.units[1].target = Some(w.units[1].pos)),
            ("target cleared", |w| w.units[0].target = None),
            ("target.x", |w| {
                w.units[0].target.as_mut().expect("moving").x += Fx::EPSILON;
            }),
            ("target.y", |w| {
                w.units[0].target.as_mut().expect("moving").y += Fx::EPSILON;
            }),
            ("speed", |w| w.units[1].speed += Fx::EPSILON),
        ];
        let mut checksums = vec![base.checksum()];
        for (what, mutate) in mutations {
            let mut world = base.clone();
            mutate(&mut world);
            assert_ne!(world.checksum(), base.checksum(), "{what}");
            checksums.push(world.checksum());
        }
        checksums.sort_unstable();
        checksums.dedup();
        assert_eq!(
            checksums.len(),
            mutations.len() + 1,
            "two mutations collide"
        );
    }

    #[test]
    fn checksum_covers_map_dimensions() {
        // Identical layer contents in different shapes.
        let mut checksums =
            [(3, 2), (2, 3), (6, 1)].map(|(w, h)| World::new(Map::new(w, h), 1).checksum());
        checksums.sort_unstable();
        assert!(checksums.windows(2).all(|pair| pair[0] != pair[1]));
    }

    #[test]
    fn equal_states_have_equal_checksums() {
        let a = small_scenario();
        let b = small_scenario();
        assert_eq!(a.checksum(), b.checksum());
        assert_eq!(a.clone().checksum(), a.checksum());
    }

    /// A 12×7 map with a plateau (level 1) east of a cliff in column 5, and a ramp three lanes
    /// wide (rows 2..=4) climbing it eastward over columns 2..=5.
    fn plateau_with_ramp() -> Map {
        let mut map = Map::new(12, 7);
        let top = Map::STEPS_PER_LEVEL;
        for cy in 0..=7 {
            for cx in 6..=12 {
                map.set_corner_height(cx, cy, top);
            }
        }
        for cy in 2..=5 {
            for (cx, height) in (2..=5).zip(0..) {
                map.set_corner_height(cx, cy, height);
            }
        }
        map
    }

    #[test]
    fn cliffs_block_and_ramps_lead_up() {
        let map = plateau_with_ramp();
        assert!((0..7).all(|y| (y == 2 || y == 3 || y == 4) == map.is_passable(5, y)));
        let mut world = World::new(map, 0);
        let speed = Fx::from_ratio(1, 3);
        let at_cliff = world.spawn_unit(centre(1, 0), speed);
        let on_ramp = world.spawn_unit(centre(1, 3), speed);
        let down = world.spawn_unit(centre(9, 6), speed);
        world.step(&[
            move_to(&[at_cliff], centre(9, 0)),
            move_to(&[on_ramp], centre(9, 3)),
            move_to(&[down], centre(1, 6)),
        ]);
        for _ in 0..60 {
            world.step(&[]);
        }
        let unit = |id| world.unit(id).expect("spawned");

        // Stopped against the cliff: within one raw unit of column 5, idle.
        let stopped = unit(at_cliff);
        assert_eq!(stopped.target, None);
        assert_eq!(stopped.pos.x, Fx::from_int(5) - Fx::EPSILON);
        // Same for the way down the cliff on the far side.
        let stopped = unit(down);
        assert_eq!(stopped.target, None);
        assert_eq!(stopped.pos.x, Fx::from_int(6));

        // The ramp carries the other unit to the top.
        let climber = unit(on_ramp);
        assert_eq!((climber.pos, climber.target), (centre(9, 3), None));
        assert_eq!(world.map().height_at(climber.pos), Fx::from_int(4));
        // Halfway up the ramp the ground is halfway up the cliff.
        assert_eq!(
            world
                .map()
                .height_at(FxVec::new(Fx::from_int(4), Fx::from_ratio(7, 2))),
            Fx::from_int(2)
        );
    }

    #[test]
    fn orders_onto_a_cliff_are_ignored() {
        let mut world = World::new(plateau_with_ramp(), 0);
        let id = world.spawn_unit(centre(1, 1), Fx::ONE);
        world.step(&[move_to(&[id], centre(5, 0))]);
        assert_eq!(world.unit(id).expect("spawned").target, None);
        world.step(&[move_to(&[id], centre(5, 2))]);
        assert_eq!(world.unit(id).expect("spawned").target, Some(centre(5, 2)));
    }

    // ---------------------------------------------------------------------------------------
    // Lockstep
    // ---------------------------------------------------------------------------------------

    /// A 10×10 map crossed by a broken mountain wall, with four units of different speeds.
    fn lockstep_world(seed: u64) -> World {
        let wall: Vec<(i32, i32)> = (1..9).filter(|&y| y != 5).map(|y| (5, y)).collect();
        let mut world = World::new(map_with_mountains(10, 10, &wall), seed);
        for (i, speed) in [(1, 8), (1, 5), (1, 3), (2, 1)].into_iter().enumerate() {
            let i = i32::try_from(i).expect("four units");
            world.spawn_unit(centre(i, 2 * i), Fx::from_ratio(speed.0, speed.1));
        }
        world
    }

    /// The commands for `tick`: every 7 ticks, one unit (in turn) is sent to a tile chosen by
    /// a fixed formula, often through the wall or onto it (an ignored order).
    fn script(tick: u64) -> Vec<Command> {
        if !tick.is_multiple_of(7) {
            return Vec::new();
        }
        let n = u32::try_from(tick / 7).expect("short script");
        let tile = i32::try_from(n * 7 % 10).expect("below 10");
        vec![move_to(&[UnitId(n % 4)], centre(tile, 9 - tile))]
    }

    #[test]
    fn clones_step_identically() {
        let mut original = lockstep_world(3);
        for tick in 0..50 {
            original.step(&script(tick));
        }
        let mut copy = original.clone();
        for tick in 50..250 {
            original.step(&script(tick));
            copy.step(&script(tick));
            assert_eq!(copy.units(), original.units(), "tick {tick}");
            assert_eq!(copy.checksum(), original.checksum(), "tick {tick}");
        }
    }

    #[test]
    fn worlds_built_alike_run_in_lockstep() {
        let mut a = lockstep_world(3);
        let mut b = lockstep_world(3);
        let mut other_seed = lockstep_world(4);
        let mut moved = false;
        for tick in 0..250 {
            let commands = script(tick);
            a.step(&commands);
            b.step(&commands);
            other_seed.step(&commands);
            assert_eq!(a.checksum(), b.checksum(), "tick {tick}");
            assert_ne!(a.checksum(), other_seed.checksum(), "tick {tick}");
            moved |= a.units().iter().any(|u| u.pos != u.prev_pos);
        }
        assert!(moved);
    }
}
