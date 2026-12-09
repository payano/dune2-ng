//! The editor's toolbox (M4-07): the tools that paint the map, the brush, strokes with the
//! left mouse button and the brush outline under the cursor.
//!
//! The brush maths is plain data ([`Brush::tiles`], [`line`], [`outline`]) and a stroke is
//! [`stroke`], one call per frame with what the mouse did, so both are tested without a
//! window. Every tile a stroke paints goes through [`Doc::apply`](super::edit::Doc::apply)
//! as an [`Op`]; a stroke is one undo step.

use std::collections::BTreeSet;

use bevy::prelude::*;
use game_core::Terrain;

use super::Editor;
use super::edit::Op;
use crate::hud::HudHover;
use crate::picking::Pointer;
use crate::sim::{self, Sim};
use crate::terrain::STEP_HEIGHT;

/// A tool in the toolbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// Paints this terrain (rock and mountain take away the ore on them).
    Terrain(Terrain),
    /// Puts [`Brush::ore`] ore on sand and dunes; rock and mountain are left alone.
    Ore,
    /// Takes the ore away.
    ClearOre,
}

/// The toolbox, in the order shown; the number keys 1 to 6 pick them.
pub const TOOLS: [Tool; 6] = [
    Tool::Terrain(Terrain::Sand),
    Tool::Terrain(Terrain::Dunes),
    Tool::Terrain(Terrain::Rock),
    Tool::Terrain(Terrain::Mountain),
    Tool::Ore,
    Tool::ClearOre,
];

/// The keys that pick the [`TOOLS`], in the same order.
pub const TOOL_KEYS: [KeyCode; TOOLS.len()] = [
    KeyCode::Digit1,
    KeyCode::Digit2,
    KeyCode::Digit3,
    KeyCode::Digit4,
    KeyCode::Digit5,
    KeyCode::Digit6,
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
        }
    }
}

/// The largest brush radius, in tiles.
pub const MAX_RADIUS: i32 = 12;

/// The ore amounts the Ore tool offers, per tile. The generator's fields hold 300 at the rim
/// to 900 in the middle; 300 ore shows as one crystal cluster, up to three.
pub const ORE_RANGE: std::ops::RangeInclusive<u16> = 50..=1500;

/// The tool in hand and how it paints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Brush {
    pub tool: Tool,
    /// 0 paints one tile; `r` a round patch `2r + 1` tiles across.
    pub radius: i32,
    /// What the Ore tool puts on each tile.
    pub ore: u16,
}

impl Default for Brush {
    fn default() -> Brush {
        Brush {
            tool: Tool::Terrain(Terrain::Sand),
            radius: 2,
            ore: 600,
        }
    }
}

impl Brush {
    /// The tiles the brush covers centred on `at`, row by row (some may lie off the map).
    pub fn tiles(&self, at: (i32, i32)) -> Vec<(i32, i32)> {
        let r = self.radius.clamp(0, MAX_RADIUS);
        // r² + r rather than r²: rounder patches, and radius 1 is the full 3×3.
        let reach = r * r + r;
        (-r..=r)
            .flat_map(|dy| (-r..=r).map(move |dx| (dx, dy)))
            .filter(|(dx, dy)| dx * dx + dy * dy <= reach)
            .map(|(dx, dy)| (at.0 + dx, at.1 + dy))
            .collect()
    }

    /// The tiles a drag from `from` to `to` paints: the brush at every tile of the line
    /// between them, so a fast drag leaves no gaps. Sorted, each once.
    pub fn swept(&self, from: (i32, i32), to: (i32, i32)) -> Vec<(i32, i32)> {
        let tiles: BTreeSet<(i32, i32)> = line(from, to)
            .into_iter()
            .flat_map(|at| self.tiles(at))
            .collect();
        tiles.into_iter().collect()
    }

    /// The edit painting `tiles` makes.
    pub fn op(&self, tiles: Vec<(i32, i32)>) -> Op {
        match self.tool {
            Tool::Terrain(terrain) => Op::Terrain { tiles, terrain },
            Tool::Ore => Op::Ore {
                tiles,
                amount: self.ore,
            },
            Tool::ClearOre => Op::Ore { tiles, amount: 0 },
        }
    }

    /// One size larger (`+1`) or smaller (`-1`), within 0 to [`MAX_RADIUS`].
    pub fn resize(&mut self, by: i32) {
        self.radius = (self.radius + by).clamp(0, MAX_RADIUS);
    }
}

/// The tiles on the straight line from `a` to `b`, both included (Bresenham).
pub fn line(a: (i32, i32), b: (i32, i32)) -> Vec<(i32, i32)> {
    let (dx, dy) = ((b.0 - a.0).abs(), -(b.1 - a.1).abs());
    let (sx, sy) = ((b.0 - a.0).signum(), (b.1 - a.1).signum());
    let mut err = dx + dy;
    let mut at = a;
    let mut out = vec![at];
    while at != b {
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            at.0 += sx;
        }
        if e2 <= dx {
            err += dx;
            at.1 += sy;
        }
        out.push(at);
    }
    out
}

/// The border of a set of tiles: the tile sides with a tile of the set on one side only, as
/// pairs of corners (corner `(x, y)` is the top left of tile `(x, y)`).
pub fn outline(tiles: &BTreeSet<(i32, i32)>) -> Vec<((i32, i32), (i32, i32))> {
    let mut edges = Vec::new();
    for &(x, y) in tiles {
        let sides = [
            ((x, y - 1), (x, y), (x + 1, y)),
            ((x, y + 1), (x, y + 1), (x + 1, y + 1)),
            ((x - 1, y), (x, y), (x, y + 1)),
            ((x + 1, y), (x + 1, y), (x + 1, y + 1)),
        ];
        for (neighbour, a, b) in sides {
            if !tiles.contains(&neighbour) {
                edges.push((a, b));
            }
        }
    }
    edges
}

/// What the left mouse button did this frame, for [`stroke`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Press {
    /// Pressed this frame.
    pub started: bool,
    /// Held down (including the frame it was pressed).
    pub held: bool,
    /// The tile under the cursor; `None` off the map or over the panel.
    pub tile: Option<(i32, i32)>,
}

/// Paints with the brush for one frame: a press on the map starts a stroke and paints there,
/// moving while held paints along the way, letting go ends it (one undo step). A press that
/// started over the panel never paints.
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
    let tiles = match editor.stroke {
        None if press.started => {
            editor.doc.begin_stroke();
            editor.brush.tiles(tile)
        }
        Some(last) if last != tile => editor.brush.swept(last, tile),
        _ => return,
    };
    editor.stroke = Some(tile);
    editor.doc.apply(editor.brush.op(tiles));
}

/// The tile under the cursor, unless the cursor is over the panel.
fn hovered(pointer: &Pointer, hud: &HudHover) -> Option<(i32, i32)> {
    if hud.0 {
        return None;
    }
    pointer.pick.terrain.map(|hit| (hit.tile.x, hit.tile.y))
}

/// Paints while the left button is held over the map. Alt with the left button turns the
/// camera instead.
pub fn paint(
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    pointer: Res<Pointer>,
    hud: Res<HudHover>,
    mut editor: ResMut<Editor>,
) {
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    let press = Press {
        started: buttons.just_pressed(MouseButton::Left) && !alt,
        held: buttons.pressed(MouseButton::Left) && !alt,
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

/// The brush outline: drawn over everything, so it shows across the raised mountains too
/// (it follows the simulation's ground, which the drawn peaks stand above).
#[derive(Default, Reflect, GizmoConfigGroup)]
pub struct BrushGizmos;

/// The [`BrushGizmos`] settings.
pub fn brush_gizmos() -> GizmoConfig {
    let mut config = GizmoConfig {
        depth_bias: -1.0,
        ..GizmoConfig::default()
    };
    config.line.width = 2.5;
    config
}

/// Outline colour of the brush, and while painting.
const OUTLINE: Color = Color::srgb(1.0, 1.0, 1.0);
const OUTLINE_PAINTING: Color = Color::srgb(1.0, 0.85, 0.2);
/// How far above the ground the outline floats, in world units.
const OUTLINE_LIFT: f32 = 0.06;
/// Pieces per tile side, so the outline follows slopes.
const OUTLINE_PIECES: usize = 4;

/// The brush's outline on the ground under the cursor: the border of the tiles it would
/// paint on the map.
pub fn draw_brush(
    editor: Res<Editor>,
    pointer: Res<Pointer>,
    hud: Res<HudHover>,
    sim: Res<Sim>,
    mut gizmos: Gizmos<BrushGizmos>,
) {
    let Some(at) = hovered(&pointer, &hud) else {
        return;
    };
    let world = sim.world();
    let map = world.map();
    let tiles: BTreeSet<_> = editor
        .brush
        .tiles(at)
        .into_iter()
        .filter(|&(x, y)| map.in_bounds(x, y))
        .collect();
    let color = if editor.stroke.is_some() {
        OUTLINE_PAINTING
    } else {
        OUTLINE
    };
    let ground = |x: f32, y: f32| {
        Vec3::new(
            x,
            sim::ground_steps(world, x, y) * STEP_HEIGHT + OUTLINE_LIFT,
            y,
        )
    };
    for (a, b) in outline(&tiles) {
        let (a, b) = (
            Vec2::new(a.0 as f32, a.1 as f32),
            Vec2::new(b.0 as f32, b.1 as f32),
        );
        let points = (0..=OUTLINE_PIECES).map(|i| {
            let p = a.lerp(b, i as f32 / OUTLINE_PIECES as f32);
            ground(p.x, p.y)
        });
        gizmos.linestrip(points, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{EditorStart, edit};

    fn editor() -> Editor {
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

    fn terrain_at(ed: &Editor, at: (i32, i32)) -> Terrain {
        ed.data().map.get(at.0, at.1).unwrap().terrain
    }

    fn brush(radius: i32) -> Brush {
        Brush {
            radius,
            ..Brush::default()
        }
    }

    #[test]
    fn brush_sizes_are_round_patches() {
        assert_eq!(brush(0).tiles((5, 5)), vec![(5, 5)]);
        assert_eq!(brush(1).tiles((0, 0)).len(), 9);
        assert_eq!(brush(2).tiles((0, 0)).len(), 21);
        let big = brush(MAX_RADIUS + 5).tiles((0, 0));
        assert_eq!(big, brush(MAX_RADIUS).tiles((0, 0)), "clamped");
        // Symmetric, and the corners of the square are cut off.
        for r in 0..=MAX_RADIUS {
            let tiles: BTreeSet<_> = brush(r).tiles((0, 0)).into_iter().collect();
            for &(x, y) in &tiles {
                assert!(tiles.contains(&(-x, y)) && tiles.contains(&(y, x)));
            }
            assert!(tiles.contains(&(r, 0)) && tiles.contains(&(0, -r)));
            assert_eq!(r > 1, !tiles.contains(&(r, r)), "radius {r}");
        }
    }

    #[test]
    fn resize_stays_in_range() {
        let mut b = brush(0);
        b.resize(-1);
        assert_eq!(b.radius, 0);
        b.resize(1);
        assert_eq!(b.radius, 1);
        b.radius = MAX_RADIUS;
        b.resize(1);
        assert_eq!(b.radius, MAX_RADIUS);
    }

    #[test]
    fn lines_join_both_ends_without_gaps() {
        assert_eq!(line((2, 3), (2, 3)), vec![(2, 3)]);
        assert_eq!(line((0, 0), (3, 0)), vec![(0, 0), (1, 0), (2, 0), (3, 0)]);
        for (a, b) in [((0, 0), (7, 3)), ((5, -2), (-4, 6)), ((1, 9), (1, -9))] {
            let l = line(a, b);
            assert_eq!((l[0], *l.last().unwrap()), (a, b));
            for pair in l.windows(2) {
                let step = ((pair[1].0 - pair[0].0).abs(), (pair[1].1 - pair[0].1).abs());
                assert!(step.0 <= 1 && step.1 <= 1 && step != (0, 0), "{a:?}→{b:?}");
            }
        }
    }

    #[test]
    fn a_drag_covers_the_brush_all_along() {
        let b = brush(1);
        let swept: BTreeSet<_> = b.swept((0, 0), (10, 4)).into_iter().collect();
        for at in line((0, 0), (10, 4)) {
            for tile in b.tiles(at) {
                assert!(swept.contains(&tile));
            }
        }
        assert_eq!(swept.len(), b.swept((0, 0), (10, 4)).len(), "each once");
    }

    #[test]
    fn the_outline_is_the_border_of_the_patch() {
        let one: BTreeSet<_> = [(3, 4)].into();
        let mut edges = outline(&one);
        edges.sort_unstable();
        assert_eq!(
            edges,
            vec![
                ((3, 4), (3, 5)),
                ((3, 4), (4, 4)),
                ((3, 5), (4, 5)),
                ((4, 4), (4, 5)),
            ]
        );
        // A 3×3 patch: 12 outer sides, none inside.
        let square: BTreeSet<_> = brush(1).tiles((0, 0)).into_iter().collect();
        assert_eq!(outline(&square).len(), 12);
    }

    #[test]
    fn each_tool_makes_its_edit() {
        let tiles = vec![(1, 1)];
        let mut b = Brush {
            tool: Tool::Terrain(Terrain::Mountain),
            ..Brush::default()
        };
        assert_eq!(
            b.op(tiles.clone()),
            Op::Terrain {
                tiles: tiles.clone(),
                terrain: Terrain::Mountain
            }
        );
        b.tool = Tool::Ore;
        b.ore = 777;
        assert_eq!(
            b.op(tiles.clone()),
            Op::Ore {
                tiles: tiles.clone(),
                amount: 777
            }
        );
        b.tool = Tool::ClearOre;
        assert_eq!(b.op(tiles.clone()), Op::Ore { tiles, amount: 0 });
        assert_eq!(TOOLS.len(), TOOL_KEYS.len());
    }

    fn held(tile: (i32, i32)) -> Press {
        Press {
            started: false,
            held: true,
            tile: Some(tile),
        }
    }

    #[test]
    fn a_stroke_paints_along_the_drag_and_is_one_undo_step() {
        let mut ed = editor();
        let start = ed.data().clone();
        ed.brush = Brush {
            tool: Tool::Terrain(Terrain::Dunes),
            radius: 0,
            ore: 600,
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
                tile: None,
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

    #[test]
    fn the_paint_system_follows_the_button_the_cursor_and_the_panel() {
        use crate::picking::{Pick, TerrainHit};
        let mut app = App::new();
        let mut ed = editor();
        ed.brush = Brush {
            tool: Tool::Terrain(Terrain::Mountain),
            radius: 0,
            ore: 600,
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
        let radius = app.world().resource::<Editor>().brush.radius;
        press(&mut app, KeyCode::BracketRight);
        assert_eq!(app.world().resource::<Editor>().brush.radius, radius + 1);
        press(&mut app, KeyCode::BracketLeft);
        press(&mut app, KeyCode::BracketLeft);
        assert_eq!(app.world().resource::<Editor>().brush.radius, radius - 1);
    }
}
