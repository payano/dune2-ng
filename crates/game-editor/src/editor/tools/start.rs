//! The Start tool (M4-10): a click places a start position, up to [`MAX_STARTS`], on sand too
//! (#60): it lays a rock pad under the construction yard where the ground is not bare rock
//! ([`start_spot`]), then the rock its base needs to build on, as a generated map's cramped
//! bases get it ([`game_setup::room_to_build`]), then its standard base as placed pieces
//! (#64: yard, refinery and starting group, [`game_setup::standard_bases`]), which the Place
//! tool moves, removes and replaces. A drag that begins on a start moves it with every piece
//! of its player (onto flat rock only, so a drag leaves no trail of rock, and only where every
//! piece fits); a right click takes it away (with what is placed for its player).

use game_core::{Footprint, PlaceError, PlayerId, Terrain, World};
use game_data::map_file::{MAX_STARTS, Placed};
use game_setup::{PieceProblem, START_BUILDING};

use crate::editor::edit::Op;
use crate::editor::fit_error::StartSpotError;
use crate::editor::{Editor, Status};

/// A click of the Start tool at `tile`: the left button picks up the start there for the drag
/// to move, or else places a new one with its rock pad ([`start_spot`]), room to build and
/// standard base; the right button takes away the start there.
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
    let spot = match start_spot(&editor.world(), &starts, tile) {
        Ok(spot) => spot,
        Err(why) => {
            editor.status = Status::error(format!("no start here: {why}"));
            return;
        }
    };
    // The pad, the start, the rock for its base and the base are one undo step: the click's
    // stroke.
    let laid_pad = !spot.pad.is_empty();
    if laid_pad {
        editor.doc.apply(Op::Terrain {
            tiles: spot.pad,
            terrain: Terrain::Rock,
        });
    }
    starts.push(spot.at);
    let player = starts.len();
    editor.stroke.as_mut().expect("a stroke is open").start = Some(player - 1);
    editor.doc.apply(Op::Starts(starts));
    let room = game_setup::room_to_build(editor.data(), player - 1, editor.seed(), &editor.rules);
    let laid_room = !room.is_empty();
    if laid_room {
        editor.doc.apply(Op::Terrain {
            tiles: room,
            terrain: Terrain::Rock,
        });
    }
    let based =
        game_setup::standard_bases(editor.data(), &[player - 1], editor.seed, &editor.rules);
    editor.doc.apply(Op::Buildings(based.buildings));
    editor.doc.apply(Op::Units(based.units));
    editor.status = Status::ok(match (laid_pad, laid_room) {
        (false, false) => format!("player {player}'s start"),
        (true, false) => format!("player {player}'s start, on a rock pad laid for its yard"),
        (_, true) => format!("player {player}'s start, with rock laid for its base to build on"),
    });
}

/// Where a click of the Start tool puts a new start, and the ground it lays for its yard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartSpot {
    /// The start: the tile clicked, moved in from the map's edge as far as its yard needs.
    pub at: (i32, i32),
    /// The yard's tiles that are not bare rock (sand, dunes, mountain, or ore on them): the
    /// click paints them rock, which clears their ore.
    pub pad: Vec<(i32, i32)>,
}

/// Where a new start clicked at `tile` goes on `world`'s map among `starts`: its yard is moved
/// in from the map's edge, and the yard's tiles that are not bare rock make the rock pad laid
/// under it. Refused only for what a pad cannot fix: another start's yard, a ramp or slope, a
/// building or units in the way.
///
/// # Errors
/// Why no start can go there, for the status line.
pub fn start_spot(
    world: &World,
    starts: &[(i32, i32)],
    tile: (i32, i32),
) -> Result<StartSpot, StartSpotError> {
    let Some(Footprint { size: (w, h), .. }) = yard_at(world, tile) else {
        return Err(StartSpotError::NoYardType);
    };
    let map = world.map();
    if w > map.width() || h > map.height() {
        return Err(StartSpotError::DoesNotFit(PlaceError::OutOfBounds));
    }
    // The yard reaches w / 2 tiles west of its start and the rest of its width east.
    let at = (
        tile.0.clamp(w / 2, map.width() - (w - w / 2)),
        tile.1.clamp(h / 2, map.height() - (h - h / 2)),
    );
    let ground = match start_fits(world, starts, None, at) {
        Ok(()) => {
            return Ok(StartSpot {
                at,
                pad: Vec::new(),
            });
        }
        Err(StartSpotError::DoesNotFit(PlaceError::NotBuildable | PlaceError::Ore)) => {
            yard_tiles(world, at)
        }
        Err(why) => return Err(why),
    };
    // Terrain and ore came first in the game's check: what it did not get to, checked here.
    for &(x, y) in &ground {
        if map.slope(x, y) != Some(0) {
            return Err(StartSpotError::NotFlat);
        }
        if map.is_blocked(x, y) {
            return Err(StartSpotError::DoesNotFit(PlaceError::Building));
        }
    }
    if world.units().iter().any(|u| ground.contains(&u.pos.tile())) {
        return Err(StartSpotError::DoesNotFit(PlaceError::Unit));
    }
    let pad = ground
        .into_iter()
        .filter(|&(x, y)| {
            map.get(x, y)
                .is_some_and(|t| t.terrain != Terrain::Rock || t.ore > 0)
        })
        .collect();
    Ok(StartSpot { at, pad })
}

/// The tiles of the yard centred on `at`, row by row; none if the rules have no yard.
fn yard_tiles(world: &World, at: (i32, i32)) -> Vec<(i32, i32)> {
    yard_at(world, at).map_or_else(Vec::new, |yard| yard.tiles().collect())
}

/// Moves start `i` to `tile`, with every building and unit of its player by the same step, if
/// a yard fits there ([`start_fits`]) and every piece fits where it lands among the other
/// players' ([`pieces_moved`]); otherwise it stays.
pub(super) fn move_start(editor: &mut Editor, i: usize, tile: (i32, i32)) {
    let mut starts = editor.data().starts.clone();
    if i >= starts.len()
        || starts[i] == tile
        || start_fits(placer(editor), &starts, Some(i), tile).is_err()
    {
        return;
    }
    let by = (tile.0 - starts[i].0, tile.1 - starts[i].1);
    let Ok((buildings, units)) = pieces_moved(editor, i, by) else {
        return;
    };
    starts[i] = tile;
    editor.doc.apply(Op::Starts(starts));
    editor.doc.apply(Op::Buildings(buildings));
    editor.doc.apply(Op::Units(units));
}

/// The map's buildings and units with those of start `i`'s player moved `by` tiles, each
/// where it was in its list.
///
/// # Errors
/// The first moved piece that does not fit where it lands, among the other players' pieces
/// and those moved before it.
fn pieces_moved(
    editor: &Editor,
    i: usize,
    by: (i32, i32),
) -> Result<(Vec<Placed>, Vec<Placed>), PieceProblem> {
    let data = editor.data();
    let owned = |p: &Placed| usize::from(p.player) == i;
    let shift = |p: &Placed| {
        if owned(p) {
            Placed {
                at: (p.at.0 + by.0, p.at.1 + by.1),
                ..p.clone()
            }
        } else {
            p.clone()
        }
    };
    let buildings: Vec<Placed> = data.buildings.iter().map(shift).collect();
    let units: Vec<Placed> = data.units.iter().map(shift).collect();
    let mut others = data.clone();
    others.buildings.retain(|p| !owned(p));
    others.units.retain(|p| !owned(p));
    let mut world = game_setup::editor_world(&others, editor.seed, &editor.rules);
    for building in buildings.iter().filter(|p| owned(p)) {
        let kind = game_setup::check_placed_building(&world, building)?;
        world
            .spawn_building(PlayerId(building.player), kind, building.at)
            .map_err(PieceProblem::DoesNotFit)?;
    }
    for unit in units.iter().filter(|p| owned(p)) {
        game_setup::check_placed_unit(&world, unit)?;
    }
    Ok((buildings, units))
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

/// The footprint of the construction yard centred on start `at`, as a game puts
/// it; `None` if the rules have no yard.
pub fn yard_at(world: &World, at: (i32, i32)) -> Option<Footprint> {
    let kind = world.rules().building_kind(START_BUILDING)?;
    let ty = world.rules().building(kind)?;
    let (w, h) = (ty.width, ty.height);
    Some(Footprint::new((at.0 - w / 2, at.1 - h / 2), (w, h)))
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
    let Some(Footprint {
        origin,
        size: (w, h),
    }) = yard_at(world, tile)
    else {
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
        Ok(()) | Err(PlaceError::TooFar) => Ok(()),
        Err(error) => Err(StartSpotError::DoesNotFit(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;
    use crate::editor::edit::Op;
    use crate::editor::edit::tests::{block, ramp_east};
    use crate::editor::tests::editor;
    use crate::editor::tools::tests::{held, pressed, released, right};
    use crate::editor::tools::{Tool, stroke};
    use game_core::{Map, Relief};
    use game_data::map_file::MapData;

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
        // A click beside a start.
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

        // With its standard base, as placed pieces.
        let of = |ed: &Editor, player: u8| -> Vec<Placed> {
            let data = ed.data();
            (data.buildings.iter().chain(&data.units))
                .filter(|p| p.player == player)
                .cloned()
                .collect()
        };
        let base = of(&ed, 2);
        assert_eq!(base.len(), 2 + game_setup::GROUP.len());
        assert!(base.contains(&Placed::new(2, START_BUILDING, (20, 15))));

        // A drag that begins on it moves it with its pieces; where they do not all fit (its
        // refinery off the pad, or over sand) it stays where it last fitted.
        stroke(&mut ed, pressed((22, 17)));
        stroke(&mut ed, held((22, 18)));
        stroke(&mut ed, held((22, 22)));
        stroke(&mut ed, held((40, 5)));
        stroke(&mut ed, released());
        assert_eq!(ed.data().starts[2], (22, 18));
        let moved: Vec<Placed> = (base.iter())
            .map(|p| Placed::new(2, p.kind.clone(), (p.at.0 + 1, p.at.1 + 2)))
            .collect();
        assert_eq!(of(&ed, 2), moved);
        // The whole drag is one undo step.
        ed.doc.undo();
        assert_eq!(ed.data().starts[2], (21, 16));
        assert_eq!(of(&ed, 2), base);
        ed.doc.undo();
        assert_eq!(ed.data().starts, first);
        assert!(of(&ed, 2).is_empty());
        ed.doc.redo();
        ed.doc.redo();
        assert_eq!(ed.data().starts[2], (22, 18));

        // A right click on a start takes it away; the others move up.
        stroke(&mut ed, right(pressed((16, 17))));
        stroke(&mut ed, released());
        assert_eq!(ed.data().starts, [(47, 47), (22, 18)]);

        // Four at most.
        for at in [(10, 10), (40, 5)] {
            stroke(&mut ed, pressed(at));
            stroke(&mut ed, released());
        }
        assert_eq!(ed.data().starts.len(), 4, "{:?}", ed.status);
        stroke(&mut ed, pressed((20, 10)));
        stroke(&mut ed, released());
        assert!(ed.status.text.contains("at most 4"), "{:?}", ed.status);
        assert_eq!(ed.data().starts.len(), 4);
    }

    /// The editor on a blank 64×64 sand map, with the Start tool.
    fn blank() -> Editor {
        let mut ed = editor();
        let map = MapData::new(Map::new(64, 64), Relief::flat(64, 64), Vec::new());
        ed.replace_map(map);
        ed.brush.tool = Tool::Start;
        ed
    }

    fn click(ed: &mut Editor, at: (i32, i32)) {
        stroke(ed, pressed(at));
        stroke(ed, released());
    }

    fn terrain(ed: &Editor, at: (i32, i32)) -> Terrain {
        ed.data().map.get(at.0, at.1).expect("on the map").terrain
    }

    #[test]
    fn a_click_on_sand_lays_rock_for_the_start_and_its_base() {
        let mut ed = blank();
        let undos = ed.doc.undo_count();
        click(&mut ed, (10, 20));
        assert_eq!(ed.data().starts, [(10, 20)], "{:?}", ed.status);
        assert!(ed.status.text.contains("rock laid"), "{:?}", ed.status);
        // Rock under the yard and around it to build on; the far side of the map stays sand.
        for (x, y) in (8..=12).flat_map(|x| (18..=22).map(move |y| (x, y))) {
            assert_eq!(terrain(&ed, (x, y)), Terrain::Rock, "({x}, {y})");
        }
        assert_eq!(terrain(&ed, (40, 40)), Terrain::Sand);
        // Pad, start and room are one undo step.
        assert_eq!(ed.doc.undo_count(), undos + 1);
        ed.doc.undo();
        assert!(ed.data().starts.is_empty());
        assert_eq!(terrain(&ed, (10, 20)), Terrain::Sand);
        assert_eq!(terrain(&ed, (12, 20)), Terrain::Sand);
    }

    #[test]
    fn two_starts_clicked_on_sand_beside_ore_make_a_map_that_plays() {
        let mut ed = blank();
        for field in [(14, 30), (49, 33)] {
            let tiles = (-3..=3)
                .flat_map(|dx| (-3..=3).map(move |dy| (field.0 + dx, field.1 + dy)))
                .collect();
            ed.doc.apply(Op::Ore { tiles, amount: 600 });
        }
        click(&mut ed, (14, 46));
        click(&mut ed, (49, 17));
        assert_eq!(ed.data().starts, [(14, 46), (49, 17)], "{:?}", ed.status);
        let found = game_setup::check::check(ed.data(), ed.seed(), &ed.rules);
        assert!(found.clean(), "{found:#?}");
    }

    #[test]
    fn a_click_by_the_edge_moves_the_start_in_and_the_pad_clears_ore() {
        let mut ed = blank();
        ed.doc.apply(Op::Ore {
            tiles: vec![(62, 62)],
            amount: 100,
        });
        click(&mut ed, (0, 0));
        click(&mut ed, (63, 63));
        assert_eq!(ed.data().starts, [(1, 1), (62, 62)], "{:?}", ed.status);
        let ore = ed.data().map.get(62, 62).expect("on the map").ore;
        assert_eq!(ore, 0);
        assert_eq!(terrain(&ed, (63, 63)), Terrain::Rock);
    }

    #[test]
    fn a_pad_does_not_go_over_a_slope_or_a_building() {
        let ed = editor();
        let world = ed.world();
        let starts = &ed.data().starts;
        // Bare rock needs no pad; sand does.
        let spot = start_spot(&world, starts, (21, 16)).expect("fits");
        assert!(spot.pad.is_empty());
        assert_eq!(
            start_spot(&world, starts, (40, 5)).expect("fits").pad.len(),
            9
        );
        // Another start's yard is in the way.
        assert_eq!(
            start_spot(&world, starts, (17, 16)),
            Err(StartSpotError::TooClose(0))
        );
        // A ramp is a slope, which a pad cannot level.
        let mut ramp = blank();
        ramp.doc.apply(Op::Levels(block((20, 30), (2, 12), 1)));
        ramp.doc.apply(Op::Ramps(vec![ramp_east()]));
        let top = ramp_east().top;
        let world = ramp.world();
        assert_ne!(world.map().slope(top.0 + 1, top.1), Some(0));
        assert_eq!(
            start_spot(&world, &[], (top.0 + 1, top.1)),
            Err(StartSpotError::NotFlat)
        );
        // A building half on sand: the pad would go under it. (The starts are left out, so
        // only the yard standing at (10, 20) is in the way.)
        let mut ed = blank();
        click(&mut ed, (10, 20));
        let world = ed.world();
        assert_eq!(
            start_spot(&world, &[], (12, 20)),
            Err(StartSpotError::DoesNotFit(PlaceError::Building))
        );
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
        assert_eq!(
            yard_at(&world, (10, 10)),
            Some(Footprint::new((9, 9), (3, 3)))
        );
        assert_eq!(start_under(starts, (17, 15)), Some(0));
        assert_eq!(start_under(starts, (18, 16)), None);
    }
}
