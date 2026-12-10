//! The Place tool (M4-11): places the building or unit picked in the panel for the player
//! picked. A click puts a building centred on the cursor, a unit on the tile, where it fits
//! ([`piece_fits`], the game's own rules); a drag that begins on a placed piece moves it, a
//! right click takes it away.

use game_core::World;
use game_data::map_file::Placed;
use game_setup::PieceProblem;

use super::brush::Brush;
use crate::editor::edit::Op;
use crate::editor::fit_error::PieceError;
use crate::editor::{Editor, Status};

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
pub(super) fn click_piece(editor: &mut Editor, tile: (i32, i32), right: bool) {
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
pub(super) fn move_piece(editor: &mut Editor, which: PlacedRef, tile: (i32, i32)) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;
    use crate::editor::edit::Op;
    use crate::editor::tests::editor;
    use crate::editor::tools::tests::{held, pressed, released, right};
    use crate::editor::tools::{Tool, stroke};
    use game_setup::{START_BUILDING, START_REFINERY};

    /// The yards of a new map's standard bases: what is placed on it but its refineries and
    /// units.
    fn yards(ed: &Editor) -> Vec<Placed> {
        (ed.data().buildings.iter())
            .filter(|b| b.kind == START_BUILDING)
            .cloned()
            .collect()
    }

    fn click(ed: &mut Editor, at: (i32, i32)) {
        stroke(ed, pressed(at));
        stroke(ed, released());
    }

    fn right_click(ed: &mut Editor, at: (i32, i32)) {
        stroke(ed, right(pressed(at)));
        stroke(ed, released());
    }

    #[test]
    fn the_place_tool_places_moves_and_removes_pieces() {
        let mut ed = editor();
        // Only the yards of the standard bases, to place among.
        let yards = yards(&ed);
        ed.doc.apply(Op::Buildings(yards.clone()));
        ed.doc.apply(Op::Units(Vec::new()));
        let undos = ed.doc.undo_count();
        let rules = ed.rules.clone();
        let index = |name: &str| rules.buildings.iter().position(|b| b.name == name).unwrap();
        ed.brush.tool = Tool::Place;
        ed.brush.piece = Piece::Building(index("power_plant"));
        ed.brush.owner = 0;

        // Over the yard, on sand, for a player without a start: refused, nothing changes.
        for (at, why) in [((18, 18), "does not fit"), ((40, 5), "needs flat rock")] {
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
        assert_eq!(ed.doc.undo_count(), undos);
        let added = |ed: &Editor| -> Vec<Placed> {
            (ed.data().buildings.iter())
                .filter(|b| !yards.contains(b))
                .cloned()
                .collect()
        };

        // A power plant (2×2) centred on the cursor: its north-west tile one up and left.
        ed.brush.owner = 0;
        stroke(&mut ed, pressed((20, 12)));
        stroke(&mut ed, released());
        assert_eq!(added(&ed), [Placed::new(0, "power_plant", (19, 11))]);
        // A tank of player 2 beside its yard.
        ed.brush.piece = Piece::Unit(rules.unit_kind("tank").unwrap().0.into());
        ed.brush.owner = 1;
        stroke(&mut ed, pressed((44, 47)));
        stroke(&mut ed, released());
        assert_eq!(ed.data().units, [Placed::new(1, "tank", (44, 47))]);

        // A drag that begins on the plant moves it, staying where it last fitted; one step.
        let steps = ed.doc.undo_count();
        stroke(&mut ed, pressed((19, 11)));
        stroke(&mut ed, held((21, 13)));
        stroke(&mut ed, held((16, 16)));
        stroke(&mut ed, released());
        assert_eq!(added(&ed), [Placed::new(0, "power_plant", (20, 12))]);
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
        assert_eq!(ed.data().buildings, yards);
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
    fn a_starts_base_is_changed_and_removed_like_any_piece() {
        // #64: the yard, refinery and starting group of a standard base are placed pieces.
        let mut ed = editor();
        ed.brush.tool = Tool::Place;
        let undos = ed.doc.undo_count();
        let of = |ed: &Editor, kind: &str| -> Vec<Placed> {
            let data = ed.data();
            (data.buildings.iter().chain(&data.units))
                .filter(|p| p.player == 0 && p.kind == kind)
                .cloned()
                .collect()
        };
        let refinery = of(&ed, START_REFINERY)[0].clone();
        let harvester = of(&ed, "harvester")[0].clone();

        // A right click on the yard, the refinery and a harvester takes each away.
        right_click(&mut ed, (16, 16));
        assert!(of(&ed, START_BUILDING).is_empty(), "{:?}", ed.status);
        right_click(&mut ed, refinery.at);
        assert!(of(&ed, START_REFINERY).is_empty(), "{:?}", ed.status);
        right_click(&mut ed, harvester.at);
        assert_eq!(of(&ed, "harvester").len(), 1, "{:?}", ed.status);

        // Another building in the yard's place: the main building changed.
        let rules = ed.rules.clone();
        let factory = rules.buildings.iter().position(|b| b.name == "factory");
        ed.brush.piece = Piece::Building(factory.expect("a factory"));
        ed.brush.owner = 0;
        click(&mut ed, (16, 16));
        assert!(!ed.status.error, "{:?}", ed.status);
        assert_eq!(of(&ed, "factory").len(), 1);
        // The map plays with that base.
        let world = game_setup::start_on_map(ed.data(), ed.seed(), &ed.rules)
            .expect("plays")
            .world;
        let names: Vec<&str> = (world.buildings().iter())
            .filter(|b| b.owner.0 == 0)
            .map(|b| rules.building(b.kind).unwrap().name.as_str())
            .collect();
        assert_eq!(names, ["factory"]);

        // Each was an undo step of its own; undone, the standard base is back.
        assert_eq!(ed.doc.undo_count(), undos + 4);
        for _ in 0..4 {
            ed.doc.undo();
        }
        assert_eq!(of(&ed, START_BUILDING).len(), 1);
        assert_eq!(of(&ed, START_REFINERY), [refinery]);
        assert_eq!(of(&ed, "harvester").len(), 2);
    }
}
