//! The map editor (M4-06 on): `game-editor [file]` opens a map with no game running.
//!
//! The map being edited is a [`Doc`] ([`edit`]): a `MapData` changed only by operations, with
//! undo and redo. The editor shows it through the usual views by putting a world built from
//! the map, never stepped, into the [`Sim`]: an edit gives a fresh world on the edited map
//! ([`Sim::show_edit`], the terrain re-meshes only what changed), a map of another size a new
//! one ([`Sim::replace`]) and a new camera. No sim state is ever changed by the editor
//! (determinism rule 4): a game on the map starts from the map file.
//!
//! The side panel (egui) starts with the toolbox ([`tools`]): terrain, ore and clear-ore
//! brushes painted with the left mouse button, a Height tool that raises and lowers plateau
//! levels, a Ramp tool that puts ramps down cliffs, a brush outline (or ramp ghost) under the
//! cursor, and a Start tool that places, moves and takes away start positions. Below it, the
//! live checks ([`checks`]): what would keep the map from playing, or play badly, listed per
//! start and shown on the map. Then the map's file, New (size), Open, the generator ([`generator`]: size, seed and terrain
//! shares as sliders, the map made again as they move), Save, Undo,
//! Redo and "Play this map", which saves the map to a scratch file and starts the game on it
//! in a process of its own (the `game-client` program beside this one), so the editor stays open
//! behind it. Buttons and keys queue an
//! [`Action`]; [`perform`] carries them out in `Update`.

pub mod checks;
pub mod edit;
pub mod generator;
pub mod tools;

use std::path::{Path, PathBuf};
use std::process::Child;

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use game_core::mapgen::MapGenParams;
use game_core::{Rules, World};
use game_data::MapData;

use crate::designer::{EditorView, view_bar};
use edit::{Doc, NEW_MAX_SIDE, NEW_MIN_SIDE, Op};
use game_client::camera::MapView;
use game_client::hud::HudHover;
use game_client::models::TeamColour;
use game_client::picking::PickingSet;
use game_client::sim::Sim;
use game_client::terrain::{self};
use tools::{Brush, MAX_RADIUS, ORE_RANGE, TOOL_KEYS, TOOLS};

/// Where the editor offers map files and names new ones: `assets/maps`, beside the data files.
fn maps_dir() -> PathBuf {
    game_data::find_data_dir()
        .and_then(|data| data.parent().map(|assets| assets.join("maps")))
        .unwrap_or_else(|| Path::new("assets").join("maps"))
}

/// Width of the side panel, in logical pixels.
const PANEL_WIDTH: f32 = 260.0;

/// What the editor starts on, set up by `main`.
pub struct EditorStart {
    pub data: MapData,
    /// The file it came from, if any: where Save writes.
    pub path: Option<PathBuf>,
    /// The seed of the generated map, and of the worlds shown and played.
    pub seed: u64,
    /// The editor runs fullscreen; a game started from it does too.
    pub fullscreen: bool,
}

/// The editor's state.
#[derive(Resource)]
pub struct Editor {
    doc: Doc,
    rules: Rules,
    /// The file Save writes and Open reads, as typed in the panel.
    file: String,
    /// What the map is: a file's name, "generated from seed N" or "new".
    source: String,
    seed: u64,
    /// The size New makes.
    new_size: (i32, i32),
    status: Status,
    fullscreen: bool,
    /// The game started by "Play this map", while it runs.
    game: Option<Child>,
    /// Quit was clicked with unsaved changes: a second click quits.
    quit_armed: bool,
    /// The map files offered under Open.
    maps: Vec<PathBuf>,
    /// The [`Doc::revision`] the [`Sim`] shows.
    shown: u64,
    /// The [`Sim`] shows another world (the designer's test fight): the map's goes back in
    /// as a new world, with a new camera.
    away: bool,
    /// The tool in hand.
    brush: Brush,
    /// The stroke being painted, while a button is held.
    stroke: Option<tools::Stroke>,
    /// The live checks on the map.
    checks: checks::Checks,
    /// A world on the map, for the Start tool to ask where a yard fits.
    placer: Option<World>,
    /// The map generator's settings and work.
    generator: generator::Generator,
}

/// The last thing worth telling: what an action did, or why it could not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Status {
    text: String,
    error: bool,
}

impl Status {
    fn ok(text: impl Into<String>) -> Status {
        Status {
            text: text.into(),
            error: false,
        }
    }

    fn error(text: impl Into<String>) -> Status {
        Status {
            text: text.into(),
            error: true,
        }
    }
}

impl Editor {
    pub fn new(start: EditorStart, rules: Rules) -> Editor {
        let source = match &start.path {
            Some(path) => file_label(path),
            None => format!("generated from seed {}", start.seed),
        };
        let file = start.path.as_ref().map_or_else(
            || maps_dir().join("untitled.ron").display().to_string(),
            |p| p.display().to_string(),
        );
        let (w, h) = (start.data.map.width(), start.data.map.height());
        let checks = checks::Checks::new(&start.data, 0, start.seed, &rules);
        Editor {
            doc: Doc::new(start.data),
            rules,
            file,
            source,
            seed: start.seed,
            new_size: (
                w.clamp(NEW_MIN_SIDE, NEW_MAX_SIDE),
                h.clamp(NEW_MIN_SIDE, NEW_MAX_SIDE),
            ),
            status: Status::default(),
            fullscreen: start.fullscreen,
            game: None,
            quit_armed: false,
            maps: list_maps(&maps_dir()),
            shown: 0,
            away: false,
            brush: Brush::default(),
            stroke: None,
            checks,
            placer: None,
            generator: generator::Generator::new(game_setup::default_params(start.seed)),
        }
    }

    /// The map being edited.
    pub fn data(&self) -> &MapData {
        self.doc.data()
    }

    /// The seed of the worlds shown and played.
    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// A world on the edited map, as the views show it: never stepped, with a construction
    /// yard on every start and the buildings and units the map places
    /// ([`game_setup::editor_world`]).
    pub fn world(&self) -> World {
        game_setup::editor_world(self.data(), self.seed, &self.rules)
    }

    /// The [`Sim`] was given another world: show the map's again when the map editor or
    /// designer shows.
    pub fn sim_taken(&mut self) {
        self.away = true;
    }

    /// A world on the edited map with nothing on it.
    pub fn bare_world(&self) -> World {
        World::new(self.rules.clone(), self.data().map.clone(), self.seed)
    }
}

/// Something the panel or a key asks the editor to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// A new map of this size ([`edit::new_map`]).
    New(i32, i32),
    /// Open the map file named in the panel.
    Open,
    /// Generate the map a game would start on with these settings, starts and all (on a
    /// background task: [`generator`]).
    Generate(MapGenParams),
    /// Show the terrain these settings generate, without starts: quick, while a slider moves.
    Preview(MapGenParams),
    /// Save to the file named in the panel.
    Save,
    Undo,
    Redo,
    /// Start a game on the map.
    Play,
    Quit,
}

/// Actions asked for this frame, carried out by [`perform`].
#[derive(Resource, Default)]
pub struct Actions(pub Vec<Action>);

pub struct EditorPlugin;

impl Plugin for EditorPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Actions>()
            .init_resource::<HudHover>()
            .insert_gizmo_config(tools::BrushGizmos, tools::brush_gizmos())
            .add_systems(
                Update,
                (
                    keys.run_if(map_view),
                    // The wheel over the panel scrolls the panel, not the map.
                    game_client::hud::consume_wheel.before(game_client::camera::control),
                    perform,
                    show_doc.before(game_client::camera::apply).run_if(
                        |view: Option<Res<EditorView>>| {
                            view.is_none_or(|v| *v != EditorView::Fight)
                        },
                    ),
                    watch_game,
                    draw_starts.run_if(map_view),
                )
                    .chain(),
            )
            .add_systems(
                Update,
                (
                    tools::tool_keys.run_if(map_view),
                    tools::paint.run_if(map_view),
                    generator::run_generator,
                    checks::run_checks,
                    tools::draw_brush.run_if(map_view),
                    checks::draw_checks.run_if(map_view),
                )
                    .chain()
                    .after(perform)
                    .after(PickingSet),
            )
            .add_systems(
                EguiPrimaryContextPass,
                panel.after(view_bar).run_if(map_view),
            );
    }
}

/// Whether the map editor shows (not the designer); always, in an app without views.
fn map_view(view: Option<Res<EditorView>>) -> bool {
    view.is_none_or(|v| *v == EditorView::Map)
}

/// Ctrl+Z undo, Ctrl+Y or Ctrl+Shift+Z redo, Ctrl+S save. egui takes the keys while a text
/// field has focus, so typing there never edits the map.
fn keys(keys: Res<ButtonInput<KeyCode>>, mut actions: ResMut<Actions>) {
    if !keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]) {
        return;
    }
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    if keys.just_pressed(KeyCode::KeyZ) {
        actions
            .0
            .push(if shift { Action::Redo } else { Action::Undo });
    }
    if keys.just_pressed(KeyCode::KeyY) {
        actions.0.push(Action::Redo);
    }
    if keys.just_pressed(KeyCode::KeyS) {
        actions.0.push(Action::Save);
    }
}

/// Carries out the actions asked for.
pub fn perform(
    mut actions: ResMut<Actions>,
    mut editor: ResMut<Editor>,
    mut exit: MessageWriter<AppExit>,
) {
    for action in std::mem::take(&mut actions.0) {
        if action != Action::Quit {
            editor.quit_armed = false;
        }
        // Undo, Open and the like end a stroke: painting on needs a new press.
        if editor.stroke.take().is_some() {
            editor.doc.end_stroke();
        }
        if let Some(code) = run(&mut editor, action) {
            exit.write(code);
        }
    }
}

/// Carries out one action; `Some` to quit.
fn run(editor: &mut Editor, action: Action) -> Option<AppExit> {
    // Anything else gives up the map being generated, so it cannot land over what was done.
    if !matches!(action, Action::Generate(_) | Action::Preview(_)) {
        generator::cancel(editor);
    }
    match action {
        Action::New(w, h) => {
            let (w, h) = (
                w.clamp(NEW_MIN_SIDE, NEW_MAX_SIDE),
                h.clamp(NEW_MIN_SIDE, NEW_MAX_SIDE),
            );
            editor.doc.apply(Op::Replace(Box::new(edit::new_map(w, h))));
            editor.source = "new".to_owned();
            editor.status = Status::ok(format!("new {w}x{h} map"));
        }
        Action::Open => {
            let path = PathBuf::from(editor.file.trim());
            match game_data::load_map(&path) {
                Ok(data) => {
                    editor.doc.apply(Op::Replace(Box::new(data)));
                    // The map as in the file: unchanged until edited (undo still goes back).
                    editor.doc.mark_saved();
                    editor.source = file_label(&path);
                    editor.status = Status::ok(format!("opened {}", path.display()));
                }
                Err(error) => editor.status = Status::error(format!("cannot open: {error}")),
            }
        }
        Action::Generate(params) => editor.generator.ask(generator::Job {
            params,
            stage: generator::Stage::Full,
        }),
        Action::Preview(params) => editor.generator.ask(generator::Job {
            params,
            stage: generator::Stage::Terrain,
        }),
        Action::Save => {
            let path = PathBuf::from(editor.file.trim());
            editor.status = match save(editor.data(), &path) {
                Ok(()) => {
                    editor.doc.mark_saved();
                    editor.source = file_label(&path);
                    editor.maps = list_maps(&maps_dir());
                    Status::ok(format!("saved {}", path.display()))
                }
                Err(error) => Status::error(error),
            };
        }
        Action::Undo => {
            if !editor.doc.undo() {
                editor.status = Status::ok("nothing to undo");
            }
        }
        Action::Redo => {
            if !editor.doc.redo() {
                editor.status = Status::ok("nothing to redo");
            }
        }
        Action::Play => {
            if editor.game.is_some() {
                editor.status = Status::error("a game on this map is still running");
                return None;
            }
            editor.status = match play(editor) {
                Ok(child) => {
                    editor.game = Some(child);
                    Status::ok("game started")
                }
                Err(error) => Status::error(error),
            };
        }
        Action::Quit => {
            if editor.doc.is_dirty() && !editor.quit_armed {
                editor.quit_armed = true;
                editor.status =
                    Status::error("unsaved changes: Quit again to leave without saving");
            } else {
                return Some(AppExit::Success);
            }
        }
    }
    None
}

/// Writes `data` to `path` if it would load again.
fn save(data: &MapData, path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("cannot save: no file named".to_owned());
    }
    edit::check(data).map_err(|error| format!("cannot save: {error}"))?;
    game_data::save_map(path, data).map_err(|error| format!("cannot save: {error}"))
}

/// Starts a game on the editor's map: checks that it plays, saves it to a scratch file and
/// runs this program on it.
fn play(editor: &Editor) -> Result<Child, String> {
    let data = editor.data();
    edit::check(data).map_err(|error| format!("cannot play: {error}"))?;
    game_setup::start_on_map(data, editor.seed, &editor.rules)
        .map_err(|error| format!("cannot play: {error}"))?;
    let path = std::env::temp_dir().join(format!("map-editor-play-{}.ron", std::process::id()));
    game_data::save_map(&path, data).map_err(|error| format!("cannot play: {error}"))?;
    let exe = game_exe().map_err(|error| format!("cannot play: {error}"))?;
    std::process::Command::new(exe)
        .args(play_args(&path, editor.seed, editor.fullscreen))
        .spawn()
        .map_err(|error| format!("cannot start the game: {error}"))
}

/// The game program: `game-client` beside this one (cargo builds both into one folder).
fn game_exe() -> Result<PathBuf, String> {
    let me = std::env::current_exe().map_err(|error| error.to_string())?;
    let game = me.with_file_name(format!("game-client{}", std::env::consts::EXE_SUFFIX));
    if game.is_file() {
        Ok(game)
    } else {
        Err(format!(
            "no game program at {} (build it: cargo build --release -p game-client)",
            game.display()
        ))
    }
}

/// The arguments that play the map file `path`.
fn play_args(path: &Path, seed: u64, fullscreen: bool) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = vec![
        "--map".into(),
        path.into(),
        "--seed".into(),
        seed.to_string().into(),
    ];
    if !fullscreen {
        args.push("--windowed".into());
    }
    args
}

/// Notices when the game started from the editor ends.
fn watch_game(mut editor: ResMut<Editor>) {
    let ended = match editor.game.as_mut().map(Child::try_wait) {
        None | Some(Ok(None)) => return,
        Some(Ok(Some(status))) if status.success() => Status::ok("the game ended"),
        Some(Ok(Some(status))) => Status::error(format!("the game failed ({status})")),
        Some(Err(error)) => Status::error(format!("lost the game: {error}")),
    };
    editor.game = None;
    editor.status = ended;
}

/// Keeps the [`Sim`] showing the edited map; a map of another size, or the map back from a
/// test fight, gets a new world and camera.
fn show_doc(mut editor: ResMut<Editor>, mut sim: ResMut<Sim>, mut camera: Single<&mut MapView>) {
    let revision = editor.doc.revision();
    if revision == editor.shown && !editor.away {
        return;
    }
    editor.shown = revision;
    let away = std::mem::take(&mut editor.away);
    let world = editor.world();
    let size = |w: &World| (w.map().width(), w.map().height());
    if size(&world) == size(sim.world()) && !away {
        sim.show_edit(world);
    } else {
        let (w, h) = size(&world);
        let map_size = Vec2::new(w as f32, h as f32);
        let pose = camera.0.target();
        **camera = MapView::new(map_size, map_size / 2.0, pose.distance, pose.yaw);
        sim.replace(world, editor.seed);
    }
}

/// A ring and a post on each start position, in its player's colour.
fn draw_starts(editor: Res<Editor>, sim: Res<Sim>, mut gizmos: Gizmos) {
    let world = sim.world();
    for (player, &(x, y)) in editor.data().starts.iter().enumerate() {
        let color = TeamColour::ALL[player % TeamColour::ALL.len()].colour();
        let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
        let ground = terrain::ground_height(world, Vec2::new(cx, cy));
        let at = Vec3::new(cx, ground + 0.05, cy);
        let flat = Isometry3d::new(at, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2));
        gizmos.circle(flat, 1.5, color).resolution(32);
        gizmos.circle(flat, 1.2, color).resolution(32);
        gizmos.line(at, at + Vec3::Y * 4.0, color);
    }
}

/// The side panel.
fn panel(
    mut contexts: EguiContexts,
    mut editor: ResMut<Editor>,
    mut actions: ResMut<Actions>,
    mut hover: ResMut<HudHover>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let mut root = egui::Ui::new(
        ctx.clone(),
        "editor".into(),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );
    egui::Panel::left("editor_panel")
        .resizable(false)
        .exact_size(PANEL_WIDTH)
        .show(&mut root, |ui| {
            // A long list of checks would run off the screen.
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| panel_contents(ui, &mut editor, &mut actions.0));
        });
    // Also while a drag that began on the panel (a slider) goes on over the map.
    hover.set_if_neq(HudHover(
        ctx.is_pointer_over_egui() || ctx.egui_is_using_pointer(),
    ));
    Ok(())
}

fn panel_contents(ui: &mut egui::Ui, editor: &mut Editor, actions: &mut Vec<Action>) {
    let ed = &mut *editor;
    ui.heading("Map editor");
    let (w, h) = (ed.data().map.width(), ed.data().map.height());
    let dirty = if ed.doc.is_dirty() { "  (unsaved)" } else { "" };
    ui.label(format!("{}{dirty}", ed.source));
    ui.label(format!(
        "{w} × {h} tiles, {} starts",
        ed.data().starts.len()
    ));
    ui.separator();
    toolbox(ui, &mut ed.brush);
    if ed.brush.tool == tools::Tool::Place {
        place_ui(ui, &mut ed.brush, &ed.rules, ed.doc.data().starts.len());
    }
    ui.separator();

    ui.label("File");
    ui.add(egui::TextEdit::singleline(&mut ed.file).desired_width(f32::INFINITY));
    ui.horizontal(|ui| {
        if ui.button("Save  (Ctrl+S)").clicked() {
            actions.push(Action::Save);
        }
        if ui.button("Open").clicked() {
            actions.push(Action::Open);
        }
    });
    if !ed.maps.is_empty() {
        egui::CollapsingHeader::new("Maps")
            .default_open(true)
            .show(ui, |ui| {
                for path in &ed.maps {
                    let label = file_label(path);
                    if ui
                        .selectable_label(Path::new(ed.file.trim()) == path, label)
                        .clicked()
                    {
                        ed.file = path.display().to_string();
                        actions.push(Action::Open);
                    }
                }
            });
    }
    ui.separator();

    ui.horizontal(|ui| {
        ui.add_enabled_ui(ed.doc.undo_count() > 0, |ui| {
            if ui
                .button(format!("Undo ({})", ed.doc.undo_count()))
                .clicked()
            {
                actions.push(Action::Undo);
            }
        });
        ui.add_enabled_ui(ed.doc.redo_count() > 0, |ui| {
            if ui
                .button(format!("Redo ({})", ed.doc.redo_count()))
                .clicked()
            {
                actions.push(Action::Redo);
            }
        });
    });
    ui.separator();

    ui.horizontal(|ui| {
        let side = NEW_MIN_SIDE..=NEW_MAX_SIDE;
        ui.add(egui::DragValue::new(&mut ed.new_size.0).range(side.clone()));
        ui.label("×");
        ui.add(egui::DragValue::new(&mut ed.new_size.1).range(side));
        if ui.button("New").clicked() {
            actions.push(Action::New(ed.new_size.0, ed.new_size.1));
        }
    });
    egui::CollapsingHeader::new("Generator")
        .default_open(true)
        .show(ui, |ui| {
            generator::generator_ui(ui, &mut ed.generator, actions);
        });
    ui.separator();

    checks::checks_ui(ui, ed);
    ui.separator();

    let playing = ed.game.is_some();
    ui.add_enabled_ui(!playing, |ui| {
        let label = if playing {
            "Game running…"
        } else {
            "Play this map"
        };
        if ui.button(label).clicked() {
            actions.push(Action::Play);
        }
    });
    if ui.button("Quit").clicked() {
        actions.push(Action::Quit);
    }
    if !ed.status.text.is_empty() {
        ui.separator();
        let color = if ed.status.error {
            egui::Color32::from_rgb(230, 90, 70)
        } else {
            ui.visuals().text_color()
        };
        ui.colored_label(color, &ed.status.text);
    }
}

/// The toolbox: a button per tool (number keys 1 to 9 and 0), the brush size and the ore
/// amount.
fn toolbox(ui: &mut egui::Ui, brush: &mut Brush) {
    ui.strong("Toolbox");
    egui::Grid::new("toolbox")
        .num_columns(2)
        .spacing([4.0, 4.0])
        .show(ui, |ui| {
            for (i, (tool, key)) in TOOLS.into_iter().zip(TOOL_KEYS).enumerate() {
                let [r, g, b] = tool.swatch();
                let text = egui::RichText::new(format!("{}  {}", (i + 1) % 10, tool.label()));
                let swatch = egui::RichText::new("■").color(egui::Color32::from_rgb(r, g, b));
                ui.horizontal(|ui| {
                    ui.label(swatch);
                    if ui
                        .selectable_label(brush.tool == tool, text)
                        .on_hover_text(format!("{key:?}"))
                        .clicked()
                    {
                        brush.tool = tool;
                    }
                });
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
        });
    ui.horizontal(|ui| {
        ui.label("Brush");
        ui.add(
            egui::Slider::new(&mut brush.radius, 0..=MAX_RADIUS).custom_formatter(|r, _| {
                let side = 2.0 * r + 1.0;
                format!("{side:.0}")
            }),
        )
        .on_hover_text("Tiles across  ([ and ])");
    });
    ui.add_enabled_ui(brush.tool == tools::Tool::Ore, |ui| {
        ui.horizontal(|ui| {
            ui.label("Ore");
            ui.add(egui::Slider::new(&mut brush.ore, ORE_RANGE).step_by(50.0))
                .on_hover_text("Ore per tile; 300 shows as one crystal cluster");
        });
    });
    ui.weak(format!(
        "{} · middle drag moves the view",
        brush.tool.hint()
    ));
}

/// The Place tool's choices: the player it places for and the building or unit type.
fn place_ui(ui: &mut egui::Ui, brush: &mut Brush, rules: &Rules, starts: usize) {
    ui.horizontal_wrapped(|ui| {
        ui.label("For");
        if starts == 0 {
            ui.weak("no starts yet");
        }
        for player in 0..u8::try_from(starts).unwrap_or(u8::MAX) {
            let [r, g, b, _] = TeamColour::ALL[usize::from(player) % TeamColour::ALL.len()]
                .colour()
                .to_srgba()
                .to_u8_array();
            let text = egui::RichText::new(format!("Player {}", player + 1))
                .color(egui::Color32::from_rgb(r, g, b));
            if ui.selectable_label(brush.owner == player, text).clicked() {
                brush.owner = player;
            }
        }
    });
    let current = brush.piece.name(rules).unwrap_or("?").to_owned();
    egui::ComboBox::from_id_salt("place_piece")
        .selected_text(current)
        .width(PANEL_WIDTH - 24.0)
        .show_ui(ui, |ui| {
            ui.weak("Buildings");
            for (i, b) in rules.buildings.iter().enumerate() {
                ui.selectable_value(&mut brush.piece, tools::Piece::Building(i), &b.name);
            }
            ui.separator();
            ui.weak("Units");
            for (i, u) in rules.units.iter().enumerate() {
                ui.selectable_value(&mut brush.piece, tools::Piece::Unit(i), &u.name);
            }
        });
}

/// The file name of `path`, for labels.
fn file_label(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The map files (`*.ron`) in `dir`, sorted; none if it cannot be read.
fn list_maps(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut maps: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "ron"))
        .collect();
    maps.sort();
    maps
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn editor() -> Editor {
        let rules = game_data::load_shipped_rules().expect("rules");
        Editor::new(
            EditorStart {
                data: edit::new_map(64, 64),
                path: None,
                seed: 3,
                fullscreen: false,
            },
            rules,
        )
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("editor-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir.join(name)
    }

    #[test]
    fn save_then_open_gives_the_same_map() {
        let mut ed = editor();
        ed.doc.apply(Op::Terrain {
            tiles: vec![(1, 1), (2, 1)],
            terrain: game_core::Terrain::Dunes,
        });
        let edited = ed.data().clone();
        let path = scratch("round_trip.ron");
        ed.file = path.display().to_string();
        assert!(ed.doc.is_dirty());
        assert_eq!(run(&mut ed, Action::Save), None);
        assert!(!ed.status.error, "{:?}", ed.status);
        assert!(!ed.doc.is_dirty());
        run(&mut ed, Action::New(48, 48));
        assert_eq!(ed.data().map.width(), 48);
        run(&mut ed, Action::Open);
        assert!(!ed.status.error, "{:?}", ed.status);
        assert_eq!(ed.data(), &edited);
        assert!(!ed.doc.is_dirty());
        // Open is a change like any other: undo goes back to the new map.
        run(&mut ed, Action::Undo);
        assert_eq!(ed.data().map.width(), 48);
    }

    #[test]
    fn a_map_that_would_not_load_is_not_saved() {
        let mut ed = editor();
        ed.doc.apply(Op::Starts(vec![(0, 0)]));
        let path = scratch("refused.ron");
        let _ = std::fs::remove_file(&path);
        ed.file = path.display().to_string();
        run(&mut ed, Action::Save);
        assert!(ed.status.error);
        assert!(
            ed.status.text.contains("start positions"),
            "{:?}",
            ed.status
        );
        assert!(!path.exists());
        assert!(ed.doc.is_dirty());
    }

    #[test]
    fn a_bad_file_is_not_opened() {
        let mut ed = editor();
        let before = ed.data().clone();
        let path = scratch("bad.ron");
        std::fs::write(&path, "(version: 1)").expect("write");
        ed.file = path.display().to_string();
        run(&mut ed, Action::Open);
        assert!(ed.status.error);
        assert_eq!(ed.data(), &before);
        assert_eq!(ed.doc.undo_count(), 0);
    }

    #[test]
    fn undo_and_redo_actions_move_through_the_history() {
        let mut ed = editor();
        let start = ed.data().clone();
        run(&mut ed, Action::New(50, 60));
        let new = ed.data().clone();
        run(&mut ed, Action::Undo);
        assert_eq!(ed.data(), &start);
        run(&mut ed, Action::Redo);
        assert_eq!(ed.data(), &new);
        run(&mut ed, Action::Redo);
        assert_eq!(ed.status.text, "nothing to redo");
    }

    #[test]
    fn new_clamps_the_size() {
        let mut ed = editor();
        run(&mut ed, Action::New(1, 100_000));
        let map = &ed.data().map;
        assert_eq!((map.width(), map.height()), (NEW_MIN_SIDE, NEW_MAX_SIDE));
    }

    #[test]
    fn quit_with_unsaved_changes_asks_twice() {
        let mut ed = editor();
        assert_eq!(run(&mut ed, Action::Quit), Some(AppExit::Success));
        run(&mut ed, Action::New(50, 50));
        assert_eq!(run(&mut ed, Action::Quit), None);
        assert!(ed.status.error);
        assert_eq!(run(&mut ed, Action::Quit), Some(AppExit::Success));
    }

    #[test]
    fn play_refuses_a_map_without_room_for_a_yard() {
        let mut ed = editor();
        let start = ed.data().starts[0];
        // The start's own tile stays rock (the file allows it), the yard around it does not fit.
        let around: Vec<_> = (-1..=1)
            .flat_map(|dy| (-1..=1).map(move |dx| (start.0 + dx, start.1 + dy)))
            .filter(|&t| t != start)
            .collect();
        ed.doc.apply(Op::Terrain {
            tiles: around,
            terrain: game_core::Terrain::Mountain,
        });
        run(&mut ed, Action::Play);
        assert!(ed.status.error);
        assert!(ed.status.text.contains("does not fit"), "{:?}", ed.status);
        assert!(ed.game.is_none());
    }

    #[test]
    fn play_runs_the_game_on_the_saved_map() {
        let args = play_args(Path::new("/tmp/m.ron"), 9, false);
        let args: Vec<_> = args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args, ["--map", "/tmp/m.ron", "--seed", "9", "--windowed"]);
        // And they parse as a game on that map.
        let parsed = game_client::args::parse(args.iter().map(std::ffi::OsString::from));
        match parsed {
            Ok(game_client::args::Command::Run { mode, game }) => {
                assert!(matches!(mode, game_client::args::Mode::Play { .. }));
                assert_eq!(game.map.as_deref(), Some(Path::new("/tmp/m.ron")));
                assert_eq!(game.seed, Some(9));
            }
            other => panic!("{other:?}"),
        }
        assert!(!play_args(Path::new("m.ron"), 0, true).contains(&"--windowed".into()));
    }

    #[test]
    fn the_shipped_maps_are_listed() {
        let maps = list_maps(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/maps"
        )));
        assert!(maps.iter().any(|p| p.ends_with("seed_0.ron")), "{maps:?}");
        assert!(list_maps(Path::new("/no/such/dir")).is_empty());
    }

    #[test]
    fn the_sim_shows_edits_and_a_new_size_gets_a_new_world_and_camera() {
        let ed = editor();
        let sim = Sim::new(ed.world(), ed.seed());
        let mut app = App::new();
        app.add_message::<AppExit>()
            .init_resource::<Actions>()
            .insert_resource(ed)
            .insert_resource(sim)
            .add_systems(Update, (perform, show_doc).chain());
        let size = Vec2::splat(64.0);
        app.world_mut()
            .spawn(MapView::new(size, size / 2.0, 40.0, 0.0));
        let sim_state = |app: &App| {
            let sim = app.world().resource::<Sim>();
            let map = sim.world().map();
            (
                sim.generation(),
                sim.revision(),
                map.width(),
                map.get(0, 0).unwrap().terrain,
            )
        };
        app.update();
        assert_eq!(sim_state(&app), (0, 0, 64, game_core::Terrain::Sand));

        app.world_mut()
            .resource_mut::<Editor>()
            .doc
            .apply(Op::Terrain {
                tiles: vec![(0, 0)],
                terrain: game_core::Terrain::Dunes,
            });
        app.update();
        assert_eq!(sim_state(&app), (0, 1, 64, game_core::Terrain::Dunes));

        app.world_mut()
            .resource_mut::<Actions>()
            .0
            .push(Action::New(80, 50));
        app.update();
        assert_eq!(sim_state(&app), (1, 1, 80, game_core::Terrain::Sand));
        let mut views = app.world_mut().query::<&MapView>();
        let focus = views.single(app.world()).unwrap().0.target().focus;
        assert_eq!(focus, Vec2::new(40.0, 25.0));

        app.world_mut()
            .resource_mut::<Actions>()
            .0
            .push(Action::Undo);
        app.update();
        assert_eq!(sim_state(&app), (2, 1, 64, game_core::Terrain::Dunes));

        // Back from a test fight: the map is a new world again, though it did not change.
        app.world_mut().resource_mut::<Editor>().sim_taken();
        app.update();
        assert_eq!(sim_state(&app), (3, 1, 64, game_core::Terrain::Dunes));
        app.update();
        assert_eq!(
            sim_state(&app),
            (3, 1, 64, game_core::Terrain::Dunes),
            "once"
        );
    }

    #[test]
    fn a_map_made_from_scratch_plays() {
        use game_core::{Relief, Terrain};
        use tools::{Press, Tool, stroke};
        let mut ed = editor();
        // A blank sand map: no rock, no ore, no starts.
        let blank = MapData::new(
            game_core::Map::new(64, 64),
            Relief::flat(64, 64),
            Vec::new(),
        );
        ed.doc.apply(Op::Replace(Box::new(blank)));
        let click = |ed: &mut Editor, tool: Tool, at: (i32, i32)| {
            ed.brush.tool = tool;
            let press = Press {
                started: true,
                held: true,
                tile: Some(at),
                ..Press::default()
            };
            stroke(ed, press);
            stroke(ed, Press::default());
        };
        // Two rock pads, an ore field beside each, a start on each pad.
        ed.brush.radius = 10;
        click(&mut ed, Tool::Terrain(Terrain::Rock), (14, 46));
        click(&mut ed, Tool::Terrain(Terrain::Rock), (49, 17));
        ed.brush.radius = 3;
        click(&mut ed, Tool::Ore, (14, 30));
        click(&mut ed, Tool::Ore, (49, 33));
        click(&mut ed, Tool::Start, (14, 46));
        click(&mut ed, Tool::Start, (49, 17));
        assert_eq!(ed.data().starts, [(14, 46), (49, 17)], "{:?}", ed.status);

        let found = game_setup::check::check(ed.data(), ed.seed, &ed.rules);
        assert!(found.clean(), "{found:#?}");
        // It saves, opens again unchanged, and a game starts on it.
        let path = scratch("from_scratch.ron");
        ed.file = path.display().to_string();
        run(&mut ed, Action::Save);
        assert!(!ed.status.error, "{:?}", ed.status);
        let loaded = game_data::load_map(&path).expect("loads");
        assert_eq!(&loaded, ed.data());
        let world = game_setup::start_on_map(&loaded, ed.seed, &ed.rules)
            .expect("plays")
            .world;
        assert_eq!(world.buildings().len(), 4);
    }

    #[test]
    fn a_pre_placed_base_saves_loads_and_plays() {
        use game_data::map_file::Placed;
        use tools::{Piece, Press, Tool, stroke};
        let mut ed = editor();
        let rules = ed.rules.clone();
        let building = |name: &str| {
            Piece::Building(rules.buildings.iter().position(|b| b.name == name).unwrap())
        };
        let unit =
            |name: &str| Piece::Unit(rules.units.iter().position(|u| u.name == name).unwrap());
        ed.brush.tool = Tool::Place;
        let place = |ed: &mut Editor, owner: u8, piece: Piece, at: (i32, i32)| {
            ed.brush.owner = owner;
            ed.brush.piece = piece;
            let press = Press {
                started: true,
                held: true,
                tile: Some(at),
                ..Press::default()
            };
            stroke(ed, press);
            stroke(ed, Press::default());
            assert!(!ed.status.error, "{at:?}: {:?}", ed.status);
        };
        place(&mut ed, 0, building("power_plant"), (21, 13));
        place(&mut ed, 0, building("refinery"), (16, 21));
        place(&mut ed, 0, building("gun_turret"), (11, 19));
        place(&mut ed, 0, unit("tank"), (22, 17));
        place(&mut ed, 0, unit("tank"), (23, 17));
        place(&mut ed, 1, building("gun_turret"), (43, 43));
        assert_eq!(ed.data().buildings.len(), 4);

        let found = game_setup::check::check(ed.data(), ed.seed, &ed.rules);
        assert!(found.plays(), "{found:#?}");
        let path = scratch("pre_placed.ron");
        ed.file = path.display().to_string();
        run(&mut ed, Action::Save);
        assert!(!ed.status.error, "{:?}", ed.status);
        let loaded = game_data::load_map(&path).expect("loads");
        assert_eq!(&loaded, ed.data());
        assert_eq!(loaded.units[1], Placed::new(0, "tank", (23, 17)));

        let world = game_setup::start_on_map(&loaded, ed.seed, &ed.rules)
            .expect("plays")
            .world;
        let owned = |p: u8| world.buildings().iter().filter(|b| b.owner.0 == p).count();
        // Player 1: yard and its 3 placed; player 2: yard, turret and its own refinery.
        assert_eq!((owned(0), owned(1)), (4, 3));
        let units = |p: u8| world.units().iter().filter(|u| u.owner.0 == p).count();
        assert_eq!((units(0), units(1)), (2, game_setup::GROUP.len()));
        // And the game runs on it.
        let mut world = world;
        for _ in 0..40 {
            world.step(&[]);
        }
    }

    #[test]
    fn the_sim_draws_pieces_again_only_when_they_change() {
        use game_data::map_file::Placed;
        let mut ed = editor();
        let mut sim = Sim::new(ed.world(), ed.seed());
        ed.doc.apply(Op::Terrain {
            tiles: vec![(0, 0)],
            terrain: game_core::Terrain::Dunes,
        });
        sim.show_edit(ed.world());
        assert_eq!((sim.revision(), sim.pieces_revision()), (1, 0));
        ed.doc
            .apply(Op::Units(vec![Placed::new(0, "tank", (22, 17))]));
        sim.show_edit(ed.world());
        assert_eq!((sim.revision(), sim.pieces_revision()), (2, 1));
        assert_eq!(sim.world().units().len(), 1);
    }
}
