//! The game client: window, input, rendering and audio around the `game-core` simulation.
//!
//! A library shared by the two programs: the game (`src/main.rs`) and the editor
//! (`crates/game-editor`: map editor and unit designer).

// Bevy system parameters (`Res<T>`, `Query<..>`, `Commands`) are written without their
// lifetimes everywhere in Bevy code; spelling out `'_` on each would only add noise.
#![allow(elided_lifetimes_in_paths)]

pub mod ai;
pub mod app;
pub mod args;
pub mod bench;
pub mod blank;
pub mod build_panel;
pub mod buildings;
pub mod camera;
pub mod combat_view;
pub mod debug_panel;
pub mod diag;
pub mod display;
pub mod fog;
pub mod groups;
pub mod hud;
pub mod models;
pub mod noise;
pub mod orders;
pub mod perf;
pub mod picking;
pub mod placement;
pub mod reload;
pub mod scenario;
pub mod screenshot;
pub mod selection;
pub mod sim;
pub mod speed;
pub mod terrain;
pub mod units;
pub mod wrecks;
