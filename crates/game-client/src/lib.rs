//! The game client: window, input and rendering around the `game-core` simulation.
//!
//! A library shared by the two programs: the game (`src/main.rs`) and the editor
//! (`crates/game-editor`: map editor and unit designer).

// Bevy system parameters (`Res<T>`, `Query<..>`, `Commands`) are written without their
// lifetimes everywhere in Bevy code; spelling out `'_` on each would only add noise.
#![allow(elided_lifetimes_in_paths)]

pub mod ai;
pub mod app;
pub mod args;
pub mod blank;
pub mod camera;
pub mod debug;
pub mod display;
pub mod fog;
pub mod hud;
pub mod input;
pub mod models;
pub mod picking;
pub mod reload;
pub mod scenario;
pub mod screenshot;
pub mod sim;
pub mod staging;
pub mod terrain;
pub mod view;
