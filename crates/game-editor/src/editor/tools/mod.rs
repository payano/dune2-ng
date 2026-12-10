//! The editor's toolbox (M4-07, M4-09): the tools that paint the map and strokes with the
//! mouse.
//!
//! A stroke is [`stroke`], one call per frame with what the mouse did, so it is tested
//! without a window. Every tile a stroke paints goes through
//! [`Doc::apply`](super::edit::Doc::apply) as an [`Op`]; a stroke is one undo step.
//!
//! Heights are levels and ramps, as the map file stores them. The Height tool raises the
//! tiles a left drag touches by one level and a right drag lowers them, each tile at most once
//! per stroke; with Shift the drag flattens them to the level where it began.
//!
//! By concern: the brush and what it paints ([`brush`]), the Ramp tool ([`ramp`]), the
//! Start tool ([`start`]), the Place tool ([`place`]) and what the tools draw under the cursor
//! ([`draw`]).

pub mod brush;
pub mod draw;
pub mod place;
pub mod ramp;
pub mod start;

use std::collections::BTreeSet;

use bevy::prelude::*;
use game_core::Terrain;
use game_core::relief::MAX_LEVEL;

use super::Editor;
use super::edit::Op;
use game_client::hud::HudHover;
use game_client::picking::Pointer;
use place::PlacedRef;

/// A tool in the toolbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// Paints this terrain (rock and mountain take away the ore on them).
    Terrain(Terrain),
    /// Puts [`Brush::ore`] ore on sand and dunes; rock and mountain are left alone.
    Ore,
    /// Takes the ore away.
    ClearOre,
    /// Raises (left) or lowers (right) the level of the tiles by one; Shift flattens.
    Height,
    /// Places a ramp down a cliff (left click) or takes one away (right click).
    Ramp,
    /// Places (left click), moves (left drag) or takes away (right click) a start position.
    Start,
    /// Places (left click), moves (left drag) or takes away (right click) a building or unit
    /// for a player, before the game starts.
    Place,
}

/// The toolbox, in the order shown; the number keys 1 to 9 and 0 pick them.
pub const TOOLS: [Tool; 10] = [
    Tool::Terrain(Terrain::Sand),
    Tool::Terrain(Terrain::Dunes),
    Tool::Terrain(Terrain::Rock),
    Tool::Terrain(Terrain::Mountain),
    Tool::Ore,
    Tool::ClearOre,
    Tool::Height,
    Tool::Ramp,
    Tool::Start,
    Tool::Place,
];

/// The keys that pick the [`TOOLS`], in the same order.
pub const TOOL_KEYS: [KeyCode; TOOLS.len()] = [
    KeyCode::Digit1,
    KeyCode::Digit2,
    KeyCode::Digit3,
    KeyCode::Digit4,
    KeyCode::Digit5,
    KeyCode::Digit6,
    KeyCode::Digit7,
    KeyCode::Digit8,
    KeyCode::Digit9,
    KeyCode::Digit0,
];

impl Tool {
    pub fn label(self) -> &'static str {
        match self {
            Tool::Terrain(Terrain::Sand) => "Sand",
            Tool::Terrain(Terrain::Dunes) => "Dunes",
            Tool::Terrain(Terrain::Rock) => "Rock",
            Tool::Terrain(Terrain::Mountain) => "Mountain",
            Tool::Ore => "Ore",
            Tool::ClearOre => "Clear ore",
            Tool::Height => "Height",
            Tool::Ramp => "Ramp",
            Tool::Start => "Start",
            Tool::Place => "Place",
        }
    }

    /// The swatch beside its button, sRGB.
    pub fn swatch(self) -> [u8; 3] {
        match self {
            Tool::Terrain(Terrain::Sand) => [222, 190, 130],
            Tool::Terrain(Terrain::Dunes) => [205, 150, 85],
            Tool::Terrain(Terrain::Rock) => [125, 118, 110],
            Tool::Terrain(Terrain::Mountain) => [85, 65, 55],
            Tool::Ore => [60, 200, 170],
            Tool::ClearOre => [220, 80, 70],
            Tool::Height => [175, 150, 225],
            Tool::Ramp => [120, 195, 95],
            Tool::Start => [235, 235, 235],
            Tool::Place => [90, 150, 235],
        }
    }

    /// How the mouse works the tool, for the panel.
    pub fn hint(self) -> &'static str {
        match self {
            Tool::Height => "Left drag raises a level, right drag lowers, Shift+drag flattens",
            Tool::Ramp => "Click a cliff edge: a ramp down it · right click removes one",
            Tool::Start => {
                "Click: a new start (up to 4) · drag a start to move it · right click removes one"
            }
            Tool::Place => {
                "Click: place it · drag a placed one to move it · right click removes one"
            }
            _ => "Left drag paints",
        }
    }

    /// Whether the tool paints with the brush (and so shows its outline).
    fn brushes(self) -> bool {
        !matches!(self, Tool::Ramp | Tool::Start | Tool::Place)
    }

    /// Whether the right button works the tool too.
    fn uses_right(self) -> bool {
        matches!(self, Tool::Height | Tool::Ramp | Tool::Start | Tool::Place)
    }

    /// Whether the tool acts once per click rather than painting along a drag.
    fn clicks(self) -> bool {
        self == Tool::Ramp
    }
}

/// What the mouse did this frame, for [`stroke`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Press {
    /// Pressed this frame.
    pub started: bool,
    /// Held down (including the frame it was pressed).
    pub held: bool,
    /// The button is the right one (else the left).
    pub right: bool,
    /// Shift is held.
    pub shift: bool,
    /// The tile under the cursor; `None` off the map or over the panel.
    pub tile: Option<(i32, i32)>,
}

/// What a stroke of the Height tool does to each tile it touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Height {
    Raise,
    Lower,
    /// To this level: the one where the stroke began.
    Flatten(u8),
}

impl Height {
    /// The level a tile at `level` gets.
    pub fn apply(self, level: u8) -> u8 {
        match self {
            Height::Raise => level.saturating_add(1).min(MAX_LEVEL),
            Height::Lower => level.saturating_sub(1),
            Height::Flatten(to) => to,
        }
    }
}

/// A stroke being painted: from the press until the button is let go.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stroke {
    /// The tile it last painted at.
    last: (i32, i32),
    /// For the Height tool: what it does, and the tiles it has changed already.
    height: Option<(Height, BTreeSet<(i32, i32)>)>,
    /// For the Start tool: the start being moved.
    start: Option<usize>,
    /// For the Place tool: the placed piece being moved.
    piece: Option<PlacedRef>,
}

/// Works the tool in hand for one frame: a press on the map starts a stroke and paints there,
/// moving while held paints along the way, letting go ends it (one undo step). A press that
/// started over the panel never paints. The painting tools use the left button only, the
/// Height tool both, the Ramp tool acts once per click, the Start tool places or takes away a
/// start with a click and moves the one a drag began on.
pub fn stroke(editor: &mut Editor, press: Press) {
    if !press.held {
        if editor.stroke.take().is_some() {
            editor.doc.end_stroke();
        }
        return;
    }
    let Some(tile) = press.tile else {
        return;
    };
    let tool = editor.brush.tool;
    if press.right && !tool.uses_right() {
        return;
    }
    let tiles = match &editor.stroke {
        None if press.started => {
            // A map still being generated would land over the stroke.
            crate::editor::generator::cancel(editor);
            editor.doc.begin_stroke();
            let height = (tool == Tool::Height).then(|| {
                let level = editor.data().relief.level(tile.0, tile.1).unwrap_or(0);
                let how = match (press.shift, press.right) {
                    (true, _) => Height::Flatten(level),
                    (false, true) => Height::Lower,
                    (false, false) => Height::Raise,
                };
                (how, BTreeSet::new())
            });
            editor.stroke = Some(Stroke {
                last: tile,
                height,
                start: None,
                piece: None,
            });
            match tool {
                Tool::Ramp => ramp::click_ramp(editor, tile, press.right),
                Tool::Start => start::click_start(editor, tile, press.right),
                Tool::Place => place::click_piece(editor, tile, press.right),
                _ => {}
            }
            if !tool.brushes() {
                return;
            }
            editor.brush.tiles(tile)
        }
        Some(s) if s.last != tile && tool == Tool::Start => {
            if let Some(start) = s.start {
                start::move_start(editor, start, tile);
            }
            editor.stroke.as_mut().expect("a stroke is open").last = tile;
            return;
        }
        Some(s) if s.last != tile && tool == Tool::Place => {
            if let Some(piece) = s.piece {
                place::move_piece(editor, piece, tile);
            }
            editor.stroke.as_mut().expect("a stroke is open").last = tile;
            return;
        }
        Some(s) if s.last != tile && !tool.clicks() => editor.brush.swept(s.last, tile),
        _ => return,
    };
    let stroke = editor.stroke.as_mut().expect("a stroke is open");
    stroke.last = tile;
    let op = match &mut stroke.height {
        Some((how, touched)) => {
            let relief = &editor.doc.data().relief;
            let levels = tiles
                .into_iter()
                .filter_map(|(x, y)| {
                    let level = relief.level(x, y)?;
                    touched.insert((x, y)).then(|| ((x, y), how.apply(level)))
                })
                .collect();
            Some(Op::Levels(levels))
        }
        None => editor.brush.op(tiles),
    };
    if let Some(op) = op {
        editor.doc.apply(op);
    }
}

/// The tile under the cursor, unless the cursor is over the panel.
fn hovered(pointer: &Pointer, hud: &HudHover) -> Option<(i32, i32)> {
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
pub(super) mod tests {
    use super::*;
    use crate::editor::edit;
    use crate::editor::tests::editor;
    use brush::{Brush, MAX_RADIUS};

    fn terrain_at(ed: &Editor, at: (i32, i32)) -> Terrain {
        ed.data().map.get(at.0, at.1).unwrap().terrain
    }

    /// The button held over `tile`.
    pub(in crate::editor) fn held(tile: (i32, i32)) -> Press {
        Press {
            held: true,
            tile: Some(tile),
            ..Press::default()
        }
    }

    /// The button pressed this frame over `tile`.
    pub(in crate::editor) fn pressed(tile: (i32, i32)) -> Press {
        Press {
            started: true,
            ..held(tile)
        }
    }

    /// No button held.
    pub(in crate::editor) fn released() -> Press {
        Press::default()
    }

    /// `press` with the right button.
    pub(in crate::editor) fn right(press: Press) -> Press {
        Press {
            right: true,
            ..press
        }
    }

    #[test]
    fn every_tool_has_a_key() {
        assert_eq!(TOOLS.len(), TOOL_KEYS.len());
    }

    #[test]
    fn a_stroke_paints_along_the_drag_and_is_one_undo_step() {
        let mut ed = editor();
        let start = ed.data().clone();
        ed.brush = Brush {
            tool: Tool::Terrain(Terrain::Dunes),
            radius: 0,
            ore: 600,
            ..Brush::default()
        };
        stroke(
            &mut ed,
            Press {
                started: true,
                ..held((30, 2))
            },
        );
        assert_eq!(terrain_at(&ed, (30, 2)), Terrain::Dunes);
        // A jump of several tiles in one frame paints the tiles between too.
        stroke(&mut ed, held((36, 2)));
        stroke(&mut ed, held((36, 2)));
        for x in 30..=36 {
            assert_eq!(terrain_at(&ed, (x, 2)), Terrain::Dunes, "x {x}");
        }
        assert_eq!(terrain_at(&ed, (37, 2)), Terrain::Sand);
        stroke(&mut ed, Press::default());
        assert!(ed.stroke.is_none());
        assert_eq!(ed.doc.undo_count(), 1);
        // The next stroke is an undo step of its own.
        stroke(
            &mut ed,
            Press {
                started: true,
                ..held((40, 2))
            },
        );
        stroke(&mut ed, Press::default());
        assert_eq!(ed.doc.undo_count(), 2);
        ed.doc.undo();
        ed.doc.undo();
        assert_eq!(ed.data(), &start);
    }

    #[test]
    fn a_press_over_the_panel_or_off_the_map_does_not_paint() {
        let mut ed = editor();
        ed.brush.tool = Tool::Terrain(Terrain::Dunes);
        // Pressed over the panel (no tile), then dragged onto the map: no stroke.
        stroke(
            &mut ed,
            Press {
                started: true,
                held: true,
                ..Press::default()
            },
        );
        stroke(&mut ed, held((30, 2)));
        assert!(ed.stroke.is_none());
        assert_eq!(ed.doc.undo_count(), 0);
        stroke(&mut ed, Press::default());
        // Leaving the map mid-stroke pauses it; coming back paints on.
        stroke(
            &mut ed,
            Press {
                started: true,
                ..held((30, 2))
            },
        );
        stroke(
            &mut ed,
            Press {
                tile: None,
                ..held((0, 0))
            },
        );
        stroke(&mut ed, held((31, 2)));
        stroke(&mut ed, Press::default());
        assert_eq!(ed.doc.undo_count(), 1);
    }

    #[test]
    fn ore_paints_only_on_sand_and_dunes() {
        let mut ed = editor();
        let rock = ed.data().starts[0];
        ed.brush = Brush {
            tool: Tool::Ore,
            radius: MAX_RADIUS,
            ore: 450,
            ..Brush::default()
        };
        stroke(
            &mut ed,
            Press {
                started: true,
                ..held(rock)
            },
        );
        stroke(&mut ed, Press::default());
        let map = &ed.data().map;
        let mut sand = 0;
        for (x, y) in ed.brush.tiles(rock) {
            let tile = map.get(x, y).unwrap();
            match tile.terrain {
                Terrain::Rock | Terrain::Mountain => assert_eq!(tile.ore, 0),
                _ => {
                    assert_eq!(tile.ore, 450);
                    sand += 1;
                }
            }
        }
        assert!(sand > 0, "the brush reached past the pad");
        edit::check(ed.data()).expect("saves");
        // Clear ore takes it away again.
        ed.brush.tool = Tool::ClearOre;
        stroke(
            &mut ed,
            Press {
                started: true,
                ..held(rock)
            },
        );
        stroke(&mut ed, Press::default());
        for (x, y) in ed.brush.tiles(rock) {
            assert_eq!(ed.data().map.get(x, y).unwrap().ore, 0);
        }
    }

    fn level_at(ed: &Editor, at: (i32, i32)) -> u8 {
        ed.data().relief.level(at.0, at.1).unwrap()
    }

    #[test]
    fn the_height_tool_raises_lowers_and_flattens_each_tile_once_per_stroke() {
        let mut ed = editor();
        ed.brush = Brush {
            tool: Tool::Height,
            radius: 1,
            ore: 600,
            ..Brush::default()
        };
        // Back and forth over the same tiles: each goes up one level only.
        stroke(&mut ed, pressed((30, 30)));
        stroke(&mut ed, held((34, 30)));
        stroke(&mut ed, held((30, 30)));
        stroke(&mut ed, Press::default());
        assert_eq!(level_at(&ed, (30, 30)), 1);
        assert_eq!(level_at(&ed, (32, 31)), 1);
        assert_eq!(level_at(&ed, (32, 33)), 0);
        assert_eq!(ed.doc.undo_count(), 1);
        // A second stroke raises again; the corners follow.
        stroke(&mut ed, pressed((31, 30)));
        stroke(&mut ed, Press::default());
        assert_eq!(level_at(&ed, (31, 30)), 2);
        assert_eq!(ed.data().map.tile_corners(31, 30), Some([8; 4]));
        // Right lowers.
        stroke(
            &mut ed,
            Press {
                right: true,
                ..pressed((31, 30))
            },
        );
        stroke(&mut ed, Press::default());
        assert_eq!(level_at(&ed, (31, 30)), 1);
        // Shift flattens to the level where the stroke began: 0 here, across the raised tiles.
        ed.brush.radius = 0;
        stroke(
            &mut ed,
            Press {
                shift: true,
                ..pressed((26, 30))
            },
        );
        stroke(
            &mut ed,
            Press {
                shift: true,
                ..held((36, 30))
            },
        );
        stroke(&mut ed, Press::default());
        assert!((26..=36).all(|x| level_at(&ed, (x, 30)) == 0));
        assert_eq!(level_at(&ed, (31, 31)), 1, "outside the drag");
        // Each stroke is one undo step.
        assert_eq!(ed.doc.undo_count(), 4);
        for _ in 0..4 {
            ed.doc.undo();
        }
        assert!(ed.data().relief.levels().iter().all(|&l| l == 0));
        assert!(ed.data().map.height_layer().iter().all(|&h| h == 0));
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
