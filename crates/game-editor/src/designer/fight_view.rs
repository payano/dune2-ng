//! The test fight shown live (X-20): the editor's third view. Started from the designer with
//! the rules and models as the designer has them, saved or not ([`FightView::start`]): the
//! arena world ([`fight`]) goes into the editor's [`Sim`], drawn as in a game (units, shots,
//! wrecks), and is stepped at the game's tick rate, sped up by the speed chosen. A window
//! shows the sides' counts as it goes and the result at the end; it can run the rest at once,
//! fight again from the same seed or the next one, or go back.
//!
//! While the fight shows, the map editor's models and roster are put aside and the map's
//! world comes back as a new world when another view shows ([`Editor::sim_taken`]).

use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use game_client::camera::MapView;
use game_client::models::{LibrarySet, ModelRecipes};
use game_client::scenario::Roster;
use game_client::sim::{Sim, SimEvents};
use game_core::{Rules, TICKS_PER_SECOND};

use super::EditorView;
use super::fight::{self, End, Fight, Report, SideScore};
use crate::editor::Editor;

/// The speeds offered: game seconds per real second.
pub const SPEEDS: [f32; 5] = [1.0, 2.0, 4.0, 8.0, 16.0];
/// The camera's distance over the arena.
const CAMERA_DISTANCE: f32 = 24.0;

/// The fight being set up in the designer, and the one shown.
#[derive(Resource)]
pub struct FightView {
    /// The opponent's unit type, as chosen in the designer.
    pub opponent: String,
    /// Units a side.
    pub count: u32,
    pub seed: u64,
    /// Index in [`SPEEDS`].
    pub speed: usize,
    pub paused: bool,
    /// A start asked for, taken by [`start_fight`].
    request: Option<Start>,
    /// The fight in the [`Sim`], while the fight view shows.
    live: Option<Live>,
    /// The map editor's roster and models, while the fight's replace them.
    kept: Option<(Roster, ModelRecipes)>,
}

impl Default for FightView {
    fn default() -> FightView {
        FightView {
            opponent: String::new(),
            count: 5,
            seed: 1,
            speed: 2,
            paused: false,
            request: None,
            live: None,
            kept: None,
        }
    }
}

/// What a fight starts from.
struct Start {
    rules: Rules,
    recipes: ModelRecipes,
    setup: fight::Setup,
}

struct Live {
    fight: Fight,
    rules: Rules,
    recipes: ModelRecipes,
    report: Option<Report>,
}

impl FightView {
    /// Asks for a fight of `count` `unit`s against as many of [`FightView::opponent`] under
    /// `rules`, drawn with `recipes`; it starts in the next frame.
    pub fn start(&mut self, rules: Rules, recipes: ModelRecipes, unit: &str) {
        self.request = Some(Start {
            rules,
            recipes,
            setup: fight::Setup {
                side: [unit.to_owned(), self.opponent.clone()],
                count: self.count,
                seed: self.seed,
            },
        });
    }

    /// The same fight again, with `seed`.
    fn again(&mut self, seed: u64) {
        if let Some(live) = &self.live {
            let mut setup = live.fight.setup.clone();
            setup.seed = seed;
            self.seed = seed;
            self.request = Some(Start {
                rules: live.rules.clone(),
                recipes: live.recipes.clone(),
                setup,
            });
        }
    }

    /// The fight's report, once it is over.
    #[cfg(test)]
    pub fn report(&self) -> Option<&Report> {
        self.live.as_ref()?.report.as_ref()
    }
}

/// The fight's systems.
pub fn plugin(app: &mut App) {
    app.init_resource::<FightView>()
        .init_resource::<SimEvents>()
        // The game's tick rate: the fixed step is the sim's step, as in the game.
        .insert_resource(Time::<Fixed>::from_hz(f64::from(TICKS_PER_SECOND)))
        .add_systems(First, |mut events: ResMut<SimEvents>| events.0.clear())
        .add_systems(
            Update,
            (start_fight, leave_fight, pace)
                .chain()
                .before(LibrarySet)
                .before(game_client::view::units::UnitsSet)
                .before(game_client::camera::apply),
        )
        .add_systems(FixedUpdate, step_fight);
}

/// Puts a requested fight into the [`Sim`], with the fight's models and roster.
fn start_fight(
    mut view: ResMut<FightView>,
    mut editor_view: ResMut<EditorView>,
    mut sim: ResMut<Sim>,
    mut editor: Option<ResMut<Editor>>,
    mut recipes: ResMut<ModelRecipes>,
    mut roster: ResMut<Roster>,
    mut camera: Query<&mut MapView>,
) {
    let Some(start) = view.request.take() else {
        return;
    };
    let (fight, world) = match Fight::new(&start.rules, start.setup) {
        Ok(it) => it,
        Err(why) => {
            warn!("test fight not started: {why}");
            return;
        }
    };
    if view.kept.is_none() {
        view.kept = Some((roster.clone(), recipes.clone()));
    }
    *roster = Roster::new(&start.rules, &start.recipes);
    *recipes = start.recipes.clone();
    let seed = fight.setup.seed;
    sim.replace(world, seed);
    if let Some(editor) = &mut editor {
        editor.sim_taken();
    }
    let size = Vec2::new(fight::ARENA.0 as f32, fight::ARENA.1 as f32);
    for mut camera in &mut camera {
        *camera = MapView::new(size, size / 2.0, CAMERA_DISTANCE, 0.0);
    }
    view.live = Some(Live {
        fight,
        rules: start.rules,
        recipes: start.recipes,
        report: None,
    });
    view.paused = false;
    *editor_view = EditorView::Fight;
}

/// Another view shows: the map editor's models and roster come back.
fn leave_fight(
    editor_view: Res<EditorView>,
    mut view: ResMut<FightView>,
    mut recipes: ResMut<ModelRecipes>,
    mut roster: ResMut<Roster>,
) {
    if *editor_view == EditorView::Fight {
        return;
    }
    view.live = None;
    if let Some((kept_roster, kept_recipes)) = view.kept.take() {
        *roster = kept_roster;
        *recipes = kept_recipes;
    }
}

/// Game time runs at the chosen speed in the fight view, at 1× elsewhere (the turntable).
fn pace(editor_view: Res<EditorView>, view: Res<FightView>, mut time: ResMut<Time<Virtual>>) {
    let fighting = *editor_view == EditorView::Fight && view.live.is_some();
    let speed = if fighting { SPEEDS[view.speed] } else { 1.0 };
    if time.relative_speed() != speed {
        time.set_relative_speed(speed);
    }
    let pause = fighting && view.paused;
    if time.is_paused() != pause {
        if pause {
            time.pause();
        } else {
            time.unpause();
        }
    }
}

/// One tick of the fight, until it is over.
fn step_fight(
    editor_view: Res<EditorView>,
    mut view: ResMut<FightView>,
    mut sim: ResMut<Sim>,
    mut events: ResMut<SimEvents>,
) {
    if *editor_view != EditorView::Fight {
        return;
    }
    let Some(live) = &mut view.live else {
        return;
    };
    if live.report.is_none() {
        tick(live, &mut sim, &mut events);
    }
}

/// One step of the fight's world, with its orders.
fn tick(live: &mut Live, sim: &mut Sim, events: &mut SimEvents) {
    let orders = fight::orders(sim.world());
    sim.step(&orders);
    events.0.extend_from_slice(sim.world().events());
    live.report = live.fight.end(sim.world());
}

/// Runs the rest of the fight at once.
fn finish(live: &mut Live, sim: &mut Sim, events: &mut SimEvents) {
    while live.report.is_none() {
        tick(live, sim, events);
    }
}

/// The fight's window: who fights, the counts, the result, and what to do next.
pub fn window(
    mut contexts: EguiContexts,
    mut view: ResMut<FightView>,
    mut editor_view: ResMut<EditorView>,
    mut sim: ResMut<Sim>,
    mut events: ResMut<SimEvents>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    if view.live.is_none() {
        // No fight shown (one asked for starts in the next frame): back to the designer.
        if view.request.is_none() {
            *editor_view = EditorView::Designer;
        }
        return Ok(());
    }
    let FightView {
        speed,
        paused,
        live: Some(live),
        ..
    } = &mut *view
    else {
        return Ok(());
    };
    let mut next = None;
    egui::Window::new("Test fight")
        .anchor(egui::Align2::LEFT_TOP, egui::vec2(10.0, 10.0))
        .resizable(false)
        .collapsible(false)
        .show(ctx, |ui| {
            let setup = &live.fight.setup.clone();
            ui.label(format!(
                "{} × {} against {} × {}, seed {}",
                setup.side[0], setup.count, setup.side[1], setup.count, setup.seed
            ));
            let tick = sim.world().tick();
            ui.label(format!("time {}", clock(tick)));
            let sides = live
                .report
                .as_ref()
                .map_or_else(|| live.fight.score(sim.world()), |r| r.sides);
            score_grid(ui, setup, &sides);
            ui.separator();
            match &live.report {
                Some(report) => {
                    let (text, colour) = verdict(report, setup);
                    ui.colored_label(colour, egui::RichText::new(text).strong());
                }
                None => {
                    ui.horizontal(|ui| {
                        ui.label("speed");
                        for (i, s) in SPEEDS.iter().enumerate() {
                            ui.selectable_value(speed, i, format!("{s}×"));
                        }
                    });
                    ui.horizontal(|ui| {
                        let label = if *paused { "Resume" } else { "Pause" };
                        if ui.button(label).clicked() {
                            *paused = !*paused;
                        }
                        if ui.button("Result now").clicked() {
                            finish(live, &mut sim, &mut events);
                        }
                    });
                }
            }
            ui.horizontal(|ui| {
                if ui
                    .button("Again")
                    .on_hover_text("the same fight from the start")
                    .clicked()
                {
                    next = Some(setup.seed);
                }
                if ui
                    .button("Next seed")
                    .on_hover_text("the same sides, placed a little differently")
                    .clicked()
                {
                    next = Some(setup.seed.wrapping_add(1));
                }
                if ui.button("Back to the designer").clicked() {
                    *editor_view = EditorView::Designer;
                }
            });
        });
    if let Some(seed) = next {
        view.again(seed);
    }
    Ok(())
}

/// Game time `tick` as minutes and seconds.
fn clock(tick: u64) -> String {
    let seconds = tick / u64::from(TICKS_PER_SECOND);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

const SIDE_NAMES: [&str; 2] = ["blue", "red"];

fn score_grid(ui: &mut egui::Ui, setup: &fight::Setup, sides: &[SideScore; 2]) {
    egui::Grid::new("fight score")
        .num_columns(5)
        .spacing([14.0, 4.0])
        .show(ui, |ui| {
            for head in ["side", "standing", "lost", "health left", "damage dealt"] {
                ui.label(egui::RichText::new(head).weak());
            }
            ui.end_row();
            for (i, side) in sides.iter().enumerate() {
                ui.label(format!("{} ({})", setup.side[i], SIDE_NAMES[i]));
                ui.label(side.alive.to_string());
                ui.label(side.lost.to_string());
                ui.label(side.health.to_string());
                ui.label(side.dealt.to_string());
                ui.end_row();
            }
        });
}

/// The result in words, and its colour.
fn verdict(report: &Report, setup: &fight::Setup) -> (String, egui::Color32) {
    let time = clock(report.ticks);
    match report.end {
        End::Won(side) => (
            format!(
                "{} ({}) wins in {time}, {} of {} left",
                setup.side[side], SIDE_NAMES[side], report.sides[side].alive, setup.count
            ),
            if side == 0 { super::GOOD } else { super::BAD },
        ),
        End::BothDestroyed => (
            format!("draw: both sides destroyed in {time}"),
            super::NEUTRAL,
        ),
        End::Unarmed => (
            format!("draw: no one left can fight ({time})"),
            super::NEUTRAL,
        ),
        End::TimeUp => (format!("draw: time is up ({time})"), super::NEUTRAL),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let rules = game_data::load_shipped_rules().expect("shipped rules");
        let recipes = ModelRecipes::load_shipped().expect("shipped models");
        let editor = crate::editor::tests::editor();
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(Roster::new(&rules, &recipes))
            .insert_resource(recipes)
            .insert_resource(Sim::new(editor.world(), editor.seed()))
            .insert_resource(editor)
            .insert_resource(EditorView::Designer)
            .add_plugins(plugin);
        app.update();
        app
    }

    #[test]
    fn the_live_fight_is_the_fight_run_at_once_and_leaving_puts_the_map_back() {
        let mut app = app();
        let rules = game_data::load_shipped_rules().expect("shipped rules");
        // The designer's models with the tank's ring changed: the fight draws them.
        let mut file = game_client::models::recipe::parse_file(
            &std::fs::read_to_string(
                game_data::find_data_dir()
                    .expect("data")
                    .join(game_client::models::recipe::MODELS_FILE),
            )
            .expect("models.ron"),
        )
        .expect("parses");
        file.models[0].ring += 0.1;
        let recipes = ModelRecipes::new(file).expect("valid");
        let map_roster = app.world().resource::<Roster>().clone();

        let mut view = app.world_mut().resource_mut::<FightView>();
        view.opponent = "tank".to_owned();
        view.count = 3;
        view.seed = 4;
        view.start(rules.clone(), recipes, "tank");
        app.update();
        assert_eq!(*app.world().resource::<EditorView>(), EditorView::Fight);
        let world = app.world().resource::<Sim>().world();
        assert_eq!((world.map().width(), world.map().height()), fight::ARENA);
        assert_eq!(world.units().len(), 6);
        let ring = |app: &App| app.world().resource::<ModelRecipes>().recipes()[0].ring;
        assert!(
            (ring(&app) - (map_ring() + 0.1)).abs() < 1e-6,
            "the fight's models"
        );

        // Tick by tick, as the fixed step runs them, to the end.
        while app.world().resource::<FightView>().report().is_none() {
            app.world_mut().run_schedule(FixedUpdate);
        }
        let live = app.world().resource::<FightView>().report().cloned();
        let setup = fight::Setup {
            side: ["tank".to_owned(), "tank".to_owned()],
            count: 3,
            seed: 4,
        };
        assert_eq!(live.as_ref(), Fight::run(&rules, setup).as_ref().ok());
        // Over: the world stands still.
        let tick = app.world().resource::<Sim>().world().tick();
        app.world_mut().run_schedule(FixedUpdate);
        assert_eq!(app.world().resource::<Sim>().world().tick(), tick);

        // Back to the designer: the map's world, roster and models return.
        *app.world_mut().resource_mut::<EditorView>() = EditorView::Designer;
        app.update();
        assert_eq!(*app.world().resource::<Roster>(), map_roster);
        assert!((ring(&app) - map_ring()).abs() < 1e-6);
        assert!(app.world().resource::<FightView>().report().is_none());
        // The editor was told: its `show_doc` puts the map's world back (its own test).
    }

    fn map_ring() -> f32 {
        ModelRecipes::load_shipped().expect("shipped").recipes()[0].ring
    }
}
