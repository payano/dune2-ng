//! `--bench`: measures what each costly rendering feature costs on the machine at hand.
//!
//! Runs in a window with vsync off where the driver allows, so frame times are not capped at
//! the display's rate (where it doesn't, the GPU times per pass still are exact). It
//! goes through [`STEPS`]: each switches one setting of [`Toggles`] (shadows, anti-aliasing,
//! shadow filtering, shadow map size, cascades), a combination of them, or the terrain level,
//! waits for the change to settle, then records frame times and the GPU time of every render pass. At
//! the end it prints one table and exits.
//!
//! With `--size` the camera draws into an offscreen image of that size instead of the window,
//! so a machine can measure a screen it does not have: the GPU work is the same, only showing
//! the frame on a screen is left out.
//!
//! GPU pass times come from Bevy's render diagnostics, which need timestamp queries (Vulkan
//! and DX12 have them). Without them only frame times are shown.

use bevy::diagnostic::DiagnosticsStore;
use bevy::prelude::*;
use bevy::render::diagnostic::RenderDiagnosticsPlugin;
use bevy::render::renderer::RenderAdapterInfo;

use crate::app::debug::diag::Toggles;
use crate::camera::MapView;
use crate::camera::scale::RenderScale;
use crate::terrain::{ForceLevel, LEVELS, TerrainStats};

/// Seconds before the first step, for the terrain to mesh and the shaders to compile.
const START_SECS: f32 = 5.0;
/// Seconds after each change before measuring, for new pipelines to compile.
const SETTLE_SECS: f32 = 3.0;
/// Seconds each step is measured.
const MEASURE_SECS: f32 = 5.0;
/// GPU passes faster than this (ms) are left out of the table.
const MIN_PASS_MS: f64 = 0.05;

/// One configuration to measure.
#[derive(Debug, Clone, Copy)]
struct Step {
    name: &'static str,
    toggles: Toggles,
    /// Terrain level forced for every chunk; `None` chooses by distance.
    level: Option<usize>,
}

/// The game's normal settings.
const DEFAULTS: Toggles = Toggles::DEFAULT;

const STEPS: &[Step] = &[
    Step {
        name: "defaults",
        toggles: DEFAULTS,
        level: None,
    },
    // The defaults draw large screens at a lower render scale; these measure it.
    Step {
        name: "full resolution",
        toggles: Toggles {
            render_scale: RenderScale::Percent(100),
            ..DEFAULTS
        },
        level: None,
    },
    Step {
        name: "render scale 85%",
        toggles: Toggles {
            render_scale: RenderScale::Percent(85),
            ..DEFAULTS
        },
        level: None,
    },
    Step {
        name: "render scale 70%",
        toggles: Toggles {
            render_scale: RenderScale::Percent(70),
            ..DEFAULTS
        },
        level: None,
    },
    Step {
        name: "shadows off",
        toggles: Toggles {
            shadows: false,
            ..DEFAULTS
        },
        level: None,
    },
    Step {
        name: "SMAA off",
        toggles: Toggles {
            smaa: false,
            ..DEFAULTS
        },
        level: None,
    },
    Step {
        name: "terrain coarsest",
        toggles: DEFAULTS,
        level: Some(LEVELS - 1),
    },
    Step {
        // The candidate for a low quality level (M1-23). (A depth prepass was measured too and
        // cost more than it saved: +1.3 ms GPU at 1920×1080.)
        name: "hard shadow edges",
        toggles: Toggles {
            soft_shadows: false,
            ..DEFAULTS
        },
        level: None,
    },
    Step {
        name: "shadow map 2048",
        toggles: Toggles {
            large_shadow_map: true,
            ..DEFAULTS
        },
        level: None,
    },
    // Rounds 1–4 measured "everything on" with these: shadow map 2048, four fixed cascades out
    // to 250 tiles.
    Step {
        name: "old shadows",
        toggles: Toggles {
            large_shadow_map: true,
            fitted_cascades: false,
            ..DEFAULTS
        },
        level: None,
    },
];

pub struct BenchPlugin {
    /// The camera draws into an offscreen image (`--size`), not the window.
    pub offscreen: bool,
}

impl Plugin for BenchPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(RenderDiagnosticsPlugin)
            .insert_resource(Bench {
                offscreen: self.offscreen,
                ..Bench::default()
            })
            .add_systems(Update, run);
    }
}

/// What one step measured.
#[derive(Debug, Clone, Default)]
struct StepResult {
    pixels: (u32, u32),
    frame_secs: Vec<f32>,
    terrain_triangles: usize,
    ore_triangles: usize,
    /// Average GPU milliseconds per render pass, by diagnostic path, sorted by path.
    passes: Vec<(String, f64)>,
}

#[derive(Resource, Debug, Default)]
struct Bench {
    offscreen: bool,
    /// Index into [`STEPS`] of the step being run; `STEPS.len()` once done.
    step: usize,
    /// Whether the first step has been set up.
    started: bool,
    /// Seconds into the current phase.
    clock: f32,
    measuring: bool,
    current: StepResult,
    results: Vec<(Step, StepResult)>,
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn run(
    time: Res<Time<Real>>,
    mut bench: ResMut<Bench>,
    mut toggles: ResMut<Toggles>,
    mut diagnostics: ResMut<DiagnosticsStore>,
    terrain: Res<TerrainStats>,
    adapter: Option<Res<RenderAdapterInfo>>,
    camera: Single<&Camera, With<MapView>>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    let dt = time.delta_secs();
    if !bench.started {
        bench.started = true;
        println!(
            "Benchmark: {} steps, about {:.0} s. Leave the window alone until it closes.",
            STEPS.len(),
            START_SECS - SETTLE_SECS + STEPS.len() as f32 * (SETTLE_SECS + MEASURE_SECS)
        );
        configure(STEPS[0], &mut toggles, &mut commands);
        return;
    }
    bench.clock += dt;

    if bench.measuring {
        bench.current.frame_secs.push(dt);
        if bench.clock < MEASURE_SECS {
            return;
        }
        // Step done: keep its numbers and move on.
        let step = STEPS[bench.step];
        let mut result = std::mem::take(&mut bench.current);
        result.pixels = camera
            .physical_viewport_size()
            .map_or((0, 0), |s| (s.x, s.y));
        result.terrain_triangles = terrain.triangles;
        result.ore_triangles = terrain.ore_triangles;
        result.passes = gpu_passes(&diagnostics);
        let (mean, _) = frame_stats(&result.frame_secs);
        println!(
            "  {}/{} {}: {mean:.2} ms per frame",
            bench.step + 1,
            STEPS.len(),
            step.name
        );
        bench.results.push((step, result));
        bench.step += 1;
        bench.clock = 0.0;
        bench.measuring = false;
        if bench.step == STEPS.len() {
            let adapter = adapter.map_or("unknown GPU".to_owned(), |a| {
                format!("{} ({:?}, {})", a.name, a.backend, a.driver_info)
            });
            println!("{}", report(&adapter, bench.offscreen, &bench.results));
            exit.write(AppExit::Success);
            return;
        }
        configure(STEPS[bench.step], &mut toggles, &mut commands);
        return;
    }

    let wait = if bench.results.is_empty() {
        START_SECS
    } else {
        SETTLE_SECS
    };
    if bench.clock >= wait {
        bench.clock = 0.0;
        bench.measuring = true;
        bench.current = StepResult::default();
        for diagnostic in diagnostics.iter_mut() {
            diagnostic.clear_history();
        }
    }
}

fn configure(step: Step, toggles: &mut Toggles, commands: &mut Commands) {
    if *toggles != step.toggles {
        *toggles = step.toggles;
    }
    match step.level {
        Some(level) => commands.insert_resource(ForceLevel(level)),
        None => commands.remove_resource::<ForceLevel>(),
    }
}

/// Average GPU time of each render pass that has one, in milliseconds.
fn gpu_passes(diagnostics: &DiagnosticsStore) -> Vec<(String, f64)> {
    let mut passes: Vec<(String, f64)> = diagnostics
        .iter()
        .filter_map(|d| {
            let path = d.path().as_str();
            let pass = path.strip_prefix("render/")?.strip_suffix("/elapsed_gpu")?;
            Some((pass.to_owned(), d.average()?))
        })
        .collect();
    passes.sort_by(|a, b| a.0.cmp(&b.0));
    passes
}

/// Frame time statistics in milliseconds: mean and 99th percentile.
fn frame_stats(frame_secs: &[f32]) -> (f64, f64) {
    if frame_secs.is_empty() {
        return (0.0, 0.0);
    }
    let mut ms: Vec<f64> = frame_secs.iter().map(|&s| f64::from(s) * 1000.0).collect();
    let mean = ms.iter().sum::<f64>() / ms.len() as f64;
    ms.sort_by(f64::total_cmp);
    let p99 = ms[(ms.len() - 1) * 99 / 100];
    (mean, p99)
}

/// Sum of the passes that are not nested in another pass.
fn gpu_total(passes: &[(String, f64)]) -> f64 {
    passes
        .iter()
        .filter(|(path, _)| !path.contains('/'))
        .map(|(_, ms)| ms)
        .sum()
}

fn report(adapter: &str, offscreen: bool, results: &[(Step, StepResult)]) -> String {
    let mut out = format!("\nBenchmark on {adapter}\n");
    if offscreen {
        out += "Drawn offscreen (--size): frames are not shown on a screen\n";
    }
    out += "\n";
    out += &format!(
        "{:<28} {:>11} {:>6} {:>9} {:>9} {:>9} {:>10} {:>8}\n",
        "step", "scene px", "FPS", "frame ms", "p99 ms", "GPU ms", "terrain", "ore"
    );
    for (step, r) in results {
        let (mean, p99) = frame_stats(&r.frame_secs);
        let fps = if mean > 0.0 { 1000.0 / mean } else { 0.0 };
        let gpu = gpu_total(&r.passes);
        let gpu = if r.passes.is_empty() {
            "-".to_owned()
        } else {
            format!("{gpu:.2}")
        };
        out += &format!(
            "{:<28} {:>11} {:>6.0} {:>9.2} {:>9.2} {:>9} {:>9}k {:>7}k\n",
            step.name,
            format!("{}×{}", r.pixels.0, r.pixels.1),
            fps,
            mean,
            p99,
            gpu,
            r.terrain_triangles.div_ceil(1000),
            r.ore_triangles.div_ceil(1000),
        );
    }
    out += &format!("\nGPU ms per pass (passes under {MIN_PASS_MS} ms in every step left out)\n");
    let mut names: Vec<&str> = results
        .iter()
        .flat_map(|(_, r)| r.passes.iter())
        .filter(|(_, ms)| *ms >= MIN_PASS_MS)
        .map(|(name, _)| name.as_str())
        .collect();
    names.sort_unstable();
    names.dedup();
    if names.is_empty() {
        out += "  none: this GPU or backend reports no pass timings\n";
        return out;
    }
    let width = names.iter().map(|n| n.chars().count()).max().unwrap_or(0);
    out += &format!("{:<width$}", "pass");
    for i in 0..results.len() {
        out += &format!(" {:>7}", format!("step{}", i + 1));
    }
    out += "\n";
    for name in names {
        out += &format!("{name:<width$}");
        for (_, r) in results {
            match r.passes.iter().find(|(n, _)| n == name) {
                Some((_, ms)) => out += &format!(" {ms:>7.2}"),
                None => out += &format!(" {:>7}", "-"),
            }
        }
        out += "\n";
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_step_is_the_game_as_shipped() {
        assert_eq!(DEFAULTS, Toggles::default());
        assert_eq!(STEPS[0].toggles, Toggles::default());
        assert_eq!(STEPS[0].level, None);
    }

    #[test]
    fn frame_statistics() {
        let mut frames = vec![0.01; 99];
        frames.push(0.05);
        let (mean, p99) = frame_stats(&frames);
        assert!((mean - 10.4).abs() < 1e-3, "{mean}");
        assert!((p99 - 10.0).abs() < 1e-3, "{p99}");
        assert_eq!(frame_stats(&[]), (0.0, 0.0));
    }

    #[test]
    fn gpu_total_skips_nested_passes() {
        let passes = vec![
            ("a".to_owned(), 1.0),
            ("a/inner".to_owned(), 0.5),
            ("b".to_owned(), 2.0),
        ];
        assert_eq!(gpu_total(&passes), 3.0);
    }

    #[test]
    fn report_lists_every_step_and_pass() {
        let result = StepResult {
            pixels: (1920, 1200),
            frame_secs: vec![0.02; 10],
            terrain_triangles: 285_000,
            ore_triangles: 31_000,
            passes: vec![("shadows".to_owned(), 4.0), ("tiny".to_owned(), 0.01)],
        };
        let text = report(
            "Test GPU",
            false,
            &[(STEPS[0], result.clone()), (STEPS[1], result.clone())],
        );
        assert!(text.contains("Test GPU"), "{text}");
        assert!(text.contains("defaults"), "{text}");
        assert!(text.contains("1920×1200"), "{text}");
        assert!(text.contains("shadows    4.00    4.00"), "{text}");
        assert!(!text.contains("tiny"), "{text}");
        assert!(!text.contains("offscreen"), "{text}");
        let text = report("Test GPU", true, &[(STEPS[0], result)]);
        assert!(text.contains("Drawn offscreen"), "{text}");
    }
}
