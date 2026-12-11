//! The checksum: one hash of all simulation state, which peers compare to detect desyncs.

use super::{Unit, World};
use crate::base::economy::Job;
use crate::base::production::{Item, Production};
use crate::command::Order;
use crate::destruction::{Wreck, Wrecked};
use crate::fx::{Fx, FxVec};
use crate::map::Map;
use crate::map::vision::Sight;
use crate::outcome::Standing;
use crate::units::combat::{Projectile, Target};

impl World {
    /// A 64-bit FNV-1a hash of all simulation state.
    ///
    /// Equal on every platform for equal states; any state change changes it with overwhelming
    /// probability. Peers compare it to detect desyncs. Integers are fed as little-endian
    /// bytes and [`Fx`] values as their raw `i32`, in this order:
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
    use crate::base::building::BuildingId;
    use crate::base::economy::{Harvest, Threat};
    use crate::map::Terrain;
    use crate::rules::tests::rules;
    use crate::rules::{BuildingKind, PlayerId, UnitKind};
    use crate::units::combat;
    use crate::world::UnitId;
    use crate::world::tests::{TILE, centre, map_with_mountains, move_to, raw_vec};
    use alloc::vec;
    use alloc::vec::Vec;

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
                    remembered.push(crate::map::vision::Remembered {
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
}
