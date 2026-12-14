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
pub mod base;
pub mod command;
pub mod destruction;
pub mod fx;
pub mod map;
pub mod outcome;
pub mod rng;
pub mod rules;
pub mod storm;
pub mod units;
pub mod world;

pub use ai::{Ai, AiConfig, BuildStep, TargetWorth};
pub use base::building::{Building, BuildingId, Footprint, PlaceError, Refusal};
pub use base::economy::{Harvest, Job, Threat};
pub use base::level::Lock;
pub use base::power::Power;
pub use base::production::{Item, Production, QUEUE_LIMIT};
pub use command::{Command, Order};
pub use destruction::{Event, Wreck, WreckId, Wrecked};
pub use fx::{Fx, FxVec};
pub use map::mapgen::MapGenParams;
pub use map::relief::{Ramp, Relief};
pub use map::vision::{Remembered, Sight, Vision};
pub use map::{Map, Terrain, Tile, tile_distance_sq};
pub use outcome::{Outcome, Standing};
pub use rng::Rng;
pub use rules::{
    ArmourKind, BaseLevel, BaseLevels, BuildingKind, BuildingType, Flight, HarvesterStats,
    HighGround, LevelUpgrade, PlayerId, Recipe, Rules, RulesChangeError, RulesError, StormType,
    UnitKind, UnitType, WeaponKind, WeaponType,
};
pub use storm::Storm;
pub use units::combat::{ArcPath, Course, Projectile, ProjectileId, Target};
pub use world::{Sketch, TICKS_PER_SECOND, Unit, UnitId, World};
