//! The editor's toolbox (M4-07, M4-09): the tools that paint the map, the brush, strokes with
//! the mouse and the brush outline (or the ramp's ghost) under the cursor.
//!
//! The brush maths is plain data ([`Brush::tiles`], [`line()`], [`outline`]) and a stroke is
//! [`stroke`], one call per frame with what the mouse did, so both are tested without a
//! window. Every tile a stroke paints goes through [`Doc::apply`](super::edit::Doc::apply)
//! as an [`Op`]; a stroke is one undo step.
//!
//! Heights are levels and ramps, as the map file stores them. The Height tool raises the
//! tiles a left drag touches by one level and a right drag lowers them, each tile at most once
//! per stroke; with Shift the drag flattens them to the level where it began. The Ramp tool
//! puts a ramp down the cliff clicked ([`ramp_at`]) and a right click takes away the ramp
//! under the cursor.
//!
//! The Start tool (M4-10) places a start position with a click where a construction yard
//! fits ([`start_fits`]), up to [`MAX_STARTS`]; a drag that begins on a start moves it, a
//! right click takes it away (with what is placed for its player).
//!
//! The Place tool (M4-11) places the building or unit picked in the panel for the player
//! picked: a click puts a building centred on the cursor, a unit on the tile, where it fits
//! ([`piece_fits`], the game's own rules); a drag that begins on a placed piece moves it, a
//! right click takes it away.

use std::collections::BTreeSet;

use bevy::prelude::*;
use game_core::relief::{DOWNHILL, MAX_LEVEL, RampProblem};
use game_core::{PlayerId, Ramp, Relief, Terrain, World};
use game_data::map_file::{MAX_STARTS, Placed};

use super::edit::Op;
use super::fit_error::{PieceError, StartSpotError};
use super::{Editor, Status};
use game_client::hud::HudHover;
use game_client::picking::Pointer;
use game_client::sim::Sim;
use game_client::terrain::{self};
use game_setup::{PieceProblem, START_BUILDING};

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

/// The largest brush radius, in tiles.
pub const MAX_RADIUS: i32 = 12;

/// The ore amounts the Ore tool offers, per tile. The generator's fields hold 300 at the rim
/// to 900 in the middle; 300 ore shows as one crystal cluster, up to three.
pub const ORE_RANGE: std::ops::RangeInclusive<u16> = 50..=1500;

/// What the Place tool places: a building or unit type, by its index in the rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Piece {
    Building(usize),
    Unit(usize),
}

impl Piece {
    /// Its type's name in `rules`, if the rules have it.
    pub fn name(self, rules: &game_core::Rules) -> Option<&str> {
        match self {
            Piece::Building(i) => rules.buildings.get(i).map(|b| b.name.as_str()),
            Piece::Unit(i) => rules.units.get(i).map(|u| u.name.as_str()),
        }
    }
}

/// A piece the map places: its index in the map's buildings or units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacedRef {
    Building(usize),
    Unit(usize),
}

/// The tool in hand and how it paints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Brush {
    pub tool: Tool,
    /// 0 paints one tile; `r` a round patch `2r + 1` tiles across.
    pub radius: i32,
    /// What the Ore tool puts on each tile.
    pub ore: u16,
    /// What the Place tool places.
    pub piece: Piece,
    /// The player the Place tool places for.
    pub owner: u8,
}

impl Default for Brush {
    fn default() -> Brush {
        Brush {
            tool: Tool::Terrain(Terrain::Sand),
            radius: 2,
            ore: 600,
            piece: Piece::Unit(0),
            owner: 0,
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

    /// The edit painting `tiles` makes; `None` for the height and ramp tools, which work
    /// differently ([`stroke`]).
    pub fn op(&self, tiles: Vec<(i32, i32)>) -> Option<Op> {
        match self.tool {
            Tool::Terrain(terrain) => Some(Op::Terrain { tiles, terrain }),
            Tool::Ore => Some(Op::Ore {
                tiles,
                amount: self.ore,
            }),
            Tool::ClearOre => Some(Op::Ore { tiles, amount: 0 }),
            Tool::Height | Tool::Ramp | Tool::Start | Tool::Place => None,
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

/// A tile side, as its two corners (corner `(x, y)` is the top left of tile `(x, y)`).
pub type Edge = ((i32, i32), (i32, i32));

/// The border of a set of tiles: the tile sides with a tile of the set on one side only, as
/// pairs of corners (corner `(x, y)` is the top left of tile `(x, y)`).
pub fn outline(tiles: &BTreeSet<(i32, i32)>) -> Vec<Edge> {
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
            super::generator::cancel(editor);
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
                Tool::Ramp => click_ramp(editor, tile, press.right),
                Tool::Start => click_start(editor, tile, press.right),
                Tool::Place => click_piece(editor, tile, press.right),
                _ => {}
            }
            if !tool.brushes() {
                return;
            }
            editor.brush.tiles(tile)
        }
        Some(s) if s.last != tile && tool == Tool::Start => {
            if let Some(start) = s.start {
                move_start(editor, start, tile);
            }
            editor.stroke.as_mut().expect("a stroke is open").last = tile;
            return;
        }
        Some(s) if s.last != tile && tool == Tool::Place => {
            if let Some(piece) = s.piece {
                move_piece(editor, piece, tile);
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

/// A click of the Ramp tool at `tile`: the left button places the ramp [`ramp_at`] shows if
/// it fits, the right takes away the ramp under the cursor.
fn click_ramp(editor: &mut Editor, tile: (i32, i32), right: bool) {
    let relief = &editor.data().relief;
    let mut ramps = relief.ramps().to_vec();
    if right {
        match ramp_under(relief, tile) {
            Some(i) => {
                ramps.remove(i);
                editor.doc.apply(Op::Ramps(ramps));
            }
            None => editor.status = Status::error("no ramp here to remove"),
        }
        return;
    }
    let Some((ramp, fits)) = ramp_at(relief, tile) else {
        return;
    };
    match fits {
        Ok(()) => {
            ramps.push(ramp);
            editor.doc.apply(Op::Ramps(ramps));
        }
        Err(problem) => {
            editor.status = Status::error(format!("no ramp fits here: {}", why(problem)));
        }
    }
}

/// A click of the Start tool at `tile`: the left button picks up the start there for the drag
/// to move, or else places a new one if a yard fits ([`start_fits`]); the right button takes
/// away the start there.
fn click_start(editor: &mut Editor, tile: (i32, i32), right: bool) {
    let mut starts = editor.data().starts.clone();
    let under = start_under(&starts, tile);
    if right {
        match under {
            Some(i) => {
                editor.doc.apply(Op::RemoveStart(i));
            }
            None => editor.status = Status::error("no start here to remove"),
        }
        return;
    }
    if let Some(i) = under {
        editor.stroke.as_mut().expect("a stroke is open").start = Some(i);
        return;
    }
    if starts.len() >= MAX_STARTS {
        editor.status = Status::error(format!("a map has at most {MAX_STARTS} starts"));
        return;
    }
    // Among the yards and placed buildings too, as the ghost shows it.
    let fits = start_fits(&editor.world(), &starts, None, tile);
    match fits {
        Ok(()) => {
            starts.push(tile);
            editor.stroke.as_mut().expect("a stroke is open").start = Some(starts.len() - 1);
            editor.doc.apply(Op::Starts(starts));
        }
        Err(why) => editor.status = Status::error(format!("no start here: {why}")),
    }
}

/// Moves start `i` to `tile` if a yard fits there ([`start_fits`]); otherwise it stays.
fn move_start(editor: &mut Editor, i: usize, tile: (i32, i32)) {
    let mut starts = editor.data().starts.clone();
    if i >= starts.len() || start_fits(placer(editor), &starts, Some(i), tile).is_err() {
        return;
    }
    starts[i] = tile;
    editor.doc.apply(Op::Starts(starts));
}

/// A world on the edited map for [`start_fits`], made again only when the map has changed.
fn placer(editor: &mut Editor) -> &World {
    let stale = (editor.placer.as_ref()).is_none_or(|world| *world.map() != editor.data().map);
    if stale {
        editor.placer = Some(editor.bare_world());
    }
    editor.placer.as_ref().expect("just made")
}

/// The placed piece at `tile` in `data`: a unit on it first, else a building covering it.
pub fn placed_under(
    data: &game_data::MapData,
    rules: &game_core::Rules,
    tile: (i32, i32),
) -> Option<PlacedRef> {
    if let Some(i) = data.units.iter().position(|u| u.at == tile) {
        return Some(PlacedRef::Unit(i));
    }
    (data.buildings.iter())
        .position(|b| {
            building_size(rules, &b.kind).is_some_and(|(w, h)| {
                (b.at.0..b.at.0 + w).contains(&tile.0) && (b.at.1..b.at.1 + h).contains(&tile.1)
            })
        })
        .map(PlacedRef::Building)
}

/// The footprint size of the building type named `kind`.
pub fn building_size(rules: &game_core::Rules, kind: &str) -> Option<(i32, i32)> {
    let ty = rules.building(rules.building_kind(kind)?)?;
    Some((ty.width, ty.height))
}

/// The piece the Place tool would put down with the cursor on `tile`: a building centred on
/// it, a unit on it.
pub fn piece_at(brush: &Brush, rules: &game_core::Rules, tile: (i32, i32)) -> Option<Placed> {
    let name = brush.piece.name(rules)?;
    let at = match brush.piece {
        Piece::Building(_) => {
            let (w, h) = building_size(rules, name)?;
            (tile.0 - w / 2, tile.1 - h / 2)
        }
        Piece::Unit(_) => tile,
    };
    Some(Placed::new(brush.owner, name, at))
}

/// Whether `piece` (a building, or else a unit) fits on the edited map among what is there
/// already (start yards, placed buildings and units), leaving out `moving`, the piece it
/// replaces.
///
/// # Errors
/// Why it does not fit, for the status line.
pub fn piece_fits(
    editor: &Editor,
    piece: &Placed,
    building: bool,
    moving: Option<PlacedRef>,
) -> Result<(), PieceError> {
    let data = editor.data();
    if usize::from(piece.player) >= data.starts.len() {
        return Err(PieceError::NoStart(piece.player));
    }
    let mut others = data.clone();
    match moving {
        Some(PlacedRef::Building(i)) if i < others.buildings.len() => {
            others.buildings.remove(i);
        }
        Some(PlacedRef::Unit(i)) if i < others.units.len() => {
            others.units.remove(i);
        }
        _ => {}
    }
    let world = game_setup::editor_world(&others, editor.seed, &editor.rules);
    fits_on(&world, piece, building).map_err(PieceError::Problem)
}

/// Whether `piece` fits on `world` (see [`piece_fits`]).
///
/// # Errors
/// Why not.
pub fn fits_on(world: &World, piece: &Placed, building: bool) -> Result<(), PieceProblem> {
    if building {
        game_setup::check_placed_building(world, piece).map(drop)
    } else {
        game_setup::check_placed_unit(world, piece).map(drop)
    }
}

/// A click of the Place tool at `tile`: the left button picks up the placed piece there for
/// the drag to move, or else places the brush's piece if it fits; the right button takes away
/// the piece there.
fn click_piece(editor: &mut Editor, tile: (i32, i32), right: bool) {
    let under = placed_under(editor.data(), &editor.rules, tile);
    if right {
        let data = editor.data();
        match under {
            Some(PlacedRef::Building(i)) => {
                let mut list = data.buildings.clone();
                list.remove(i);
                editor.doc.apply(Op::Buildings(list));
            }
            Some(PlacedRef::Unit(i)) => {
                let mut list = data.units.clone();
                list.remove(i);
                editor.doc.apply(Op::Units(list));
            }
            None => editor.status = Status::error("nothing placed here to remove"),
        }
        return;
    }
    if under.is_some() {
        editor.stroke.as_mut().expect("a stroke is open").piece = under;
        return;
    }
    let Some(piece) = piece_at(&editor.brush, &editor.rules, tile) else {
        return;
    };
    let building = matches!(editor.brush.piece, Piece::Building(_));
    if let Err(why) = piece_fits(editor, &piece, building, None) {
        editor.status = Status::error(format!("cannot place the {} here: {why}", piece.kind));
        return;
    }
    let data = editor.data();
    let (op, placed) = if building {
        let mut list = data.buildings.clone();
        list.push(piece);
        (
            Op::Buildings(list.clone()),
            PlacedRef::Building(list.len() - 1),
        )
    } else {
        let mut list = data.units.clone();
        list.push(piece);
        (Op::Units(list.clone()), PlacedRef::Unit(list.len() - 1))
    };
    editor.doc.apply(op);
    editor.stroke.as_mut().expect("a stroke is open").piece = Some(placed);
}

/// Moves placed piece `which` so that it is where the Place tool would put it with the cursor
/// on `tile`, if it fits there; otherwise it stays.
fn move_piece(editor: &mut Editor, which: PlacedRef, tile: (i32, i32)) {
    let data = editor.data();
    let (piece, building) = match which {
        PlacedRef::Building(i) => (data.buildings.get(i), true),
        PlacedRef::Unit(i) => (data.units.get(i), false),
    };
    let Some(piece) = piece else {
        return;
    };
    let at = if building {
        let Some((w, h)) = building_size(&editor.rules, &piece.kind) else {
            return;
        };
        (tile.0 - w / 2, tile.1 - h / 2)
    } else {
        tile
    };
    let moved = Placed {
        at,
        ..piece.clone()
    };
    if moved == *piece || piece_fits(editor, &moved, building, Some(which)).is_err() {
        return;
    }
    let data = editor.data();
    let op = match which {
        PlacedRef::Building(i) => {
            let mut list = data.buildings.clone();
            list[i] = moved;
            Op::Buildings(list)
        }
        PlacedRef::Unit(i) => {
            let mut list = data.units.clone();
            list[i] = moved;
            Op::Units(list)
        }
    };
    editor.doc.apply(op);
}

/// The start whose yard would cover `tile` (the nearest, if two would), if any.
pub fn start_under(starts: &[(i32, i32)], tile: (i32, i32)) -> Option<usize> {
    (0..starts.len())
        .filter(|&i| (starts[i].0 - tile.0).abs() <= 1 && (starts[i].1 - tile.1).abs() <= 1)
        .min_by_key(|&i| (starts[i].0 - tile.0).pow(2) + (starts[i].1 - tile.1).pow(2))
}

/// The footprint (origin, size) of the construction yard centred on start `at`, as a game puts
/// it; `None` if the rules have no yard.
pub fn yard_at(world: &World, at: (i32, i32)) -> Option<((i32, i32), (i32, i32))> {
    let kind = world.rules().building_kind(START_BUILDING)?;
    let ty = world.rules().building(kind)?;
    let (w, h) = (ty.width, ty.height);
    Some(((at.0 - w / 2, at.1 - h / 2), (w, h)))
}

/// Whether a start can go on `tile` (start `moving` of `starts` moved there, or a new one): the
/// construction yard centred on it fits on `world`'s map and keeps clear of the other starts'
/// yards. The reason if not.
///
/// # Errors
/// Why the start cannot go there, for the status line.
pub fn start_fits(
    world: &World,
    starts: &[(i32, i32)],
    moving: Option<usize>,
    tile: (i32, i32),
) -> Result<(), StartSpotError> {
    let Some((origin, (w, h))) = yard_at(world, tile) else {
        return Err(StartSpotError::NoYardType);
    };
    let others = (0..starts.len()).filter(|&i| Some(i) != moving);
    for i in others {
        let (x, y) = starts[i];
        if (x - tile.0).abs() < w && (y - tile.1).abs() < h {
            return Err(StartSpotError::TooClose(i));
        }
    }
    let kind = world.rules().building_kind(START_BUILDING).expect("a yard");
    match world.can_place(PlayerId(0), kind, origin) {
        // A first building has no base to be near.
        Ok(()) | Err(game_core::PlaceError::TooFar) => Ok(()),
        Err(error) => Err(StartSpotError::DoesNotFit(error)),
    }
}

/// Why a ramp does not fit, for the status line.
fn why(problem: RampProblem) -> String {
    match problem {
        RampProblem::OffMap(_) => "it would reach off the map".to_owned(),
        RampProblem::Climb(at) => format!(
            "a ramp climbs one level, from flat ground below to a plateau above \
             (tile {at:?} does not fit)"
        ),
        RampProblem::Overlap(_) => "it would overlap another ramp".to_owned(),
    }
}

/// The ramp the Ramp tool shows with the cursor on `tile`, and whether it fits
/// ([`Relief::check_new_ramp`]); `None` off the map.
///
/// The ramp runs down the cliff at the cursor: directions are tried steepest first (the
/// tile behind the cursor highest above the one in front), and for each the cursor on the
/// ramp's top row, then its approach, then its first sloped tile, in the middle lane first. The
/// first that fits wins; if none does, the first tried is shown, refused.
pub fn ramp_at(relief: &Relief, tile: (i32, i32)) -> Option<(Ramp, Result<(), RampProblem>)> {
    let here = i32::from(relief.level(tile.0, tile.1)?);
    let level = |(x, y): (i32, i32)| relief.level(x, y).map_or(here, i32::from);
    let mut downs = DOWNHILL;
    // A stable sort: equal drops keep DOWNHILL's order.
    downs.sort_by_key(|&(dx, dy)| {
        let drop = level((tile.0 - dx, tile.1 - dy)) - level((tile.0 + dx, tile.1 + dy));
        std::cmp::Reverse(drop)
    });
    let candidates = downs.into_iter().flat_map(|(dx, dy)| {
        [0, -1, 1].into_iter().flat_map(move |u| {
            [1, 0, 2].into_iter().map(move |v| {
                let top = (tile.0 - u * dx + v * dy, tile.1 - u * dy - v * dx);
                relief.ramp(top, (dx, dy))
            })
        })
    });
    let mut first = None;
    for ramp in candidates {
        let fits = relief.check_new_ramp(&ramp);
        if fits.is_ok() {
            return Some((ramp, fits));
        }
        first.get_or_insert((ramp, fits));
    }
    first
}

/// The index of the ramp whose footprint holds `tile`, if any.
pub fn ramp_under(relief: &Relief, tile: (i32, i32)) -> Option<usize> {
    (relief.ramps().iter()).position(|ramp| ramp.footprint().any(|t| t == tile))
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
/// The ramp ghost where it fits, and where it does not.
const RAMP_FITS: Color = Color::srgb(0.45, 1.0, 0.4);
const RAMP_REFUSED: Color = Color::srgb(1.0, 0.25, 0.2);
/// The ramp a right click would take away.
const RAMP_REMOVE: Color = Color::srgb(1.0, 0.6, 0.15);
/// How far above the ground the outline floats, in world units.
const OUTLINE_LIFT: f32 = 0.06;
/// Pieces per tile side, so the outline follows slopes.
const OUTLINE_PIECES: usize = 4;

/// The start ghost where a click places a start, and where it cannot.
const START_FITS: Color = Color::srgb(0.45, 1.0, 0.4);
const START_REFUSED: Color = Color::srgb(1.0, 0.25, 0.2);
/// The start a drag would move or a right click take away.
const START_PICKED: Color = Color::srgb(1.0, 0.6, 0.15);

/// Draws the border of `tiles` (on `world`'s map) on the ground, following its slopes.
pub fn draw_outline<G: GizmoConfigGroup>(
    gizmos: &mut Gizmos<G>,
    world: &World,
    tiles: &BTreeSet<(i32, i32)>,
    colour: Color,
) {
    draw_edges(gizmos, world, &outline(tiles), colour);
}

/// Draws tile sides (pairs of corners, as [`outline`] gives them) on the ground of `world`.
pub fn draw_edges<G: GizmoConfigGroup>(
    gizmos: &mut Gizmos<G>,
    world: &World,
    edges: &[Edge],
    colour: Color,
) {
    for &(a, b) in edges {
        let (a, b) = (
            Vec2::new(a.0 as f32, a.1 as f32),
            Vec2::new(b.0 as f32, b.1 as f32),
        );
        let points = (0..=OUTLINE_PIECES).map(|i| {
            let p = a.lerp(b, i as f32 / OUTLINE_PIECES as f32);
            on_ground(world, p)
        });
        gizmos.linestrip(points, colour);
    }
}

/// The point on the ground of `world` at `p` (tile units), lifted a little.
pub fn on_ground(world: &World, p: Vec2) -> Vec3 {
    Vec3::new(p.x, terrain::ground_height(world, p) + OUTLINE_LIFT, p.y)
}

/// The tiles of the footprint `(origin, size)` that lie on `world`'s map.
pub fn footprint_tiles(
    world: &World,
    ((x, y), (w, h)): ((i32, i32), (i32, i32)),
) -> BTreeSet<(i32, i32)> {
    (y..y + h)
        .flat_map(|ty| (x..x + w).map(move |tx| (tx, ty)))
        .filter(|&(tx, ty)| world.map().in_bounds(tx, ty))
        .collect()
}

/// The brush's outline on the ground under the cursor: the border of the tiles it would
/// paint on the map. For the Ramp tool, the ramp a click would place (green where it fits, red
/// where not, with a line down its middle lane) and the ramp under the cursor, which a right
/// click would take away. For the Start tool, the yard of the start a click would place (green
/// or red), or of the start under the cursor, which a drag would move.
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
    let on_map = |tiles: &mut dyn Iterator<Item = (i32, i32)>| -> BTreeSet<(i32, i32)> {
        tiles.filter(|&(x, y)| map.in_bounds(x, y)).collect()
    };
    match editor.brush.tool {
        Tool::Place => {
            draw_place_ghost(&editor, world, at, &mut gizmos);
            return;
        }
        Tool::Start => {
            let starts = &editor.data().starts;
            let moving = editor.stroke.as_ref().and_then(|s| s.start);
            let (centre, colour) = match (moving, start_under(starts, at)) {
                (Some(i), _) | (None, Some(i)) => (starts.get(i).copied(), START_PICKED),
                (None, None) => {
                    let fits =
                        starts.len() < MAX_STARTS && start_fits(world, starts, None, at).is_ok();
                    (Some(at), if fits { START_FITS } else { START_REFUSED })
                }
            };
            if let Some(yard) = centre.and_then(|c| yard_at(world, c)) {
                draw_outline(&mut gizmos, world, &footprint_tiles(world, yard), colour);
            }
            return;
        }
        tool if tool.brushes() => {
            let colour = if editor.stroke.is_some() {
                OUTLINE_PAINTING
            } else {
                OUTLINE
            };
            let tiles = on_map(&mut editor.brush.tiles(at).into_iter());
            draw_outline(&mut gizmos, world, &tiles, colour);
            return;
        }
        _ => {}
    }
    let relief = &editor.data().relief;
    if let Some(i) = ramp_under(relief, at) {
        let tiles = on_map(&mut relief.ramps()[i].lanes());
        draw_outline(&mut gizmos, world, &tiles, RAMP_REMOVE);
    }
    let Some((ramp, fits)) = ramp_at(relief, at) else {
        return;
    };
    let colour = if fits.is_ok() {
        RAMP_FITS
    } else {
        RAMP_REFUSED
    };
    draw_outline(&mut gizmos, world, &on_map(&mut ramp.lanes()), colour);
    // Down the middle lane, from the approach to the foot.
    let centre = |(x, y): (i32, i32)| Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
    let (from, to) = (
        ramp.tile(-1, 1),
        ramp.tile(game_core::relief::RAMP_LENGTH, 1),
    );
    if map.in_bounds(from.0, from.1) && map.in_bounds(to.0, to.1) {
        let points = (0..=12).map(|i| {
            let p = centre(from).lerp(centre(to), i as f32 / 12.0);
            on_ground(world, p)
        });
        gizmos.linestrip(points, colour);
    }
}

/// The tiles a placed piece covers on `world`'s map: a building's footprint, a unit's tile.
fn piece_tiles(world: &World, piece: &Placed, building: bool) -> BTreeSet<(i32, i32)> {
    let size = if building {
        building_size(world.rules(), &piece.kind).unwrap_or((1, 1))
    } else {
        (1, 1)
    };
    footprint_tiles(world, (piece.at, size))
}

/// The Place tool's ghost: the placed piece under the cursor (or being moved), which a drag
/// would move or a right click take away; else the piece a click would place, green where it
/// fits, red where not.
fn draw_place_ghost(
    editor: &Editor,
    world: &World,
    at: (i32, i32),
    gizmos: &mut Gizmos<BrushGizmos>,
) {
    let data = editor.data();
    let moving = editor.stroke.as_ref().and_then(|s| s.piece);
    if let Some(which) = moving.or_else(|| placed_under(data, &editor.rules, at)) {
        let piece = match which {
            PlacedRef::Building(i) => data.buildings.get(i).map(|p| (p, true)),
            PlacedRef::Unit(i) => data.units.get(i).map(|p| (p, false)),
        };
        if let Some((piece, building)) = piece {
            draw_outline(
                gizmos,
                world,
                &piece_tiles(world, piece, building),
                START_PICKED,
            );
        }
        return;
    }
    let Some(piece) = piece_at(&editor.brush, &editor.rules, at) else {
        return;
    };
    let building = matches!(editor.brush.piece, Piece::Building(_));
    // The shown world holds everything placed, so it answers for a new piece.
    let fits =
        usize::from(piece.player) < data.starts.len() && fits_on(world, &piece, building).is_ok();
    let colour = if fits { START_FITS } else { START_REFUSED };
    draw_outline(gizmos, world, &piece_tiles(world, &piece, building), colour);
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
            Some(Op::Terrain {
                tiles: tiles.clone(),
                terrain: Terrain::Mountain
            })
        );
        b.tool = Tool::Ore;
        b.ore = 777;
        assert_eq!(
            b.op(tiles.clone()),
            Some(Op::Ore {
                tiles: tiles.clone(),
                amount: 777
            })
        );
        b.tool = Tool::ClearOre;
        assert_eq!(
            b.op(tiles.clone()),
            Some(Op::Ore {
                tiles: tiles.clone(),
                amount: 0
            })
        );
        b.tool = Tool::Height;
        assert_eq!(b.op(tiles), None);
        assert_eq!(TOOLS.len(), TOOL_KEYS.len());
    }

    fn held(tile: (i32, i32)) -> Press {
        Press {
            held: true,
            tile: Some(tile),
            ..Press::default()
        }
    }

    fn pressed(tile: (i32, i32)) -> Press {
        Press {
            started: true,
            ..held(tile)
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

    /// An editor whose map has a level-1 plateau over x 20..30, y 20..34.
    fn plateau() -> Editor {
        let mut ed = editor();
        let tiles = (20..34)
            .flat_map(|y| (20..30).map(move |x| ((x, y), 1)))
            .collect();
        ed.doc.apply(Op::Levels(tiles));
        ed
    }

    #[test]
    fn a_ramp_goes_down_the_cliff_clicked() {
        let mut ed = plateau();
        ed.brush.tool = Tool::Ramp;
        // On the east cliff, facing east: the cursor's tile is the middle lane's top.
        let (ramp, fits) = ramp_at(&ed.data().relief, (29, 26)).unwrap();
        assert_eq!(fits, Ok(()));
        assert_eq!((ramp.top, ramp.down, ramp.level), ((29, 25), (1, 0), 1));
        stroke(&mut ed, pressed((29, 26)));
        stroke(&mut ed, held((29, 27)));
        stroke(&mut ed, Press::default());
        assert_eq!(ed.data().relief.ramps(), [ramp], "one ramp per click");
        // Both levels are one walkable region now: across the ramp from top to foot.
        let map = &ed.data().map;
        assert!((22..=35).all(|x| map.is_passable(x, 26)));
        edit::check(ed.data()).expect("saves");
        // The south cliff gets one running south.
        let (south, fits) = ramp_at(&ed.data().relief, (25, 33)).unwrap();
        assert_eq!((fits, south.down), (Ok(()), (0, 1)));
        // On flat ground nothing fits: the ghost is refused and a click places nothing.
        let (_, fits) = ramp_at(&ed.data().relief, (45, 45)).unwrap();
        assert!(fits.is_err());
        stroke(&mut ed, pressed((45, 45)));
        stroke(&mut ed, Press::default());
        assert_eq!(ed.data().relief.ramps().len(), 1);
        assert!(
            ed.status.error && ed.status.text.contains("no ramp fits"),
            "{:?}",
            ed.status
        );
        // Right click on the ramp takes it away; undo brings it back.
        stroke(
            &mut ed,
            Press {
                right: true,
                ..pressed((31, 25))
            },
        );
        stroke(&mut ed, Press::default());
        assert!(ed.data().relief.ramps().is_empty());
        assert!(!ed.data().map.is_passable(29, 26));
        ed.doc.undo();
        assert_eq!(ed.data().relief.ramps(), [ramp]);
        assert!(ramp_at(&ed.data().relief, (-1, 0)).is_none());
    }

    #[test]
    fn a_ramp_overlapping_another_is_refused() {
        let mut ed = plateau();
        ed.brush.tool = Tool::Ramp;
        stroke(&mut ed, pressed((29, 26)));
        stroke(&mut ed, Press::default());
        // Right beside it: every place the cursor could take on this cliff overlaps.
        let (_, fits) = ramp_at(&ed.data().relief, (29, 27)).unwrap();
        assert!(fits.is_err(), "{fits:?}");
        let (ramp, fits) = ramp_at(&ed.data().relief, (29, 31)).unwrap();
        assert_eq!(fits, Ok(()), "{ramp:?}");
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

    fn released() -> Press {
        Press::default()
    }

    fn right(press: Press) -> Press {
        Press {
            right: true,
            ..press
        }
    }

    #[test]
    fn the_start_tool_places_moves_and_removes_starts() {
        let mut ed = editor();
        ed.brush.tool = Tool::Start;
        let first = ed.data().starts.clone();
        assert_eq!(first, [(16, 16), (47, 47)]);

        // Right click where there is no start.
        stroke(&mut ed, right(pressed((30, 10))));
        stroke(&mut ed, released());
        assert!(ed.status.text.contains("no start here"), "{:?}", ed.status);
        // A click on sand, where no yard fits, and one beside a start.
        stroke(&mut ed, pressed((40, 5)));
        stroke(&mut ed, released());
        assert!(ed.status.text.contains("does not fit"), "{:?}", ed.status);
        stroke(&mut ed, pressed((18, 16)));
        stroke(&mut ed, released());
        assert!(
            ed.status.text.contains("too close to player 1"),
            "{:?}",
            ed.status
        );
        assert_eq!(ed.data().starts, first);
        assert_eq!(ed.doc.undo_count(), 0);

        // A click on player 1's pad, clear of its yard: a third start.
        stroke(&mut ed, pressed((21, 16)));
        stroke(&mut ed, released());
        assert_eq!(ed.data().starts, [(16, 16), (47, 47), (21, 16)]);

        // A drag that begins on it moves it; over sand it stays where it last fitted.
        stroke(&mut ed, pressed((22, 17)));
        stroke(&mut ed, held((22, 20)));
        stroke(&mut ed, held((22, 22)));
        stroke(&mut ed, held((40, 5)));
        stroke(&mut ed, released());
        assert_eq!(ed.data().starts[2], (22, 22));
        // The whole drag is one undo step.
        ed.doc.undo();
        assert_eq!(ed.data().starts[2], (21, 16));
        ed.doc.undo();
        assert_eq!(ed.data().starts, first);
        ed.doc.redo();
        ed.doc.redo();
        assert_eq!(ed.data().starts[2], (22, 22));

        // A right click on a start takes it away; the others move up.
        stroke(&mut ed, right(pressed((16, 17))));
        stroke(&mut ed, released());
        assert_eq!(ed.data().starts, [(47, 47), (22, 22)]);

        // Four at most.
        for at in [(10, 10), (45, 41)] {
            stroke(&mut ed, pressed(at));
            stroke(&mut ed, released());
        }
        assert_eq!(ed.data().starts.len(), 4, "{:?}", ed.status);
        stroke(&mut ed, pressed((20, 10)));
        stroke(&mut ed, released());
        assert!(ed.status.text.contains("at most 4"), "{:?}", ed.status);
        assert_eq!(ed.data().starts.len(), 4);
    }

    #[test]
    fn the_place_tool_places_moves_and_removes_pieces() {
        let mut ed = editor();
        let rules = ed.rules.clone();
        let index = |name: &str| rules.buildings.iter().position(|b| b.name == name).unwrap();
        ed.brush.tool = Tool::Place;
        ed.brush.piece = Piece::Building(index("power_plant"));
        ed.brush.owner = 0;

        // On the yard, on sand, for a player without a start: refused, nothing changes.
        for (at, why) in [((16, 16), "does not fit"), ((40, 5), "needs flat rock")] {
            stroke(&mut ed, pressed(at));
            stroke(&mut ed, released());
            assert!(ed.status.text.contains(why), "{at:?}: {:?}", ed.status);
        }
        ed.brush.owner = 2;
        stroke(&mut ed, pressed((20, 12)));
        stroke(&mut ed, released());
        assert!(
            ed.status.text.contains("player 3 has no start"),
            "{:?}",
            ed.status
        );
        assert_eq!(ed.doc.undo_count(), 0);

        // A power plant (2×2) centred on the cursor: its north-west tile one up and left.
        ed.brush.owner = 0;
        stroke(&mut ed, pressed((20, 12)));
        stroke(&mut ed, released());
        assert_eq!(
            ed.data().buildings,
            [Placed::new(0, "power_plant", (19, 11))]
        );
        // A tank of player 2 beside its yard.
        ed.brush.piece = Piece::Unit(rules.unit_kind("tank").unwrap().0.into());
        ed.brush.owner = 1;
        stroke(&mut ed, pressed((44, 47)));
        stroke(&mut ed, released());
        assert_eq!(ed.data().units, [Placed::new(1, "tank", (44, 47))]);
        // Not under a building: a click on the yard is refused.
        stroke(&mut ed, pressed((46, 46)));
        stroke(&mut ed, released());
        assert!(
            ed.status.text.contains("not on open ground"),
            "{:?}",
            ed.status
        );
        assert_eq!(ed.data().units.len(), 1);

        // A drag that begins on the plant moves it, staying where it last fitted; one step.
        let steps = ed.doc.undo_count();
        stroke(&mut ed, pressed((19, 11)));
        stroke(&mut ed, held((21, 13)));
        stroke(&mut ed, held((16, 16)));
        stroke(&mut ed, released());
        assert_eq!(
            ed.data().buildings,
            [Placed::new(0, "power_plant", (20, 12))]
        );
        assert_eq!(ed.doc.undo_count(), steps + 1);
        // A unit moves onto open ground only.
        stroke(&mut ed, pressed((44, 47)));
        stroke(&mut ed, held((43, 50)));
        stroke(&mut ed, held((47, 47)));
        stroke(&mut ed, released());
        assert_eq!(ed.data().units, [Placed::new(1, "tank", (43, 50))]);

        // A right click takes away the piece under the cursor.
        stroke(&mut ed, right(pressed((21, 13))));
        stroke(&mut ed, released());
        assert!(ed.data().buildings.is_empty());
        stroke(&mut ed, right(pressed((30, 30))));
        stroke(&mut ed, released());
        assert!(
            ed.status.text.contains("nothing placed here"),
            "{:?}",
            ed.status
        );

        // Taking away player 1's start takes its tank with it.
        ed.brush.tool = Tool::Start;
        stroke(&mut ed, right(pressed((47, 47))));
        stroke(&mut ed, released());
        assert_eq!(ed.data().starts, [(16, 16)]);
        assert!(ed.data().units.is_empty());
        ed.doc.undo();
        assert_eq!(ed.data().units, [Placed::new(1, "tank", (43, 50))]);
    }

    #[test]
    fn a_start_fits_where_its_yard_does() {
        let ed = editor();
        let world = ed.bare_world();
        let starts = &ed.data().starts;
        assert_eq!(start_fits(&world, starts, None, (21, 16)), Ok(()));
        // Its own place, when moved.
        assert_eq!(start_fits(&world, starts, Some(0), (17, 16)), Ok(()));
        assert_eq!(
            start_fits(&world, starts, None, (17, 16)),
            Err(StartSpotError::TooClose(0))
        );
        // Off the map's edge and on sand.
        let does_not_fit = |tile| {
            matches!(
                start_fits(&world, starts, None, tile),
                Err(StartSpotError::DoesNotFit(_))
            )
        };
        assert!(does_not_fit((0, 0)));
        assert!(does_not_fit((40, 5)));
        // The yard is centred on the start.
        assert_eq!(yard_at(&world, (10, 10)), Some(((9, 9), (3, 3))));
        assert_eq!(start_under(starts, (17, 15)), Some(0));
        assert_eq!(start_under(starts, (18, 16)), None);
    }
}
