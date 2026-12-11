//! The Ramp tool (M4-09): a click puts a ramp down the cliff under the cursor ([`ramp_at`]),
//! a right click takes away the ramp there ([`ramp_under`]).

use game_core::map::relief::{DOWNHILL, RampProblem};
use game_core::{Ramp, Relief};

use crate::editor::edit::Op;
use crate::editor::{Editor, Status};

/// A click of the Ramp tool at `tile`: the left button places the ramp [`ramp_at`] shows if
/// it fits, the right takes away the ramp under the cursor.
pub(super) fn click_ramp(editor: &mut Editor, tile: (i32, i32), right: bool) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::edit;
    use crate::editor::tests::editor;
    use crate::editor::tools::tests::{held, pressed};
    use crate::editor::tools::{Press, Tool, stroke};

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
}
