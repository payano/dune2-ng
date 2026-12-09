//! Builds the Bevy app for each run mode.

use std::time::Duration;

use bevy::app::ScheduleRunnerPlugin;
use bevy::light::{CascadeShadowConfig, CascadeShadowConfigBuilder};
use bevy::prelude::*;
use bevy::window::PresentMode;
use bevy::winit::WinitPlugin;

use crate::ai::{AiPlayers, AiPlugin};
use crate::args::{Mode, View};
use crate::bench::BenchPlugin;
use crate::build_panel::BuildPanelPlugin;
use crate::buildings::{BuildingsPlugin, ScreenConstruct};
use crate::camera::{self, DEFAULT_DISTANCE, MAX_DISTANCE, MapView};
use crate::debug_panel::DebugPanelPlugin;
use crate::diag::{DiagPlugin, Toggles};
use crate::display;
use crate::editor::{Editor, EditorPlugin, EditorStart};
use crate::groups::GroupsPlugin;
use crate::hud::HudPlugin;
use crate::hud::pings::ScreenPing;
use crate::models::{ModelRecipes, ModelsPlugin};
use crate::orders::{OrdersPlugin, ScreenOrders};
use crate::perf::PerfOverlayPlugin;
use crate::picking::{PickingPlugin, ScreenPick};
use crate::placement::{PlacementInput, PlacementPlugin, ScreenGhost};
use crate::scenario::{self, Roster};
use crate::screenshot::{ScreenshotPlugin, ScreenshotTarget};
use crate::selection::{ScreenSelect, SelectionPlugin};
use crate::sim::{Sim, SimPlugin};
use crate::speed::SpeedPlugin;
use crate::terrain;
use crate::units::UnitsPlugin;

/// Sky colour behind the map until M1-23 brings a real sky.
const SKY: Color = Color::srgb(0.72, 0.62, 0.50);

/// The app for `mode`, starting on `world` (set up by `main`: [`scenario::start`] or
/// [`scenario::start_on_map`]) whose simulation was seeded with `seed`, and, in play
/// mode, computer opponents playing by `ai` (unless `--no-ai`).
///
/// # Errors
/// `--produce` names something the local player cannot produce at the start.
///
/// # Panics
/// If `--ghost` names a building type the rules lack (`main` checks that first).
pub fn build(
    mode: Mode,
    world: game_core::World,
    seed: u64,
    ai: &game_core::AiConfig,
    recipes: ModelRecipes,
) -> Result<App, String> {
    let mut app = App::new();
    let rules = world.rules().clone();
    let playing = matches!(mode, Mode::Play { .. });
    let view = base(&mut app, mode);
    if playing {
        app.add_systems(
            Update,
            (
                // Esc cancels building placement or a rally point first.
                display::quit_on_escape.after(PlacementInput),
                scenario::new_map_on_key,
            ),
        );
        if !view.no_ai {
            app.insert_resource(AiPlayers::for_opponents(ai));
        }
        app.add_plugins(crate::reload::ReloadPlugin);
    }
    app.insert_resource(crate::fog::Fog {
        enabled: !view.no_fog,
    });
    if let Some((x, y)) = view.pick {
        app.insert_resource(ScreenPick(Vec2::new(x, y)));
    }
    if let Some([x0, y0, x1, y1]) = view.select {
        app.insert_resource(ScreenSelect(Rect::new(x0, y0, x1, y1)));
    }
    if let Some((x, y)) = view.ping {
        app.insert_resource(ScreenPing(Vec2::new(x as f32 + 0.5, y as f32 + 0.5)));
    }
    if let Some((name, origin)) = &view.ghost {
        let kind = rules
            .building_kind(name)
            .expect("main checks --ghost against the rules");
        app.insert_resource(ScreenGhost {
            kind,
            origin: *origin,
            to: view.ghost_to,
        });
    }
    let roster = Roster::new(&rules, &recipes);
    // Before the models plugin, which otherwise loads the shipped recipes itself.
    app.insert_resource(recipes);
    let mut world = world;
    let mut placed = Vec::new();
    for (name, origin) in &view.place {
        let kind = world
            .rules()
            .building_kind(name)
            .expect("main checks --place against the rules");
        let id = world
            .spawn_building(scenario::LOCAL_PLAYER, kind, *origin)
            .map_err(|error| format!("--place {name} at {origin:?}: {error:?}"))?;
        placed.push(id);
    }
    for (name, player, (x, y)) in &view.spawn {
        let kind = world
            .rules()
            .unit_kind(name)
            .expect("main checks --spawn against the rules");
        if !world.map().is_passable(*x, *y) {
            return Err(format!("--spawn {name} at ({x}, {y}): not open ground"));
        }
        world.spawn_unit(
            game_core::PlayerId(*player),
            kind,
            game_core::FxVec::tile_center(*x, *y),
        );
    }
    if !view.orders.is_empty() {
        let points = view
            .orders
            .iter()
            .map(|&(x, y)| Vec2::new(x as f32 + 0.5, y as f32 + 0.5));
        app.insert_resource(ScreenOrders(points.collect()));
    }
    if let Some(percent) = view.construct {
        app.insert_resource(ScreenConstruct {
            buildings: placed,
            progress: f32::from(percent) / 100.0,
        });
    }
    if let Some(names) = &view.produce {
        let orders = scenario::produce_orders(&world, scenario::LOCAL_PLAYER, names)
            .map_err(|error| format!("--produce: {error}"))?;
        for order in &orders {
            if let game_core::Command::Queue { producer, item, .. } = order
                && let Some(b) = world.building(*producer)
            {
                info!("--produce: {item:?} at {producer:?}, origin {:?}", b.origin);
            }
        }
        world.step(&orders);
    }
    if let Some((x, y)) = view.rally {
        let player = scenario::LOCAL_PLAYER;
        let rules = world.rules();
        let producer = world
            .buildings()
            .iter()
            .find(|b| b.owner == player && rules.is_producer(b.kind))
            .map(|b| b.id)
            .ok_or("--rally: player 0 has no producer")?;
        world.step(&[game_core::Command::SetRally {
            player,
            producer,
            rally: Some(game_core::FxVec::tile_center(x, y)),
        }]);
    }
    let mut start_events = Vec::new();
    let mut ais: Vec<_> = view
        .ai
        .iter()
        .map(|&p| game_core::Ai::new(game_core::PlayerId(p), ai.clone()))
        .collect();
    for _ in 0..view.ticks.unwrap_or(0) {
        let commands: Vec<_> = ais.iter_mut().flat_map(|a| a.think(&world)).collect();
        world.step(&commands);
        let tick = world.tick() - 1;
        start_events.extend(world.events().iter().map(|e| (tick, e.clone())));
    }
    app.add_plugins((
        SimPlugin,
        AiPlugin,
        SpeedPlugin,
        UnitsPlugin,
        SelectionPlugin,
    ))
    .add_plugins((
        BuildingsPlugin,
        PlacementPlugin,
        BuildPanelPlugin,
        HudPlugin,
        OrdersPlugin,
        GroupsPlugin,
        crate::combat_view::CombatViewPlugin,
        crate::wrecks::WrecksPlugin,
    ))
    .insert_resource(crate::wrecks::StartEvents(start_events))
    .insert_resource(roster);
    scene(&mut app, Sim::new(world, seed), view);
    Ok(app)
}

/// The map editor's app for `mode` (play: a window; screenshot: offscreen), on `start`.
pub fn build_editor(
    mode: Mode,
    start: EditorStart,
    rules: game_core::Rules,
    recipes: ModelRecipes,
) -> App {
    let mut app = App::new();
    let view = base(&mut app, mode);
    if let Some((x, y)) = view.pick {
        // Where the brush outline shows in a screenshot.
        app.insert_resource(ScreenPick(Vec2::new(x, y)));
    }
    let roster = Roster::new(&rules, &recipes);
    let editor = Editor::new(start, rules);
    let sim = Sim::new(editor.world(), editor.seed());
    // The start yards and placed buildings and units, drawn as in a game.
    app.add_plugins((UnitsPlugin, BuildingsPlugin))
        .insert_resource(recipes)
        .insert_resource(roster)
        .insert_resource(editor)
        // The whole map shows: there is no player to see it.
        .insert_resource(crate::fog::Fog { enabled: false })
        .add_plugins(EditorPlugin);
    scene(&mut app, sim, view);
    app
}

/// The window or offscreen target for `mode` and the tools every mode has (debug keys,
/// overlay, egui); gives the mode's [`View`].
fn base(app: &mut App, mode: Mode) -> View {
    let view = match mode {
        Mode::Play { fullscreen, view } => {
            app.add_plugins(DefaultPlugins.set(display::window_plugin(fullscreen)))
                .add_systems(Update, display::toggle_fullscreen)
                .add_systems(Update, camera::control.before(camera::apply))
                .add_plugins((
                    PerfOverlayPlugin,
                    DiagPlugin,
                    DebugPanelPlugin {
                        open: view.debug_panel,
                    },
                ));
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
            .add_plugins((
                ScreenshotPlugin { path, frames },
                DiagPlugin,
                DebugPanelPlugin {
                    open: view.debug_panel,
                },
            ));
            view
        }
    };
    if let Some(level) = view.terrain_level {
        app.insert_resource(terrain::ForceLevel(level));
    }
    view
}

/// What shows the map: the `sim`, terrain, camera, sun and light, picking and the fog.
fn scene(app: &mut App, sim: Sim, view: View) {
    app.insert_resource(sim)
        .insert_resource(StartView(view))
        .insert_resource(ClearColor(SKY))
        .insert_resource(GlobalAmbientLight {
            color: Color::srgb(0.85, 0.9, 1.0),
            brightness: 380.0,
            ..default()
        })
        .add_plugins((
            terrain::TerrainPlugin,
            ModelsPlugin,
            PickingPlugin,
            crate::fog::FogPlugin,
        ))
        .add_systems(Startup, (spawn_camera, spawn_sun))
        .add_systems(Update, (camera::apply, fit_sun_cascades).chain());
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
        sun_cascades(true, DEFAULT_DISTANCE),
    ));
}

/// How the sun's shadow map is split by distance from the camera.
///
/// `fitted` (the default): two cascades whose range follows the camera's `distance` from its
/// focus, so the shadow map's detail goes where the view is. The first ends a little past the
/// focus, so the near half of the screen (units, close cliffs) gets full detail; the second reaches
/// the top of the screen: about 2.1 × `distance` in view depth at the closest pitch (38°, half the
/// 45° field of view above the focus ray), less when the pitch steepens, plus a margin for
/// plateaus. Zoomed out, units are a few pixels big, so the coarser texels don't show.
///
/// Not fitted: the earlier four fixed cascades out to 250 tiles, kept for `--bench` to compare.
pub fn sun_cascades(fitted: bool, distance: f32) -> CascadeShadowConfig {
    let (num_cascades, first_cascade_far_bound, maximum_distance) = if fitted {
        (
            2,
            (distance * FIRST_CASCADE_PER_DISTANCE).max(MIN_FIRST_CASCADE),
            (distance * SHADOW_RANGE_PER_DISTANCE).max(MIN_SHADOW_RANGE),
        )
    } else {
        (4, 15.0, 250.0)
    };
    CascadeShadowConfigBuilder {
        num_cascades,
        first_cascade_far_bound,
        maximum_distance,
        ..default()
    }
    .build()
}

/// First cascade's far bound per tile of camera distance.
const FIRST_CASCADE_PER_DISTANCE: f32 = 1.15;
/// Shadow range per tile of camera distance.
const SHADOW_RANGE_PER_DISTANCE: f32 = 3.0;
/// Lower limits, so the closest zoom still has some range.
const MIN_FIRST_CASCADE: f32 = 8.0;
const MIN_SHADOW_RANGE: f32 = 30.0;
/// Relative change of the camera distance that refits the cascades: small enough not to show
/// as a jump in shadow detail, large enough not to rebuild them every frame of a zoom.
const REFIT_STEP: f32 = 0.04;

/// Keeps the sun's cascades fitted to the camera's distance (and to the cascade toggle).
fn fit_sun_cascades(
    toggles: Res<Toggles>,
    camera: Single<&MapView>,
    mut lights: Query<&mut CascadeShadowConfig, With<DirectionalLight>>,
    mut fitted_to: Local<Option<(bool, f32)>>,
) {
    let distance = camera.0.current().distance;
    let fitted = toggles.fitted_cascades;
    if let Some((was_fitted, was_distance)) = *fitted_to
        && was_fitted == fitted
        && (!fitted || (distance / was_distance).ln().abs() < REFIT_STEP)
    {
        return;
    }
    *fitted_to = Some((fitted, distance));
    for mut cascades in &mut lights {
        *cascades = sun_cascades(fitted, distance);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fitted_cascades_follow_the_camera_distance() {
        for distance in [20.0, 40.0, MAX_DISTANCE] {
            let config = sun_cascades(true, distance);
            assert_eq!(config.bounds.len(), 2);
            // The first cascade covers the focus, the last reaches the top of the screen.
            assert!(
                config.bounds[0] > distance,
                "{distance}: {:?}",
                config.bounds
            );
            assert!(
                config.bounds[1] >= 2.5 * distance,
                "{distance}: {:?}",
                config.bounds
            );
        }
    }

    #[test]
    fn fitted_cascades_keep_a_minimum_range_up_close() {
        let config = sun_cascades(true, 1.0);
        assert_eq!(config.bounds, [MIN_FIRST_CASCADE, MIN_SHADOW_RANGE]);
    }

    #[test]
    fn fixed_cascades_are_the_earlier_four() {
        let config = sun_cascades(false, 10.0);
        assert_eq!(config.bounds.len(), 4);
        assert!(
            (config.bounds[3] - 250.0).abs() < 0.01,
            "{:?}",
            config.bounds
        );
        assert_eq!(config.bounds, sun_cascades(false, MAX_DISTANCE).bounds);
    }
}
