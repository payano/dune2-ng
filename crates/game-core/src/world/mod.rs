//! The simulation state and its fixed-tick update.
//!
//! [`World::step`] is the one entry point; each of its phases lives with the rules it runs:
//! commands and orders in [`command`](crate::command), production in
//! [`production`](crate::base::production), placement in [`building`](crate::base::building), the
//! harvester loop in [`economy`](crate::base::economy), fighting in
//! [`combat`](crate::units::combat), removal of the dead in [`destruction`](crate::destruction),
//! defeats in [`outcome`](crate::outcome) and sight in [`vision`](crate::map::vision). Here are the
//! state, its setup (`setup`), the path queue (`paths`), movement (`movement`) and the checksum
//! (`checksum`).

mod checksum;
mod movement;
mod paths;
mod setup;
mod sketch;

pub use sketch::{Mark, Sketch};

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use crate::base::building::{Building, BuildingId};
use crate::base::economy::{Harvest, Threat};
use crate::base::power::Power;
use crate::command::{Command, Order};
use crate::destruction::{Event, Wreck};
use crate::fx::{Fx, FxVec};
use crate::map::Map;
use crate::map::vision::{Sighting, Vision};
use crate::outcome::Standing;
use crate::rng::Rng;
use crate::rules::{BaseLevel, PlayerId, Rules, UnitKind};
use crate::storm::Weather;
use crate::units::combat::TargetGrid;
use crate::units::combat::{Projectile, Target};
use crate::units::crowd::CrowdGrid;
use crate::units::path::Pathfinder;

pub(crate) use checksum::Fnv1a;
pub(crate) use movement::blocked_stop;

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
    /// [`crowd`](crate::units::crowd)). Set by each order from the size of its group.
    pub(crate) arrive_radius: Fx,
    /// Consecutive ticks without progress near the destination (see
    /// [`crowd`](crate::units::crowd)).
    pub(crate) stall: u8,
    /// The hold and job of a harvester (see [`economy`](crate::base::economy)); `None` for other
    /// unit types.
    pub harvest: Option<Harvest>,
    /// The player's order being carried out, or `None` when the unit acts on its own: idle, or
    /// a harvester in its loop (which [`Order::Harvest`] sends it back to).
    pub order: Option<Order>,
    /// Orders to carry out after `order`, next first ([`Command::Order`] with `queue`).
    /// Empty whenever `order` is `None`.
    pub queue: Vec<Order>,
    /// Hit points left; positive (a unit at zero is removed in the step that took them).
    pub health: u32,
    /// Ticks until the weapon can fire again; `0` when ready (see
    /// [`combat`](crate::units::combat)).
    pub cooldown: u32,
    /// What the unit fires at when in range (see [`combat`](crate::units::combat)); `None` for
    /// unarmed units.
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
    pub(crate) rng: Rng,
    /// Sorted by id; ids increase monotonically, so pushing keeps it sorted.
    pub(crate) units: Vec<Unit>,
    next_unit_id: u32,
    /// Sorted by id; ids increase monotonically, so pushing keeps it sorted.
    pub(crate) buildings: Vec<Building>,
    pub(crate) next_building_id: u32,
    /// Credits per player, indexed by [`PlayerId`]; players past the end have none. Grows
    /// when a player beyond it first gains credits.
    credits: Vec<u32>,
    /// Base level per player, indexed by [`PlayerId`]; players past the end are at level 1
    /// (see [`level`](crate::base::level)). Grows when a player beyond it first goes up a level.
    pub(crate) base_levels: Vec<BaseLevel>,
    /// Units waiting for a path, in the order they asked but for the front one, whose turn
    /// it is (see `paths`); its search may be under way in `pathfinder`. A unit appears at
    /// most once.
    path_queue: VecDeque<UnitId>,
    /// The owner of the unit whose search began last: the queue is served by turns between
    /// players from the one after it (see `paths`).
    path_turn: Option<PlayerId>,
    /// Built from `map` and refreshed when buildings change passability; holds the paused search of
    /// the front of `path_queue`, if any. Its state is a function of the map and its
    /// [`path::SearchProgress`], which is hashed.
    pub(crate) pathfinder: Pathfinder,
    /// Node pops spent on paths during the last step.
    path_nodes: u32,
    /// Scratch: the units by where they stand, rebuilt for each use by the crowd rules.
    crowd_grid: CrowdGrid,
    /// Scratch: the units by where they stand when combat begins, for target search.
    pub(crate) target_grid: TargetGrid,
    /// Shots in flight, sorted by id; ids increase monotonically.
    pub(crate) projectiles: Vec<Projectile>,
    pub(crate) next_projectile_id: u32,
    /// Remains of destroyed units and buildings, sorted by id; ids increase monotonically.
    pub(crate) wrecks: Vec<Wreck>,
    pub(crate) next_wreck_id: u32,
    /// What happened during the last step (see [`destruction`](crate::destruction)); output, not
    /// state.
    pub(crate) events: Vec<Event>,
    /// What each player has explored and sees, indexed by [`PlayerId`] (see
    /// [`vision`](crate::map::vision)); grows when a player beyond it first owns something.
    pub(crate) visions: Vec<Vision>,
    /// Ground heights and sight shapes for line of sight; fixed, derived from rules and map.
    pub(crate) sighting: Sighting,
    /// Who is in the game and who has lost, indexed by [`PlayerId`] (see
    /// [`outcome`](crate::outcome)); grows when a player beyond it joins at setup.
    pub(crate) standings: Vec<Standing>,
    /// Where each player's harvesters met armed enemies, in the order first noted (see
    /// [`economy`](crate::base::economy)).
    pub(crate) threats: Vec<Threat>,
    /// Whether the game has storms, and the storm or calm under way (see
    /// [`storm`](crate::storm)).
    pub(crate) weather: Weather,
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
            base_levels: Vec::new(),
            path_queue: VecDeque::new(),
            path_turn: None,
            path_nodes: 0,
            crowd_grid: CrowdGrid::default(),
            target_grid: TargetGrid::default(),
            projectiles: Vec::new(),
            next_projectile_id: 0,
            wrecks: Vec::new(),
            next_wreck_id: 0,
            events: Vec::new(),
            standings: Vec::new(),
            threats: Vec::new(),
            weather: Weather::default(),
        }
    }

    /// Where players' harvesters met armed enemies and keep away from, in the order first
    /// noted (see [`economy`](crate::base::economy)).
    #[must_use]
    pub fn threats(&self) -> &[Threat] {
        &self.threats
    }

    /// What `player`'s buildings supply and use in power (see [`power`](crate::base::power)).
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

    pub(crate) fn credits_mut(&mut self, player: PlayerId) -> &mut u32 {
        let i = usize::from(player.0);
        if self.credits.len() <= i {
            self.credits.resize(i + 1, 0);
        }
        &mut self.credits[i]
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

    /// Units waiting for a path, the one whose search is under way first, then in the order
    /// they asked; served by turns between players (see [`World::step`]).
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
    ///    and `SetRally` change a producer's queue and rally point
    ///    ([`production`](crate::base::production)). Then orders that are done end, and queued ones
    ///    start.
    /// 3. **Production**, in building id order: the first item of each queue advances one
    ///    tick if its owner's power allows it this tick ([`power`](crate::base::power)), they
    ///    can pay the tick's share and have the base level and buildings it needs
    ///    ([`level`](crate::base::level)); a finished unit rolls out and, unless it
    ///    is a harvester, is ordered to the rally point like a `Move` of one unit
    ///    ([`production`](crate::base::production)); a finished level upgrade raises its
    ///    owner's base level.
    /// 4. **Economy**, in id order: every harvester runs one tick of its loop (see
    ///    [`economy`](crate::base::economy)): gathers or unloads, or gives itself a move order,
    ///    which joins the path queue like a player's (or, while its owner has threats on record,
    ///    comes with its route and leaves the queue). A player's `Move` takes a harvester out of
    ///    the loop until it stops.
    /// 5. **Combat**, in id order: every armed unit settles its aim, chases or stops for it
    ///    or heads back to its order's point (joining the path queue), and fires if the aim
    ///    is in range and the weapon has reloaded; then every armed building, in id order,
    ///    settles its aim and fires likewise, reloading at its owner's production speed
    ///    ([`combat`](crate::units::combat)).
    /// 6. **Paths**: serves the path queue with a budget of [`PATH_NODES_PER_TICK`] node
    ///    pops, by turns between players: each player's requests in the order they came, the
    ///    next search for the player after the last one served that has a request waiting, so
    ///    the order of a tick's commands never puts one player's units ahead of another's; a search
    ///    that runs out pauses and resumes next tick (see [`path`](crate::units::path)). A search
    ///    runs from the unit's tile to its target's tile, or to the nearest reachable tile if the
    ///    target cannot be reached, and is smoothed into waypoints
    ///    ([`path::smooth`](crate::units::path::smooth)) when it finishes. Short paths are ready in
    ///    the tick they are ordered, so most units start moving at once.
    /// 7. **Movement**, in id order: a moving unit walks along its waypoints by up to `speed`,
    ///    turning at waypoints without losing distance, unless it side-steps oncoming traffic
    ///    this tick ([`crowd`](crate::units::crowd)). Reaching the last waypoint makes it idle. A
    ///    unit with zero speed keeps its orders without moving, unless it already stands on its
    ///    destination.
    /// 8. **Crowds**: units touching an idle unit at their destination stop; overlapping units
    ///    are pushed apart; units jammed near their destination stop
    ///    ([`crowd`](crate::units::crowd)).
    /// 9. Units whose move was blocked (see below) request a new path, in id order.
    /// 10. **Projectiles**, in id order: each flies toward its target and hits it on arrival
    ///     ([`combat`](crate::units::combat)).
    /// 11. **Storms**, if the game has them: the storm under way drifts, or one forms after
    ///     the calm, and hits everything in reach when it is time ([`storm`](crate::storm)).
    /// 12. Units and buildings with no health left are removed; a building's tiles become
    ///     passable and the pathfinder is refreshed. A player left without a construction
    ///     yard drops to base level 1 ([`level`](crate::base::level)).
    /// 13. **Defeats**: players who have lost everything that keeps them in the game are out
    ///     ([`outcome`](crate::outcome)).
    /// 14. **Sight**: what each player sees and remembers is brought up to date
    ///     ([`vision`](crate::map::vision)).
    /// 15. Increments [`World::tick`].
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

        self.move_units();
        self.run_projectiles();
        self.run_storms();
        self.remove_dead();
        self.drop_lost_levels();
        self.check_defeats();
        self.update_vision();
        self.tick += 1;
    }

    /// Puts `rules` in force (they passed [`Rules::check_change`]): units take their type's
    /// new speed, units and buildings keep their share of full health (rounded up, so none
    /// dies of it), harvesters keep at most a full hold; a storm under way blows out if the
    /// new rules have none; derived tables are rebuilt.
    pub(crate) fn set_rules(&mut self, rules: Rules) {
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
        if rules.storm.is_none() {
            self.weather.storm = None;
        }
        self.sighting = Sighting::new(&rules, &self.map);
        self.rules_hash = rules.hash();
        self.rules = rules;
    }

    /// The index in `units` of the unit with `id`, if it exists.
    pub(crate) fn unit_index(&self, id: UnitId) -> Option<usize> {
        self.units.binary_search_by_key(&id, |unit| unit.id).ok()
    }

    /// The unit with `id`, if it exists, to change.
    pub(crate) fn unit_mut(&mut self, id: UnitId) -> Option<&mut Unit> {
        self.unit_index(id).map(|i| &mut self.units[i])
    }
}

#[cfg(test)]
pub(crate) mod tests;
