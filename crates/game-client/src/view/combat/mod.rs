//! Draws combat: shells in flight, a flash where each lands, and health bars.
//!
//! - **Shells**: one small glowing ball per sim projectile, placed between ticks like units
//!   at the height the sim gives it (straight shots, arcs), with a short streak behind
//!   it along its flight.
//! - **Impacts**: where the sim says a shell came down
//!   ([`ShellLanded`](game_core::Event::ShellLanded): on its target, where the target was, or on
//!   terrain in its way), a puff of fire bursts: it swells quickly, turns from white hot to dark
//!   orange and fades out over `FLASH_SECONDS` of game time.
//! - **Health bars**: over every damaged unit and building and every selected unit: a dark
//!   back and a fill (green, amber below half, red below a quarter), lying along the
//!   screen's horizontal so they read from any view angle. Drawn as gizmos over everything.
//! - **Slowed turrets**: while the local player is short of power, a blinking amber
//!   lightning bolt over each of their armed buildings, which then reload at the production
//!   speed ([`slowed_guns`]). Only the owner sees it.
//!
//! All of it only where the local player sees it (see `fog/mod.rs`). Explosions on
//! destruction and wrecks are in [`wrecks`](crate::view::wrecks); sounds come later.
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

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;

    #[test]
    fn bar_backs_frame_their_fills_and_the_fills_draw_in_front() {
        // The groups alone: the plugin's gizmo meshes need the renderer.
        let mut store = GizmoConfigStore::default();
        store.insert(GizmoConfig::default(), BarBackGizmos);
        store.insert(GizmoConfig::default(), BarGizmos);
        store.insert(GizmoConfig::default(), StreakGizmos);
        let mut world = World::new();
        world.insert_resource(store);
        world
            .run_system_once(configure_gizmos)
            .expect("the store is there");
        let store = world.resource::<GizmoConfigStore>();
        let (back, _) = store.config::<BarBackGizmos>();
        let (fill, _) = store.config::<BarGizmos>();
        let (streak, _) = store.config::<StreakGizmos>();
        assert!(back.line.width > fill.line.width);
        // A more negative bias draws nearer the camera.
        assert!(fill.depth_bias < back.depth_bias);
        assert!(streak.line.width > 0.0);
    }
}
