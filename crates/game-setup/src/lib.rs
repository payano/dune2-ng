//! The starting setup until missions exist, without an engine: a map (generated, or a map
//! file) and two players, each with the base the map gives it (by default a construction yard,
//! a refinery and a small group of units, harvesters among them, which start working at once)
//! and starting credits. Also the map
//! editor's checks on a map's starts ([`check`]) and its blank map ([`blank`]).
//!
//! Setup is the world's initial state ([`World::spawn_building`], [`World::spawn_unit`] before
//! the first step); after that everything goes through [`World::step`]. Every machine of a
//! game builds its starting world here, so the setup follows `game-core`'s determinism rules:
//! no floats, no randomness but the seeds given, no hash-map iteration.
//!
//! The entry points do not log: what is worth telling about a setup comes back as [`Note`]s,
//! and the program decides how to show them.

mod bases;
pub mod blank;
pub mod check;
mod error;
mod generated;
mod note;
mod on_map;
mod orders;
mod paving;
mod pieces;
mod siting;
#[cfg(test)]
mod test_support;

use game_core::World;

pub use bases::{BaseProblem, standard_bases};
pub use error::StartError;
pub use generated::{default_params, next_seed, start, start_map, start_map_with, start_with};
pub use note::Note;
pub use on_map::{editor_world, start_on_map};
pub use orders::{ProduceError, produce_orders};
pub use paving::room_to_build;
pub use pieces::{PieceProblem, check_placed_building, check_placed_unit};

/// Seed of the first map and simulation unless `--seed` gives another; R moves on to the
/// next ([`next_seed`]).
pub const START_SEED: u64 = 0;

/// Players in the starting setup.
pub const PLAYERS: u8 = 2;

/// The building a standard base is built around, by name in `buildings.ron`.
pub const START_BUILDING: &str = "construction_yard";

/// The refinery of a standard base, next to the yard, by name in `buildings.ron`.
pub const START_REFINERY: &str = "refinery";

/// Every player's credits at the start.
pub const START_CREDITS: u32 = 1000;

/// The starting group of a standard base, by unit type name in `units.ron`.
pub const GROUP: [&str; 6] = ["harvester", "harvester", "tank", "tank", "tank", "tank"];

/// A starting world and what is worth telling about how it was set up.
#[derive(Clone, Debug)]
pub struct Started {
    /// The world before its first step.
    pub world: World,
    /// What is worth telling about the setup, in the order it happened.
    pub notes: Vec<Note>,
}
