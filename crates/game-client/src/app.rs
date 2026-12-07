//! Builds the Bevy app for each run mode.

use std::time::Duration;

use bevy::app::ScheduleRunnerPlugin;
use bevy::light::{CascadeShadowConfig, CascadeShadowConfigBuilder};
use bevy::prelude::*;
use bevy::window::PresentMode;
use bevy::winit::WinitPlugin;
use game_core::World;
use game_core::mapgen::{self, MapGenParams};

use crate::args::{Mode, View};
use crate::bench::BenchPlugin;
use crate::camera::{self, DEFAULT_DISTANCE, MAX_DISTANCE, MapView};
use crate::diag::DiagPlugin;
use crate::display;
use crate::models::ModelsPlugin;
use crate::perf::PerfOverlayPlugin;
use crate::picking::PickingPlugin;
use crate::screenshot::{ScreenshotPlugin, ScreenshotTarget};
use crate::sim::{Sim, SimPlugin};
use crate::terrain;

/// Seed of the simulation's random generator until scenarios choose one.
const WORLD_SEED: u64 = 0;

/// Sky colour behind the map until M1-23 brings a real sky.
const SKY: Color = Color::srgb(0.72, 0.62, 0.50);

pub fn build(mode: Mode) -> App {
    let mut app = App::new();
    let view = match mode {
        Mode::Play { fullscreen, view } => {
            app.add_plugins(DefaultPlugins.set(display::window_plugin(fullscreen)))
                .add_systems(
                    Update,
                    (display::toggle_fullscreen, display::quit_on_escape),
                )
                .add_systems(Update, camera::control.before(camera::apply))
                .add_plugins((PerfOverlayPlugin, DiagPlugin));
            view
        }
        Mode::Bench { fullscreen, view } => {
            let mut window = display::window_plugin(fullscreen);
            if let Some(window) = &mut window.primary_window {
                // Uncapped, so the frame time shows the real cost.
                window.present_mode = PresentMode::AutoNoVsync;
            }
            app.add_plugins(DefaultPlugins.set(window))
                .add_systems(Update, display::quit_on_escape)
                .add_plugins((DiagPlugin, BenchPlugin));
            View {
                distance: view.distance.or(Some(MAX_DISTANCE)),
                ..view
            }
        }
        Mode::Screenshot { path, frames, view } => {
            app.add_plugins((
                DefaultPlugins
                    .set(display::headless_window_plugin())
                    // Needs a display server; the schedule runner drives the app instead.
                    .disable::<WinitPlugin>(),
                ScheduleRunnerPlugin::run_loop(Duration::ZERO),
            ))
            .add_plugins(ScreenshotPlugin { path, frames });
            view
        }
    };

    if let Some(level) = view.terrain_level {
        app.insert_resource(terrain::ForceLevel(level));
    }
    let map = mapgen::generate(&MapGenParams::default());
    app.add_plugins(SimPlugin)
        .insert_resource(Sim::new(World::new(map, WORLD_SEED)))
        .insert_resource(StartView(view))
        .insert_resource(ClearColor(SKY))
        .insert_resource(GlobalAmbientLight {
            color: Color::srgb(0.85, 0.9, 1.0),
            brightness: 380.0,
            ..default()
        })
        .add_plugins((terrain::TerrainPlugin, ModelsPlugin, PickingPlugin))
        .add_systems(Startup, (spawn_camera, spawn_sun))
        .add_systems(Update, camera::apply);
    app
}

#[derive(Resource)]
struct StartView(View);

fn spawn_camera(
    mut commands: Commands,
    sim: Res<Sim>,
    start: Res<StartView>,
    offscreen: Option<Res<ScreenshotTarget>>,
) {
    let map = sim.world().map();
    let map_size = Vec2::new(map.width() as f32, map.height() as f32);
    let focus = start.0.center.map_or(map_size / 2.0, |(x, y)| {
        Vec2::new(x as f32 + 0.5, y as f32 + 0.5)
    });
    let distance = start.0.distance.unwrap_or(DEFAULT_DISTANCE);
    let yaw = start.0.yaw.unwrap_or(0.0).to_radians();
    let view = MapView::new(map_size, focus, distance, yaw);
    camera::spawn(
        &mut commands,
        view,
        offscreen.map(|target| target.render_target()),
    );
}

/// Low-ish sun from the south-west so cliffs cast readable shadows (refined in M1-23).
fn spawn_sun(mut commands: Commands) {
    commands.spawn((
        DirectionalLight {
            color: Color::srgb(1.0, 0.94, 0.84),
            illuminance: 11_000.0,
            shadow_maps_enabled: true,
            // Steep cliff faces at a grazing sun angle show acne with the default biases.
            shadow_depth_bias: 0.04,
            shadow_normal_bias: 2.6,
            ..default()
        },
        Transform::default().looking_at(Vec3::new(0.55, -0.62, -0.55), Vec3::Y),
        sun_cascades(false),
    ));
}

/// How the sun's shadow map is split by distance: 4 cascades, or 2 (`few`, a debug setting to
/// measure what the near cascades cost).
pub fn sun_cascades(few: bool) -> CascadeShadowConfig {
    CascadeShadowConfigBuilder {
        num_cascades: if few { 2 } else { 4 },
        first_cascade_far_bound: if few { 60.0 } else { 15.0 },
        maximum_distance: 250.0,
        ..default()
    }
    .build()
}
