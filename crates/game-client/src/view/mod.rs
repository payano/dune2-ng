//! Draws what is in the simulation's world: units ([`units`]), buildings ([`buildings`]),
//! explosions, wrecks and ruins ([`wrecks`]), shells and health bars ([`combat`]), and storms
//! ([`storm`]). Each reads [`crate::sim::Sim`] and keeps its models in step with it; none
//! changes the world.

pub mod buildings;
pub mod combat;
pub mod storm;
pub mod units;
pub mod wrecks;
