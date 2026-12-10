//! The editor's toolbox (M4-07, M4-09): the tools that paint the map and strokes with the
//! mouse.
//!
//! A stroke is [`stroke`], one call per frame with what the mouse did, so it is tested
//! without a window. Every tile a stroke paints goes through
//! [`Doc::apply`](super::edit::Doc::apply) as an [`Op`](super::edit::Op); a stroke is one
//! undo step.
//!
//! By concern: the brush and what it paints ([`brush`]), the Height tool ([`height`]), the
//! Ramp tool ([`ramp`]), the Start tool ([`start`]), the Place tool ([`place`]), what the
//! tools draw under the cursor ([`draw`]) and the mouse and keys that work them ([`input`]).

pub mod brush;
pub mod draw;
pub mod height;
pub mod input;
pub mod place;
pub mod ramp;
pub mod start;

use bevy::prelude::*;
use game_core::Terrain;

use super::Editor;
use height::HeightStroke;
use place::PlacedRef;

/// A tool in the toolbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// Paints this terrain (rock and mountain take away the ore on them).
    Terrain(Terrain),
    /// Puts [`Brush::ore`](brush::Brush::ore) ore on sand and dunes; rock and mountain are left alone.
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
                "Click: a new start (up to 4) on a rock pad laid for its yard · drag a start to move it \
                 onto flat rock · right click removes one"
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

/// A stroke being painted: from the press until the button is let go.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stroke {
    /// The tile it last painted at.
    last: (i32, i32),
    /// For the Height tool: what it does, and the tiles it has changed already.
    height: Option<HeightStroke>,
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
        None if press.started => match begin(editor, tile, press) {
            Some(tiles) => tiles,
            None => return,
        },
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
        Some(height) => Some(height.op(&editor.doc.data().relief, tiles)),
        None => editor.brush.op(tiles),
    };
    if let Some(op) = op {
        editor.doc.apply(op);
    }
}

/// A press on the map with the tool in hand: opens the stroke (one undo step) and does what a
/// click of the tool does. The tiles to paint there, for the tools that paint with the brush.
fn begin(editor: &mut Editor, tile: (i32, i32), press: Press) -> Option<Vec<(i32, i32)>> {
    let tool = editor.brush.tool;
    // A map still being generated would land over the stroke.
    crate::editor::generator::cancel(editor);
    editor.doc.begin_stroke();
    let height = (tool == Tool::Height)
        .then(|| HeightStroke::begin(&editor.data().relief, tile, press.shift, press.right));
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
        Tool::Terrain(_) | Tool::Ore | Tool::ClearOre | Tool::Height => {}
    }
    tool.brushes().then(|| editor.brush.tiles(tile))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::editor::tests::editor;
    use brush::Brush;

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
}
