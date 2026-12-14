//! Draws combat (M3-01): shells in flight, a flash where each lands, and health bars.
//!
//! - **Shells**: one small glowing ball per sim projectile, placed between ticks like units
//!   at the height the sim gives it (M3-10: straight shots, arcs), with a short streak behind
//!   it along its flight.
//! - **Impacts**: where the sim says a shell came down ([`ShellLanded`](game_core::Event::ShellLanded): on its target,
//!   where the target was, or on terrain in its way), a puff of fire bursts: it swells
//!   quickly, turns from white hot to dark orange and fades out over `FLASH_SECONDS` of game
//!   time.
//! - **Health bars**: over every damaged unit and building and every selected unit: a dark
//!   back and a fill (green, amber below half, red below a quarter), lying along the
//!   screen's horizontal so they read from any view angle. Drawn as gizmos over everything.
//! - **Slowed turrets** (M3-20): while the local player is short of power, a blinking amber
//!   lightning bolt over each of their armed buildings, which then reload at the production
//!   speed ([`slowed_guns`]). Only the owner sees it.
//!
//! All of it only where the local player sees it (see `fog/mod.rs`). Explosions on
//! destruction and wrecks are in [`wrecks`](crate::view::wrecks) (M3-03); sounds come later.
//! Shells and flashes are in `shells.rs`, bars and bolts in `bars.rs`.

mod bars;
mod shells;

pub use bars::{bar_colour, slowed_guns};

use bevy::prelude::*;

/// Draws shells, impact flashes, health bars and slowed-turret bolts (see the module docs).
pub struct CombatViewPlugin;

impl Plugin for CombatViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_gizmo_group::<BarBackGizmos>()
            .init_gizmo_group::<BarGizmos>()
            .init_gizmo_group::<StreakGizmos>()
            .add_systems(Startup, configure_gizmos)
            .add_plugins((shells::plugin, bars::plugin));
    }
}

/// Dark backs of health bars, wider than the fill so they frame it.
#[derive(Default, Reflect, GizmoConfigGroup)]
struct BarBackGizmos;

/// Health bar fills, drawn in front of their backs.
#[derive(Default, Reflect, GizmoConfigGroup)]
struct BarGizmos;

/// Streaks behind shells.
#[derive(Default, Reflect, GizmoConfigGroup)]
struct StreakGizmos;

fn configure_gizmos(mut store: ResMut<GizmoConfigStore>) {
    let (back, _) = store.config_mut::<BarBackGizmos>();
    back.depth_bias = -0.98;
    back.line.width = 7.0;
    let (fill, _) = store.config_mut::<BarGizmos>();
    fill.depth_bias = -1.0;
    fill.line.width = 4.0;
    let (streak, _) = store.config_mut::<StreakGizmos>();
    streak.line.width = 3.0;
}
