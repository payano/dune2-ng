//! The game client: window, input and rendering around the `game-core` simulation.
//!
//! A library shared by the two programs: the game (`src/main.rs`) and the editor
//! (`crates/game-editor`: map editor and unit designer). The modules the two programs use are
//! public; the game's own wiring (computer players, debug tools, display, data reload, the R
//! restart, screenshot staging) is `pub(crate)`, reached through [`app::build`].
//!
//! Errors: what loads or checks something a caller may act on returns a typed error that
//! implements [`std::error::Error`] and keeps its source ([`args::ArgError`],
//! [`models::recipe::RecipeError`], `reload::ReloadError`, and `game-setup`'s and
//! `game-data`'s errors). `String` is only for a message that goes straight to the person
//! running the program, such as a screenshot's staging (`staging::stage`, [`app::build`]).

// Bevy system parameters (`Res<T>`, `Query<..>`, `Commands`) are written without their
// lifetimes everywhere in Bevy code; spelling out `'_` on each would only add noise.
#![allow(elided_lifetimes_in_paths)]

pub(crate) mod ai;
pub mod app;
pub mod args;
pub mod camera;
pub(crate) mod debug;
pub(crate) mod display;
pub mod fog;
pub mod hud;
pub mod input;
pub mod models;
pub mod picking;
pub(crate) mod reload;
pub(crate) mod scenario;
pub mod screenshot;
pub mod sim;
pub(crate) mod staging;
pub mod terrain;
pub mod view;
