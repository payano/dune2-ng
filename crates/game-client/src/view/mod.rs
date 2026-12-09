//! Draws what is in the simulation's world: units ([`units`]), buildings ([`buildings`]),
//! explosions, wrecks and ruins ([`wrecks`]), and shells and health bars ([`combat`]). Each
//! reads [`crate::sim::Sim`] and keeps its models in step with it; none changes the world.

pub mod buildings;
pub mod combat;
pub mod units;
pub mod wrecks;
