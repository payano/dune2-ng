//! The mouse and keys working the toolbox: [`paint`] turns the buttons, the cursor and the
//! panel into a [`Press`] for [`stroke`] each frame, [`tool_keys`] picks tools and sizes the
//! brush.

use bevy::prelude::*;
use game_client::hud::HudHover;
use game_client::picking::Pointer;

use super::{Press, TOOL_KEYS, TOOLS, stroke};
use crate::editor::Editor;

/// The tile under the cursor, unless the cursor is over the panel.
pub(super) fn hovered(pointer: &Pointer, hud: &HudHover) -> Option<(i32, i32)> {
    if hud.0 {
        return None;
    }
    pointer.pick.terrain.map(|hit| (hit.tile.x, hit.tile.y))
}

/// Paints while a button is held over the map (the left one, or the right one for the
/// tools that use it). Alt with the left button turns the camera instead.
pub fn paint(
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    pointer: Res<Pointer>,
    hud: Res<HudHover>,
    mut editor: ResMut<Editor>,
) {
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    let left = buttons.pressed(MouseButton::Left) && !alt;
    // The button a stroke began with keeps it going; otherwise the left one comes first.
    let right = !left && buttons.pressed(MouseButton::Right);
    let button = if right {
        MouseButton::Right
    } else {
        MouseButton::Left
    };
    let press = Press {
        started: buttons.just_pressed(button) && (left || right),
        held: left || right,
        right,
        shift: keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]),
        tile: hovered(&pointer, &hud),
    };
    stroke(&mut editor, press);
}

/// Number keys pick a tool, `[` and `]` change the brush size (not with Ctrl, which is for
/// the editor's commands).
pub fn tool_keys(keys: Res<ButtonInput<KeyCode>>, mut editor: ResMut<Editor>) {
    if keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]) {
        return;
    }
    for (tool, key) in TOOLS.into_iter().zip(TOOL_KEYS) {
        if keys.just_pressed(key) {
            editor.brush.tool = tool;
        }
    }
    if keys.just_pressed(KeyCode::BracketLeft) {
        editor.brush.resize(-1);
    }
    if keys.just_pressed(KeyCode::BracketRight) {
        editor.brush.resize(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::tests::editor;
    use crate::editor::tools::Tool;
    use crate::editor::tools::brush::Brush;
    use game_core::Terrain;

    fn terrain_at(ed: &Editor, at: (i32, i32)) -> Terrain {
        ed.data().map.get(at.0, at.1).unwrap().terrain
    }

    #[test]
    fn the_paint_system_follows_the_button_the_cursor_and_the_panel() {
        use game_client::picking::{Pick, TerrainHit};
        let mut app = App::new();
        let mut ed = editor();
        ed.brush = Brush {
            tool: Tool::Terrain(Terrain::Mountain),
            radius: 0,
            ore: 600,
            ..Brush::default()
        };
        app.insert_resource(ed)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<HudHover>()
            .add_systems(Update, paint);
        let frame = |app: &mut App, tile: (i32, i32), down: bool, alt: bool, over_panel: bool| {
            let mut buttons = ButtonInput::<MouseButton>::default();
            if down {
                buttons.press(MouseButton::Left);
            }
            let mut keys = ButtonInput::<KeyCode>::default();
            if alt {
                keys.press(KeyCode::AltLeft);
            }
            let hit = TerrainHit {
                point: Vec3::new(tile.0 as f32 + 0.5, 0.0, tile.1 as f32 + 0.5),
                tile: IVec2::new(tile.0, tile.1),
                distance: 10.0,
            };
            app.insert_resource(buttons)
                .insert_resource(keys)
                .insert_resource(HudHover(over_panel))
                .insert_resource(Pointer {
                    cursor: Some(Vec2::ZERO),
                    pick: Pick {
                        terrain: Some(hit),
                        unit: None,
                    },
                });
            app.update();
        };
        let at = |app: &App, x| terrain_at(app.world().resource::<Editor>(), (x, 2));
        frame(&mut app, (30, 2), true, true, false);
        assert_eq!(at(&app, 30), Terrain::Sand, "Alt+left turns the camera");
        frame(&mut app, (31, 2), true, false, true);
        assert_eq!(at(&app, 31), Terrain::Sand, "over the panel");
        frame(&mut app, (32, 2), true, false, false);
        frame(&mut app, (34, 2), false, false, false);
        assert_eq!(
            (at(&app, 32), at(&app, 33), at(&app, 34)),
            (Terrain::Mountain, Terrain::Sand, Terrain::Sand)
        );
        assert_eq!(app.world().resource::<Editor>().doc.undo_count(), 1);
    }

    #[test]
    fn number_keys_pick_tools_and_brackets_size_the_brush() {
        let mut app = App::new();
        app.insert_resource(editor())
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Update, tool_keys);
        let press = |app: &mut App, key| {
            let mut keys = ButtonInput::<KeyCode>::default();
            keys.press(key);
            app.insert_resource(keys);
            app.update();
        };
        press(&mut app, KeyCode::Digit4);
        assert_eq!(
            app.world().resource::<Editor>().brush.tool,
            Tool::Terrain(Terrain::Mountain)
        );
        press(&mut app, KeyCode::Digit5);
        assert_eq!(app.world().resource::<Editor>().brush.tool, Tool::Ore);
        press(&mut app, KeyCode::Digit7);
        assert_eq!(app.world().resource::<Editor>().brush.tool, Tool::Height);
        press(&mut app, KeyCode::Digit8);
        assert_eq!(app.world().resource::<Editor>().brush.tool, Tool::Ramp);
        let radius = app.world().resource::<Editor>().brush.radius;
        press(&mut app, KeyCode::BracketRight);
        assert_eq!(app.world().resource::<Editor>().brush.radius, radius + 1);
        press(&mut app, KeyCode::BracketLeft);
        press(&mut app, KeyCode::BracketLeft);
        assert_eq!(app.world().resource::<Editor>().brush.radius, radius - 1);
    }
}
