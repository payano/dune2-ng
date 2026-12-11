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
//!   [`GUARD_OFFSET`] tiles from its middle toward the map centre ([`Ai::guard_site`]).
//!   With nothing queued at its builder, queues the next building of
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
//!   attack, they leave as a wave. The wave attack-moves to the enemy building (not a wall)
//!   it remembers nearest its lead unit (the one with the lowest id), else the nearest enemy unit in
//!   sight, else explores: the point opposite its base through the map centre, or once that
//!   is explored the unexplored tile nearest it. It fights until it is destroyed; a new wave
//!   that leaves while one is under way joins it.
//!
//! The AI knows only what its player sees ([`World::sees`], [`Vision::remembered`]), plus
//! the map's terrain.
//!
//! # Where the code is
//! One module per concern: `build` queues and places buildings, at the sites `site` picks
//! (`area` checks that a site walls nothing off); `produce` queues units; `army` defends,
//! gathers and sends waves; `tiles` holds the tile helpers they share.

mod area;
mod army;
mod build;
mod produce;
mod site;
#[cfg(test)]
mod tests;
mod tiles;

use alloc::vec::Vec;

use crate::base::building::Building;
use crate::command::Command;
#[cfg(doc)]
use crate::map::vision::Vision;
use crate::rules::{BuildingKind, PlayerId};
use crate::world::{Unit, UnitId, World};

pub use site::{GUARD_OFFSET, GUARD_RADIUS, SITE_RADIUS};
use tiles::{centre, field_region};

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
}
