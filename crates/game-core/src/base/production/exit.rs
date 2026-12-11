//! Where a finished unit rolls out of its producer.

use crate::base::building::Building;
use crate::fx::FxVec;
use crate::map::Map;
use crate::world::Unit;

/// Where a unit finished at `producer` rolls out: among the passable tiles touching the
/// footprint (edge or corner), the one whose centre is nearest to `rally`, or without one to
/// the middle of the footprint's south edge; tiles with no unit on them first, ties to the
/// lower row, then column. `None` if no passable tile touches the footprint.
#[must_use]
pub fn exit_tile(
    map: &Map,
    units: &[Unit],
    producer: &Building,
    rally: Option<FxVec>,
) -> Option<(i32, i32)> {
    let (x0, y0) = producer.origin;
    let (w, h) = producer.size;
    let one = i64::from(crate::fx::Fx::ONE.raw());
    // Target in raw fixed-point units, as i64 so squared distances cannot overflow.
    let (gx, gy) = match rally {
        Some(p) => (i64::from(p.x.raw()), i64::from(p.y.raw())),
        None => (
            i64::from(x0) * one + i64::from(w) * one / 2,
            i64::from(y0 + h) * one,
        ),
    };
    let mut best: Option<((bool, i64), (i32, i32))> = None;
    for y in (y0 - 1)..=(y0 + h) {
        for x in (x0 - 1)..=(x0 + w) {
            let on_ring = x == x0 - 1 || x == x0 + w || y == y0 - 1 || y == y0 + h;
            if !on_ring || !map.is_passable(x, y) {
                continue;
            }
            let occupied = units.iter().any(|u| u.pos.tile() == (x, y));
            let dx = i64::from(x) * one + one / 2 - gx;
            let dy = i64::from(y) * one + one / 2 - gy;
            let key = (occupied, dx * dx + dy * dy);
            if best.is_none_or(|(k, _)| key < k) {
                best = Some((key, (x, y)));
            }
        }
    }
    best.map(|(_, tile)| tile)
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::base::building::BuildingId;
    use crate::base::production::Production;
    use crate::fx::Fx;
    use crate::map::Terrain;
    use crate::rules::PlayerId;
    use crate::rules::{BuildingKind, UnitKind};

    fn producer() -> Building {
        Building {
            id: BuildingId(0),
            owner: PlayerId(0),
            kind: BuildingKind(0),
            origin: (3, 3),
            size: (3, 2),
            production: Production::default(),
            health: 1,
            aim: None,
            cooldown: 0,
        }
    }

    #[test]
    fn units_roll_out_south_or_toward_the_rally_point() {
        let mut map = Map::new(10, 10);
        let b = producer();
        // South side, middle: the footprint spans x 3..6, so x = 4.5 is the middle column.
        assert_eq!(exit_tile(&map, &[], &b, None), Some((4, 5)));
        let rally = |x, y| Some(FxVec::tile_center(x, y));
        assert_eq!(exit_tile(&map, &[], &b, rally(9, 0)), Some((6, 2)));
        assert_eq!(exit_tile(&map, &[], &b, rally(0, 4)), Some((2, 4)));
        // A mountain on the best tile: the next best.
        map.set_terrain(4, 5, Terrain::Mountain);
        let next = exit_tile(&map, &[], &b, None);
        assert!(next == Some((3, 5)) || next == Some((5, 5)), "{next:?}");
        assert_eq!(next, Some((3, 5)), "ties to the lower column");
        // An occupied tile is passed over while a free one exists.
        let unit = Unit {
            id: crate::world::UnitId(0),
            owner: PlayerId(0),
            kind: UnitKind(0),
            pos: FxVec::new(Fx::from_ratio(7, 2), Fx::from_ratio(11, 2)),
            prev_pos: FxVec::ZERO,
            target: None,
            path: Vec::new(),
            speed: Fx::ZERO,
            arrive_radius: Fx::ZERO,
            stall: 0,
            harvest: None,
            order: None,
            queue: Vec::new(),
            health: 1,
            cooldown: 0,
            aim: None,
        };
        assert_eq!(exit_tile(&map, &[unit], &b, None), Some((5, 5)));
        // Walled in: nowhere to go.
        let mut closed = Map::new(10, 10);
        for y in 2..=5 {
            for x in 2..=6 {
                if !b.covers(x, y) {
                    closed.set_terrain(x, y, Terrain::Mountain);
                }
            }
        }
        assert_eq!(exit_tile(&closed, &[], &b, None), None);
    }
}
