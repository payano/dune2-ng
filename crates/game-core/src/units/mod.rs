//! Units on the move and in a fight: pathfinding ([`path`]), how they keep apart in a crowd
//! ([`crowd`]) and how they pick targets and fire ([`combat`]); `unit_grid` finds the units
//! near a point for both.

pub mod combat;
pub mod crowd;
pub mod path;
pub(crate) mod unit_grid;
