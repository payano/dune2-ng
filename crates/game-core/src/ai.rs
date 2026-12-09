//! Computer players (M3-05): an [`Ai`] reads the world as its player may see it and issues
//! [`Command`]s, through the same path as a human. It never changes the world itself.
//!
//! # Determinism
//! An AI's decisions are a function of the world and its own state ([`Ai`] is plain data),
//! stepped in a fixed order: call [`Ai::think`] once before every [`World::step`], for each AI
//! player in player order, and append its commands to the tick's. Every peer running the
//! same AIs from the same start then issues the same commands. (A lockstep peer may instead
//! run an AI alone and send its commands like a player's.)
//!
//! # What it does
//! Every [`AiConfig::think_interval`] ticks (offset by the player id, so AIs think on
//! different ticks), in this order:
//! - **Build**: places a ready building at the free site nearest its base, preferring sites
//!   that keep a lane of one tile around every building ([`Ai::find_site`]); cancels it if
//!   there is none. An armed building (a gun turret) goes instead by the refinery, else the
//!   building-maker (the yard), with the fewest armed buildings of its own within
//!   [`GUARD_RADIUS`] tiles, refineries first on a tie: at the free site nearest the point
//!   [`GUARD_OFFSET`] tiles from its middle toward the map centre ([`Ai::guard_site`]). With nothing queued at its builder, queues the next building of
//!   [`AiConfig::build_order`] it lacks (lost ones are rebuilt), or a power plant first when
//!   that building would leave it short of power; once the order is complete, only power
//!   plants, when short.
//! - **Produce**: each idle unit producer queues a harvester while the player has fewer than
//!   [`AiConfig::harvesters_per_refinery`] per refinery (counting those in production), else
//!   the armed unit type it has fewest of. A producer that could make a harvester the player
//!   lacks, but is making something else the player cannot pay the rest of, cancels it (the
//!   credits paid come back) and queues the harvester: with its harvesters lost and no income,
//!   the item would never finish. Each one's rally point is its doorstep toward the
//!   *gather point*, [`AiConfig::rally_distance`] tiles from the base toward the map centre,
//!   both on ground from which the far side of the map can be reached.
//! - **Defend**: armed units at home attack-move to the enemy unit nearest the base that it
//!   sees within [`AiConfig::defence_radius`] of one of its buildings. With none, idle ones
//!   guard the gather point.
//! - **Attack**: once enough armed units are at home ([`AiConfig::first_wave`], growing by
//!   [`AiConfig::wave_growth`] per wave up to [`AiConfig::max_wave`]) and the base is not under
//!   attack, they leave as a wave. The wave attack-moves to the enemy building (not a wall) it remembers
//!   nearest its lead unit (the one with the lowest id), else the nearest enemy unit in
//!   sight, else explores: the point opposite its base through the map centre, or once that
//!   is explored the unexplored tile nearest it. It fights until it is destroyed; a new wave
//!   that leaves while one is under way joins it.
//!
//! The AI knows only what its player sees ([`World::sees`], [`Vision::remembered`]), plus
//! the map's terrain.

use alloc::vec::Vec;

use crate::building::Building;
use crate::command::{Command, Order};
use crate::fx::FxVec;
use crate::production::Item;
use crate::rules::{BuildingKind, PlayerId, Rules, UnitKind};
#[cfg(doc)]
use crate::vision::Vision;
use crate::world::{Unit, UnitId, World};

/// How an AI plays. Loaded from `ai.ron` by the `game-data` crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiConfig {
    /// Ticks between decisions; at least 1.
    pub think_interval: u32,
    /// Buildings to have, in the order they are built; a kind listed twice is built twice.
    pub build_order: Vec<BuildingKind>,
    /// Harvesters wanted per refinery.
    pub harvesters_per_refinery: u32,
    /// Armed units at home that make the first attack wave.
    pub first_wave: u32,
    /// How many more units each later wave waits for.
    pub wave_growth: u32,
    /// The largest wave it waits for.
    pub max_wave: u32,
    /// Enemies this close to one of its buildings (tiles) are attacked by the units at home.
    pub defence_radius: i32,
    /// How far from the base toward the map centre its units gather (tiles).
    pub rally_distance: i32,
}

impl Default for AiConfig {
    /// Thinks twice a second; no build order; two harvesters a refinery; waves of 6, 8, …,
    /// 16; defends within 12 tiles; gathers 6 tiles out.
    fn default() -> AiConfig {
        AiConfig {
            think_interval: 10,
            build_order: Vec::new(),
            harvesters_per_refinery: 2,
            first_wave: 6,
            wave_growth: 2,
            max_wave: 16,
            defence_radius: 12,
            rally_distance: 6,
        }
    }
}

/// How far from the base centre [`Ai::find_site`] looks, in tiles.
pub const SITE_RADIUS: i32 = 16;

/// A new building may wall off pockets of ground smaller than this many tiles
/// ([`Ai::find_site`]).
const POCKET: u32 = 8;

/// How far around its ideal point a rally point is sought, in tiles.
const RALLY_SEARCH: i32 = 10;

/// Armed buildings within this many tiles of a refinery or yard's middle guard it
/// ([`Ai::guard_site`]).
pub const GUARD_RADIUS: i32 = 6;

/// How far from the middle of the building it guards, toward the map centre, an armed
/// building is sought, in tiles ([`Ai::guard_site`]).
pub const GUARD_OFFSET: i32 = 3;

/// A wave's goal moves this many tiles before the wave is sent to the new one.
const REGOAL_TILES: i32 = 3;

/// A computer player's memory between decisions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ai {
    player: PlayerId,
    config: AiConfig,
    /// The units of the wave under way, by id.
    wave: Vec<UnitId>,
    /// Armed units at home the next wave waits for.
    next_wave: u32,
    /// Where the wave was last sent.
    goal: Option<(i32, i32)>,
    /// Waves sent so far.
    waves: u32,
}

impl Ai {
    /// An AI for `player`, playing by `config`.
    #[must_use]
    pub fn new(player: PlayerId, config: AiConfig) -> Ai {
        Ai {
            player,
            next_wave: config.first_wave,
            config,
            wave: Vec::new(),
            goal: None,
            waves: 0,
        }
    }

    /// The player it plays.
    #[must_use]
    pub const fn player(&self) -> PlayerId {
        self.player
    }

    /// How it plays.
    #[must_use]
    pub const fn config(&self) -> &AiConfig {
        &self.config
    }

    /// Plays by `config` from now on (edited data files loaded into a running game), keeping
    /// its wave under way and the count of waves sent.
    pub fn set_config(&mut self, config: AiConfig) {
        self.config = config;
    }

    /// The units of the attack wave under way, by id (some may have died since the last
    /// decision).
    #[must_use]
    pub fn wave(&self) -> &[UnitId] {
        &self.wave
    }

    /// Attack waves sent so far.
    #[must_use]
    pub const fn waves(&self) -> u32 {
        self.waves
    }

    /// The commands for the coming step of `world` (see the module docs); empty on ticks it
    /// does not think, and once its player owns nothing.
    #[must_use]
    pub fn think(&mut self, world: &World) -> Vec<Command> {
        let interval = u64::from(self.config.think_interval.max(1));
        if !(world.tick() + u64::from(self.player.0)).is_multiple_of(interval) {
            return Vec::new();
        }
        let Some(home) = self.home(world) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        self.build(world, home, &mut out);
        let field = field_region(world, home);
        let gather = self.gather_point(world, home, field);
        self.produce(world, field, gather, &mut out);
        self.command_army(world, home, gather, &mut out);
        out
    }

    /// The base centre: the middle of its lowest-id building, else its lowest-id unit's tile.
    fn home(&self, world: &World) -> Option<(i32, i32)> {
        let me = self.player;
        world
            .buildings()
            .iter()
            .find(|b| b.owner == me)
            .map(centre)
            .or_else(|| {
                world
                    .units()
                    .iter()
                    .find(|u| u.owner == me)
                    .map(|u| u.pos.tile())
            })
    }

    fn own_buildings<'w>(&self, world: &'w World) -> impl Iterator<Item = &'w Building> + use<'w> {
        let me = self.player;
        world.buildings().iter().filter(move |b| b.owner == me)
    }

    fn own_units<'w>(&self, world: &'w World) -> impl Iterator<Item = &'w Unit> + use<'w> {
        let me = self.player;
        world.units().iter().filter(move |u| u.owner == me)
    }

    /// Places ready buildings and queues the next one at each building producer.
    fn build(&self, world: &World, home: (i32, i32), out: &mut Vec<Command>) {
        let rules = world.rules();
        let me = self.player;
        for producer in self.own_buildings(world) {
            if let Some(kind) = producer.production.ready_building(rules) {
                let item = Item::Building(kind);
                let site = if rules.building_weapon(kind).is_some() {
                    self.guard_site(world, kind, home)
                } else {
                    self.find_site(world, kind, home)
                };
                out.push(match site {
                    Some(origin) => Command::PlaceBuilding {
                        owner: me,
                        kind,
                        origin,
                    },
                    None => Command::Cancel {
                        player: me,
                        producer: producer.id,
                        item,
                    },
                });
            } else if producer.production.queue.is_empty()
                && let Some(kind) = self.next_building(world)
                && rules.made_at(producer.kind).contains(&Item::Building(kind))
            {
                out.push(Command::Queue {
                    player: me,
                    producer: producer.id,
                    item: Item::Building(kind),
                });
                // One new building a decision: the next choice must see this one planned.
                return;
            }
        }
    }

    /// The next building to queue: the first of the build order it lacks (counting standing
    /// and queued ones), or a power plant if that one, or the player already, would be short
    /// of power. `None` when the order is complete and power suffices.
    fn next_building(&self, world: &World) -> Option<BuildingKind> {
        let rules = world.rules();
        let mut have: Vec<(BuildingKind, u32)> = Vec::new();
        let count = |kind: BuildingKind, have: &mut Vec<(BuildingKind, u32)>| match have
            .iter_mut()
            .find(|(k, _)| *k == kind)
        {
            Some((_, n)) => *n += 1,
            None => have.push((kind, 1)),
        };
        let mut surplus: i64 = 0;
        for b in self.own_buildings(world) {
            count(b.kind, &mut have);
            surplus += power_of(rules, b.kind);
            for item in &b.production.queue {
                if let Item::Building(kind) = *item {
                    count(kind, &mut have);
                    surplus += power_of(rules, kind);
                }
            }
        }
        let mut wanted: Vec<(BuildingKind, u32)> = Vec::new();
        let want = self.config.build_order.iter().copied().find(|&kind| {
            count(kind, &mut wanted);
            let n = wanted.iter().find(|(k, _)| *k == kind).map_or(0, |e| e.1);
            let owned = have.iter().find(|(k, _)| *k == kind).map_or(0, |e| e.1);
            owned < n && rules.building(kind).is_some_and(|t| t.recipe.is_some())
        });
        let need = want.map_or(0, |kind| power_of(rules, kind));
        if surplus + need < 0 {
            return power_plant(rules).or(want);
        }
        want
    }

    /// Where to put a `kind` building, among the origins within [`SITE_RADIUS`] of `home`
    /// that pass [`World::can_place`]: the one whose footprint centre is nearest `home` (ties
    /// to the lower row, then column) that leaves a free tile between it and every other
    /// building and cuts no ground near the base off from the rest of the map (pockets under
    /// [`POCKET`] tiles aside) nor splits the open ground around it (a one-tile neck); else the nearest that cuts nothing off; else the one that cuts
    /// least off. Rock is scarce on some maps.
    #[must_use]
    pub fn find_site(
        &self,
        world: &World,
        kind: BuildingKind,
        home: (i32, i32),
    ) -> Option<(i32, i32)> {
        let ty = world.rules().building(kind)?;
        let (w, h) = (ty.width, ty.height);
        let mut offsets: Vec<(i32, i32)> = (-SITE_RADIUS..=SITE_RADIUS)
            .flat_map(|dy| (-SITE_RADIUS..=SITE_RADIUS).map(move |dx| (dx, dy)))
            .collect();
        offsets.sort_by_key(|&(dx, dy)| (dx * dx + dy * dy, dy, dx));
        let map = world.map();
        let area = Area::around(world, home, SITE_RADIUS + 6);
        let outside = area.outside(None);
        // The nearest site that splits nothing and keeps a lane, else the nearest that splits
        // nothing, else the one that splits least.
        let mut fallback: Option<(u32, (i32, i32))> = None;
        for (dx, dy) in offsets {
            let origin = (home.0 + dx - w / 2, home.1 + dy - h / 2);
            if world.can_place(self.player, kind, origin).is_err() {
                continue;
            }
            let lane = (origin.1 - 1..=origin.1 + h).all(|y| {
                (origin.0 - 1..=origin.0 + w).all(|x| !map.in_bounds(x, y) || !map.is_blocked(x, y))
            });
            if !lane && fallback.is_some_and(|(split, _)| split == 0) {
                continue;
            }
            // Ground no longer connected to the outside, besides the footprint itself.
            let cut = outside.saturating_sub(
                area.outside(Some((origin, (w, h)))) + area.covered(origin, (w, h)),
            );
            let split = if cut < POCKET { 0 } else { cut };
            // Splitting the ground around it is as bad as cutting off the whole square.
            let split = if area.ring_groups(origin, (w, h), true)
                > area.ring_groups(origin, (w, h), false)
            {
                split.max(area.open.len().try_into().unwrap_or(u32::MAX))
            } else {
                split
            };
            if lane && split == 0 {
                return Some(origin);
            }
            if fallback.is_none_or(|(least, _)| split < least) {
                fallback = Some((split, origin));
            }
        }
        fallback.map(|(_, origin)| origin)
    }

    /// Where to put an armed `kind` building (see the module docs): by the refinery, else the
    /// building that makes buildings, with the fewest of the player's armed buildings within
    /// [`GUARD_RADIUS`] of its middle (refineries first, then by id), at the site
    /// [`Ai::find_site`] picks around the point [`GUARD_OFFSET`] tiles from that middle toward
    /// the map centre; else around `home`.
    #[must_use]
    pub fn guard_site(
        &self,
        world: &World,
        kind: BuildingKind,
        home: (i32, i32),
    ) -> Option<(i32, i32)> {
        let rules = world.rules();
        let armed: Vec<(i32, i32)> = self
            .own_buildings(world)
            .filter(|b| rules.building_weapon(b.kind).is_some())
            .map(centre)
            .collect();
        let refinery = |b: &&Building| rules.building(b.kind).is_some_and(|t| t.refinery);
        let builder = |b: &&Building| {
            (rules.made_at(b.kind).iter()).any(|item| matches!(item, Item::Building(_)))
        };
        let guards = |b: &Building| {
            let r2 = GUARD_RADIUS * GUARD_RADIUS;
            armed.iter().filter(|&&t| dist2(t, centre(b)) <= r2).count()
        };
        let guarded = (self.own_buildings(world).filter(refinery))
            .chain(self.own_buildings(world).filter(builder))
            .enumerate()
            .min_by_key(|&(rank, b)| (guards(b), rank))
            .map(|(_, b)| centre(b));
        let point = guarded.map(|(x, y)| {
            let map = world.map();
            let (dx, dy) = (map.width() / 2 - x, map.height() / 2 - y);
            let len = isqrt(dx * dx + dy * dy).max(1);
            (x + dx * GUARD_OFFSET / len, y + dy * GUARD_OFFSET / len)
        });
        point
            .and_then(|point| self.find_site(world, kind, point))
            .or_else(|| self.find_site(world, kind, home))
    }

    /// Queues a unit at each idle unit producer (one that makes no buildings: those are
    /// left to [`Ai::build`]), cancelling an item that blocks a needed harvester (see the
    /// module docs), and keeps each one's rally point on its doorstep ([`door`]).
    fn produce(
        &self,
        world: &World,
        field: Option<u32>,
        gather: Option<(i32, i32)>,
        out: &mut Vec<Command>,
    ) {
        let rules = world.rules();
        let me = self.player;
        let is_harvester = |kind: UnitKind| rules.unit(kind).is_some_and(|t| t.harvester.is_some());
        let refineries = self
            .own_buildings(world)
            .filter(|b| rules.building(b.kind).is_some_and(|t| t.refinery))
            .count();
        let mut harvesters = self
            .own_units(world)
            .filter(|u| is_harvester(u.kind))
            .count()
            + self
                .own_buildings(world)
                .flat_map(|b| &b.production.queue)
                .filter(|item| matches!(item, Item::Unit(k) if is_harvester(*k)))
                .count();
        let wanted = refineries * self.config.harvesters_per_refinery as usize;
        for producer in self.own_buildings(world) {
            let units: Vec<UnitKind> = rules
                .made_at(producer.kind)
                .into_iter()
                .filter_map(|item| match item {
                    Item::Unit(kind) => Some(kind),
                    Item::Building(_) => None,
                })
                .collect();
            let builds = rules
                .made_at(producer.kind)
                .iter()
                .any(|item| matches!(item, Item::Building(_)));
            if units.is_empty() || builds {
                continue;
            }
            let door = door(world, producer, field, gather).map(|(x, y)| FxVec::tile_center(x, y));
            if door.is_some() && producer.production.rally != door {
                out.push(Command::SetRally {
                    player: me,
                    producer: producer.id,
                    rally: door,
                });
            }
            let harvester = units.iter().copied().find(|&k| is_harvester(k));
            // Short of harvesters and unable to pay for the item in production: it would
            // never finish, so take it back (with what was paid) and make a harvester.
            let stuck = match producer.production.head(rules) {
                Some((item, recipe)) => {
                    harvester.is_some()
                        && harvesters < wanted
                        && !matches!(item, Item::Unit(k) if is_harvester(k))
                        && world.credits(me) < recipe.cost.saturating_sub(producer.production.spent)
                }
                None => false,
            };
            if stuck && let Some((item, _)) = producer.production.head(rules) {
                out.push(Command::Cancel {
                    player: me,
                    producer: producer.id,
                    item,
                });
            } else if !producer.production.queue.is_empty() {
                continue;
            }
            let armed = units
                .iter()
                .copied()
                .filter(|&k| rules.unit_weapon(k).is_some())
                .min_by_key(|&k| (self.own_units(world).filter(|u| u.kind == k).count(), k));
            let pick = match harvester {
                Some(k) if harvesters < wanted => {
                    harvesters += 1;
                    Some(k)
                }
                _ => armed,
            };
            if let Some(kind) = pick {
                out.push(Command::Queue {
                    player: me,
                    producer: producer.id,
                    item: Item::Unit(kind),
                });
            }
        }
    }

    /// Where units at home gather: the open tile in the `field` region ([`field_region`])
    /// nearest the point [`AiConfig::rally_distance`] tiles from `home` toward the map centre,
    /// within [`RALLY_SEARCH`] tiles of it.
    fn gather_point(
        &self,
        world: &World,
        home: (i32, i32),
        field: Option<u32>,
    ) -> Option<(i32, i32)> {
        let map = world.map();
        let mid = (map.width() / 2, map.height() / 2);
        let (dx, dy) = (mid.0 - home.0, mid.1 - home.1);
        let len = isqrt(dx * dx + dy * dy).max(1);
        let d = self.config.rally_distance;
        let point = (home.0 + dx * d / len, home.1 + dy * d / len);
        (-RALLY_SEARCH..=RALLY_SEARCH)
            .flat_map(|dy| {
                (-RALLY_SEARCH..=RALLY_SEARCH).map(move |dx| (point.0 + dx, point.1 + dy))
            })
            .filter(|&(x, y)| in_field(world, field, x, y))
            .min_by_key(|&t| (dist2(t, point), t.1, t.0))
    }

    /// Defence, waves and the wave's goal.
    fn command_army(
        &mut self,
        world: &World,
        home: (i32, i32),
        gather: Option<(i32, i32)>,
        out: &mut Vec<Command>,
    ) {
        let rules = world.rules();
        let me = self.player;
        let armed: Vec<&Unit> = self
            .own_units(world)
            .filter(|u| rules.unit_weapon(u.kind).is_some())
            .collect();
        self.wave
            .retain(|id| armed.binary_search_by_key(id, |u| u.id).is_ok());
        let at_home: Vec<&Unit> = armed
            .iter()
            .copied()
            .filter(|u| self.wave.binary_search(&u.id).is_err())
            .collect();

        let threat = self.threat(world, home);
        if let Some(enemy) = threat {
            let units = ids(at_home
                .iter()
                .copied()
                .filter(|u| matches!(u.order, None | Some(Order::Guard(_)))));
            order(out, me, units, Order::AttackMove(enemy));
        } else {
            let (gx, gy) = gather.unwrap_or(home);
            let guard = FxVec::tile_center(gx, gy);
            order(
                out,
                me,
                ids(at_home.iter().copied().filter(|u| u.order.is_none())),
                Order::Guard(guard),
            );
            if at_home.len() >= self.next_wave as usize {
                self.wave.extend(at_home.iter().map(|u| u.id));
                self.wave.sort_unstable();
                self.next_wave =
                    (self.next_wave + self.config.wave_growth).min(self.config.max_wave);
                self.goal = None;
                self.waves += 1;
            }
        }

        let Some(lead) = self.wave.first().and_then(|&id| world.unit(id)) else {
            return;
        };
        let lead = lead.pos.tile();
        let goal = self.wave_goal(world, home, lead);
        let moved = match (self.goal, goal) {
            (Some(a), Some(b)) => dist2(a, b) > REGOAL_TILES * REGOAL_TILES,
            (None, Some(_)) => true,
            _ => false,
        };
        let Some((gx, gy)) = goal else {
            return;
        };
        let target = Order::AttackMove(FxVec::tile_center(gx, gy));
        let units = if moved {
            self.goal = goal;
            self.wave.clone()
        } else {
            ids(self
                .wave
                .iter()
                .filter_map(|&id| world.unit(id))
                .filter(|u| u.order.is_none()))
        };
        order(out, me, units, target);
    }

    /// The position of the enemy unit nearest `home` that the player sees within
    /// [`AiConfig::defence_radius`] of one of its buildings.
    fn threat(&self, world: &World, home: (i32, i32)) -> Option<FxVec> {
        let me = self.player;
        let r2 = self.config.defence_radius * self.config.defence_radius;
        let bases: Vec<(i32, i32)> = self.own_buildings(world).map(centre).collect();
        world
            .units()
            .iter()
            .filter(|u| u.owner != me && world.sees(me, crate::Target::Unit(u.id)))
            .filter(|u| bases.iter().any(|&b| dist2(b, u.pos.tile()) <= r2))
            .min_by_key(|u| (dist2(home, u.pos.tile()), u.id))
            .map(|u| u.pos)
    }

    /// Where the wave heads (see the module docs): a passable tile.
    fn wave_goal(&self, world: &World, home: (i32, i32), lead: (i32, i32)) -> Option<(i32, i32)> {
        let me = self.player;
        let map = world.map();
        let vision = world.vision(me)?;
        let building = vision
            .remembered()
            .iter()
            .filter(|r| r.owner != me)
            .filter(|r| world.rules().building(r.kind).is_some_and(|t| !t.wall))
            .filter_map(|r| {
                let ring = ring(r.origin, r.size).filter(|&(x, y)| is_open(world, x, y));
                ring.min_by_key(|&t| (dist2(t, lead), t.1, t.0))
            })
            .min_by_key(|&t| (dist2(t, lead), t.1, t.0));
        if building.is_some() {
            return building;
        }
        let unit = world
            .units()
            .iter()
            .filter(|u| u.owner != me && world.sees(me, crate::Target::Unit(u.id)))
            .min_by_key(|u| (dist2(u.pos.tile(), lead), u.id))
            .map(|u| u.pos.tile());
        if unit.is_some() {
            return unit;
        }
        let opposite = opposite(world, home);
        if !vision.is_explored(opposite.0, opposite.1) {
            return nearest_open(world, opposite, 6);
        }
        let step = 4;
        (0..map.height() / step)
            .flat_map(|j| {
                (0..map.width() / step).map(move |i| (i * step + step / 2, j * step + step / 2))
            })
            .filter(|&(x, y)| !vision.is_explored(x, y) && is_open(world, x, y))
            .min_by_key(|&t| (dist2(t, opposite), t.1, t.0))
    }
}

/// A square of the map around a base, for checking that a building does not wall off part
/// of it.
struct Area {
    x0: i32,
    y0: i32,
    side: i32,
    /// Row-major over the square: passable and free of buildings.
    open: Vec<bool>,
}

impl Area {
    fn around(world: &World, centre: (i32, i32), radius: i32) -> Area {
        let (x0, y0, side) = (centre.0 - radius, centre.1 - radius, 2 * radius + 1);
        let open = (y0..y0 + side)
            .flat_map(|y| (x0..x0 + side).map(move |x| (x, y)))
            .map(|(x, y)| is_open(world, x, y))
            .collect();
        Area { x0, y0, side, open }
    }

    /// How many open tiles connect to the square's edge (joined by edges, since units do not
    /// squeeze diagonally between obstacles), with the footprint `(origin, size)` closed if
    /// given: the ground in the square from which units can drive out of it.
    fn outside(&self, closed: Option<((i32, i32), (i32, i32))>) -> u32 {
        let side = self.side;
        let mut open = self.open.clone();
        if let Some(((ox, oy), (w, h))) = closed {
            for y in oy..oy + h {
                for x in ox..ox + w {
                    let (i, j) = (x - self.x0, y - self.y0);
                    if (0..side).contains(&i) && (0..side).contains(&j) {
                        open[index(i, j, side)] = false;
                    }
                }
            }
        }
        let mut stack: Vec<usize> = (0..side)
            .flat_map(|k| [(k, 0), (k, side - 1), (0, k), (side - 1, k)])
            .map(|(i, j)| index(i, j, side))
            .filter(|&n| open[n])
            .collect();
        for &n in &stack {
            open[n] = false;
        }
        let mut count = 0;
        while let Some(k) = stack.pop() {
            count += 1;
            let k = i32::try_from(k).expect("the square is small");
            let (i, j) = (k % side, k / side);
            for (ni, nj) in [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)] {
                if (0..side).contains(&ni) && (0..side).contains(&nj) {
                    let n = index(ni, nj, side);
                    if open[n] {
                        open[n] = false;
                        stack.push(n);
                    }
                }
            }
        }
        count
    }

    /// Into how many groups the open tiles around the footprint `(origin, size)` (touching it
    /// at an edge or corner, inside the square) fall, joined by edges through open tiles of
    /// the square, with the footprint itself closed if `closed`. More groups once closed than
    /// open means the building would split the ground around it, even where every part still
    /// reaches the square's edge (a one-tile neck between a base and its ore).
    fn ring_groups(&self, (ox, oy): (i32, i32), (w, h): (i32, i32), closed: bool) -> u32 {
        let side = self.side;
        let inside = |i: i32, j: i32| (0..side).contains(&i) && (0..side).contains(&j);
        let mut open = self.open.clone();
        if closed {
            for y in oy..oy + h {
                for x in ox..ox + w {
                    let (i, j) = (x - self.x0, y - self.y0);
                    if inside(i, j) {
                        open[index(i, j, side)] = false;
                    }
                }
            }
        }
        let ring = ((oy - 1)..=(oy + h))
            .flat_map(|y| ((ox - 1)..=(ox + w)).map(move |x| (x, y)))
            .filter(|&(x, y)| !(ox..ox + w).contains(&x) || !(oy..oy + h).contains(&y));
        let mut groups = 0;
        let mut stack = Vec::new();
        for (x, y) in ring {
            let (i, j) = (x - self.x0, y - self.y0);
            if !inside(i, j) || !open[index(i, j, side)] {
                continue;
            }
            groups += 1;
            open[index(i, j, side)] = false;
            stack.push((i, j));
            while let Some((i, j)) = stack.pop() {
                for (ni, nj) in [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)] {
                    if inside(ni, nj) && open[index(ni, nj, side)] {
                        open[index(ni, nj, side)] = false;
                        stack.push((ni, nj));
                    }
                }
            }
        }
        groups
    }

    /// How many of the footprint's tiles are open.
    fn covered(&self, (ox, oy): (i32, i32), (w, h): (i32, i32)) -> u32 {
        let mut n = 0;
        for y in oy..oy + h {
            for x in ox..ox + w {
                let (i, j) = (x - self.x0, y - self.y0);
                if (0..self.side).contains(&i)
                    && (0..self.side).contains(&j)
                    && self.open[index(i, j, self.side)]
                {
                    n += 1;
                }
            }
        }
        n
    }
}

/// The index of `(i, j)` in a row-major square of `side`; both in `0..side`.
fn index(i: i32, j: i32, side: i32) -> usize {
    usize::try_from(j * side + i).expect("inside the square")
}

/// The point opposite `home` through the map centre: where an enemy is expected.
fn opposite(world: &World, home: (i32, i32)) -> (i32, i32) {
    let map = world.map();
    (map.width() - 1 - home.0, map.height() - 1 - home.1)
}

/// The walkable region ([`Pathfinder::region`](crate::path::Pathfinder::region)) of the
/// open tile nearest the point opposite `home`: the ground units must reach to fight. Units
/// gather only where they can reach it.
fn field_region(world: &World, home: (i32, i32)) -> Option<u32> {
    let (x, y) = nearest_open(world, opposite(world, home), RALLY_SEARCH)?;
    world.pathfinder.region(x, y)
}

/// Whether `(x, y)` is open and in the `field` region (any region if `None`).
fn in_field(world: &World, field: Option<u32>, x: i32, y: i32) -> bool {
    is_open(world, x, y) && field.is_none_or(|r| world.pathfinder.region(x, y) == Some(r))
}

/// A producer's doorstep: of the open tiles touching it in the `field` region, the one
/// nearest `gather` (ties to the lower row, then column). As its rally point, units roll
/// out there (the touching tile nearest the rally point) rather than into a pocket the
/// base may have walled off.
fn door(
    world: &World,
    producer: &Building,
    field: Option<u32>,
    gather: Option<(i32, i32)>,
) -> Option<(i32, i32)> {
    let to = gather.unwrap_or_else(|| centre(producer));
    ring(producer.origin, producer.size)
        .filter(|&(x, y)| in_field(world, field, x, y))
        .min_by_key(|&t| (dist2(t, to), t.1, t.0))
}

/// Appends an order to `units` unless there are none.
fn order(out: &mut Vec<Command>, player: PlayerId, units: Vec<UnitId>, order: Order) {
    if !units.is_empty() {
        out.push(Command::Order {
            player,
            units,
            order,
            queue: false,
        });
    }
}

fn ids<'a>(units: impl Iterator<Item = &'a Unit>) -> Vec<UnitId> {
    units.map(|u| u.id).collect()
}

/// The power a `kind` building supplies (positive) or uses (negative).
fn power_of(rules: &Rules, kind: BuildingKind) -> i64 {
    rules.building(kind).map_or(0, |t| i64::from(t.power))
}

/// The producible building type that supplies the most power, if any supplies some.
fn power_plant(rules: &Rules) -> Option<BuildingKind> {
    rules
        .building_kinds()
        .filter(|&k| {
            rules
                .building(k)
                .is_some_and(|t| t.recipe.is_some() && t.power > 0)
        })
        .max_by_key(|&k| (power_of(rules, k), core::cmp::Reverse(k)))
}

/// The footprint's middle tile.
fn centre(b: &Building) -> (i32, i32) {
    (b.origin.0 + b.size.0 / 2, b.origin.1 + b.size.1 / 2)
}

fn dist2(a: (i32, i32), b: (i32, i32)) -> i32 {
    (a.0 - b.0).pow(2) + (a.1 - b.1).pow(2)
}

/// The floor of the square root of a non-negative `n`.
fn isqrt(n: i32) -> i32 {
    let mut r = 0;
    while (r + 1) * (r + 1) <= n {
        r += 1;
    }
    r
}

/// A passable tile with no building on it.
fn is_open(world: &World, x: i32, y: i32) -> bool {
    world.map().is_passable(x, y) && !world.map().is_blocked(x, y)
}

/// The tiles touching a footprint, edge or corner.
fn ring(origin: (i32, i32), size: (i32, i32)) -> impl Iterator<Item = (i32, i32)> {
    let (x0, y0, x1, y1) = (
        origin.0 - 1,
        origin.1 - 1,
        origin.0 + size.0,
        origin.1 + size.1,
    );
    (y0..=y1)
        .flat_map(move |y| (x0..=x1).map(move |x| (x, y)))
        .filter(move |&(x, y)| x == x0 || x == x1 || y == y0 || y == y1)
}

/// The open tile nearest `point` within `radius` tiles (ties to the lower row, then column).
fn nearest_open(world: &World, point: (i32, i32), radius: i32) -> Option<(i32, i32)> {
    (-radius..=radius)
        .flat_map(|dy| (-radius..=radius).map(move |dx| (point.0 + dx, point.1 + dy)))
        .filter(|&(x, y)| is_open(world, x, y))
        .min_by_key(|&t| (dist2(t, point), t.1, t.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Target;
    use crate::building::BuildingId;
    use crate::map::{Map, Terrain};
    use crate::rules::{BuildingType, Recipe};
    use alloc::string::ToString;
    use alloc::vec;

    const P0: PlayerId = PlayerId(0);
    const P1: PlayerId = PlayerId(1);
    /// Kinds of [`rules`]: the test rules' 3×3 yard (+20 power), 2×2 refinery (−10) and
    /// 1×1 post (+30), and a 2×2 factory (−5) made at the yard.
    const YARD: BuildingKind = BuildingKind(0);
    const REFINERY: BuildingKind = BuildingKind(1);
    const POST: BuildingKind = BuildingKind(2);
    const FACTORY: BuildingKind = BuildingKind(3);
    const UNIT: UnitKind = UnitKind(0);
    const HARVESTER: UnitKind = UnitKind(1);

    /// The crate's test rules with the units made at a factory instead of the yard.
    fn rules() -> Rules {
        let mut rules = crate::rules::tests::rules();
        rules.buildings.push(BuildingType {
            name: "factory".to_string(),
            power: -5,
            refinery: false,
            ..rules.buildings[1].clone()
        });
        for unit in &mut rules.units {
            unit.recipe = Some(Recipe {
                made_at: FACTORY,
                ..unit.recipe.expect("made")
            });
        }
        rules
    }

    fn rock_map(width: i32, height: i32) -> Map {
        let mut map = Map::new(width, height);
        for y in 0..height {
            for x in 0..width {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        map
    }

    fn config(build_order: &[BuildingKind]) -> AiConfig {
        AiConfig {
            think_interval: 1,
            build_order: build_order.to_vec(),
            ..AiConfig::default()
        }
    }

    /// A 40×40 rock world with player 0's yard at (4, 4) (centre (5, 5)) and credits.
    fn base() -> World {
        let mut world = World::new(rules(), rock_map(40, 40), 1);
        world.spawn_building(P0, YARD, (4, 4)).expect("rock");
        world.set_credits(P0, 100_000);
        world
    }

    fn queued(commands: &[Command]) -> Vec<Item> {
        commands
            .iter()
            .filter_map(|c| match c {
                Command::Queue { item, .. } => Some(*item),
                _ => None,
            })
            .collect()
    }

    /// The orders in `commands`, with their units.
    fn orders(commands: &[Command]) -> Vec<(Vec<UnitId>, Order)> {
        commands
            .iter()
            .filter_map(|c| match c {
                Command::Order { units, order, .. } => Some((units.clone(), *order)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn it_follows_the_build_order_with_power_first_when_short() {
        let mut world = base();
        let mut ai = Ai::new(P0, config(&[REFINERY, REFINERY, REFINERY]));
        let mut items = Vec::new();
        for _ in 0..400 {
            let commands = ai.think(&world);
            items.extend(queued(&commands));
            world.step(&commands);
        }
        // The yard supplies 20 and each refinery uses 10: the third needs a post first.
        let b = |k| Item::Building(k);
        assert_eq!(items, [b(REFINERY), b(REFINERY), b(POST), b(REFINERY)]);
        let kinds: Vec<_> = world.buildings().iter().map(|b| b.kind).collect();
        assert_eq!(kinds, [YARD, REFINERY, REFINERY, POST, REFINERY]);
        assert!(!world.power(P0).is_short());
    }

    #[test]
    fn armed_buildings_guard_the_refinery_then_the_yard() {
        // The test rules plus a 1×1 turret (kind 4) made at the yard, using 5 power.
        let mut rules = rules();
        let turret = BuildingKind(4);
        rules.buildings.push(BuildingType {
            name: "turret".to_string(),
            power: -5,
            weapon: Some(crate::rules::WeaponKind(0)),
            ..rules.buildings[usize::from(POST.0)].clone()
        });
        let mut world = World::new(rules, rock_map(40, 40), 1);
        world.spawn_building(P0, YARD, (4, 4)).expect("rock");
        // Ten tiles east of the yard: its guards do not count for the yard.
        world.spawn_building(P0, REFINERY, (14, 4)).expect("rock");
        world.set_credits(P0, 100_000);
        let mut ai = Ai::new(P0, config(&[turret, turret, turret]));
        for _ in 0..400 {
            let commands = ai.think(&world);
            world.step(&commands);
        }
        let turrets: Vec<(i32, i32)> = (world.buildings().iter())
            .filter(|b| b.kind == turret)
            .map(|b| b.origin)
            .collect();
        assert_eq!(turrets.len(), 3, "{:?}", world.buildings());
        let near = |t: (i32, i32), c: (i32, i32)| dist2(t, c) <= GUARD_RADIUS * GUARD_RADIUS;
        let (yard, refinery) = ((5, 5), (15, 5));
        // First the refinery, then the yard, then the refinery again (a tie, refinery first);
        // each on the side toward the map centre (20, 20).
        assert!(
            near(turrets[0], refinery) && !near(turrets[0], yard),
            "{turrets:?}"
        );
        assert!(
            near(turrets[1], yard) && !near(turrets[1], refinery),
            "{turrets:?}"
        );
        assert!(near(turrets[2], refinery), "{turrets:?}");
        assert!(
            turrets[0].1 > 5 && turrets[1].0 > 5 && turrets[1].1 > 5,
            "{turrets:?}"
        );
    }

    #[test]
    fn sites_never_close_a_one_tile_neck() {
        // A mountain wall at x = 10 with one gap at (10, 5), beside the yard: both sides
        // still reach the edge of the search square, but a post in the gap would part them.
        let mut map = rock_map(40, 40);
        for y in (0..40).filter(|&y| y != 5) {
            map.set_terrain(10, y, Terrain::Mountain);
        }
        let mut world = World::new(rules(), map, 1);
        world.spawn_building(P0, YARD, (6, 4)).expect("rock");
        let ai = Ai::new(P0, config(&[]));
        let site = ai.find_site(&world, POST, (10, 5)).expect("room");
        assert_ne!(site, (10, 5));
        world.spawn_building(P0, POST, site).expect("valid");
        let pathfinder = crate::path::Pathfinder::new(world.map());
        assert_eq!(pathfinder.region(5, 20), pathfinder.region(20, 20));
    }

    #[test]
    fn sites_keep_a_lane_around_buildings() {
        let mut world = base();
        let ai = Ai::new(P0, config(&[]));
        let site = ai.find_site(&world, POST, (5, 5)).expect("room");
        assert_eq!(world.can_place(P0, POST, site), Ok(()));
        let yard = world.building(BuildingId(0)).expect("yard");
        let gap = |(x, y): (i32, i32)| {
            let dx = (yard.origin.0 - x - 1).max(x - (yard.origin.0 + yard.size.0));
            let dy = (yard.origin.1 - y - 1).max(y - (yard.origin.1 + yard.size.1));
            dx.max(dy)
        };
        assert_eq!(gap(site), 1, "{site:?}: one free tile, then the yard");
        // Placed, the next one keeps its lane too.
        world.step(&[]);
        assert!(ai.find_site(&world, POST, (5, 5)).is_some());
    }

    #[test]
    fn sites_never_wall_off_the_base() {
        // A 5×5 rock room around the yard, its only way out a corridor at (5, 2) into a big
        // room east; mountains everywhere else.
        let mut map = rock_map(30, 5);
        for y in 0..5 {
            map.set_terrain(5, y, Terrain::Mountain);
        }
        map.set_terrain(5, 2, Terrain::Rock);
        let mut world = World::new(rules(), map, 1);
        world.spawn_building(P0, YARD, (1, 1)).expect("rock");
        let ai = Ai::new(P0, config(&[]));
        // (6, 2), just past the corridor, is the nearest site that keeps a lane, but it
        // would shut the base in.
        assert_eq!(ai.find_site(&world, POST, (2, 2)), Some((6, 1)));
    }

    #[test]
    fn factories_make_harvesters_up_to_the_refineries_share_then_armed_units() {
        let mut world = base();
        world.spawn_building(P0, REFINERY, (9, 4)).expect("rock");
        let factory = world.spawn_building(P0, FACTORY, (4, 9)).expect("rock");
        let mut ai = Ai::new(P0, config(&[]));
        let commands = ai.think(&world);
        assert_eq!(queued(&commands), [Item::Unit(HARVESTER)]);
        let rally = commands.iter().find_map(|c| match c {
            Command::SetRally {
                producer, rally, ..
            } if *producer == factory => *rally,
            _ => None,
        });
        // The tile beside the factory nearest the gather point (9, 9).
        assert_eq!(rally, Some(FxVec::tile_center(6, 9)));

        let mut items = Vec::new();
        for _ in 0..200 {
            let commands = ai.think(&world);
            items.extend(queued(&commands));
            world.step(&commands);
        }
        let (h, u) = (Item::Unit(HARVESTER), Item::Unit(UNIT));
        assert_eq!(items[..4], [h, h, u, u]);
        let harvesters = world.units().iter().filter(|u| u.kind == HARVESTER).count();
        assert_eq!(harvesters, 2);
    }

    #[test]
    fn a_broke_factory_drops_what_it_cannot_finish_for_a_harvester() {
        let cost = rules()
            .unit(UNIT)
            .and_then(|t| t.recipe)
            .expect("made")
            .cost;
        // A unit in production at a factory, no harvesters, and `credits` at the start.
        let start = |credits: u32| {
            let mut world = base();
            world.set_credits(P0, credits);
            world.spawn_building(P0, REFINERY, (9, 4)).expect("rock");
            let factory = world.spawn_building(P0, FACTORY, (4, 9)).expect("rock");
            let queue = Command::Queue {
                player: P0,
                producer: factory,
                item: Item::Unit(UNIT),
            };
            world.step(&[queue]);
            (world, factory)
        };
        let cancel = |factory| Command::Cancel {
            player: P0,
            producer: factory,
            item: Item::Unit(UNIT),
        };
        // Able to pay for the rest: it waits.
        let (world, factory) = start(cost);
        let commands = Ai::new(P0, config(&[])).think(&world);
        assert!(!commands.contains(&cancel(factory)), "{commands:?}");
        assert_eq!(queued(&commands), []);
        // Half paid and out of credits: it cancels and makes a harvester.
        let (mut world, factory) = start(cost / 2);
        while world.credits(P0) > 0 {
            world.step(&[]);
        }
        let production = &world.building(factory).expect("built").production;
        assert_eq!(production.spent, cost / 2);
        let commands = Ai::new(P0, config(&[])).think(&world);
        assert!(commands.contains(&cancel(factory)), "{commands:?}");
        assert_eq!(queued(&commands), [Item::Unit(HARVESTER)]);
        world.step(&commands);
        let production = &world.building(factory).expect("built").production;
        assert_eq!(production.queue, [Item::Unit(HARVESTER)]);
        assert!(world.credits(P0) > 0, "the credits paid came back");
    }

    #[test]
    fn units_at_home_attack_enemies_near_the_base() {
        let mut world = base();
        let a = world.spawn_unit(P0, UNIT, FxVec::tile_center(10, 10));
        let b = world.spawn_unit(P0, UNIT, FxVec::tile_center(11, 10));
        // In the yard's sight (4 tiles from its middle).
        let enemy = world.spawn_unit(P1, UNIT, FxVec::tile_center(5, 1));
        assert!(world.sees(P0, Target::Unit(enemy)));
        let mut ai = Ai::new(P0, config(&[]));
        let at = world.unit(enemy).expect("spawned").pos;
        assert_eq!(
            orders(&ai.think(&world)),
            [(vec![a, b], Order::AttackMove(at))]
        );
        assert_eq!(ai.waves(), 0, "no wave leaves while the base is attacked");
    }

    #[test]
    fn idle_units_at_home_guard_the_gather_point() {
        let mut world = base();
        let a = world.spawn_unit(P0, UNIT, FxVec::tile_center(5, 9));
        let mut ai = Ai::new(P0, config(&[]));
        // 6 tiles from the base centre (5, 5) toward the map centre (20, 20).
        let gather = FxVec::tile_center(9, 9);
        assert_eq!(orders(&ai.think(&world)), [(vec![a], Order::Guard(gather))]);
    }

    #[test]
    fn a_wave_leaves_once_enough_units_are_home_and_heads_for_a_seen_building() {
        let mut world = World::new(rules(), rock_map(40, 40), 1);
        let a = world.spawn_unit(P0, UNIT, FxVec::tile_center(10, 10));
        let b = world.spawn_unit(P0, UNIT, FxVec::tile_center(10, 11));
        world.spawn_building(P1, POST, (14, 10)).expect("rock");
        let mut ai = Ai::new(
            P0,
            AiConfig {
                first_wave: 2,
                ..config(&[])
            },
        );
        world.step(&[]);
        let commands = ai.think(&world);
        assert_eq!(ai.waves(), 1);
        assert_eq!(ai.wave(), [a, b]);
        // The tile beside the post nearest the lead unit `a`.
        let goal = Order::AttackMove(FxVec::tile_center(13, 10));
        assert_eq!(orders(&commands).last(), Some(&(vec![a, b], goal)));
        // The next wave waits for more units.
        assert_eq!(ai.next_wave, 4);
    }

    #[test]
    fn a_wave_that_knows_no_enemy_explores_the_far_side() {
        let mut world = World::new(rules(), rock_map(32, 32), 1);
        let a = world.spawn_unit(P0, UNIT, FxVec::tile_center(3, 3));
        let mut ai = Ai::new(
            P0,
            AiConfig {
                first_wave: 1,
                ..config(&[])
            },
        );
        let commands = ai.think(&world);
        let far = Order::AttackMove(FxVec::tile_center(28, 28));
        assert_eq!(orders(&commands).last(), Some(&(vec![a], far)));
    }

    #[test]
    fn it_thinks_on_its_own_ticks_and_not_once_it_owns_nothing() {
        let mut world = base();
        world.spawn_building(P1, YARD, (30, 30)).expect("rock");
        world.set_credits(P1, 100_000);
        let order = [REFINERY, POST, REFINERY, POST];
        let busy = AiConfig {
            think_interval: 10,
            ..config(&order)
        };
        let mut ais = [Ai::new(P0, busy.clone()), Ai::new(P1, busy)];
        let mut nobody = Ai::new(PlayerId(5), AiConfig::default());
        let mut thought = [Vec::new(), Vec::new()];
        for _ in 0..300 {
            let mut commands = Vec::new();
            for (ai, ticks) in ais.iter_mut().zip(&mut thought) {
                let mine = ai.think(&world);
                if !mine.is_empty() {
                    ticks.push(world.tick());
                }
                commands.extend(mine);
            }
            assert!(nobody.think(&world).is_empty(), "player 5 owns nothing");
            world.step(&commands);
        }
        assert!(thought[0].len() > 4 && thought[1].len() > 4, "{thought:?}");
        assert!(thought[0].iter().all(|t| t % 10 == 0), "{thought:?}");
        assert!(thought[1].iter().all(|t| (t + 1) % 10 == 0), "{thought:?}");
    }

    #[test]
    fn ais_play_alike_from_the_same_start() {
        let run = || {
            let mut world = base();
            world.spawn_building(P1, YARD, (30, 30)).expect("rock");
            world.set_credits(P1, 100_000);
            let order = [FACTORY, REFINERY, POST];
            let mut ais = [Ai::new(P0, config(&order)), Ai::new(P1, config(&order))];
            for _ in 0..600 {
                let commands: Vec<Command> =
                    ais.iter_mut().flat_map(|ai| ai.think(&world)).collect();
                world.step(&commands);
            }
            (world.checksum(), world.units().len(), ais)
        };
        let (a, b) = (run(), run());
        assert_eq!(a.0, b.0);
        assert_eq!(a.2, b.2);
        assert!(a.1 > 4, "both made units: {}", a.1);
    }
}
