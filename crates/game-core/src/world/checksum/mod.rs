//! The checksum: one hash of all simulation state, which peers compare to detect desyncs.

mod fnv1a;

pub(crate) use fnv1a::Fnv1a;

use super::{Unit, World};
use crate::base::building::Building;
use crate::base::economy::{Job, Threat};
use crate::base::production::{Item, Production};
use crate::command::Order;
use crate::destruction::{Wreck, Wrecked};
use crate::map::Map;
use crate::map::vision::{Sight, Vision};
use crate::outcome::Standing;
use crate::storm::Weather;
use crate::units::combat::{Course, Projectile, Target};

impl World {
    /// A 64-bit FNV-1a hash of all simulation state.
    ///
    /// Equal on every platform for equal states; any state change changes it with overwhelming
    /// probability. Peers compare it to detect desyncs. Integers are fed as little-endian
    /// bytes and [`Fx`](crate::fx::Fx) values as their raw `i32`, in this order:
    ///
    /// 1. The tick (`u64`), the generator state (`u64`), then the rules' hash
    ///    ([`Rules::hash`](crate::Rules::hash), `u64`).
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
    ///    unit kind, `1` and the building kind, or `2` and the base level, as `u16`), the progress and credits spent
    ///    (`u32`), and the rally point (`u8` `0` for none, or `1` followed by x and y); then
    ///    its health and cooldown (`u32`) and its aim (as a unit's).
    /// 6. The credits: the number of entries (`u64`), then each player's (`u32`) by id.
    /// 7. The path queue: its length (`u64`) and each unit id (`u32`) from the front; the
    ///    owner whose search began last (`u8` `0` for none, or `1` followed by the owner as
    ///    `u8`); then the paused search (`u8` `0` for none, or `1` followed by its start, goal and node count
    ///    as `u32`); then the path nodes spent in the last step (`u32`).
    /// 8. The next projectile id (`u32`), the projectile count (`u64`), then every projectile
    ///    in id order: id (`u32`), owner (`u8`), weapon (`u16`), `from`, `pos` and `prev_pos`,
    ///    `height` and `prev_height`, target, aim point and course (`u8` `0` for guided, or
    ///    `1` followed by the arc's start height, landing height and apex, its ticks and ticks
    ///    flown (`u32`) and its hit radius).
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
    /// 13. The weather: storms on (`u8` 0 or 1), the tick the next storm forms (`u64`), then
    ///     the storm (`u8` `0` for none, or `1` followed by `pos`, `prev_pos` and `goal`, x
    ///     then y, and the ticks it formed and ends, `u64`).
    /// 14. The base levels: the number of entries (`u64`), then each player's level (`u8`)
    ///     by id.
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
            hash_building(&mut hash, building);
        }
        hash.u64(self.credits.len() as u64);
        for &credits in &self.credits {
            hash.u32(credits);
        }
        self.hash_paths(&mut hash);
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
            hash_vision(&mut hash, vision);
        }
        hash.u64(self.standings.len() as u64);
        for &standing in &self.standings {
            hash_standing(&mut hash, standing);
        }
        hash.u64(self.threats.len() as u64);
        for threat in &self.threats {
            hash_threat(&mut hash, threat);
        }
        hash_weather(&mut hash, &self.weather);
        hash.u64(self.base_levels.len() as u64);
        for level in &self.base_levels {
            hash.u8(level.0);
        }
        hash.finish()
    }

    /// Feeds the path queue, the paused search and the nodes spent into `hash` (see
    /// [`World::checksum`]).
    fn hash_paths(&self, hash: &mut Fnv1a) {
        hash.u64(self.path_queue.len() as u64);
        for id in &self.path_queue {
            hash.u32(id.0);
        }
        match self.path_turn {
            None => hash.u8(0),
            Some(owner) => {
                hash.u8(1);
                hash.u8(owner.0);
            }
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
    }
}

/// Feeds `building` into `hash` (see [`World::checksum`]).
fn hash_building(hash: &mut Fnv1a, building: &Building) {
    hash.u32(building.id.0);
    hash.u8(building.owner.0);
    hash.u16(building.kind.0);
    hash.i32(building.origin.0);
    hash.i32(building.origin.1);
    hash.i32(building.size.0);
    hash.i32(building.size.1);
    hash_production(hash, &building.production);
    hash.u32(building.health);
    hash.u32(building.cooldown);
    hash_aim(hash, building.aim);
}

/// Feeds a player's `vision` into `hash`: explored tiles as bits, then remembered buildings
/// (see [`World::checksum`]).
fn hash_vision(hash: &mut Fnv1a, vision: &Vision) {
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

/// Feeds the `weather` into `hash` (see [`World::checksum`]).
fn hash_weather(hash: &mut Fnv1a, weather: &Weather) {
    hash.u8(u8::from(weather.on));
    hash.u64(weather.next);
    match &weather.storm {
        None => hash.u8(0),
        Some(storm) => {
            hash.u8(1);
            hash.fx_vec(storm.pos);
            hash.fx_vec(storm.prev_pos);
            hash.fx_vec(storm.goal);
            hash.u64(storm.formed);
            hash.u64(storm.ends);
        }
    }
}

/// Feeds a player's `standing` into `hash` (see [`World::checksum`]).
fn hash_standing(hash: &mut Fnv1a, standing: Standing) {
    match standing {
        Standing::Absent => hash.u8(0),
        Standing::Playing => hash.u8(1),
        Standing::Defeated { tick } => {
            hash.u8(2);
            hash.u64(tick);
        }
    }
}

/// Feeds `threat` into `hash` (see [`World::checksum`]).
fn hash_threat(hash: &mut Fnv1a, threat: &Threat) {
    hash.u8(threat.owner.0);
    hash.fx_vec(threat.centre);
    hash.fx(threat.reach);
    hash.u64(threat.seen);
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
            Item::BaseLevel(level) => {
                hash.u8(2);
                hash.u16(u16::from(level.0));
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

/// Feeds wreck `w` into `hash` (see [`World::checksum`]).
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

/// Feeds projectile `p` into `hash` (see [`World::checksum`]).
fn hash_projectile(hash: &mut Fnv1a, p: &Projectile) {
    hash.u32(p.id.0);
    hash.u8(p.owner.0);
    hash.u16(p.weapon.0);
    hash.fx_vec(p.from);
    hash.fx_vec(p.pos);
    hash.fx_vec(p.prev_pos);
    hash.fx(p.height);
    hash.fx(p.prev_height);
    hash_target(hash, p.target);
    hash.fx_vec(p.aim);
    match p.course {
        Course::Guided => hash.u8(0),
        Course::Arc(arc) => {
            hash.u8(1);
            hash.fx(arc.start_height);
            hash.fx(arc.land_height);
            hash.fx(arc.apex);
            hash.u32(arc.ticks);
            hash.u32(arc.flown);
            hash.fx(arc.hit_radius);
        }
    }
}

#[cfg(test)]
mod tests;
