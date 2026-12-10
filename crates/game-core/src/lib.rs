//! Deterministic simulation core.
//!
//! Everything in this crate must produce bit-identical results on every machine, OS and build,
//! because lockstep multiplayer, replays and save-game verification depend on it. The rules
//! (see `CLAUDE.md`) are enforced by the compiler wherever possible:
//!
//! - `#![no_std]`: no clocks, threads, I/O, OS randomness or hash maps are reachable at all.
//!   Only `core` and `alloc` are available.
//! - `clippy.toml` disallows the `f32` and `f64` types; `clippy::float_arithmetic` is denied.
//!   Use [`Fx`] and [`FxVec`] instead.
//! - Randomness comes only from the world's seeded [`Rng`].
//! - All state changes go through [`World::step`].

#![no_std]
#![deny(clippy::float_arithmetic)]
#![warn(
    missing_docs,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::missing_panics_doc
)]

extern crate alloc;

pub mod ai;
pub mod building;
pub mod combat;
pub mod command;
pub mod crowd;
pub mod destruction;
pub mod economy;
pub mod fx;
mod grid;
pub mod map;
pub mod mapgen;
pub mod outcome;
pub mod path;
pub mod power;
pub mod production;
pub mod relief;
pub mod rng;
pub mod rules;
pub mod vision;
pub mod world;

pub use ai::{Ai, AiConfig};
pub use building::{Building, BuildingId, PlaceError};
pub use combat::{Projectile, ProjectileId, Target};
pub use command::{Command, Order};
pub use destruction::{Event, Wreck, WreckId, Wrecked};
pub use economy::{Harvest, Job, Threat};
pub use fx::{Fx, FxVec};
pub use map::{Map, Terrain, Tile};
pub use mapgen::MapGenParams;
pub use outcome::{Outcome, Standing};
pub use power::Power;
pub use production::{Item, Production, QUEUE_LIMIT};
pub use relief::{Ramp, Relief};
pub use rng::Rng;
pub use rules::{
    ArmourKind, BuildingKind, BuildingType, HarvesterStats, PlayerId, Recipe, Rules,
    RulesChangeError, RulesError, UnitKind, UnitType, WeaponKind, WeaponType,
};
pub use vision::{Remembered, Sight, Vision};
pub use world::{TICKS_PER_SECOND, Unit, UnitId, World};
