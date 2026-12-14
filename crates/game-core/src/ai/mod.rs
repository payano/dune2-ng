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
//!   With nothing queued at its builder, queues the next step of [`AiConfig::build_order`] it
//!   lacks (lost buildings are rebuilt): a building, or the upgrade to the next base level
//!   ([`BuildStep::BaseLevel`]). A step it may not make yet ([`World::lock`]: a level it lacks,
//!   an upgrade's needed buildings not standing) is passed over until it may. Once the order is
//!   complete and it has [`AiConfig::expand_credits`] to spare, it queues the next of
//!   [`AiConfig::expand_order`], over and over. A power plant comes first when the building
//!   would leave it short of power.
//!   A player that lost its builder ([`Rules::is_builder`](crate::Rules::is_builder)) makes a new one first, at the
//!   building that makes it (the factory), before units there; with the yard back, the build
//!   order raises its base again.
//! - **Produce**: each idle unit producer queues a harvester while the player has fewer than
//!   [`AiConfig::harvesters_per_refinery`] per refinery (counting those in production), then a
//!   scout if one is due, else the armed unit type it has fewest of: of the types its base
//!   level unlocks. A producer that could make a harvester the player
//!   lacks, but is making something else the player cannot pay the rest of, cancels it (the
//!   credits paid come back) and queues the harvester: with its harvesters lost and no income,
//!   the item would never finish. Each one's rally point is its doorstep toward the
//!   *gather point*, [`AiConfig::rally_distance`] tiles from the base toward the map centre,
//!   both on ground from which the far side of the map can be reached.
//! - **Scout**: with [`AiConfig::scout_guard`] armed units at home besides it, one of the
//!   fastest type leaves to explore: the nearest unexplored rock it can drive to (bases stand on
//!   rock), then other ground, until it is destroyed or all is explored
//!   ([`AiConfig::scouts`] in a game).
//! - **Defend**: armed units at home attack-move to the enemy unit nearest the base that it
//!   sees within [`AiConfig::defence_radius`] of one of its buildings, else to an armed one
//!   within [`AiConfig::harvester_defence_radius`] of a harvester, if they are strong enough
//!   ([`AiConfig::engage_percent`]). With none, idle ones guard the gather point, on the
//!   highest ground near it ([`AiConfig::high_ground_search`]).
//! - **Attack**: once enough armed units are at the gather point ([`AiConfig::first_wave`],
//!   growing by [`AiConfig::wave_growth`] per wave up to [`AiConfig::max_wave`]) and nothing is
//!   there to defend against, they leave as a wave. Each wave attack-moves to its target: of the
//!   enemy buildings (not walls) it remembers and the harvesters in sight, the one worth most
//!   for the drive and the turrets known around it ([`TargetWorth`]); else the nearest enemy
//!   unit in sight; else it explores as the scout does. Units more than
//!   [`AiConfig::wave_spread`] ahead of the rear stop and wait for it. When the enemies near
//!   the wave are too strong for it ([`AiConfig::retreat_percent`]) it drives back to the gather
//!   point, and its units leave again with the next wave.
//!
//! The AI knows only what its player sees ([`World::sees`], [`Vision::remembered`]), plus
//! the map's terrain.
//!
//! # Where the code is
//! One module per concern: `build` queues and places buildings, at the sites `site` picks
//! (`area` checks that a site walls nothing off); `produce` queues units; `army` commands the
//! units at home, `scout` the scout and `wave` the waves, at the `targets` worth most;
//! `strength` weighs fights; `config` holds the numbers all of it uses; `tiles` holds the tile helpers they share.

mod area;
mod army;
mod build;
mod config;
mod produce;
mod scout;
mod site;
mod strength;
mod targets;
#[cfg(test)]
mod tests;
mod tiles;
mod wave;

use alloc::vec::Vec;

use crate::base::building::{Building, Footprint};
use crate::command::Command;
#[cfg(doc)]
use crate::map::vision::Vision;
use crate::rules::PlayerId;
use crate::world::{Unit, UnitId, World};

pub use config::{AiConfig, BuildStep, TargetWorth};
pub use site::{GUARD_OFFSET, GUARD_RADIUS, SITE_RADIUS};
use tiles::{field_region, ground_region};
use wave::Wave;

/// A computer player's memory between decisions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ai {
    player: PlayerId,
    config: AiConfig,
    /// The attack waves under way, in the order they left.
    waves: Vec<Wave>,
    /// Armed units at home the next wave waits for.
    next_wave: u32,
    /// Waves sent so far.
    waves_sent: u32,
    /// The tick from which it looks for room to expand again.
    expand_from: u64,
    /// The unit away scouting (it may have died since the last decision).
    scout: Option<UnitId>,
    /// Scouts sent so far.
    scouts_sent: u32,
}

impl Ai {
    /// An AI for `player`, playing by `config`.
    #[must_use]
    pub fn new(player: PlayerId, config: AiConfig) -> Ai {
        Ai {
            player,
            next_wave: config.first_wave,
            config,
            waves: Vec::new(),
            waves_sent: 0,
            expand_from: 0,
            scout: None,
            scouts_sent: 0,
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
    /// its waves under way and the count of waves sent.
    pub fn set_config(&mut self, config: AiConfig) {
        self.config = config;
    }

    /// Attack waves sent so far.
    #[must_use]
    pub const fn waves_sent(&self) -> u32 {
        self.waves_sent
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
        // The ground the far side is on may be out of reach (a pocket there): then units gather
        // on the base's own ground.
        let gather = (self.gather_point(world, home, field))
            .or_else(|| self.gather_point(world, home, ground_region(world, home)));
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
            .map(|b| Footprint::new(b.origin, b.size).middle_tile())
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
