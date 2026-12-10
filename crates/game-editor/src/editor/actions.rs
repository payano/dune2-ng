//! What the panel's buttons and the editor's keys ask for ([`Action`]), carried out by
//! [`perform`] in `Update`: New, Open, Generate, Save, Undo, Redo, Play and Quit.

use std::path::PathBuf;
use std::process::Child;

use bevy::prelude::*;
use game_core::mapgen::MapGenParams;

use super::edit::{self, NEW_MAX_SIDE, NEW_MIN_SIDE, Op};
use super::files::{file_label, list_maps, maps_dir, save};
use super::{Editor, Status, generator, play};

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

/// Ctrl+Z undo, Ctrl+Y or Ctrl+Shift+Z redo, Ctrl+S save. egui takes the keys while a text
/// field has focus, so typing there never edits the map.
pub(super) fn keys(keys: Res<ButtonInput<KeyCode>>, mut actions: ResMut<Actions>) {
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
pub(super) fn run(editor: &mut Editor, action: Action) -> Option<AppExit> {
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
                Err(error) => Status::error(format!("cannot save: {error}")),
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
            editor.status = match play::play(editor) {
                Ok(child) => {
                    editor.game = Some(child);
                    Status::ok("game started")
                }
                Err(error) => Status::error(format!("cannot play: {error}")),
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

/// Notices when the game started from the editor ends.
pub(super) fn watch_game(mut editor: ResMut<Editor>) {
    let ended = match editor.game.as_mut().map(Child::try_wait) {
        None | Some(Ok(None)) => return,
        Some(Ok(Some(status))) if status.success() => Status::ok("the game ended"),
        Some(Ok(Some(status))) => Status::error(format!("the game failed ({status})")),
        Some(Err(error)) => Status::error(format!("lost the game: {error}")),
    };
    editor.game = None;
    editor.status = ended;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::tests::{editor, scratch};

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
    fn ctrl_keys_ask_for_undo_redo_and_save() {
        let mut app = App::new();
        app.init_resource::<Actions>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Update, keys);
        let press = |app: &mut App, held: &[KeyCode]| {
            let mut input = ButtonInput::<KeyCode>::default();
            for &key in held {
                input.press(key);
            }
            app.insert_resource(input);
            app.update();
            std::mem::take(&mut app.world_mut().resource_mut::<Actions>().0)
        };
        let ctrl = KeyCode::ControlLeft;
        assert_eq!(press(&mut app, &[ctrl, KeyCode::KeyZ]), [Action::Undo]);
        assert_eq!(
            press(&mut app, &[ctrl, KeyCode::ShiftLeft, KeyCode::KeyZ]),
            [Action::Redo]
        );
        assert_eq!(press(&mut app, &[ctrl, KeyCode::KeyY]), [Action::Redo]);
        assert_eq!(press(&mut app, &[ctrl, KeyCode::KeyS]), [Action::Save]);
        assert_eq!(press(&mut app, &[KeyCode::KeyZ]), [], "without Ctrl");
    }
}
