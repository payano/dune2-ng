//! The editor's map generator (M4-03): the procedural generator's settings (size, seed, the
//! rock, mountain, dune and ore shares) as sliders in the side panel, the map made again while
//! one is dragged.
//!
//! Making a map is two stages of very different cost. The terrain alone (the generator, with
//! its levels and ramps) takes milliseconds: 12 ms for 128 × 128, about 50 ms for 256 × 256.
//! The start setup a game does on it (bases sought, rock paved around cramped ones, the starts
//! read back: [`game_setup::start_map_with`]) takes seconds: about 2 s for 128 × 128, 3.5 s
//! for 256 × 256 (and up to a minute for 512 × 512, which is why the generator stops at
//! [`GEN_MAX_SIDE`]). So while a slider is held the map shows the terrain alone, with no
//! starts; letting go (or a click, a typed value, Generate) runs the whole setup. Both run on
//! a background task, never more than one at a time, and every map made from one drag up to
//! its full setup is one undo step ([`Doc::begin_stroke`](super::edit::Doc::begin_stroke)).
//! Any other action or edit cancels what is still running.

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, TaskPool, block_on, futures::check_ready};
use bevy_egui::egui;
use game_core::Rules;
use game_core::map::mapgen::{self, MapGenParams};
use game_data::MapData;

use super::actions::Action;
use super::edit::NEW_MIN_SIDE;
use super::generate_error::{BadSettings, GenerateError};
use super::{Editor, Status};

/// The largest side the generator makes: the start setup on a 512-tile map takes up to a
/// minute.
pub const GEN_MAX_SIDE: i32 = 256;

/// How much of a map a job makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// The terrain alone, with no starts: quick enough to follow a slider.
    Terrain,
    /// The map a game would start on, with its starts ([`game_setup::start_map_with`]).
    Full,
}

/// A map to make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub params: MapGenParams,
    pub stage: Stage,
}

/// The generator's settings and its work in progress.
pub struct Generator {
    /// The settings in the panel.
    pub params: MapGenParams,
    /// A slider is being dragged.
    pub held: bool,
    /// The terrain was shown while dragging: letting go makes the full map.
    dragged: bool,
    /// The job asked for, not yet started.
    wanted: Option<Job>,
    /// The job running.
    running: Option<(Job, Task<Result<MapData, GenerateError>>)>,
    /// The generator's undo step is open: its maps join it.
    open: bool,
}

impl Generator {
    pub fn new(params: MapGenParams) -> Generator {
        Generator {
            params,
            held: false,
            dragged: false,
            wanted: None,
            running: None,
            open: false,
        }
    }

    /// Asks for `job`, in place of any job asked for and not yet started.
    pub fn ask(&mut self, job: Job) {
        self.wanted = Some(job);
    }

    /// Whether a map is being made or a slider held.
    pub fn busy(&self) -> bool {
        self.held || self.wanted.is_some() || self.running.is_some()
    }

    /// The stage being made, if any.
    pub fn making(&self) -> Option<Stage> {
        (self.running.as_ref().map(|(job, _)| job))
            .or(self.wanted.as_ref())
            .map(|job| job.stage)
    }
}

/// Why `params` cannot be generated, if they cannot.
pub fn invalid(params: &MapGenParams) -> Option<BadSettings> {
    let (rock, mountain, dunes, ore) = (
        u32::from(params.rock_pct),
        u32::from(params.mountain_pct),
        u32::from(params.dunes_pct),
        u32::from(params.ore_pct),
    );
    let side = NEW_MIN_SIDE..=GEN_MAX_SIDE;
    if !side.contains(&params.width) || !side.contains(&params.height) {
        Some(BadSettings::Side)
    } else if rock + mountain + dunes > 100 {
        Some(BadSettings::Cover(rock + mountain + dunes))
    } else if ore + rock + mountain > 100 {
        Some(BadSettings::Ore(ore + rock + mountain))
    } else {
        debug_assert!(params.is_valid());
        None
    }
}

/// Makes the map `job` asks for.
///
/// # Errors
/// The settings are not valid ([`invalid`]), or the start setup found no site for a base.
pub fn make(job: &Job, rules: &Rules) -> Result<MapData, GenerateError> {
    if let Some(why) = invalid(&job.params) {
        return Err(GenerateError::Settings(why));
    }
    match job.stage {
        Stage::Terrain => {
            let (map, report) = mapgen::generate_with_report(&job.params);
            let relief = report.relief(&map);
            Ok(MapData::new(map, relief, Vec::new()))
        }
        Stage::Full => game_setup::start_map_with(&job.params, rules).map_err(GenerateError::Start),
    }
}

/// Stops the generator: nothing more is made, and its undo step is closed.
pub fn cancel(editor: &mut Editor) {
    let generator = &mut editor.generator;
    generator.wanted = None;
    // Dropping the task cancels it; its result, if it still comes, is thrown away.
    generator.running = None;
    generator.dragged = false;
    if std::mem::take(&mut generator.open) {
        editor.doc.end_stroke();
    }
}

/// The generator's frame: takes a finished map into the document, then starts the job asked
/// for once nothing runs. A slow full setup still running is given up for a newer job; a
/// quick terrain job is let finish, so a drag keeps showing maps. With `wait`, blocks until
/// the job started is done (tests).
pub fn work(editor: &mut Editor, wait: bool) {
    loop {
        let generator = &mut editor.generator;
        if generator.wanted.is_some()
            && matches!(&generator.running, Some((job, _)) if job.stage == Stage::Full)
        {
            generator.running = None;
        }
        if let Some((job, task)) = generator.running.as_mut() {
            let done = if wait {
                Some(block_on(task))
            } else {
                check_ready(task)
            };
            let Some(result) = done else {
                return;
            };
            let job = job.clone();
            generator.running = None;
            take(editor, &job, result);
        }
        let generator = &mut editor.generator;
        if let Some(job) = generator.wanted.take() {
            let rules = editor.rules.clone();
            let pool = AsyncComputeTaskPool::get_or_init(TaskPool::default);
            let task = pool.spawn({
                let job = job.clone();
                async move { make(&job, &rules) }
            });
            generator.running = Some((job, task));
            if wait {
                continue;
            }
        }
        break;
    }
    let generator = &mut editor.generator;
    if !generator.busy() && std::mem::take(&mut generator.open) {
        editor.doc.end_stroke();
    }
}

/// Puts a made map into the document, in the generator's undo step.
fn take(editor: &mut Editor, job: &Job, result: Result<MapData, GenerateError>) {
    let data = match result {
        Ok(data) => data,
        Err(error) => {
            editor.status = Status::error(format!("cannot generate: {error}"));
            return;
        }
    };
    if !editor.generator.open {
        editor.doc.begin_stroke();
        editor.generator.open = true;
    }
    let p = &job.params;
    editor.seed = p.seed;
    editor.replace_map(data);
    editor.source = format!("generated from seed {}", p.seed);
    if job.stage == Stage::Full {
        editor.status = Status::ok(format!(
            "generated {}×{} from seed {}",
            p.width, p.height, p.seed
        ));
    }
}

/// The generator's frame in the app.
pub fn run_generator(mut editor: ResMut<Editor>) {
    work(&mut editor, false);
}

/// The generator in the side panel: size, seed and shares as sliders, the map made again as
/// they move.
pub fn generator_ui(ui: &mut egui::Ui, generator: &mut Generator, actions: &mut Vec<Action>) {
    let p = &mut generator.params;
    let (mut changed, mut held, mut released) = (false, false, false);
    let mut track = |r: egui::Response| {
        changed |= r.changed();
        held |= r.dragged();
        released |= r.drag_stopped();
    };
    let mut new_seed = false;
    egui::Grid::new("generator")
        .num_columns(2)
        .spacing([6.0, 4.0])
        .show(ui, |ui| {
            let side = NEW_MIN_SIDE..=GEN_MAX_SIDE;
            ui.label("Width");
            track(ui.add(egui::Slider::new(&mut p.width, side.clone())));
            ui.end_row();
            ui.label("Height");
            track(ui.add(egui::Slider::new(&mut p.height, side)));
            ui.end_row();
            for (label, value) in [
                ("Rock %", &mut p.rock_pct),
                ("Mountain %", &mut p.mountain_pct),
                ("Dunes %", &mut p.dunes_pct),
                ("Ore %", &mut p.ore_pct),
            ] {
                ui.label(label);
                track(ui.add(egui::Slider::new(value, 0..=100)));
                ui.end_row();
            }
            ui.label("Seed");
            ui.horizontal(|ui| {
                track(ui.add(egui::DragValue::new(&mut p.seed)));
                new_seed = ui.button("Next").on_hover_text("Another seed").clicked();
            });
            ui.end_row();
        });
    if new_seed {
        p.seed = game_setup::next_seed(p.seed);
        changed = true;
    }
    generator.held = held;
    let why = invalid(&generator.params);
    ui.horizontal(|ui| {
        let generate = ui
            .add_enabled(why.is_none(), egui::Button::new("Generate"))
            .clicked();
        if ui.button("Defaults").clicked() {
            generator.params = MapGenParams {
                seed: generator.params.seed,
                ..MapGenParams::default()
            };
            changed = true;
        }
        match generator.making() {
            Some(Stage::Terrain) => ui.weak("generating…"),
            Some(Stage::Full) => ui.weak("placing starts…"),
            None => ui.weak(""),
        };
        if generate {
            changed = true;
        }
    });
    if let Some(why) = &why {
        ui.colored_label(egui::Color32::from_rgb(230, 90, 70), why.to_string());
        return;
    }
    let params = generator.params.clone();
    if changed && held {
        generator.dragged = true;
        actions.push(Action::Preview(params));
    } else if changed || (released && generator.dragged) {
        generator.dragged = false;
        actions.push(Action::Generate(params));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::tests::editor;

    fn params(seed: u64, side: i32) -> MapGenParams {
        MapGenParams {
            width: side,
            height: side,
            seed,
            ..MapGenParams::default()
        }
    }

    #[test]
    fn the_full_map_is_the_one_a_game_starts_on() {
        let rules = game_data::load_shipped_rules().expect("rules");
        for (seed, side) in [(0, 128), (5, 64), (11, 96)] {
            let mut p = params(seed, side);
            p.rock_pct = 30;
            p.dunes_pct = 10;
            let job = Job {
                params: p.clone(),
                stage: Stage::Full,
            };
            let data = make(&job, &rules).expect("a map");
            assert_eq!((data.map.width(), data.map.height()), (side, side));
            assert_eq!(data.starts.len(), usize::from(game_setup::PLAYERS));
            assert_eq!(data, game_setup::start_map_with(&p, &rules).unwrap());
            // It plays, and the checks pass on the default mix.
            let world = game_setup::start_on_map(&data, seed, &rules)
                .expect("plays")
                .world;
            assert_eq!(world.map().width(), side);
            assert!(crate::editor::edit::check(&data).is_ok());
        }
        // The default settings give the map of `--seed`.
        let job = Job {
            params: game_setup::default_params(3),
            stage: Stage::Full,
        };
        assert_eq!(
            make(&job, &rules).unwrap(),
            game_setup::start_map(3, &rules).unwrap()
        );
    }

    #[test]
    fn the_terrain_stage_is_the_generator_alone() {
        let rules = game_data::load_shipped_rules().expect("rules");
        let p = params(7, 80);
        let terrain = make(
            &Job {
                params: p.clone(),
                stage: Stage::Terrain,
            },
            &rules,
        )
        .unwrap();
        assert!(terrain.starts.is_empty());
        assert_eq!(terrain.map, mapgen::generate(&p));
    }

    #[test]
    fn bad_settings_are_refused_with_the_reason() {
        let rules = game_data::load_shipped_rules().expect("rules");
        let bad = |edit: fn(&mut MapGenParams)| {
            let mut p = params(1, 64);
            edit(&mut p);
            let job = Job {
                params: p,
                stage: Stage::Full,
            };
            match make(&job, &rules) {
                Err(GenerateError::Settings(why)) => why,
                other => panic!("refused for its settings: {other:?}"),
            }
        };
        assert_eq!(bad(|p| p.width = 20), BadSettings::Side);
        assert_eq!(bad(|p| p.height = 300), BadSettings::Side);
        assert!(matches!(bad(|p| p.rock_pct = 90), BadSettings::Cover(_)));
        let ore = bad(|p| {
            p.rock_pct = 50;
            p.dunes_pct = 0;
            p.ore_pct = 60;
        });
        assert_eq!(ore, BadSettings::Ore(115));
        assert_eq!(
            ore.to_string(),
            "ore + rock + mountain is 115%: at most 100% (ore lies on sand and dunes)"
        );
        // Whatever passes `invalid` is valid for the generator.
        assert!(invalid(&params(0, 48)).is_none());
        assert!(invalid(&params(0, GEN_MAX_SIDE)).is_none());
    }

    #[test]
    fn a_drag_and_its_full_map_are_one_undo_step() {
        let mut ed = editor();
        let before = ed.data().clone();
        // A drag: three settings shown as terrain alone, then let go.
        for rock in [10, 20, 30] {
            let mut p = params(4, 64);
            p.rock_pct = rock;
            ed.generator.held = true;
            crate::editor::actions::run(&mut ed, Action::Preview(p.clone()));
            work(&mut ed, true);
            assert_eq!(ed.data().map, mapgen::generate(&p));
            assert!(ed.data().starts.is_empty());
        }
        let mut p = params(4, 64);
        p.rock_pct = 30;
        ed.generator.held = false;
        crate::editor::actions::run(&mut ed, Action::Generate(p.clone()));
        work(&mut ed, true);
        assert!(!ed.status.error, "{:?}", ed.status);
        assert!(!ed.generator.busy());
        // The generated map, with its standard bases as placed pieces.
        let full = game_setup::start_map_with(&p, &ed.rules).unwrap();
        let full = game_setup::standard_bases(&full, &[], p.seed, &ed.rules);
        assert!(ed.data() == &full);
        assert_eq!(ed.seed, 4);
        assert_eq!(ed.doc.undo_count(), 1);
        crate::editor::actions::run(&mut ed, Action::Undo);
        assert_eq!(ed.data(), &before);
        crate::editor::actions::run(&mut ed, Action::Redo);
        assert_eq!(ed.data(), &full);
        // A second Generate is an undo step of its own.
        crate::editor::actions::run(&mut ed, Action::Generate(params(5, 64)));
        work(&mut ed, true);
        assert_eq!(ed.doc.undo_count(), 2);
    }

    #[test]
    fn another_action_cancels_the_generator() {
        let mut ed = editor();
        let before = ed.data().clone();
        crate::editor::actions::run(&mut ed, Action::Generate(params(9, 64)));
        work(&mut ed, false);
        assert!(ed.generator.busy());
        crate::editor::actions::run(&mut ed, Action::New(50, 50));
        assert!(!ed.generator.busy());
        work(&mut ed, true);
        assert_eq!(ed.data().map.width(), 50);
        crate::editor::actions::run(&mut ed, Action::Undo);
        assert_eq!(ed.data(), &before);
    }

    #[test]
    fn a_failed_setup_says_why_and_leaves_the_map() {
        let mut ed = editor();
        let before = ed.data().clone();
        // All mountain: no site for any base.
        let mut p = params(2, 48);
        p.rock_pct = 0;
        p.mountain_pct = 100;
        p.dunes_pct = 0;
        p.ore_pct = 0;
        crate::editor::actions::run(&mut ed, Action::Generate(p));
        work(&mut ed, true);
        assert!(ed.status.error, "{:?}", ed.status);
        assert!(ed.status.text.starts_with("cannot generate"));
        assert_eq!(ed.data(), &before);
        assert_eq!(ed.doc.undo_count(), 0);
    }
}
