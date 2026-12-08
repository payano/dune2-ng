//! Debug overlay in the top-left corner (M1-15), F3 hides and shows it:
//! - frames per second and frame times: the average over the last second and the worst single
//!   frame in it (an average can look fine while single long frames make movement stutter);
//!   terrain and ore triangles;
//! - the simulation: tick, game speed, seed, checksum ([`game_core::World::checksum`]) and how
//!   many units are selected, and the local player's credits (until the HUD, M2-09);
//! - window size and the rendering debug toggles (F5–F10).
//!
//! The backlog planned F1 for it; it stays on F3, where the frame-time overlay already was.

use std::collections::VecDeque;

use bevy::prelude::*;

use crate::diag::{self, Toggles};
use crate::scenario::LOCAL_PLAYER;
use crate::selection::Selection;
use crate::sim::Sim;
use crate::speed::GameSpeed;
use crate::terrain::{ForceLevel, TerrainStats};

/// Shows and hides the overlay.
const TOGGLE_KEY: KeyCode = KeyCode::F3;

/// Frames older than this drop out of the statistics.
const WINDOW_SECS: f32 = 1.0;
/// How often the text is rewritten, so it stays readable.
const REFRESH_SECS: f32 = 0.25;

pub struct PerfOverlayPlugin;

impl Plugin for PerfOverlayPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FrameTimes>()
            .add_systems(Startup, spawn)
            .add_systems(Update, (record, refresh, toggle).chain());
    }
}

/// Recent frame durations in seconds, oldest first, covering about [`WINDOW_SECS`].
#[derive(Resource, Default, Debug)]
struct FrameTimes {
    frames: VecDeque<f32>,
    total: f32,
    since_refresh: f32,
}

/// What the overlay shows.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stats {
    fps: f32,
    avg_ms: f32,
    worst_ms: f32,
}

impl FrameTimes {
    fn push(&mut self, dt: f32) {
        self.frames.push_back(dt);
        self.total += dt;
        self.since_refresh += dt;
        // Keep at least one frame, so a single very long frame still shows.
        while self.frames.len() > 1 && self.total - self.frames[0] >= WINDOW_SECS {
            let old = self.frames.pop_front().unwrap_or_default();
            self.total -= old;
        }
    }

    fn stats(&self) -> Option<Stats> {
        if self.frames.is_empty() || self.total <= 0.0 {
            return None;
        }
        let worst = self.frames.iter().copied().fold(0.0, f32::max);
        let count = self.frames.len() as f32;
        Some(Stats {
            fps: count / self.total,
            avg_ms: self.total / count * 1000.0,
            worst_ms: worst * 1000.0,
        })
    }
}

#[derive(Component)]
struct PerfText;

fn spawn(mut commands: Commands) {
    commands.spawn((
        Name::new("perf overlay"),
        PerfText,
        Text::new("FPS --"),
        TextFont {
            font_size: FontSize::Px(18.0),
            ..default()
        },
        TextColor(Color::WHITE),
        BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.55)),
        Node {
            position_type: PositionType::Absolute,
            top: px(crate::hud::style::TOP_BAR_HEIGHT + 8.0),
            left: px(10.0),
            padding: UiRect::axes(px(8.0), px(4.0)),
            ..default()
        },
    ));
}

/// Real time, not virtual: the overlay measures rendering, not game speed.
fn record(time: Res<Time<Real>>, mut times: ResMut<FrameTimes>) {
    let dt = time.delta_secs();
    if dt > 0.0 {
        times.push(dt);
    }
}

/// The simulation's state as the overlay shows it.
#[derive(Debug, Clone, PartialEq)]
struct SimStats {
    tick: u64,
    speed: String,
    seed: u64,
    checksum: u64,
    selected: usize,
    /// The local player's.
    credits: u32,
}

#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: one parameter per resource it reads"
)]
fn refresh(
    mut times: ResMut<FrameTimes>,
    terrain: Res<TerrainStats>,
    sim: Option<Res<Sim>>,
    speed: Option<Res<GameSpeed>>,
    selection: Option<Res<Selection>>,
    toggles: Option<Res<Toggles>>,
    force: Option<Res<ForceLevel>>,
    windows: Query<&Window>,
    mut text: Single<&mut Text, With<PerfText>>,
) {
    if times.since_refresh < REFRESH_SECS {
        return;
    }
    times.since_refresh = 0.0;
    if let Some(stats) = times.stats() {
        text.0 = format(stats, terrain.triangles, terrain.ore_triangles);
        if let Some(sim) = sim {
            text.0 += "\n";
            text.0 += &format_sim(&SimStats {
                tick: sim.world().tick(),
                speed: speed.map_or_else(|| "1×".to_owned(), |s| s.label()),
                seed: sim.seed(),
                checksum: sim.world().checksum(),
                selected: selection.map_or(0, |s| s.0.len()),
                credits: sim.world().credits(LOCAL_PLAYER),
            });
        }
        if let Ok(window) = windows.single() {
            let (w, h) = (window.physical_width(), window.physical_height());
            text.0 += &format!("\n{w}×{h} pixels");
        }
        if let Some(toggles) = toggles {
            text.0 += "\n";
            text.0 += &diag::describe(&toggles, force.map(|f| f.0));
        }
    }
}

fn format(stats: Stats, terrain_triangles: usize, ore_triangles: usize) -> String {
    format!(
        "FPS {:.0}   frame {:.1} ms   worst {:.1} ms   terrain {}k tris   ore {}k tris",
        stats.fps,
        stats.avg_ms,
        stats.worst_ms,
        terrain_triangles.div_ceil(1000),
        ore_triangles.div_ceil(1000)
    )
}

fn format_sim(stats: &SimStats) -> String {
    format!(
        "tick {}   speed {}   seed {:#x}   checksum {:016x}   selected {}   credits {}",
        stats.tick, stats.speed, stats.seed, stats.checksum, stats.selected, stats.credits
    )
}

fn toggle(
    keys: Res<ButtonInput<KeyCode>>,
    mut visibility: Single<&mut Visibility, With<PerfText>>,
) {
    if keys.just_pressed(TOGGLE_KEY) {
        visibility.toggle_visible_hidden();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn steady_frames() {
        let mut times = FrameTimes::default();
        for _ in 0..240 {
            times.push(1.0 / 60.0);
        }
        let stats = times.stats().expect("stats");
        assert!(close(stats.fps, 60.0), "{stats:?}");
        assert!(close(stats.avg_ms, 1000.0 / 60.0));
        assert!(close(stats.worst_ms, 1000.0 / 60.0));
        // Only about the last second is kept.
        assert!(times.frames.len() <= 61);
    }

    #[test]
    fn one_long_frame_shows_as_worst_until_it_ages_out() {
        let mut times = FrameTimes::default();
        for _ in 0..30 {
            times.push(0.01);
        }
        times.push(0.1);
        assert!(close(times.stats().expect("stats").worst_ms, 100.0));
        for _ in 0..120 {
            times.push(0.01);
        }
        assert!(close(times.stats().expect("stats").worst_ms, 10.0));
    }

    #[test]
    fn empty_has_no_stats() {
        assert_eq!(FrameTimes::default().stats(), None);
    }

    #[test]
    fn sim_text() {
        let stats = SimStats {
            tick: 1234,
            speed: "2× paused".to_owned(),
            seed: 0xbeef,
            checksum: 0x0123_4567_89ab_cdef,
            selected: 3,
            credits: 1500,
        };
        assert_eq!(
            format_sim(&stats),
            "tick 1234   speed 2× paused   seed 0xbeef   checksum 0123456789abcdef   selected 3   credits 1500"
        );
    }

    #[test]
    fn text() {
        let stats = Stats {
            fps: 143.4,
            avg_ms: 6.97,
            worst_ms: 21.26,
        };
        assert_eq!(
            format(stats, 301_200, 30_500),
            "FPS 143   frame 7.0 ms   worst 21.3 ms   terrain 302k tris   ore 31k tris"
        );
    }
}
