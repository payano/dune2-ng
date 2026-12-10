//! The simulation state and its fixed-tick update.

use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::cmp::Ordering;

use crate::building::{self, Building, BuildingId, PlaceError};
use crate::combat::{self, Projectile, Target};
use crate::command::{Command, Order};
use crate::crowd::{self, Grid};
use crate::destruction::{Event, Wreck, Wrecked};
use crate::economy::{self, Harvest, Job, Threat};
use crate::fx::{Fx, FxVec};
use crate::map::Map;
use crate::outcome::Standing;
use crate::path::{self, Pathfinder};
use crate::power::Power;
use crate::production::{self, Item, Production, QUEUE_LIMIT};
use crate::rng::Rng;
use crate::rules::{BuildingKind, HarvesterStats, PlayerId, Rules, UnitKind};
use crate::vision::{Sight, Sighting, Vision};

/// Simulation ticks per second of game time at 1× speed. Game speed changes how many ticks run
/// per real second, never what a tick does.
pub const TICKS_PER_SECOND: u32 = 20;

/// Pathfinding work allowed per tick, in A* node pops, shared by all waiting units. A typical
/// path takes tens to a few hundred; a long detour on a 128×128 map a few thousand.
pub const PATH_NODES_PER_TICK: u32 = 4096;

/// Identifies a unit for the lifetime of a world. Ids are assigned in increasing order and never
/// reused, so sorting by id is a stable, platform-independent iteration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnitId(pub u32);

/// A mobile unit.
///
/// A unit is in one of three states:
/// - **idle**: `target` is `None` and `path` empty;
/// - **waiting** for its path: `target` is set and `path` still empty (see [`World::step`]);
/// - **moving**: `target` is set and `path` holds the waypoints still ahead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    /// Stable identity.
    pub id: UnitId,
    /// Who owns it.
    pub owner: PlayerId,
    /// Its type in [`Rules::units`].
    pub kind: UnitKind,
    /// Current position in tile units. Always on a passable tile.
    pub pos: FxVec,
    /// Position at the start of the most recent step, for every unit whether it moved or not;
    /// the client interpolates from here to `pos` between ticks, so a unit that did not move
    /// during the last step is drawn standing still. Equals `pos` before the first step.
    pub prev_pos: FxVec,
    /// The destination of the unit's current order, or `None` when idle. Always on a passable
    /// tile. If it cannot be reached, the unit goes to the nearest reachable tile instead (the
    /// last waypoint); in a crowd it may stop short. Either way it becomes `None` when the
    /// unit stops.
    pub target: Option<FxVec>,
    /// The waypoints still ahead, next first, joined by straight lines; the last one is where
    /// the unit will stop (usually `target`). Empty when idle or waiting for a path. Drawing
    /// `pos` followed by these shows the planned route.
    pub path: Vec<FxVec>,
    /// Maximum distance moved per tick, in tiles. Non-negative. Taken from the unit's type
    /// when it is spawned.
    pub speed: Fx,
    /// How close to its destination the unit may stop when the spot is crowded (see
    /// [`crowd`]). Set by each order from the size of its group.
    pub(crate) arrive_radius: Fx,
    /// Consecutive ticks without progress near the destination (see [`crowd`]).
    pub(crate) stall: u8,
    /// The hold and job of a harvester (see [`economy`]); `None` for other unit types.
    pub harvest: Option<Harvest>,
    /// The player's order being carried out ([`Order::Move`] or [`Order::Unload`]), or `None`
    /// when the unit acts on its own: idle, or a harvester in its loop.
    pub order: Option<Order>,
    /// Orders to carry out after `order`, next first ([`Command::Order`] with `queue`).
    /// Empty whenever `order` is `None`.
    pub queue: Vec<Order>,
    /// Hit points left; positive (a unit at zero is removed in the step that took them).
    pub health: u32,
    /// Ticks until the weapon can fire again; `0` when ready (see [`combat`]).
    pub cooldown: u32,
    /// What the unit fires at when in range (see [`combat`]); `None` for unarmed units.
    pub aim: Option<Target>,
}

/// The whole simulation state.
///
/// Mutated only by [`World::step`] once play has started. Everything here is deterministic and
/// is covered by [`World::checksum`], except scratch buffers that are rebuilt before use.
#[derive(Clone, Debug)]
pub struct World {
    tick: u64,
    /// The balance tables; changed only by [`Command::SetRules`].
    pub(crate) rules: Rules,
    /// [`Rules::hash`] of `rules`, computed once.
    rules_hash: u64,
    pub(crate) map: Map,
    rng: Rng,
    /// Sorted by id; ids increase monotonically, so pushing keeps it sorted.
    pub(crate) units: Vec<Unit>,
    next_unit_id: u32,
    /// Sorted by id; ids increase monotonically, so pushing keeps it sorted.
    pub(crate) buildings: Vec<Building>,
    next_building_id: u32,
    /// Credits per player, indexed by [`PlayerId`]; players past the end have none. Grows
    /// when a player beyond it first gains credits.
    credits: Vec<u32>,
    /// Units waiting for a path, first served first. The front one's search may be under
    /// way in `pathfinder`. A unit appears at most once.
    path_queue: VecDeque<UnitId>,
    /// Built from `map` and refreshed when buildings change passability; holds the paused search of the front of `path_queue`, if any. Its
    /// state is a function of the map and its [`path::SearchProgress`], which is hashed.
    pub(crate) pathfinder: Pathfinder,
    /// Node pops spent on paths during the last step.
    path_nodes: u32,
    /// Scratch: units bucketed by tile.
    grid: Grid,
    /// Shots in flight, sorted by id; ids increase monotonically.
    pub(crate) projectiles: Vec<Projectile>,
    pub(crate) next_projectile_id: u32,
    /// Remains of destroyed units and buildings, sorted by id; ids increase monotonically.
    pub(crate) wrecks: Vec<Wreck>,
    pub(crate) next_wreck_id: u32,
    /// What happened during the last step (see [`destruction`](crate::destruction)); output, not state.
    pub(crate) events: Vec<Event>,
    /// What each player has explored and sees, indexed by [`PlayerId`] (see
    /// [`vision`](crate::vision)); grows when a player beyond it first owns something.
    pub(crate) visions: Vec<Vision>,
    /// Ground heights and sight shapes for line of sight; fixed, derived from rules and map.
    pub(crate) sighting: Sighting,
    /// Who is in the game and who has lost, indexed by [`PlayerId`] (see
    /// [`outcome`](crate::outcome)); grows when a player beyond it joins at setup.
    pub(crate) standings: Vec<Standing>,
    /// Where each player's harvesters met armed enemies, in the order first noted (see
    /// [`economy`]).
    pub(crate) threats: Vec<Threat>,
}

impl World {
    /// Creates a world at tick 0 with `rules` on `map`, with the simulation's random generator
    /// seeded from `seed`. Every peer must use the same rules, map and seed.
    ///
    /// # Panics
    /// If `rules` fail [`Rules::validate`]. Rules from data files are validated when they are
    /// loaded, so this only stops a caller that built or changed rules and skipped that.
    #[must_use]
    #[expect(
        clippy::expect_used,
        reason = "invalid rules are a caller bug: loaders and the editor validate them first"
    )]
    pub fn new(rules: Rules, map: Map, seed: u64) -> World {
        rules
            .validate()
            .expect("World::new needs rules that pass Rules::validate");
        World {
            tick: 0,
            rules_hash: rules.hash(),
            sighting: Sighting::new(&rules, &map),
            visions: Vec::new(),
            rules,
            pathfinder: Pathfinder::new(&map),
            map,
            rng: Rng::new(seed),
            units: Vec::new(),
            next_unit_id: 0,
            buildings: Vec::new(),
            next_building_id: 0,
            credits: Vec::new(),
            path_queue: VecDeque::new(),
            path_nodes: 0,
            grid: Grid::default(),
            projectiles: Vec::new(),
            next_projectile_id: 0,
            wrecks: Vec::new(),
            next_wreck_id: 0,
            events: Vec::new(),
            standings: Vec::new(),
            threats: Vec::new(),
        }
    }

    /// Where players' harvesters met armed enemies and keep away from, in the order first
    /// noted (see [`economy`]).
    #[must_use]
    pub fn threats(&self) -> &[Threat] {
        &self.threats
    }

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
    fn add_unit(&mut self, owner: PlayerId, kind: UnitKind, pos: FxVec) -> UnitId {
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

    /// What `player`'s buildings supply and use in power (see [`power`](crate::power)).
    #[must_use]
    pub fn power(&self, player: PlayerId) -> Power {
        Power::of(&self.rules, &self.buildings, player)
    }

    /// `player`'s credits.
    #[must_use]
    pub fn credits(&self, player: PlayerId) -> u32 {
        self.credits
            .get(usize::from(player.0))
            .copied()
            .unwrap_or(0)
    }

    fn credits_mut(&mut self, player: PlayerId) -> &mut u32 {
        let i = usize::from(player.0);
        if self.credits.len() <= i {
            self.credits.resize(i + 1, 0);
        }
        &mut self.credits[i]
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
    /// or which rule forbids it (see [`building`]). A [`Command::PlaceBuilding`] runs the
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

    /// Checks the placement rules and, if they pass, adds the building, blocks its tiles and
    /// refreshes the pathfinder (abandoning the search in progress, which the path queue
    /// restarts from scratch).
    fn place(
        &mut self,
        owner: PlayerId,
        kind: BuildingKind,
        origin: (i32, i32),
        need_base: bool,
    ) -> Result<BuildingId, PlaceError> {
        let size = building::check_placement(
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
        for (x, y) in building::Footprint::new(origin, size).tiles() {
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

    /// The rules the world runs with.
    #[must_use]
    pub const fn rules(&self) -> &Rules {
        &self.rules
    }

    /// All buildings, sorted by id.
    #[must_use]
    pub fn buildings(&self) -> &[Building] {
        &self.buildings
    }

    /// The building with `id`, if it exists.
    #[must_use]
    pub fn building(&self, id: BuildingId) -> Option<&Building> {
        self.buildings
            .binary_search_by_key(&id, |b| b.id)
            .ok()
            .map(|i| &self.buildings[i])
    }

    /// The building covering tile `(x, y)`, if any.
    #[must_use]
    pub fn building_at(&self, x: i32, y: i32) -> Option<&Building> {
        if !self.map.is_blocked(x, y) {
            return None;
        }
        self.buildings.iter().find(|b| b.covers(x, y))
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

    /// Makes `kind` a finished building at the head of `producer`'s queue, ready for a
    /// [`Command::PlaceBuilding`], whatever the producer's type: for tests of placement.
    #[cfg(test)]
    pub(crate) fn stock(&mut self, producer: BuildingId, kind: BuildingKind) {
        let recipe = self
            .rules
            .recipe(Item::Building(kind))
            .expect("a producible kind");
        let i = self
            .buildings
            .binary_search_by_key(&producer, |b| b.id)
            .expect("an existing producer");
        let p = &mut self.buildings[i].production;
        p.queue = alloc::vec![Item::Building(kind)];
        (p.progress, p.spent) = (recipe.ticks, recipe.cost);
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
        self.unit_index(id).map(|i| &self.units[i])
    }

    /// Units waiting for a path, in the order they will be served.
    pub fn path_queue(&self) -> impl ExactSizeIterator<Item = UnitId> + '_ {
        self.path_queue.iter().copied()
    }

    /// Pathfinding work done in the last step, in node pops; at most
    /// [`PATH_NODES_PER_TICK`]. For profiling overlays and tests.
    #[must_use]
    pub const fn path_nodes_last_step(&self) -> u32 {
        self.path_nodes
    }

    /// Advances the simulation by exactly one tick.
    ///
    /// 1. Sets every unit's `prev_pos` to its `pos`, idle units included.
    /// 2. Applies `commands` in slice order. The caller supplies them in a canonical order that
    ///    is identical on every peer. A `Move` whose target is on an impassable or off-map tile
    ///    is ignored as a whole, so the listed units keep their current orders. Otherwise each
    ///    listed unit that exists and belongs to the ordering player, in id order, gets the
    ///    target, drops its waypoints (it stands still until its new path is ready) and joins
    ///    the end of the path queue unless it is already in it. If its search was under way,
    ///    the search restarts. A `PlaceBuilding` for a ready building that passes
    ///    [`World::can_place`] takes it from its producer's queue, adds it (complete), blocks
    ///    its tiles and refreshes the pathfinder; the search under way, if any, restarts.
    ///    Units already moving keep their waypoints: one whose next leg now crosses the
    ///    building is blocked at its edge and asks for a new path (see below), and a target on
    ///    the footprint counts as unreachable (the path ends next to it). `Queue`, `Cancel`
    ///    and `SetRally` change a producer's queue and rally point ([`production`]). Then
    ///    orders that are done end, and queued ones start.
    /// 3. **Production**, in building id order: the first item of each queue advances one
    ///    tick if its owner's power allows it this tick ([`power`](crate::power)) and they
    ///    can pay the tick's share; a finished unit rolls out and, unless it
    ///    is a harvester, is ordered to the rally point like a `Move` of one unit
    ///    ([`production`]).
    /// 4. **Economy**, in id order: every harvester runs one tick of its loop (see
    ///    [`economy`]): gathers or unloads, or gives itself a move order, which joins the path
    ///    queue like a player's (or, while its owner has threats on record, comes with its
    ///    route and leaves the queue). A player's `Move` takes a harvester out of the loop until it
    ///    stops.
    /// 5. **Combat**, in id order: every armed unit settles its aim, chases or stops for it
    ///    or heads back to its order's point (joining the path queue), and fires if the aim
    ///    is in range and the weapon has reloaded; then every armed building, in id order,
    ///    settles its aim and fires likewise, reloading at its owner's production speed ([`combat`]).
    /// 6. **Paths**: serves the path queue from the front with a budget of
    ///    [`PATH_NODES_PER_TICK`] node pops; a search that runs out pauses and resumes next
    ///    tick (see [`path`]). A search runs from the unit's tile to its target's
    ///    tile, or to the nearest reachable tile if the target cannot be reached, and is
    ///    smoothed into waypoints ([`path::smooth`]) when it finishes. Short paths are ready in
    ///    the tick they are ordered, so most units start moving at once.
    /// 7. **Movement**, in id order: a moving unit walks along its waypoints by up to `speed`,
    ///    turning at waypoints without losing distance, unless it side-steps oncoming traffic
    ///    this tick ([`crowd`]). Reaching the last waypoint makes it idle. A unit
    ///    with zero speed keeps its orders without moving, unless it already stands on its
    ///    destination.
    /// 8. **Crowds**: units touching an idle unit at their destination stop; overlapping units
    ///    are pushed apart; units jammed near their destination stop ([`crowd`]).
    /// 9. Units whose move was blocked (see below) request a new path, in id order.
    /// 10. **Projectiles**, in id order: each flies toward its target and hits it on arrival
    ///     ([`combat`]).
    /// 11. Units and buildings with no health left are removed; a building's tiles become
    ///     passable and the pathfinder is refreshed.
    /// 12. Increments [`World::tick`].
    ///
    /// # Blocked moves
    /// A unit never enters an impassable tile ([`Map::is_passable`]: mountains and cliffs) or
    /// leaves the map. Each straight leg is checked against every tile it crosses, however long
    /// it is, by the same rule paths are made with, so a unit on its path is never blocked.
    /// One pushed off its line could be: its move is cut short where it reaches the blocked
    /// tile, rounded back into the last passable tile (so it stands within one raw unit of the
    /// obstacle), and it waits for a new path to its target. A move through the exact corner
    /// where four tiles meet touches all of them: it is blocked if either tile beside the
    /// diagonal step is impassable, so units never clip a mountain's corner or squeeze
    /// between diagonally touching mountains.
    pub fn step(&mut self, commands: &[Command]) {
        self.events.clear();
        for unit in &mut self.units {
            unit.prev_pos = unit.pos;
        }
        for command in commands {
            self.apply(command);
        }
        self.run_orders();
        self.run_production();
        self.run_economy();
        self.run_combat();
        self.run_building_combat();
        self.find_paths();

        let before: Vec<_> = self.units.iter().map(crowd::remaining).collect();
        self.grid.build(&self.map, &self.units);
        let side_steps = crowd::avoidance(&self.units, &self.grid);
        let mut blocked = Vec::new();
        for (unit, side_step) in self.units.iter_mut().zip(side_steps) {
            if advance(&self.map, unit, side_step) {
                blocked.push(unit.id);
            }
        }

        self.grid.build(&self.map, &self.units);
        crowd::arrive_on_contact(&mut self.units, &self.grid);
        crowd::separate(&self.map, &mut self.units, &self.grid);
        crowd::stop_stalled(&mut self.units, &before);

        for id in blocked {
            self.request_path(id);
        }
        self.run_projectiles();
        self.remove_dead();
        self.check_defeats();
        self.update_vision();
        self.tick += 1;
    }

    /// A 64-bit FNV-1a hash of all simulation state.
    ///
    /// Equal on every platform for equal states; any state change changes it with overwhelming
    /// probability. Peers compare it to detect desyncs. Integers are fed as little-endian
    /// bytes and [`Fx`] values as their raw `i32`, in this order:
    ///
    /// 1. The tick (`u64`), the generator state (`u64`), then the rules' hash
    ///    ([`Rules::hash`], `u64`).
    /// 2. The map: width and height (`i32`), the terrain layer row-major (one `u8` discriminant
    ///    per tile), the ore layer row-major (`u16` per tile), the height layer row-major
    ///    over corners (`u8` per corner), then the blocked layer row-major (`u8` 0 or 1 per
    ///    tile).
    /// 3. The next unit id (`u32`), then the unit count (`u64`).
    /// 4. Every unit in id order: id (`u32`), owner (`u8`), kind (`u16`), `pos` and
    ///    `prev_pos` (x then y), `target` (`u8` `0` for `None`, or `1` followed by x and y),
    ///    `speed`, the waypoint count (`u64`) and each waypoint (x then y), the arrival radius,
    ///    the stall count (`u8`), then the harvest state: `u8` `0` for none, or `1` followed by
    ///    the cargo (`u32`) and the job: a `u8` tag (gather 0, return 1, unload 2, rest 3,
    ///    manual 4), then the refinery id (`u32`) for return and unload or the tick (`u64`)
    ///    for rest. Then the order: `u8` `0` for none, or `1` followed by the order; then the
    ///    queue length (`u64`) and each queued order. An order is a `u8` tag (move 0, harvest
    ///    1, unload 2, attack 3, attack-move 4, guard 5) followed by the target (x then y),
    ///    the tile (`i32` x then y), the refinery id (`u32`), the attacked target or the
    ///    point (x then y). Then the health and cooldown (`u32`) and the aim (`u8` `0` for
    ///    none, or `1` followed by the target). A target is a `u8` `0` and the unit id or `1`
    ///    and the building id (`u32`).
    /// 5. The next building id (`u32`), the building count (`u64`), then every building in id
    ///    order: id (`u32`), owner (`u8`), kind (`u16`), origin x and y, width and height
    ///    (`i32`), then its production: the queue length (`u64`), each item (`u8` `0` and the
    ///    unit kind or `1` and the building kind, as `u16`), the progress and credits spent
    ///    (`u32`), and the rally point (`u8` `0` for none, or `1` followed by x and y); then
    ///    its health and cooldown (`u32`) and its aim (as a unit's).
    /// 6. The credits: the number of entries (`u64`), then each player's (`u32`) by id.
    /// 7. The path queue: its length (`u64`) and each unit id (`u32`) from the front; then the
    ///    paused search (`u8` `0` for none, or `1` followed by its start, goal and node count
    ///    as `u32`); then the path nodes spent in the last step (`u32`).
    /// 8. The next projectile id (`u32`), the projectile count (`u64`), then every projectile
    ///    in id order: id (`u32`), owner (`u8`), weapon (`u16`), `from`, `pos` and `prev_pos`,
    ///    target and aim point.
    /// 9. The next wreck id (`u32`), the wreck count (`u64`), then every wreck in id order:
    ///    id (`u32`), owner (`u8`), what it was (`u8` `0` and the unit kind (`u16`), or `1`,
    ///    the building kind (`u16`), origin x and y and width and height (`i32`)), `pos`
    ///    (x then y) and the tick it expires (`u64`).
    /// 10. The vision: the number of players with one (`u64`), then per player its explored
    ///     tiles row-major, eight to a `u8`, the first tile in the lowest bit (the last byte
    ///     padded with zeros), then its remembered buildings: the count (`u64`) and each one's
    ///     id (`u32`), owner (`u8`), kind (`u16`), origin x and y and width and height
    ///     (`i32`). What is visible now follows from the state above.
    /// 11. The standings: the number of entries (`u64`), then each player's by id: a `u8` tag
    ///     (absent 0, playing 1, defeated 2), followed for a defeated player by the tick
    ///     (`u64`).
    /// 12. The threats: their count (`u64`), then each in order: owner (`u8`), centre (x
    ///     then y), reach, and the tick last noted (`u64`).
    ///
    /// The last step's [`World::events`] are output, not state, and are not included.
    ///
    /// New state must be added here, which intentionally changes every checksum.
    #[must_use]
    pub fn checksum(&self) -> u64 {
        let mut hash = Fnv1a::new();
        hash.u64(self.tick);
        hash.u64(self.rng.state());
        hash.u64(self.rules_hash);
        hash_map(&mut hash, &self.map);
        hash.u32(self.next_unit_id);
        hash.u64(self.units.len() as u64);
        for unit in &self.units {
            hash_unit(&mut hash, unit);
        }
        hash.u32(self.next_building_id);
        hash.u64(self.buildings.len() as u64);
        for building in &self.buildings {
            hash.u32(building.id.0);
            hash.u8(building.owner.0);
            hash.u16(building.kind.0);
            hash.i32(building.origin.0);
            hash.i32(building.origin.1);
            hash.i32(building.size.0);
            hash.i32(building.size.1);
            hash_production(&mut hash, &building.production);
            hash.u32(building.health);
            hash.u32(building.cooldown);
            hash_aim(&mut hash, building.aim);
        }
        hash.u64(self.credits.len() as u64);
        for &credits in &self.credits {
            hash.u32(credits);
        }
        hash.u64(self.path_queue.len() as u64);
        for id in &self.path_queue {
            hash.u32(id.0);
        }
        match self.pathfinder.progress() {
            None => hash.u8(0),
            Some(progress) => {
                hash.u8(1);
                hash.u32(progress.start);
                hash.u32(progress.goal);
                hash.u32(progress.nodes);
            }
        }
        hash.u32(self.path_nodes);
        hash.u32(self.next_projectile_id);
        hash.u64(self.projectiles.len() as u64);
        for projectile in &self.projectiles {
            hash_projectile(&mut hash, projectile);
        }
        hash.u32(self.next_wreck_id);
        hash.u64(self.wrecks.len() as u64);
        for wreck in &self.wrecks {
            hash_wreck(&mut hash, wreck);
        }
        hash.u64(self.visions.len() as u64);
        for vision in &self.visions {
            for chunk in vision.tiles().chunks(8) {
                let bits = chunk
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| **s != Sight::Unexplored)
                    .fold(0u8, |acc, (i, _)| acc | 1 << i);
                hash.u8(bits);
            }
            hash.u64(vision.remembered().len() as u64);
            for r in vision.remembered() {
                hash.u32(r.id.0);
                hash.u8(r.owner.0);
                hash.u16(r.kind.0);
                hash.i32(r.origin.0);
                hash.i32(r.origin.1);
                hash.i32(r.size.0);
                hash.i32(r.size.1);
            }
        }
        hash.u64(self.standings.len() as u64);
        for standing in &self.standings {
            match *standing {
                Standing::Absent => hash.u8(0),
                Standing::Playing => hash.u8(1),
                Standing::Defeated { tick } => {
                    hash.u8(2);
                    hash.u64(tick);
                }
            }
        }
        hash.u64(self.threats.len() as u64);
        for threat in &self.threats {
            hash.u8(threat.owner.0);
            hash.fx_vec(threat.centre);
            hash.fx(threat.reach);
            hash.u64(threat.seen);
        }
        hash.finish()
    }

    /// Applies one command (see [`World::step`]).
    fn apply(&mut self, command: &Command) {
        match command {
            Command::Order {
                player,
                units,
                order,
                queue,
            } => self.apply_order(*player, units, *order, *queue),
            &Command::PlaceBuilding {
                owner,
                kind,
                origin,
            } => self.apply_placement(owner, kind, origin),
            &Command::Queue {
                player,
                producer,
                item,
            } => {
                let rules = &self.rules;
                // Walls (no production time) are placed, never queued.
                let made_here = |b: &Building| {
                    rules
                        .recipe(item)
                        .is_some_and(|r| r.made_at == b.kind && r.ticks > 0)
                };
                if let Some(b) = own_building_mut(&mut self.buildings, player, producer)
                    && made_here(b)
                    && b.production.queue.len() < QUEUE_LIMIT
                {
                    b.production.queue.push(item);
                }
            }
            &Command::Cancel {
                player,
                producer,
                item,
            } => {
                let refund = own_building_mut(&mut self.buildings, player, producer)
                    .and_then(|b| b.production.cancel(item));
                if let Some(refund) = refund {
                    let credits = self.credits_mut(player);
                    *credits = credits.saturating_add(refund);
                }
            }
            &Command::SetRally {
                player,
                producer,
                rally,
            } => {
                if rally.is_some_and(|p| {
                    let (x, y) = p.tile();
                    !self.map.is_passable(x, y)
                }) {
                    return;
                }
                let rules = &self.rules;
                if let Some(b) = own_building_mut(&mut self.buildings, player, producer)
                    && rules.is_producer(b.kind)
                {
                    b.production.rally = rally;
                }
            }
            Command::SetRules(rules) => {
                if self.rules.check_change(rules).is_ok() {
                    self.set_rules((**rules).clone());
                }
            }
        }
    }

    /// Applies [`Command::Order`]: `player`'s `units` that `order` applies to start it, or
    /// queue it if `queue` is set and they are under orders.
    fn apply_order(&mut self, player: PlayerId, units: &[UnitId], order: Order, queue: bool) {
        if !self.order_valid(player, order) {
            return;
        }
        let mut ids: Vec<UnitId> = units
            .iter()
            .copied()
            .filter(|&id| {
                self.unit(id)
                    .is_some_and(|u| u.owner == player && order_applies(&self.rules, u, order))
            })
            .collect();
        ids.sort_unstable();
        ids.dedup();
        // Units already under orders queue it; the rest start it now.
        let mut start = Vec::new();
        for id in ids {
            let Some(unit) = self.unit_mut(id) else {
                continue;
            };
            if queue && unit.order.is_some() {
                unit.queue.push(order);
            } else {
                unit.queue.clear();
                start.push(id);
            }
        }
        match order {
            Order::Move(_) | Order::AttackMove(_) => self.order_group(start, order),
            _ => {
                for id in start {
                    if let Some(i) = self.unit_index(id) {
                        self.begin(i, order);
                    }
                }
            }
        }
    }

    /// Applies [`Command::PlaceBuilding`]. Invalid placements are ignored, like any command
    /// that no longer applies.
    fn apply_placement(&mut self, owner: PlayerId, kind: BuildingKind, origin: (i32, i32)) {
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

    /// Puts `rules` in force (they passed [`Rules::check_change`]): units take their type's
    /// new speed, units and buildings keep their share of full health (rounded up, so none
    /// dies of it), harvesters keep at most a full hold; derived tables are rebuilt.
    fn set_rules(&mut self, rules: Rules) {
        let share = |health: u32, old: u32, new: u32| {
            let scaled = (u64::from(health) * u64::from(new)).div_ceil(u64::from(old.max(1)));
            u32::try_from(scaled).unwrap_or(new).clamp(1, new)
        };
        for unit in &mut self.units {
            let (Some(old), Some(new)) = (self.rules.unit(unit.kind), rules.unit(unit.kind)) else {
                continue;
            };
            unit.speed = new.speed;
            unit.health = share(unit.health, old.health, new.health);
            if let (Some(harvest), Some(hold)) = (&mut unit.harvest, new.harvester) {
                harvest.cargo = harvest.cargo.min(hold.capacity);
            }
        }
        for building in &mut self.buildings {
            let (Some(old), Some(new)) = (
                self.rules.building(building.kind),
                rules.building(building.kind),
            ) else {
                continue;
            };
            building.health = share(building.health, old.health, new.health);
        }
        self.sighting = Sighting::new(&rules, &self.map);
        self.rules_hash = rules.hash();
        self.rules = rules;
    }

    /// Orders `ids` (existing units, in any order, duplicates allowed) to `target`, as one
    /// group; ignored if `target` is on an impassable or off-map tile (see [`World::step`]).
    /// Their queued orders stay.
    fn order_move(&mut self, ids: Vec<UnitId>, target: FxVec) {
        self.order_group(ids, Order::Move(target));
    }

    /// Starts `order`, a [`Order::Move`] or [`Order::AttackMove`], for `ids` (units it applies
    /// to, in any order, duplicates allowed; ids of units gone are skipped) as one group, which
    /// shares an arrival radius; ignored if its point is on an impassable or off-map tile.
    fn order_group(&mut self, ids: Vec<UnitId>, order: Order) {
        let (Order::Move(target) | Order::AttackMove(target)) = order else {
            unreachable!("order_group takes moves and attack-moves");
        };
        let (tx, ty) = target.tile();
        if !self.map.is_passable(tx, ty) {
            return;
        }
        // Units are sorted by id, so sorted indices keep id order.
        let mut indices: Vec<usize> = ids
            .into_iter()
            .filter_map(|id| self.unit_index(id))
            .collect();
        indices.sort_unstable();
        indices.dedup();
        let arrive_radius = crowd::arrival_radius(indices.len());
        for i in indices {
            self.begin_move(i, target, arrive_radius);
            self.units[i].order = Some(order);
        }
    }

    /// Whether `order` from `owner` can start now: a passable tile to move to, harvest at,
    /// attack-move to or guard, a refinery of the owner's to unload at, an enemy to attack.
    fn order_valid(&self, owner: PlayerId, order: Order) -> bool {
        match order {
            Order::Attack(target) => self.is_enemy(owner, target) && self.sees(owner, target),
            Order::Move(target) | Order::AttackMove(target) | Order::Guard(target) => {
                let (x, y) = target.tile();
                self.map.is_passable(x, y)
            }
            Order::Harvest((x, y)) => self.map.is_passable(x, y),
            Order::Unload(b) => self.building(b).is_some_and(|b| {
                b.owner == owner && self.rules.building(b.kind).is_some_and(|t| t.refinery)
            }),
        }
    }

    /// Starts unit `i` moving to `target` under a move order.
    fn begin_move(&mut self, i: usize, target: FxVec, arrive_radius: Fx) {
        let unit = &mut self.units[i];
        unit.order = Some(Order::Move(target));
        unit.target = Some(target);
        unit.path.clear();
        unit.arrive_radius = arrive_radius;
        unit.stall = 0;
        if let Some(harvest) = &mut unit.harvest {
            harvest.job = Job::Manual;
        }
        let id = unit.id;
        self.request_path(id);
    }

    /// Starts `order` (valid, see [`World::order_valid`], and applying to the unit) for unit
    /// `i` on its own. Returns whether it started: an unload with no way to its refinery does
    /// not.
    fn begin(&mut self, i: usize, order: Order) -> bool {
        let unit = &self.units[i];
        let (id, owner, tile) = (unit.id, unit.owner, unit.pos.tile());
        let (job, target) = match order {
            Order::Move(target) => {
                self.begin_move(i, target, crowd::arrival_radius(1));
                return true;
            }
            Order::AttackMove(target) | Order::Guard(target) => {
                self.begin_move(i, target, crowd::arrival_radius(1));
                self.units[i].order = Some(order);
                return true;
            }
            Order::Attack(target) => {
                // The combat step chases it, this very tick.
                let unit = &mut self.units[i];
                unit.order = Some(order);
                unit.aim = Some(target);
                unit.target = None;
                unit.path.clear();
                unit.stall = 0;
                return true;
            }
            Order::Harvest((x, y)) => (Job::Gather, FxVec::tile_center(x, y)),
            Order::Unload(refinery) => match self.head_for_refinery(owner, tile, Some(refinery)) {
                (job @ Job::Return(_), Some(target)) => (job, target),
                _ => return false,
            },
        };
        let unit = &mut self.units[i];
        if matches!(order, Order::Harvest(_)) {
            // Harvesting has no end: it ends the queue too.
            unit.order = None;
            unit.queue.clear();
        } else {
            unit.order = Some(order);
        }
        // Harvest and unload orders apply only to harvesters (`order_applies`).
        if let Some(harvest) = &mut unit.harvest {
            harvest.job = job;
        }
        unit.target = Some(target);
        unit.path.clear();
        unit.arrive_radius = crowd::arrival_radius(1);
        unit.stall = 0;
        self.request_path(id);
        true
    }

    /// Ends the orders that are done, in unit id order, and starts each such unit's next
    /// queued order, skipping those that can no longer start. A move is done when the unit
    /// stops; an unload when the harvester is no longer returning to or unloading at that
    /// refinery; an attack when its target is gone; an attack-move when the unit stops with
    /// no aim; a guard when an order is queued after it. A unit whose attack or guard ends
    /// stops where it is.
    fn run_orders(&mut self) {
        for i in 0..self.units.len() {
            let unit = &self.units[i];
            let done = match unit.order {
                None => continue,
                Some(Order::Move(_)) => unit.target.is_none(),
                Some(Order::Unload(b)) => !matches!(
                    unit.harvest.map(|h| h.job),
                    Some(Job::Return(r) | Job::Unload(r)) if r == b
                ),
                Some(Order::Harvest(_)) => true,
                Some(Order::Attack(target)) => !self.is_enemy(unit.owner, target),
                Some(Order::AttackMove(_)) => unit.target.is_none() && unit.aim.is_none(),
                Some(Order::Guard(_)) => !unit.queue.is_empty(),
            };
            if !done {
                continue;
            }
            let unit = &mut self.units[i];
            if matches!(unit.order, Some(Order::Attack(_) | Order::Guard(_))) {
                unit.target = None;
                unit.path.clear();
                unit.stall = 0;
                unit.aim = None;
            }
            unit.order = None;
            let owner = self.units[i].owner;
            while !self.units[i].queue.is_empty() {
                let next = self.units[i].queue.remove(0);
                if self.order_valid(owner, next) && self.begin(i, next) {
                    break;
                }
            }
        }
    }

    /// Runs one tick of every producer's queue, in building id order (see [`production`]).
    fn run_production(&mut self) {
        // Whether each player's production advances this tick, by player id, filled as met.
        let mut powered: Vec<Option<bool>> = Vec::new();
        for i in 0..self.buildings.len() {
            let building = &self.buildings[i];
            let Some((item, recipe)) = building.production.head(&self.rules) else {
                continue;
            };
            let owner = building.owner;
            let (progress, spent) = (building.production.progress, building.production.spent);
            if progress < recipe.ticks {
                let slot = usize::from(owner.0);
                if powered.len() <= slot {
                    powered.resize(slot + 1, None);
                }
                let advances = *powered[slot].get_or_insert_with(|| {
                    self.power(owner)
                        .advances(self.rules.low_power_min_speed, self.tick)
                });
                if !advances {
                    continue;
                }
                let share = production::due(recipe, progress, spent);
                let credits = self.credits_mut(owner);
                if *credits < share {
                    continue;
                }
                *credits -= share;
                let p = &mut self.buildings[i].production;
                p.spent += share;
                p.progress += 1;
                if p.progress < recipe.ticks {
                    continue;
                }
            }
            let Item::Unit(kind) = item else {
                // A finished building waits for its owner to place it.
                continue;
            };
            let building = &self.buildings[i];
            let rally = building.production.rally;
            let Some((x, y)) = production::exit_tile(&self.map, &self.units, building, rally)
            else {
                continue;
            };
            self.buildings[i].production.pop();
            let id = self.add_unit(owner, kind, FxVec::tile_center(x, y));
            let harvester = self.unit(id).is_some_and(|u| u.harvest.is_some());
            if let Some(rally) = rally
                && !harvester
            {
                self.order_move(alloc::vec![id], rally);
            }
        }
    }

    /// Runs one tick of every harvester's loop, in id order (see [`economy`]), after
    /// forgetting threats not noted for [`Rules::threat_ticks`].
    fn run_economy(&mut self) {
        let (tick, memory) = (self.tick, u64::from(self.rules.threat_ticks));
        self.threats.retain(|t| t.seen + memory >= tick);
        for i in 0..self.units.len() {
            if self.units[i]
                .harvest
                .is_some_and(|h| matches!(h.job, Job::Gather | Job::Return(_)))
            {
                self.spot_threats(i);
            }
            let unit = &self.units[i];
            let Some(mut harvest) = unit.harvest else {
                continue;
            };
            // Harvest state is only made for harvester types.
            let Some(stats) = self.rules.unit(unit.kind).and_then(|t| t.harvester) else {
                continue;
            };
            let (owner, tile) = (unit.owner, unit.pos.tile());
            let idle = unit.target.is_none();
            let pos = unit.pos;
            // A move order the harvester gives itself, if any, and its route if not left to
            // the pathfinder.
            let mut order = None;
            let mut route = None;
            let mut stop = false;
            match harvest.job {
                Job::Gather if self.in_fresh_threat(owner, pos) => {
                    (harvest.job, order, route) = self.route_to_refinery(owner, tile, None, true);
                    let docked = order.is_some_and(|t| t.tile() == tile);
                    if order.is_none() || (docked && harvest.cargo == 0) {
                        harvest.job = Job::Rest(self.tick + economy::REST_TICKS);
                        (order, stop) = (None, true);
                    }
                }
                Job::Manual => {
                    if idle {
                        harvest.job = Job::Gather;
                    }
                }
                Job::Rest(until) => {
                    if self.tick >= until {
                        harvest.job = Job::Gather;
                    }
                }
                Job::Gather if idle => {
                    (order, route) = self.gather(i, &mut harvest, stats);
                }
                Job::Gather => {}
                Job::Return(refinery) => match self.building(refinery) {
                    Some(b) if b.owner == owner => {
                        if economy::touches(b, tile) {
                            harvest.job = Job::Unload(refinery);
                            let unit = &mut self.units[i];
                            unit.target = None;
                            unit.path.clear();
                            unit.stall = 0;
                        } else if idle {
                            // An unload order sticks to its refinery.
                            let only =
                                (unit.order == Some(Order::Unload(refinery))).then_some(refinery);
                            (harvest.job, order, route) =
                                self.route_to_refinery(owner, tile, only, only.is_none());
                            if only.is_some() && order.is_none() {
                                harvest.job = Job::Gather;
                            }
                        } else if unit.order.is_none() && self.heading_into_fire(i) {
                            (harvest.job, order, route) =
                                self.route_to_refinery(owner, tile, None, true);
                        }
                    }
                    _ => harvest.job = Job::Gather,
                },
                Job::Unload(refinery) => {
                    if self.building(refinery).is_some_and(|b| b.owner == owner) {
                        let amount = u32::from(per_tick_min(
                            stats.unload_rate,
                            self.tick,
                            harvest.cargo,
                            u16::MAX,
                        ));
                        harvest.cargo -= amount;
                        let credits = self.credits_mut(owner);
                        *credits = credits.saturating_add(amount);
                    }
                    if harvest.cargo == 0
                        || self.building(refinery).is_none_or(|b| b.owner != owner)
                    {
                        harvest.job = Job::Gather;
                    }
                }
            }
            self.units[i].harvest = Some(harvest);
            if stop {
                let unit = &mut self.units[i];
                unit.target = None;
                unit.path.clear();
                unit.stall = 0;
            }
            if let Some(target) = order {
                self.drive_harvester(i, target, route);
            }
        }
    }

    /// One tick of idle harvester `i` gathering on its tile (`harvest` is its state, `stats`
    /// its type's): it takes ore while there is room and ore, else looks for more ore, else
    /// heads for a refinery with what it carries, else rests. Returns where it drives, if
    /// anywhere, and the route if it is not left to the pathfinder.
    fn gather(
        &mut self,
        i: usize,
        harvest: &mut Harvest,
        stats: HarvesterStats,
    ) -> (Option<FxVec>, Option<Route>) {
        let (owner, tile) = (self.units[i].owner, self.units[i].pos.tile());
        let ore = self.map.get(tile.0, tile.1).map_or(0, |t| t.ore);
        if harvest.cargo < stats.capacity && ore > 0 {
            let room = stats.capacity - harvest.cargo;
            let take = per_tick_min(stats.gather_rate, self.tick, room, ore);
            harvest.cargo += u32::from(take);
            self.map.set_ore(tile.0, tile.1, ore - take);
            return (None, None);
        }
        let found = if harvest.cargo < stats.capacity {
            let claimed = economy::claimed_tiles(&self.units, i);
            let avoid: Vec<Threat> = self
                .threats
                .iter()
                .filter(|t| t.owner == owner)
                .copied()
                .collect();
            economy::ore_route(&self.map, tile, &claimed, &avoid)
                .map(|tiles| (tiles, !avoid.is_empty()))
        } else {
            None
        };
        if let Some((tiles, wary)) = found
            && let Some(&(x, y)) = tiles.last()
        {
            // Around threats, the pathfinder's way could lead through one.
            (Some(FxVec::tile_center(x, y)), wary.then_some(tiles))
        } else if harvest.cargo > 0 {
            let (job, order, route) = self.route_to_refinery(owner, tile, None, true);
            harvest.job = job;
            (order, route)
        } else {
            harvest.job = Job::Rest(self.tick + economy::REST_TICKS);
            (None, None)
        }
    }

    /// Sends harvester `i` to `target`, along `route` if given, else by the pathfinder.
    fn drive_harvester(&mut self, i: usize, target: FxVec, route: Option<Route>) {
        let unit = &mut self.units[i];
        let id = unit.id;
        unit.target = Some(target);
        unit.path.clear();
        unit.arrive_radius = crowd::arrival_radius(1);
        unit.stall = 0;
        match route {
            Some(tiles) => {
                unit.path = path::corners(&self.map, unit.pos, &tiles, target);
                self.drop_path_request(id);
            }
            None => self.request_path(id),
        }
    }

    /// Notes a threat for the owner of harvester `i` around every armed enemy unit, then
    /// every armed enemy building (around its [`muzzle`](combat::muzzle)), that they see
    /// and whose weapon range plus the threat margin covers the harvester, in id order (see
    /// [`economy`]).
    fn spot_threats(&mut self, i: usize) {
        let (owner, pos) = (self.units[i].owner, self.units[i].pos);
        let margin = self.rules.threat_margin;
        let threat = |centre, range, seen: bool| {
            let threat = Threat {
                owner,
                centre,
                reach: range + margin,
                seen: self.tick,
            };
            (threat.covers(pos) && seen).then_some(threat)
        };
        let units = (self.units.iter())
            .filter(|u| u.owner != owner)
            .filter_map(|u| {
                let range = self.rules.unit_weapon(u.kind)?.range;
                threat(u.pos, range, self.sees(owner, Target::Unit(u.id)))
            });
        let buildings = (self.buildings.iter())
            .filter(|b| b.owner != owner)
            .filter_map(|b| {
                let range = self.rules.building_weapon(b.kind)?.range;
                let seen = self.sees(owner, Target::Building(b.id));
                threat(combat::muzzle(b), range, seen)
            });
        let spotted: Vec<Threat> = units.chain(buildings).collect();
        for threat in spotted {
            economy::note_threat(&mut self.threats, threat);
        }
    }

    /// Whether harvester `i` stands in a fresh threat ([`World::in_fresh_threat`]) and its way
    /// leads deeper in: the neighbouring tile in the direction of its next waypoint is nearer
    /// that threat's centre than its own tile is (the rule its route search follows).
    fn heading_into_fire(&self, i: usize) -> bool {
        let unit = &self.units[i];
        let Some(&next) = unit.path.first() else {
            return false;
        };
        let (x, y) = unit.pos.tile();
        let (nx, ny) = next.tile();
        let step = (x + (nx - x).signum(), y + (ny - y).signum());
        let (here, ahead) = (FxVec::tile_center(x, y), FxVec::tile_center(step.0, step.1));
        self.threats.iter().any(|t| {
            t.owner == unit.owner
                && t.seen + 1 >= self.tick
                && t.covers(unit.pos)
                && economy::distance_sq(t.centre, ahead) < economy::distance_sq(t.centre, here)
        })
    }

    /// Whether `point` lies in a threat to `owner`'s harvesters noted this tick or the last.
    fn in_fresh_threat(&self, owner: PlayerId, point: FxVec) -> bool {
        self.threats
            .iter()
            .any(|t| t.owner == owner && t.seen + 1 >= self.tick && t.covers(point))
    }

    /// The job and move order of a harvester of `owner` at `tile` that wants to unload: to
    /// the nearest reachable refinery dock (of `only`, if given), or a rest if there is none.
    fn head_for_refinery(
        &self,
        owner: PlayerId,
        tile: (i32, i32),
        only: Option<BuildingId>,
    ) -> (Job, Option<FxVec>) {
        let (job, order, _) = self.route_to_refinery(owner, tile, only, false);
        (job, order)
    }

    /// [`World::head_for_refinery`] with the route to drive, if the harvester should not
    /// leave it to the pathfinder: when `wary` and its owner has threats on record, the way
    /// keeps away from them if it can (see [`economy`]).
    fn route_to_refinery(
        &self,
        owner: PlayerId,
        tile: (i32, i32),
        only: Option<BuildingId>,
        wary: bool,
    ) -> (Job, Option<FxVec>, Option<Route>) {
        let avoid: Vec<Threat> = if wary {
            self.threats
                .iter()
                .filter(|t| t.owner == owner)
                .copied()
                .collect()
        } else {
            Vec::new()
        };
        let buildings = match only {
            Some(id) => match self.buildings.binary_search_by_key(&id, |b| b.id) {
                Ok(i) => core::slice::from_ref(&self.buildings[i]),
                Err(_) => &[],
            },
            None => &self.buildings[..],
        };
        match economy::nearest_dock(
            &self.rules,
            &self.map,
            &self.pathfinder,
            buildings,
            owner,
            tile,
            &avoid,
        ) {
            Some((refinery, tiles)) if let Some(&(x, y)) = tiles.last() => {
                let route = (!avoid.is_empty()).then_some(tiles);
                (Job::Return(refinery), Some(FxVec::tile_center(x, y)), route)
            }
            _ => (Job::Rest(self.tick + economy::REST_TICKS), None, None),
        }
    }

    /// Queues `id` for a path to its target, restarting its search if it is under way.
    pub(crate) fn request_path(&mut self, id: UnitId) {
        if self.path_queue.front() == Some(&id) {
            self.pathfinder.cancel();
        } else if !self.path_queue.contains(&id) {
            self.path_queue.push_back(id);
        }
    }

    /// Takes `id` out of the path queue, abandoning its search if it is under way.
    fn drop_path_request(&mut self, id: UnitId) {
        if self.path_queue.front() == Some(&id) {
            self.pathfinder.cancel();
        }
        self.path_queue.retain(|&queued| queued != id);
    }

    /// Serves the path queue within the tick's budget (see [`World::step`]).
    fn find_paths(&mut self) {
        let mut budget = PATH_NODES_PER_TICK;
        while budget > 0 {
            let Some(&id) = self.path_queue.front() else {
                break;
            };
            let Some(i) = self.unit_index(id) else {
                self.pathfinder.cancel();
                self.path_queue.pop_front();
                continue;
            };
            let unit = &self.units[i];
            let Some(target) = unit.target else {
                self.pathfinder.cancel();
                self.path_queue.pop_front();
                continue;
            };
            if self.pathfinder.progress().is_none() {
                match self
                    .pathfinder
                    .begin(unit.pos.tile(), target.tile(), &mut budget)
                {
                    Ok(true) => {}
                    Ok(false) => break,
                    // Units stand on passable tiles and targets are on the map, so this is a
                    // broken invariant; stopping the unit keeps the game running and in step.
                    Err(_) => {
                        self.units[i].target = None;
                        self.path_queue.pop_front();
                        continue;
                    }
                }
            }
            let Some(tiles) = self.pathfinder.advance(&mut budget) else {
                break;
            };
            // A finished search's path holds at least its start.
            let Some(&last) = tiles.last() else {
                self.path_queue.pop_front();
                continue;
            };
            let end = if last == target.tile() {
                target
            } else {
                FxVec::tile_center(last.0, last.1)
            };
            let unit = &mut self.units[i];
            unit.path = path::smooth(&self.map, unit.pos, &tiles, end);
            self.path_queue.pop_front();
        }
        self.path_nodes = PATH_NODES_PER_TICK - budget;
    }

    pub(crate) fn unit_index(&self, id: UnitId) -> Option<usize> {
        self.units.binary_search_by_key(&id, |unit| unit.id).ok()
    }

    pub(crate) fn unit_mut(&mut self, id: UnitId) -> Option<&mut Unit> {
        self.unit_index(id).map(|i| &mut self.units[i])
    }
}

/// Tiles to drive along, from the unit's tile to its destination's.
type Route = Vec<(i32, i32)>;

/// The share of `rate` in tick `tick` ([`economy::per_tick`]), but at most `a` and `b`.
fn per_tick_min(rate: u32, tick: u64, a: u32, b: u16) -> u16 {
    let share = economy::per_tick(rate, tick).min(a);
    // Past `u16::MAX` the share is above `b` too.
    u16::try_from(share).map_or(b, |share| share.min(b))
}

/// Moves `unit` one tick along its waypoints, if it has any (see [`World::step`]), or one
/// side step in direction `side_step` if that is given and clear. Returns `true` if the move
/// was blocked; the unit then stands at the stop point with its waypoints dropped.
fn advance(map: &Map, unit: &mut Unit, side_step: Option<FxVec>) -> bool {
    crowd::skip_passed_waypoint(map, unit);
    let Some(&next) = unit.path.first() else {
        return false;
    };
    if let Some(direction) = side_step
        && (next - unit.pos).length() > unit.speed
    {
        let to = unit
            .pos
            .step_towards(unit.pos + direction * unit.speed, unit.speed);
        if blocked_stop(map, unit.pos, to).is_none() && blocked_stop(map, to, next).is_none() {
            unit.pos = to;
            return false;
        }
    }
    let mut budget = unit.speed;
    while let Some(&next) = unit.path.first() {
        let to = unit.pos.step_towards(next, budget);
        if let Some(stop) = blocked_stop(map, unit.pos, to) {
            unit.pos = stop;
            unit.path.clear();
            return true;
        }
        let travelled = length_ceil(to - unit.pos);
        unit.pos = to;
        if to != next {
            break;
        }
        unit.path.remove(0);
        budget -= travelled;
        if budget <= Fx::ZERO {
            break;
        }
    }
    if unit.path.is_empty() {
        unit.target = None;
        unit.stall = 0;
    }
    false
}

/// The length of `v`, rounded up to the next raw unit.
fn length_ceil(v: FxVec) -> Fx {
    let floor = v.length();
    let (x, y) = (i64::from(v.x.raw()), i64::from(v.y.raw()));
    let f = i64::from(floor.raw());
    if f * f < x * x + y * y {
        floor + Fx::EPSILON
    } else {
        floor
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

    let start = from.tile();
    let (mut tx, mut ty) = (ax.tile(start.0), ay.tile(start.1));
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
    // `num <= den` keeps the offset within `0..=delta`, so it always fits.
    start + i32::try_from(offset).unwrap_or(delta)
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
    for &blocked in map.blocked_layer() {
        hash.u8(u8::from(blocked));
    }
}

/// The building with `id` in `buildings` (sorted by id) if `player` owns it.
fn own_building_mut(
    buildings: &mut [Building],
    player: PlayerId,
    id: BuildingId,
) -> Option<&mut Building> {
    let i = buildings.binary_search_by_key(&id, |b| b.id).ok()?;
    let building = &mut buildings[i];
    (building.owner == player).then_some(building)
}

/// Feeds a building's `production` into `hash` (see [`World::checksum`]).
fn hash_production(hash: &mut Fnv1a, production: &Production) {
    hash.u64(production.queue.len() as u64);
    for item in &production.queue {
        match *item {
            Item::Unit(kind) => {
                hash.u8(0);
                hash.u16(kind.0);
            }
            Item::Building(kind) => {
                hash.u8(1);
                hash.u16(kind.0);
            }
        }
    }
    hash.u32(production.progress);
    hash.u32(production.spent);
    match production.rally {
        None => hash.u8(0),
        Some(p) => {
            hash.u8(1);
            hash.fx_vec(p);
        }
    }
}

/// Feeds `unit` into `hash` (see [`World::checksum`]).
fn hash_unit(hash: &mut Fnv1a, unit: &Unit) {
    hash.u32(unit.id.0);
    hash.u8(unit.owner.0);
    hash.u16(unit.kind.0);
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
    hash.u64(unit.path.len() as u64);
    for &waypoint in &unit.path {
        hash.fx_vec(waypoint);
    }
    hash.fx(unit.arrive_radius);
    hash.u8(unit.stall);
    match unit.harvest {
        None => hash.u8(0),
        Some(harvest) => {
            hash.u8(1);
            hash.u32(harvest.cargo);
            match harvest.job {
                Job::Gather => hash.u8(0),
                Job::Return(b) => {
                    hash.u8(1);
                    hash.u32(b.0);
                }
                Job::Unload(b) => {
                    hash.u8(2);
                    hash.u32(b.0);
                }
                Job::Rest(until) => {
                    hash.u8(3);
                    hash.u64(until);
                }
                Job::Manual => hash.u8(4),
            }
        }
    }
    match unit.order {
        None => hash.u8(0),
        Some(order) => {
            hash.u8(1);
            hash_order(hash, order);
        }
    }
    hash.u64(unit.queue.len() as u64);
    for &order in &unit.queue {
        hash_order(hash, order);
    }
    hash.u32(unit.health);
    hash.u32(unit.cooldown);
    hash_aim(hash, unit.aim);
}

/// Feeds an aim into `hash`: `u8` `0` for none, or `1` followed by the target
/// ([`hash_target`]).
fn hash_aim(hash: &mut Fnv1a, aim: Option<Target>) {
    match aim {
        None => hash.u8(0),
        Some(target) => {
            hash.u8(1);
            hash_target(hash, target);
        }
    }
}

/// Feeds `order` into `hash`: a `u8` tag (move 0, harvest 1, unload 2, attack 3,
/// attack-move 4, guard 5), then the target (x then y), the tile (`i32` x then y), the
/// refinery id (`u32`), the attacked target ([`hash_target`]) or the point (x then y).
fn hash_order(hash: &mut Fnv1a, order: Order) {
    match order {
        Order::Attack(target) => {
            hash.u8(3);
            hash_target(hash, target);
        }
        Order::AttackMove(p) => {
            hash.u8(4);
            hash.fx_vec(p);
        }
        Order::Guard(p) => {
            hash.u8(5);
            hash.fx_vec(p);
        }
        Order::Move(p) => {
            hash.u8(0);
            hash.fx_vec(p);
        }
        Order::Harvest((x, y)) => {
            hash.u8(1);
            hash.i32(x);
            hash.i32(y);
        }
        Order::Unload(b) => {
            hash.u8(2);
            hash.u32(b.0);
        }
    }
}

/// Feeds `target` into `hash`: `u8` `0` and the unit id, or `1` and the building id
/// (`u32`).
fn hash_target(hash: &mut Fnv1a, target: Target) {
    match target {
        Target::Unit(id) => {
            hash.u8(0);
            hash.u32(id.0);
        }
        Target::Building(id) => {
            hash.u8(1);
            hash.u32(id.0);
        }
    }
}

/// Feeds `projectile` into `hash` (see [`World::checksum`]).
fn hash_wreck(hash: &mut Fnv1a, w: &Wreck) {
    hash.u32(w.id.0);
    hash.u8(w.owner.0);
    match w.of {
        Wrecked::Unit(kind) => {
            hash.u8(0);
            hash.u16(kind.0);
        }
        Wrecked::Building { kind, origin, size } => {
            hash.u8(1);
            hash.u16(kind.0);
            hash.i32(origin.0);
            hash.i32(origin.1);
            hash.i32(size.0);
            hash.i32(size.1);
        }
    }
    hash.fx_vec(w.pos);
    hash.u64(w.expires);
}

fn hash_projectile(hash: &mut Fnv1a, p: &Projectile) {
    hash.u32(p.id.0);
    hash.u8(p.owner.0);
    hash.u16(p.weapon.0);
    hash.fx_vec(p.from);
    hash.fx_vec(p.pos);
    hash.fx_vec(p.prev_pos);
    hash_target(hash, p.target);
    hash.fx_vec(p.aim);
}

/// Whether `order` is one `unit` can carry out: anyone moves, only harvesters harvest and
/// unload, only armed units attack, attack-move and guard.
fn order_applies(rules: &Rules, unit: &Unit, order: Order) -> bool {
    match order {
        Order::Move(_) => true,
        Order::Harvest(_) | Order::Unload(_) => unit.harvest.is_some(),
        Order::Attack(_) | Order::AttackMove(_) | Order::Guard(_) => combat::armed(rules, unit),
    }
}

/// The 64-bit FNV-1a hash of a byte stream, with helpers that feed values as little-endian
/// bytes.
///
/// Written out by hand rather than built on `core::hash::Hash`, whose derived output is not
/// guaranteed to stay the same across Rust versions.
pub(crate) struct Fnv1a(u64);

impl Fnv1a {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    pub(crate) const fn new() -> Fnv1a {
        Fnv1a(Self::OFFSET_BASIS)
    }

    pub(crate) fn bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(Self::PRIME);
        }
    }

    pub(crate) fn u8(&mut self, value: u8) {
        self.bytes(&[value]);
    }

    pub(crate) fn u16(&mut self, value: u16) {
        self.bytes(&value.to_le_bytes());
    }

    pub(crate) fn u32(&mut self, value: u32) {
        self.bytes(&value.to_le_bytes());
    }

    pub(crate) fn u64(&mut self, value: u64) {
        self.bytes(&value.to_le_bytes());
    }

    pub(crate) fn i32(&mut self, value: i32) {
        self.bytes(&value.to_le_bytes());
    }

    pub(crate) fn fx(&mut self, value: Fx) {
        self.i32(value.raw());
    }

    pub(crate) fn fx_vec(&mut self, value: FxVec) {
        self.fx(value.x);
        self.fx(value.y);
    }

    /// A length-prefixed string: its byte length (`u64`), then its UTF-8 bytes.
    pub(crate) fn str(&mut self, value: &str) {
        self.u64(value.len() as u64);
        self.bytes(value.as_bytes());
    }

    pub(crate) const fn finish(&self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Terrain;
    use crate::rules::tests::rules;
    use alloc::boxed::Box;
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
        Command::move_to(PlayerId(0), units.to_vec(), target)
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

    /// Spawns a unit at `from` on `map`, gives it the single waypoint `to` (no pathfinding)
    /// and steps until it has arrived or been blocked, which drops its waypoints. Tests the
    /// rule every leg of a path obeys.
    fn travel(map: Map, from: FxVec, to: FxVec, speed: Fx) -> Unit {
        let mut world = World::new(rules(), map, 0);
        let id = world.spawn_with_speed(from, speed);
        let u = world.unit_mut(id).expect("spawned");
        u.target = Some(to);
        u.path = vec![to];
        for _ in 0..1000 {
            world.step(&[]);
            if unit(&world, id).path.is_empty() {
                return unit(&world, id).clone();
            }
        }
        panic!("still travelling");
    }

    // ---------------------------------------------------------------------------------------
    // Ticks and commands
    // ---------------------------------------------------------------------------------------

    fn queue_move(units: &[UnitId], target: FxVec) -> Command {
        Command::Order {
            player: PlayerId(0),
            units: units.to_vec(),
            order: Order::Move(target),
            queue: true,
        }
    }

    #[test]
    fn queued_moves_run_one_after_another() {
        let mut world = World::new(rules(), Map::new(12, 12), 1);
        let id = world.spawn_with_speed(centre(1, 1), Fx::from_ratio(1, 2));
        let (a, b, c) = (centre(6, 1), centre(6, 6), centre(1, 6));
        world.step(&[
            move_to(&[id], a),
            queue_move(&[id], b),
            queue_move(&[id], c),
        ]);
        assert_eq!(unit(&world, id).order, Some(Order::Move(a)));
        assert_eq!(unit(&world, id).queue, [Order::Move(b), Order::Move(c)]);
        // Each leg ends where it should before the next one starts.
        let mut visited = Vec::new();
        for _ in 0..200 {
            world.step(&[]);
            let u = unit(&world, id);
            if u.target.is_none() && visited.last() != Some(&u.pos) {
                visited.push(u.pos);
            }
        }
        assert_eq!(visited, [a, b, c]);
        assert_eq!(unit(&world, id).order, None);
        assert!(unit(&world, id).queue.is_empty());
    }

    #[test]
    fn queueing_on_an_idle_unit_starts_at_once_and_an_order_replaces_the_queue() {
        let mut world = World::new(rules(), Map::new(12, 12), 1);
        let id = world.spawn_with_speed(centre(1, 1), Fx::ZERO);
        world.step(&[queue_move(&[id], centre(5, 5))]);
        assert_eq!(unit(&world, id).target, Some(centre(5, 5)));
        assert!(unit(&world, id).queue.is_empty());
        world.step(&[
            queue_move(&[id], centre(6, 6)),
            queue_move(&[id], centre(7, 7)),
        ]);
        assert_eq!(unit(&world, id).queue.len(), 2);
        // A plain order drops the queue and goes at once.
        world.step(&[move_to(&[id], centre(2, 8))]);
        assert_eq!(unit(&world, id).target, Some(centre(2, 8)));
        assert!(unit(&world, id).queue.is_empty());
        // An order to an impassable tile is ignored whole: the queue stays too.
        world.step(&[queue_move(&[id], centre(6, 6))]);
        world.step(&[move_to(&[id], centre(-1, 3))]);
        assert_eq!(unit(&world, id).target, Some(centre(2, 8)));
        assert_eq!(unit(&world, id).queue, [Order::Move(centre(6, 6))]);
    }

    #[test]
    fn only_harvesters_take_harvest_and_unload_orders() {
        let mut world = World::new(rules(), Map::new(8, 8), 1);
        let id = world.spawn_with_speed(centre(1, 1), Fx::ZERO);
        let harvest = Command::Order {
            player: PlayerId(0),
            units: vec![id],
            order: Order::Harvest((5, 5)),
            queue: false,
        };
        world.step(&[harvest]);
        assert_eq!(unit(&world, id).target, None);
        assert_eq!(unit(&world, id).order, None);
    }

    #[test]
    fn step_increments_the_tick() {
        let mut world = World::new(rules(), Map::new(2, 2), 1);
        assert_eq!(world.tick(), 0);
        for expected in 1..=3 {
            world.step(&[]);
            assert_eq!(world.tick(), expected);
        }
    }

    // Zero-speed units below keep their targets, so the effect of each command stays visible.

    #[test]
    fn move_sets_the_target_of_listed_units_only() {
        let mut world = World::new(rules(), Map::new(8, 8), 1);
        let a = world.spawn_with_speed(centre(1, 1), Fx::ZERO);
        let b = world.spawn_with_speed(centre(2, 1), Fx::ZERO);
        let c = world.spawn_with_speed(centre(3, 1), Fx::ZERO);
        let target = centre(6, 6);
        world.step(&[move_to(&[c, a], target)]);
        assert_eq!(unit(&world, a).target, Some(target));
        assert_eq!(unit(&world, b).target, None);
        assert_eq!(unit(&world, c).target, Some(target));
    }

    #[test]
    fn later_moves_override_earlier_ones_in_the_same_step() {
        let mut world = World::new(rules(), Map::new(8, 8), 1);
        let a = world.spawn_with_speed(centre(1, 1), Fx::ZERO);
        let b = world.spawn_with_speed(centre(2, 1), Fx::ZERO);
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
            let mut world = World::new(rules(), Map::new(8, 8), 1);
            let a = world.spawn_with_speed(centre(1, 1), Fx::from_ratio(1, 4));
            let b = world.spawn_with_speed(centre(2, 1), Fx::from_ratio(1, 4));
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
        let mut world = World::new(rules(), map_with_mountains(4, 4, &[(2, 2)]), 1);
        let id = world.spawn_with_speed(centre(0, 0), Fx::ZERO);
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
        let mut world = World::new(rules(), Map::new(8, 3), 1);
        let speed = Fx::from_ratio(3, 10);
        let start = centre(0, 1);
        let target = centre(5, 1);
        let id = world.spawn_with_speed(start, speed);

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
        let mut world = World::new(rules(), Map::new(8, 8), 1);
        let speed = Fx::from_ratio(1, 20);
        let target = centre(4, 3);
        let id = world.spawn_with_speed(centre(1, 1), speed);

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
            let mut world = World::new(rules(), Map::new(4, 4), 1);
            let pos = raw_vec(TILE + 12_345, 2 * TILE + 1);
            let id = world.spawn_with_speed(pos, speed);
            world.step(&[move_to(&[id], pos)]);
            assert_eq!(unit(&world, id).pos, pos, "speed {speed}");
            assert_eq!(unit(&world, id).target, None, "speed {speed}");
        }
    }

    #[test]
    fn zero_speed_units_keep_their_target_without_moving() {
        let mut world = World::new(rules(), Map::new(4, 4), 1);
        let id = world.spawn_with_speed(centre(0, 0), Fx::ZERO);
        world.step(&[move_to(&[id], centre(3, 3))]);
        for _ in 0..10 {
            world.step(&[]);
        }
        assert_eq!(unit(&world, id).pos, centre(0, 0));
        assert_eq!(unit(&world, id).target, Some(centre(3, 3)));
    }

    #[test]
    fn idle_units_are_unaffected() {
        let mut world = World::new(rules(), Map::new(6, 6), 1);
        let mover = world.spawn_with_speed(centre(0, 0), Fx::ONE);
        let idle = world.spawn_with_speed(centre(2, 3), Fx::ONE);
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
        let mut world = World::new(rules(), Map::new(8, 3), 1);
        let id = world.spawn_with_speed(centre(0, 1), Fx::from_ratio(1, 4));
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
        let mut world = World::new(rules(), map_with_mountains(6, 6, &[(3, 4)]), 1);
        let arriving = world.spawn_with_speed(centre(0, 0), Fx::ONE);
        let detour = world.spawn_with_speed(centre(1, 4), Fx::ONE);
        let idle = world.spawn_with_speed(centre(5, 0), Fx::ONE);
        world.step(&[
            move_to(&[arriving], centre(2, 0)),
            move_to(&[detour], centre(5, 4)),
        ]);
        world.step(&[]);

        // `arriving` has just stopped on its target.
        let u = unit(&world, arriving);
        assert_eq!(u.target, None);
        assert_ne!(u.prev_pos, u.pos);
        // `detour` goes around the mountain and stops on its last step.
        let steps = run_until_idle(&mut world, detour, 20);
        assert!(steps > 0);
        let u = unit(&world, detour);
        assert_eq!(u.pos, centre(5, 4));
        assert_ne!(u.prev_pos, u.pos);
        for _ in 0..3 {
            world.step(&[]);
            for id in [arriving, detour, idle] {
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
        let mut world = World::new(rules(), Map::new(3, 3), 1);
        let id = world.spawn_with_speed(centre(1, 1), Fx::from_int(10));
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

    /// A 3×2 map with a mountain, rock and ore; one unit two steps into a move, one idle of
    /// player 1, and a 1×1 building of player 1 on the rock. The two units are within range
    /// of each other, so each has fired a shell at the other, still in flight.
    fn small_scenario() -> World {
        let mut map = map_with_mountains(3, 2, &[(1, 0)]);
        map.set_terrain(2, 1, Terrain::Rock);
        map.set_ore(0, 1, 500);
        let mut world = World::new(rules(), map, 42);
        let mover = world.spawn_with_speed(centre(0, 0), Fx::from_ratio(1, 4));
        let idle = world.spawn_with_speed(centre(2, 0), Fx::from_ratio(1, 10));
        world.unit_mut(idle).expect("spawned").owner = PlayerId(1);
        world
            .spawn_building(PlayerId(1), BuildingKind(2), (2, 1))
            .expect("rock");
        world.step(&[move_to(&[mover], centre(0, 1))]);
        world.step(&[]);
        // A wreck, as if a unit had been destroyed (none is in two steps of this setup).
        world.wrecks.push(Wreck {
            id: crate::destruction::WreckId(0),
            owner: PlayerId(1),
            of: Wrecked::Unit(UnitKind(1)),
            pos: centre(1, 1),
            expires: 90,
        });
        world.next_wreck_id = 1;
        // A threat, as if a harvester of player 1 had been shot at (none is in this setup).
        world.threats.push(Threat {
            owner: PlayerId(1),
            centre: centre(0, 0),
            reach: Fx::from_int(4),
            seen: 1,
        });
        world
    }

    // Frozen: a failure means the hashed state or its order changed. That is intended when new
    // state is added to the checksum (update the value), and a desync bug otherwise. The value
    // before combat state was cross-checked against an independent Python implementation of
    // the documented order; M3-01 updated it from this implementation, with the new state
    // pinned field by field above it.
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
                    owner: PlayerId(0),
                    kind: UnitKind(0),
                    pos: raw_vec(half, TILE),
                    prev_pos: raw_vec(half, 3 * TILE / 4),
                    target: Some(raw_vec(half, TILE + half)),
                    path: vec![raw_vec(half, TILE + half)],
                    speed: Fx::from_raw(TILE / 4),
                    arrive_radius: Fx::from_raw(45_875),
                    stall: 0,
                    harvest: None,
                    order: Some(Order::Move(raw_vec(half, TILE + half))),
                    queue: Vec::new(),
                    health: 100,
                    cooldown: 4,
                    aim: Some(Target::Unit(UnitId(1))),
                },
                Unit {
                    id: UnitId(1),
                    owner: PlayerId(1),
                    kind: UnitKind(0),
                    pos: raw_vec(2 * TILE + half, half),
                    prev_pos: raw_vec(2 * TILE + half, half),
                    target: None,
                    path: Vec::new(),
                    speed: Fx::from_raw(TILE / 10),
                    arrive_radius: Fx::ZERO,
                    stall: 0,
                    harvest: None,
                    order: None,
                    queue: Vec::new(),
                    health: 100,
                    cooldown: 4,
                    aim: Some(Target::Unit(UnitId(0))),
                },
            ]
        );
        assert_eq!(world.projectiles().len(), 2);
        assert_eq!(
            world.projectiles()[0],
            Projectile {
                id: combat::ProjectileId(0),
                owner: PlayerId(0),
                weapon: crate::rules::WeaponKind(0),
                from: raw_vec(half, half),
                pos: raw_vec(TILE + half, half),
                prev_pos: raw_vec(TILE, half),
                target: Target::Unit(UnitId(1)),
                aim: raw_vec(2 * TILE + half, half),
            }
        );
        assert_eq!(world.buildings()[0].health, 500);
        assert_eq!(
            world.wrecks(),
            [Wreck {
                id: crate::destruction::WreckId(0),
                owner: PlayerId(1),
                of: Wrecked::Unit(UnitKind(1)),
                pos: raw_vec(TILE + half, TILE + half),
                expires: 90,
            }]
        );
        assert_eq!(world.checksum(), 0x6167_1194_5e6e_ba77);
    }

    /// Half a tile in raw units.
    const fn half() -> i32 {
        TILE / 2
    }

    /// Gives unit 1 of [`small_scenario`] an empty hold and `job`.
    fn set_job(world: &mut World, job: Job) {
        world.units[1].harvest = Some(Harvest { cargo: 0, job });
    }

    #[test]
    fn checksum_changes_when_any_piece_of_state_changes() {
        type Mutation = (&'static str, fn(&mut World));
        let base = small_scenario();
        let mutations: [Mutation; 109] = [
            ("health", |w| w.units[0].health -= 1),
            ("cooldown", |w| w.units[0].cooldown += 1),
            ("aim cleared", |w| w.units[0].aim = None),
            ("aim unit", |w| {
                w.units[0].aim = Some(Target::Unit(UnitId(0)))
            }),
            ("aim building", |w| {
                w.units[0].aim = Some(Target::Building(BuildingId(1)));
            }),
            ("order attack", |w| {
                w.units[0].order = Some(Order::Attack(Target::Unit(UnitId(1))));
            }),
            ("attack building", |w| {
                w.units[0].order = Some(Order::Attack(Target::Building(BuildingId(1))));
            }),
            ("order attack-move", |w| {
                w.units[0].order = Some(Order::AttackMove(raw_vec(half(), TILE + half())));
            }),
            ("order guard", |w| {
                w.units[0].order = Some(Order::Guard(raw_vec(half(), TILE + half())));
            }),
            ("building health", |w| w.buildings[0].health -= 1),
            ("building cooldown", |w| w.buildings[0].cooldown += 1),
            ("building aim unit", |w| {
                w.buildings[0].aim = Some(Target::Unit(UnitId(0)));
            }),
            ("building aim building", |w| {
                w.buildings[0].aim = Some(Target::Building(BuildingId(1)));
            }),
            ("standing count", |w| w.standings.push(Standing::Absent)),
            ("standing defeated", |w| {
                w.standings[0] = Standing::Defeated { tick: 0 };
            }),
            ("standing tick", |w| {
                w.standings[0] = Standing::Defeated { tick: 1 };
            }),
            ("standing absent", |w| w.standings[0] = Standing::Absent),
            ("threat count", |w| {
                w.threats.clear();
            }),
            ("threat owner", |w| w.threats[0].owner = PlayerId(0)),
            ("threat centre", |w| w.threats[0].centre.y += Fx::EPSILON),
            ("threat reach", |w| w.threats[0].reach += Fx::EPSILON),
            ("threat seen", |w| w.threats[0].seen += 1),
            ("next wreck id", |w| w.next_wreck_id += 1),
            ("wreck count", |w| {
                w.wrecks.clear();
            }),
            ("wreck id", |w| {
                w.wrecks[0].id = crate::destruction::WreckId(1)
            }),
            ("wreck owner", |w| w.wrecks[0].owner = PlayerId(0)),
            ("wreck kind", |w| {
                w.wrecks[0].of = Wrecked::Unit(UnitKind(0))
            }),
            ("wreck of building", |w| {
                w.wrecks[0].of = Wrecked::Building {
                    kind: BuildingKind(1),
                    origin: (0, 0),
                    size: (1, 1),
                };
            }),
            ("wreck pos", |w| w.wrecks[0].pos.y += Fx::EPSILON),
            ("wreck expires", |w| w.wrecks[0].expires += 1),
            ("next projectile id", |w| w.next_projectile_id += 1),
            ("projectile count", |w| {
                w.projectiles.pop();
            }),
            ("projectile id", |w| {
                w.projectiles[1].id = combat::ProjectileId(2)
            }),
            ("projectile owner", |w| w.projectiles[0].owner = PlayerId(1)),
            ("projectile weapon", |w| {
                w.projectiles[0].weapon = crate::rules::WeaponKind(1);
            }),
            ("projectile from", |w| {
                w.projectiles[0].from.x += Fx::EPSILON
            }),
            ("projectile pos", |w| w.projectiles[0].pos.x += Fx::EPSILON),
            ("projectile prev_pos", |w| {
                w.projectiles[0].prev_pos.y += Fx::EPSILON
            }),
            ("projectile target", |w| {
                w.projectiles[0].target = Target::Building(BuildingId(1));
            }),
            ("projectile aim", |w| w.projectiles[0].aim.x += Fx::EPSILON),
            ("vision count", |w| {
                w.visions.pop();
            }),
            ("remembered building", |w| {
                let remembered = &mut w.visions[0].remembered;
                if remembered.pop().is_none() {
                    remembered.push(crate::vision::Remembered {
                        id: BuildingId(7),
                        owner: PlayerId(1),
                        kind: BuildingKind(0),
                        origin: (0, 0),
                        size: (1, 1),
                    });
                }
            }),
            ("explored tile", |w| {
                let tile = &mut w.visions[0].tiles[0];
                *tile = match *tile {
                    Sight::Unexplored => Sight::Explored,
                    _ => Sight::Unexplored,
                };
            }),
            ("tick", |w| w.tick += 1),
            ("rng", |w| {
                w.rng.next_u32();
            }),
            ("rules", |w| w.rules_hash ^= 1),
            ("terrain", |w| w.map.set_terrain(0, 0, Terrain::Dunes)),
            ("ore", |w| w.map.set_ore(1, 1, 1)),
            ("height", |w| w.map.set_corner_height(3, 2, 1)),
            ("blocked", |w| w.map.set_blocked(0, 0, true)),
            ("next unit id", |w| w.next_unit_id += 1),
            ("unit count", |w| {
                w.units.pop();
            }),
            ("id", |w| w.units[1].id = UnitId(2)),
            ("owner", |w| w.units[0].owner = PlayerId(1)),
            ("kind", |w| w.units[0].kind = UnitKind(1)),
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
            ("waypoint added", |w| w.units[1].path.push(FxVec::ZERO)),
            ("waypoint dropped", |w| w.units[0].path.clear()),
            ("waypoint.x", |w| w.units[0].path[0].x += Fx::EPSILON),
            ("waypoint.y", |w| w.units[0].path[0].y += Fx::EPSILON),
            ("arrive radius", |w| w.units[0].arrive_radius += Fx::EPSILON),
            ("stall", |w| w.units[0].stall += 1),
            ("harvest", |w| w.units[1].harvest = Some(Harvest::NEW)),
            ("cargo", |w| {
                w.units[1].harvest = Some(Harvest {
                    cargo: 1,
                    job: Job::Gather,
                });
            }),
            ("job return", |w| set_job(w, Job::Return(BuildingId(0)))),
            ("return to", |w| set_job(w, Job::Return(BuildingId(1)))),
            ("job unload", |w| set_job(w, Job::Unload(BuildingId(0)))),
            ("job rest", |w| set_job(w, Job::Rest(0))),
            ("rest until", |w| set_job(w, Job::Rest(1))),
            ("job manual", |w| set_job(w, Job::Manual)),
            ("order cleared", |w| w.units[0].order = None),
            ("order move", |w| {
                w.units[1].order = Some(Order::Move(FxVec::ZERO))
            }),
            ("move target", |w| {
                w.units[0].order = Some(Order::Move(FxVec::ZERO));
            }),
            ("order harvest", |w| {
                w.units[1].order = Some(Order::Harvest((0, 0)))
            }),
            ("harvest tile", |w| {
                w.units[1].order = Some(Order::Harvest((0, 1)))
            }),
            ("order unload", |w| {
                w.units[1].order = Some(Order::Unload(BuildingId(0)));
            }),
            ("unload at", |w| {
                w.units[1].order = Some(Order::Unload(BuildingId(1)))
            }),
            ("queued", |w| w.units[0].queue.push(Order::Harvest((0, 0)))),
            ("queued order", |w| {
                w.units[0].queue.push(Order::Harvest((0, 0)));
                w.units[0].queue.push(Order::Harvest((1, 0)));
            }),
            ("credits entry", |w| w.credits.push(0)),
            ("credits", |w| *w.credits_mut(PlayerId(0)) = 1),
            ("path queue", |w| w.path_queue.push_back(UnitId(1))),
            ("search", |w| {
                assert!(w.pathfinder.begin((0, 0), (0, 1), &mut 1).unwrap());
            }),
            ("search nodes", |w| {
                assert!(w.pathfinder.begin((0, 0), (0, 1), &mut 1).unwrap());
                w.pathfinder.advance(&mut 1);
            }),
            ("path nodes", |w| w.path_nodes += 1),
            ("next building id", |w| w.next_building_id += 1),
            ("building count", |w| {
                w.buildings.pop();
            }),
            ("building id", |w| w.buildings[0].id = BuildingId(1)),
            ("building owner", |w| w.buildings[0].owner = PlayerId(0)),
            ("building kind", |w| w.buildings[0].kind = BuildingKind(1)),
            ("building x", |w| w.buildings[0].origin.0 += 1),
            ("building y", |w| w.buildings[0].origin.1 += 1),
            ("building width", |w| w.buildings[0].size.0 += 1),
            ("building height", |w| w.buildings[0].size.1 += 1),
            ("queue", |w| {
                w.buildings[0]
                    .production
                    .queue
                    .push(Item::Unit(UnitKind(0)));
            }),
            ("queued building", |w| {
                w.buildings[0]
                    .production
                    .queue
                    .push(Item::Building(BuildingKind(0)));
            }),
            ("queued kind", |w| {
                w.buildings[0]
                    .production
                    .queue
                    .push(Item::Unit(UnitKind(1)));
            }),
            ("progress", |w| w.buildings[0].production.progress += 1),
            ("spent", |w| w.buildings[0].production.spent += 1),
            ("rally", |w| {
                w.buildings[0].production.rally = Some(FxVec::ZERO)
            }),
            ("rally x", |w| {
                w.buildings[0].production.rally = Some(FxVec::new(Fx::EPSILON, Fx::ZERO));
            }),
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
        let mut checksums = [(3, 2), (2, 3), (6, 1)]
            .map(|(w, h)| World::new(rules(), Map::new(w, h), 1).checksum());
        checksums.sort_unstable();
        assert!(checksums.windows(2).all(|pair| pair[0] != pair[1]));
        // And the rules: the same world with other rules differs.
        let mut other = rules();
        other.build_distance += 1;
        let mut checksums = [rules(), other].map(|r| World::new(r, Map::new(3, 2), 1).checksum());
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
    fn units_climb_plateaus_by_their_ramps() {
        let map = plateau_with_ramp();
        assert!((0..7).all(|y| (y == 2 || y == 3 || y == 4) == map.is_passable(5, y)));
        let mut world = World::new(rules(), map, 0);
        let speed = Fx::from_ratio(1, 3);
        let at_cliff = world.spawn_with_speed(centre(1, 0), speed);
        let on_ramp = world.spawn_with_speed(centre(1, 3), speed);
        let down = world.spawn_with_speed(centre(9, 6), speed);
        let orders = [
            (at_cliff, centre(9, 0)),
            (on_ramp, centre(9, 3)),
            (down, centre(1, 6)),
        ];
        let commands: Vec<_> = orders.iter().map(|&(id, to)| move_to(&[id], to)).collect();
        world.step(&commands);
        for _ in 0..120 {
            world.step(&[]);
            for u in world.units() {
                // Column 5 is a cliff except where the ramp crosses it.
                let (tx, ty) = u.pos.tile();
                assert!(world.map().is_passable(tx, ty), "{u:?}");
                assert!(tx != 5 || (2..=4).contains(&ty), "{u:?}");
            }
        }
        // Everyone got there: the two from the lowland by the ramp, one down it. The one
        // from the north-west and the one from the south-east cross on the ramp.
        for (id, to) in orders {
            let u = unit(&world, id);
            assert_eq!((u.pos, u.target), (to, None), "{id:?}");
        }
        assert_eq!(world.map().height_at(centre(9, 0)), Fx::from_int(4));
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
        let mut world = World::new(rules(), plateau_with_ramp(), 0);
        let id = world.spawn_with_speed(centre(1, 1), Fx::ONE);
        world.step(&[move_to(&[id], centre(5, 0))]);
        assert_eq!(world.unit(id).expect("spawned").target, None);
        world.step(&[move_to(&[id], centre(5, 2))]);
        assert_eq!(world.unit(id).expect("spawned").target, Some(centre(5, 2)));
    }

    // ---------------------------------------------------------------------------------------
    // Paths
    // ---------------------------------------------------------------------------------------

    /// A `side`×`side` sand map split by a mountain wall down column `side / 2`, open only in
    /// the bottom row, so crossing it takes a long search.
    fn split_map(side: i32) -> Map {
        let wall: Vec<_> = (0..side - 1).map(|y| (side / 2, y)).collect();
        map_with_mountains(side, side, &wall)
    }

    #[test]
    fn units_follow_paths_around_obstacles() {
        let mut world = World::new(rules(), split_map(12), 1);
        let id = world.spawn_with_speed(centre(2, 2), Fx::from_ratio(1, 3));
        world.step(&[move_to(&[id], centre(9, 2))]);
        let u = unit(&world, id);
        // Down to the gap, through it, and up again; corners only, not every tile.
        assert!((2..=4).contains(&u.path.len()), "{:?}", u.path);
        assert_eq!(u.path.last(), Some(&centre(9, 2)));
        let steps = run_until_idle(&mut world, id, 200);
        assert_eq!(unit(&world, id).pos, centre(9, 2));
        // About 2 × 9.3 + 1 tiles at a third of a tile per tick.
        assert!((55..65).contains(&steps), "{steps}");
    }

    #[test]
    fn unreachable_targets_lead_to_the_nearest_reachable_tile() {
        // A walled pocket around (6, 2).
        let pocket = [
            (5, 1),
            (6, 1),
            (7, 1),
            (5, 2),
            (7, 2),
            (5, 3),
            (6, 3),
            (7, 3),
        ];
        let mut world = World::new(rules(), map_with_mountains(10, 8, &pocket), 1);
        let id = world.spawn_with_speed(centre(1, 6), Fx::from_ratio(1, 2));
        world.step(&[move_to(&[id], centre(6, 2))]);
        run_until_idle(&mut world, id, 100);
        // Four tiles are two away; the lowest index wins.
        let u = unit(&world, id);
        assert_eq!(u.pos, centre(6, 0));
        assert_eq!(u.target, None);
    }

    #[test]
    fn fifty_orders_are_served_within_the_node_budget() {
        let mut world = World::new(rules(), split_map(80), 1);
        // A column of units, far enough apart that the moving ones never touch the waiting.
        let ids: Vec<_> = (0..50)
            .map(|i| world.spawn_with_speed(raw_vec(2 * TILE, TILE + i * 3 * TILE / 2), Fx::ONE))
            .collect();
        let orders: Vec<_> = ids
            .iter()
            .zip(0..)
            .map(|(&id, i)| move_to(&[id], centre(70, 1 + i)))
            .collect();
        world.step(&orders);
        let (mut total, mut ticks) = (0, 1);
        loop {
            let nodes = world.path_nodes_last_step();
            assert!(nodes <= PATH_NODES_PER_TICK, "{nodes}");
            total += nodes;
            let waiting: Vec<_> = world.path_queue().collect();
            for u in world.units() {
                if waiting.contains(&u.id) {
                    assert!(u.path.is_empty(), "{u:?}");
                    assert_eq!(u.pos, u.prev_pos, "{u:?}");
                } else {
                    assert!(!u.path.is_empty() || u.target.is_none(), "{u:?}");
                }
            }
            if waiting.is_empty() {
                break;
            }
            world.step(&[]);
            ticks += 1;
        }
        // Spread over several ticks, each using the full budget but the last.
        assert!(ticks >= 5, "{ticks} ticks");
        assert!(
            total > (ticks - 1) * PATH_NODES_PER_TICK,
            "{total} in {ticks} ticks"
        );
        assert!(world.units().iter().all(|u| u.target.is_some()));
    }

    #[test]
    fn a_reordered_unit_keeps_its_place_and_restarts_its_search() {
        let mut world = World::new(rules(), split_map(128), 1);
        let a = world.spawn_with_speed(centre(2, 2), Fx::ONE);
        let b = world.spawn_with_speed(centre(2, 6), Fx::ONE);
        let c = world.spawn_with_speed(centre(2, 10), Fx::ONE);
        world.step(&[
            move_to(&[a, b], centre(120, 2)),
            move_to(&[c], centre(120, 3)),
        ]);
        assert_eq!(world.path_queue().collect::<Vec<_>>(), [a, b, c]);
        let progress = world
            .pathfinder
            .progress()
            .expect("a's search is under way");
        assert_eq!(progress.nodes, PATH_NODES_PER_TICK);

        // New orders for the searched unit and one behind it.
        world.step(&[move_to(&[b, a], centre(120, 4))]);
        assert_eq!(world.path_queue().collect::<Vec<_>>(), [a, b, c]);
        let restarted = world.pathfinder.progress().expect("still searching");
        assert_eq!(restarted.nodes, PATH_NODES_PER_TICK);
        assert_ne!(restarted.goal, progress.goal);

        // Serving continues in order and ends with every unit on its way.
        let mut served = Vec::new();
        while world.path_queue().len() > 0 {
            world.step(&[]);
            for id in [a, b, c] {
                if !unit(&world, id).path.is_empty() && !served.contains(&id) {
                    served.push(id);
                }
            }
        }
        assert_eq!(served, [a, b, c]);
        assert_eq!(unit(&world, a).path.last(), Some(&centre(120, 4)));
    }

    #[test]
    fn a_unit_pushed_off_its_line_finds_a_new_path() {
        let mut world = World::new(rules(), split_map(12), 1);
        let id = world.spawn_with_speed(centre(2, 2), Fx::from_ratio(1, 4));
        world.step(&[move_to(&[id], centre(9, 2))]);
        // Pretend it was shoved: a straight leg to the target now crosses the wall.
        let u = world.unit_mut(id).expect("spawned");
        u.path = vec![centre(9, 2)];
        for _ in 0..20 {
            world.step(&[]);
            if unit(&world, id).path.is_empty() {
                break;
            }
        }
        // Stopped at the wall, waiting for a path.
        let u = unit(&world, id);
        assert_eq!(u.pos.x, Fx::from_int(6) - Fx::EPSILON);
        assert_eq!(u.target, Some(centre(9, 2)));
        assert!(u.path.is_empty());
        assert_eq!(world.path_queue().collect::<Vec<_>>(), [id]);
        run_until_idle(&mut world, id, 200);
        assert_eq!(unit(&world, id).pos, centre(9, 2));
    }

    // ---------------------------------------------------------------------------------------
    // Lockstep
    // ---------------------------------------------------------------------------------------

    /// A 10×10 map crossed by a broken mountain wall, with four units of different speeds.
    fn lockstep_world(seed: u64) -> World {
        let wall: Vec<(i32, i32)> = (1..9).filter(|&y| y != 5).map(|y| (5, y)).collect();
        let mut world = World::new(rules(), map_with_mountains(10, 10, &wall), seed);
        for (i, speed) in [(1, 8), (1, 5), (1, 3), (2, 1)].into_iter().enumerate() {
            let i = i32::try_from(i).expect("four units");
            world.spawn_with_speed(centre(i, 2 * i), Fx::from_ratio(speed.0, speed.1));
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

    #[test]
    fn new_rules_retune_a_running_world() {
        let mut map = Map::new(16, 16);
        for (x, y) in (1..4).flat_map(|x| (1..4).map(move |y| (x, y))) {
            map.set_terrain(x, y, Terrain::Rock);
        }
        let mut world = World::new(rules(), map, 1);
        let tank = world.spawn_unit(
            PlayerId(0),
            UnitKind(0),
            FxVec::new(Fx::from_int(8), Fx::from_int(8)),
        );
        let harvester = world.spawn_unit(
            PlayerId(0),
            UnitKind(1),
            FxVec::new(Fx::from_int(9), Fx::from_int(9)),
        );
        let yard = world
            .spawn_building(PlayerId(0), BuildingKind(0), (1, 1))
            .expect("placed");
        world.step(&[]);
        world.unit_mut(tank).expect("tank").health = 31;
        world
            .unit_mut(harvester)
            .expect("harvester")
            .harvest
            .as_mut()
            .expect("hold")
            .cargo = 90;
        world.buildings[0].health = 250;
        let before = world.checksum();
        assert!(!world.sees_tile(PlayerId(0), 15, 8));

        let mut tuned = rules();
        tuned.units[0].speed = Fx::ONE;
        tuned.units[0].health = 200;
        tuned.units[1]
            .harvester
            .as_mut()
            .expect("harvester")
            .capacity = 60;
        tuned.buildings[0].health = 100;
        tuned.units[0].sight = 9;
        world.step(&[Command::SetRules(Box::new(tuned.clone()))]);

        assert_eq!(world.rules(), &tuned);
        let unit = world.unit(tank).expect("tank");
        assert_eq!(unit.speed, Fx::ONE);
        // 31 of 100 is 62 of 200; a share rounds up so none dies of it.
        assert_eq!(unit.health, 62);
        let hold = world
            .unit(harvester)
            .expect("harvester")
            .harvest
            .expect("hold");
        assert!(hold.cargo <= 60, "{}", hold.cargo);
        assert_eq!(world.building(yard).expect("yard").health, 50);
        assert_ne!(world.checksum(), before);
        // The new sight is in use: the tank sees 7 tiles away (its old sight was 5).
        assert!(world.sees_tile(PlayerId(0), 15, 8));

        // Rules a running game cannot take are ignored.
        let mut bad = tuned.clone();
        bad.buildings[0].width = 2;
        world.step(&[Command::SetRules(Box::new(bad))]);
        assert_eq!(world.rules(), &tuned);
    }
}
