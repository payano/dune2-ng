//! The editor's live checks (M4-10): the start setup's checks on the edited map
//! ([`game_setup::check`]), run again after every change on a background task (a 512-tile map
//! takes a few hundred milliseconds), listed in the side panel and shown on the map: the
//! areas no ramp joins to the main ground outlined in red, each start's yard and refinery
//! where a game would build them, and a ring around every start with a problem.

use std::collections::BTreeSet;

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, TaskPool, futures::check_ready};
use bevy_egui::egui;
use game_core::Rules;
use game_data::MapData;

use super::Editor;
use super::tools::draw::{self, BrushGizmos};
use game_client::models::TeamColour;
use game_client::sim::Sim;
use game_setup::PLAYERS;
use game_setup::check::{MapCheck, Problem};

/// The checks on the edited map: the last ones done, and the ones running.
pub struct Checks {
    /// What the last checks found.
    pub found: MapCheck,
    /// The document revision they were made on.
    pub revision: u64,
    /// The border of the closed areas, as tile sides ([`draw::outline`]).
    pub closed_edges: Vec<draw::Edge>,
    /// Checks running on a later revision.
    running: Option<(u64, Task<MapCheck>)>,
}

impl Checks {
    /// Checks `data` at once (revision `revision`).
    pub fn new(data: &MapData, revision: u64, seed: u64, rules: &Rules) -> Checks {
        let mut checks = Checks {
            found: MapCheck::default(),
            revision,
            closed_edges: Vec::new(),
            running: None,
        };
        checks.set(revision, game_setup::check::check(data, seed, rules));
        checks
    }

    fn set(&mut self, revision: u64, found: MapCheck) {
        let closed: BTreeSet<(i32, i32)> = found.closed.iter().flatten().copied().collect();
        self.closed_edges = draw::outline(&closed);
        self.found = found;
        self.revision = revision;
    }

    /// Whether the checks shown are older than the map.
    pub fn stale(&self, revision: u64) -> bool {
        self.revision != revision
    }
}

/// Starts the checks on the edited map when it has changed and no stroke is being painted
/// and nothing generated (both change it every frame), and takes their results when they are done.
pub fn run_checks(mut editor: ResMut<Editor>) {
    let ed = &mut *editor;
    if let Some((revision, task)) = ed.checks.running.as_mut()
        && let Some(found) = check_ready(task)
    {
        let revision = *revision;
        ed.checks.running = None;
        ed.checks.set(revision, found);
    }
    let revision = ed.doc.revision();
    if ed.checks.running.is_some()
        || !ed.checks.stale(revision)
        || ed.stroke.is_some()
        || ed.generator.busy()
    {
        return;
    }
    let (data, seed, rules) = (ed.data().clone(), ed.seed, ed.rules.clone());
    let pool = AsyncComputeTaskPool::get_or_init(TaskPool::default);
    let task = pool.spawn(async move { game_setup::check::check(&data, seed, &rules) });
    ed.checks.running = Some((revision, task));
}

/// A problem that stops play, at a played start or the map.
const STOPS: Color = Color::srgb(1.0, 0.2, 0.15);
/// A problem a game survives.
const WARNS: Color = Color::srgb(1.0, 0.65, 0.1);

/// The colour a problem is shown in: [`STOPS`] if it stops play (at the map or a played
/// start, `start` being `None` for the map), else [`WARNS`].
fn severity(problem: &Problem, start: Option<usize>) -> Color {
    let played = start.is_none_or(|i| i < usize::from(PLAYERS));
    if played && problem.stops_play() {
        STOPS
    } else {
        WARNS
    }
}

/// The checks on the map: closed areas outlined, each start's yard and refinery, a ring
/// around each start with a problem in the colour of its worst one.
pub fn draw_checks(editor: Res<Editor>, sim: Res<Sim>, mut gizmos: Gizmos<BrushGizmos>) {
    let world = sim.world();
    let checks = &editor.checks;
    draw::draw_edges(&mut gizmos, world, &checks.closed_edges, STOPS);
    let starts = &editor.data().starts;
    for (i, (found, &(x, y))) in checks.found.starts.iter().zip(starts).enumerate() {
        let team = TeamColour::ALL[i % TeamColour::ALL.len()].colour();
        if let Ok(base) = &found.base {
            for building in std::iter::once(base.yard).chain(base.refinery) {
                let tiles = draw::footprint_tiles(world, building);
                draw::draw_outline(&mut gizmos, world, &tiles, team);
            }
        }
        let worst = (found.problems.iter())
            .map(|p| severity(p, Some(i)))
            .find(|&c| c == STOPS)
            .or_else(|| found.problems.first().map(|_| WARNS));
        if let Some(color) = worst {
            let at = draw::on_ground(world, Vec2::new(x as f32 + 0.5, y as f32 + 0.5));
            let flat = Isometry3d::new(at, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2));
            gizmos.circle(flat, 2.6, color).resolution(40);
            gizmos.circle(flat, 2.9, color).resolution(40);
        }
    }
}

/// The checks in the side panel: the map's problems, then each start with its own.
pub fn checks_ui(ui: &mut egui::Ui, editor: &Editor) {
    let checks = &editor.checks;
    let found = &checks.found;
    let color = |c: Color| {
        let [r, g, b, _] = c.to_srgba().to_u8_array();
        egui::Color32::from_rgb(r, g, b)
    };
    ui.horizontal(|ui| {
        ui.strong("Checks");
        if checks.stale(editor.doc.revision()) {
            ui.weak("checking…");
        } else if found.clean() {
            ui.colored_label(egui::Color32::from_rgb(110, 210, 90), "all pass");
        } else if found.plays() {
            ui.colored_label(color(WARNS), "plays, with warnings");
        } else {
            ui.colored_label(color(STOPS), "does not play");
        }
    });
    for problem in &found.problems {
        ui.colored_label(color(severity(problem, None)), format!("• {problem}"));
    }
    let starts = &editor.data().starts;
    for (i, (start, &(x, y))) in found.starts.iter().zip(starts).enumerate() {
        let team = color(TeamColour::ALL[i % TeamColour::ALL.len()].colour());
        ui.horizontal(|ui| {
            ui.colored_label(team, "⏺");
            ui.label(format!("Player {}: ({x}, {y})", i + 1));
            if let Some((room, full)) = start.room {
                ui.weak(format!("room {room}/{full}"));
            }
        });
        if i >= usize::from(PLAYERS) {
            ui.weak(format!("    not played yet: a game has {PLAYERS} players"));
        }
        for problem in &start.problems {
            ui.colored_label(
                color(severity(problem, Some(i))),
                format!("    • {problem}"),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::edit::Op;
    use crate::editor::tests::editor;
    use crate::editor::tools::Tool;
    use bevy::tasks::block_on;

    /// The most [`run_checks`] rounds [`settle`] takes: one to start the checks, one more if
    /// the map changed while they ran.
    const SETTLE_ROUNDS: usize = 4;

    /// Runs [`run_checks`] until the checks are on the document's revision, waiting on the
    /// running task itself rather than polling it with sleeps.
    fn settle(app: &mut App) {
        for _ in 0..SETTLE_ROUNDS {
            app.update();
            let mut editor = app.world_mut().resource_mut::<Editor>();
            let ed = &mut *editor;
            if !ed.checks.stale(ed.doc.revision()) {
                return;
            }
            let (revision, task) = ed.checks.running.take().expect("stale checks are running");
            let found = block_on(task);
            ed.checks.set(revision, found);
        }
        panic!("the checks never caught up with the map");
    }

    #[test]
    fn a_new_map_passes_its_checks() {
        let ed = editor();
        assert!(ed.checks.found.clean(), "{:#?}", ed.checks.found);
        assert!(!ed.checks.stale(ed.doc.revision()));
    }

    #[test]
    fn checks_follow_edits_but_not_during_a_stroke() {
        let mut app = App::new();
        app.insert_resource(editor())
            .add_systems(Update, run_checks);
        // Cover player 1's pad in sand while a stroke is open.
        {
            let mut ed = app.world_mut().resource_mut::<Editor>();
            ed.brush.tool = Tool::Terrain(game_core::Terrain::Sand);
            ed.doc.begin_stroke();
            ed.stroke = Some(crate::editor::tools::Stroke::default());
            let (x, y) = ed.data().starts[0];
            let tiles = (-12..=12)
                .flat_map(|dy| (-12..=12).map(move |dx| (x + dx, y + dy)))
                .filter(|&(tx, ty)| (0..64).contains(&tx) && (0..64).contains(&ty))
                .collect();
            ed.doc.apply(Op::Terrain {
                tiles,
                terrain: game_core::Terrain::Sand,
            });
        }
        for _ in 0..5 {
            app.update();
        }
        let ed = app.world().resource::<Editor>();
        assert!(ed.checks.stale(ed.doc.revision()), "not while painting");
        assert!(ed.checks.found.clean());
        {
            let mut ed = app.world_mut().resource_mut::<Editor>();
            ed.stroke = None;
            ed.doc.end_stroke();
        }
        settle(&mut app);
        let found = &app.world().resource::<Editor>().checks.found;
        assert!(!found.plays(), "{found:#?}");
        assert!(found.problems.iter().any(|p| matches!(p, Problem::File(_))));
        assert!(matches!(
            found.starts[0].problems[..],
            [Problem::Base(game_setup::BaseProblem::Yard(_))]
        ));
        // Undo brings the pad back, and the checks pass again.
        app.world_mut().resource_mut::<Editor>().doc.undo();
        settle(&mut app);
        let found = &app.world().resource::<Editor>().checks.found;
        assert!(found.clean(), "{found:#?}");
    }

    #[test]
    fn a_closed_area_is_outlined() {
        let mut ed = editor();
        // A plateau of 6 × 6 tiles in the open sand, no ramp: its top is closed.
        let block: Vec<_> = (40..46)
            .flat_map(|y| (4..10).map(move |x| ((x, y), 1)))
            .collect();
        ed.doc.apply(Op::Levels(block));
        let found = game_setup::check::check(ed.data(), ed.seed, &ed.rules);
        let revision = ed.doc.revision();
        ed.checks.set(revision, found);
        assert!(ed.checks.found.problems.contains(&Problem::Closed(1)));
        // The top inside the cliff ring: tiles 5..9, so its border is 4 sides of 4.
        assert_eq!(
            ed.checks.closed_edges.len(),
            16,
            "{:?}",
            ed.checks.found.closed
        );
    }
}
