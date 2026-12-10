//! What the tools draw on the ground under the cursor: the brush outline, the Ramp tool's
//! ghost, the yard a start would get and the piece the Place tool would put down; and the
//! drawing helpers the live checks share ([`outline`], [`draw_edges`]).

use std::collections::BTreeSet;

use bevy::prelude::*;
use game_client::hud::HudHover;
use game_client::picking::Pointer;
use game_client::sim::Sim;
use game_client::terrain::{self};
use game_core::World;
use game_data::map_file::{MAX_STARTS, Placed};

use super::Tool;
use super::input::hovered;
use super::place::{Piece, PlacedRef, building_size, fits_on, piece_at, placed_under};
use super::ramp::{ramp_at, ramp_under};
use super::start::{start_fits, start_under, yard_at};
use crate::editor::Editor;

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
    use crate::editor::tools::brush::Brush;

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
        let square: BTreeSet<_> = Brush {
            radius: 1,
            ..Brush::default()
        }
        .tiles((0, 0))
        .into_iter()
        .collect();
        assert_eq!(outline(&square).len(), 12);
    }
}
