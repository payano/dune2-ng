//! `--bench`: measures what each costly rendering feature costs on the machine at hand.
//!
//! Runs in a window with vsync off where the driver allows, so frame times are not capped at
//! the display's rate (where it doesn't, the GPU times per pass still are exact). It
//! goes through [`STEPS`]: each switches one setting of [`Toggles`] (shadows, anti-aliasing,
//! shadow filtering, shadow map size, cascades), a combination of them, or the terrain level,
//! waits for the change to settle, then records frame times and the GPU time of every render pass. At
//! the end it prints one table and exits.
//!
//! GPU pass times come from Bevy's render diagnostics, which need timestamp queries (Vulkan
//! and DX12 have them). Without them only frame times are shown.

use bevy::diagnostic::DiagnosticsStore;
use bevy::prelude::*;
use bevy::render::diagnostic::RenderDiagnosticsPlugin;
use bevy::render::renderer::RenderAdapterInfo;
use bevy::window::PrimaryWindow;

use crate::diag::Toggles;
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
const ALL_ON: Toggles = Toggles {
    shadows: true,
    ore: true,
    smaa: true,
    soft_shadows: true,
    terrain_detail: true,
    large_shadow_map: true,
    all_cascades: true,
    depth_prepass: false,
};

const STEPS: &[Step] = &[
    Step {
        name: "everything on",
        toggles: ALL_ON,
        level: None,
    },
    Step {
        name: "shadows off",
        toggles: Toggles {
            shadows: false,
            ..ALL_ON
        },
        level: None,
    },
    Step {
        name: "SMAA off",
        toggles: Toggles {
            smaa: false,
            ..ALL_ON
        },
        level: None,
    },
    Step {
        name: "terrain coarsest",
        toggles: ALL_ON,
        level: Some(LEVELS - 1),
    },
    Step {
        name: "hard shadow edges",
        toggles: Toggles {
            soft_shadows: false,
            ..ALL_ON
        },
        level: None,
    },
    Step {
        name: "shadow map 1024",
        toggles: Toggles {
            large_shadow_map: false,
            ..ALL_ON
        },
        level: None,
    },
    Step {
        name: "2 shadow cascades",
        toggles: Toggles {
            all_cascades: false,
            ..ALL_ON
        },
        level: None,
    },
    // Combinations of the cheaper shadow settings, the candidates for new defaults. (A depth
    // prepass was measured too and cost more than it saved: +1.3 ms GPU at 1920×1080.)
    Step {
        name: "1024 + 2 cascades",
        toggles: Toggles {
            large_shadow_map: false,
            all_cascades: false,
            ..ALL_ON
        },
        level: None,
    },
    Step {
        name: "1024 + 2 casc + hard",
        toggles: Toggles {
            large_shadow_map: false,
            all_cascades: false,
            soft_shadows: false,
            ..ALL_ON
        },
        level: None,
    },
];

pub struct BenchPlugin;

impl Plugin for BenchPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(RenderDiagnosticsPlugin)
            .init_resource::<Bench>()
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

#[allow(clippy::too_many_arguments)]
fn run(
    time: Res<Time<Real>>,
    mut bench: ResMut<Bench>,
    mut toggles: ResMut<Toggles>,
    mut diagnostics: ResMut<DiagnosticsStore>,
    terrain: Res<TerrainStats>,
    adapter: Option<Res<RenderAdapterInfo>>,
    window: Single<&Window, With<PrimaryWindow>>,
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
        result.pixels = (window.physical_width(), window.physical_height());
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
            println!("{}", report(&adapter, &bench.results));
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

fn report(adapter: &str, results: &[(Step, StepResult)]) -> String {
    let mut out = format!("\nBenchmark on {adapter}\n\n");
    out += &format!(
        "{:<28} {:>11} {:>6} {:>9} {:>9} {:>9} {:>10} {:>8}\n",
        "step", "pixels", "FPS", "frame ms", "p99 ms", "GPU ms", "terrain", "ore"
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
        assert_eq!(ALL_ON, Toggles::default());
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
            &[(STEPS[0], result.clone()), (STEPS[1], result)],
        );
        assert!(text.contains("Test GPU"), "{text}");
        assert!(text.contains("everything on"), "{text}");
        assert!(text.contains("1920×1200"), "{text}");
        assert!(text.contains("shadows    4.00    4.00"), "{text}");
        assert!(!text.contains("tiny"), "{text}");
    }
}
