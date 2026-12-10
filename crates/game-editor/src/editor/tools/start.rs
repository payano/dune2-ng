//! The Start tool (M4-10): a click places a start position where a construction yard fits
//! ([`start_fits`]), up to [`MAX_STARTS`]; a drag that begins on a start moves it, a right
//! click takes it away (with what is placed for its player).

use game_core::{PlayerId, World};
use game_data::map_file::MAX_STARTS;
use game_setup::START_BUILDING;

use crate::editor::edit::Op;
use crate::editor::fit_error::StartSpotError;
use crate::editor::{Editor, Status};

/// A click of the Start tool at `tile`: the left button picks up the start there for the drag
/// to move, or else places a new one if a yard fits ([`start_fits`]); the right button takes
/// away the start there.
pub(super) fn click_start(editor: &mut Editor, tile: (i32, i32), right: bool) {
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
pub(super) fn move_start(editor: &mut Editor, i: usize, tile: (i32, i32)) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::tests::editor;
    use crate::editor::tools::tests::{held, pressed, released, right};
    use crate::editor::tools::{Tool, stroke};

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
