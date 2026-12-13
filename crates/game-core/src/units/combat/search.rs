//! Finding targets: keeping an aim or picking the nearest enemy (see "Picking targets" in the
//! module docs of [`combat`](super)).
//!
//! Every armed unit and building without an aim searches every tick, so the units are looked
//! up in a [`TargetGrid`]: only those around the shooter are weighed. Buildings are few and
//! scanned. Cheap checks (distance) come before dear ones (sight, a clear line) throughout;
//! none changes anything, so their order does not change the result.

use super::{Line, Target, distance_sq, in_range, nearest_point, square};
use crate::fx::{Fx, FxVec};
use crate::rules::PlayerId;
use crate::units::unit_grid::UnitGrid;
use crate::world::World;

/// The units as target search looks them up. Buckets 8 tiles wide: about a weapon's reach, so
/// a search touches few of them, and so few on the map that building the grid each tick costs
/// next to nothing in a small game.
pub(crate) type TargetGrid = UnitGrid<8>;

impl World {
    /// Files every unit where it stands now, for this tick's searches: before the first one,
    /// and units neither move nor come or go until the last.
    pub(super) fn file_targets(&mut self) {
        self.target_grid.build(&self.map, &self.units);
    }

    /// `aim` while it is an enemy of `player` that `player` sees within `reach` of `centre`
    /// (along a clear line from there, if `line` asks for one), else the nearest such enemy
    /// ([`World::nearest_enemy`]).
    pub(super) fn keep_or_find(
        &self,
        player: PlayerId,
        aim: Option<Target>,
        centre: FxVec,
        reach: Fx,
        line: Line,
    ) -> Option<Target> {
        aim.filter(|&t| {
            self.is_enemy(player, t)
                && self.target_point(t, centre).is_some_and(|p| {
                    in_range(centre, p, self.reach_to(reach, centre, t))
                        && self.sees(player, t)
                        && self.line_allows(line, centre, t, p)
                })
        })
        .or_else(|| self.nearest_enemy(player, centre, reach, line))
    }

    /// Whether `line` lets a shooter at `from` take `target` at its point `point`.
    pub(super) fn line_allows(
        &self,
        line: Line,
        from: FxVec,
        target: Target,
        point: FxVec,
    ) -> bool {
        match line {
            Line::Any => true,
            Line::Clear(shot) => self.clear_shot(shot, from, target, point),
        }
    }

    /// The nearest enemy of `player` sees within `reach` of `centre` (along a clear line from
    /// there, if `line` asks for one): units first, then buildings other than walls, then
    /// walls; ties to the lower id. Needs this tick's [`World::file_targets`].
    fn nearest_enemy(
        &self,
        player: PlayerId,
        centre: FxVec,
        reach: Fx,
        line: Line,
    ) -> Option<Target> {
        let farthest = self.farthest_reach(reach, centre);
        let farthest_sq = square(farthest);
        // Whether `target`, at `point` and `d` (squared) away, may be taken.
        let takes = |target: Target, point: FxVec, d: i64| {
            d <= farthest_sq
                && d <= square(self.reach_to(reach, centre, target))
                && self.sees(player, target)
                && self.line_allows(line, centre, target, point)
        };

        let mut nearest_unit = None;
        for i in self.target_grid.near(centre, farthest) {
            let unit = &self.units[i];
            if unit.owner == player {
                continue;
            }
            let d = distance_sq(centre, unit.pos);
            // The grid is not in id order, so ties are settled by the id.
            let rank = (d, unit.id);
            if nearest_unit.is_none_or(|best| rank < best)
                && takes(Target::Unit(unit.id), unit.pos, d)
            {
                nearest_unit = Some(rank);
            }
        }
        if let Some((_, id)) = nearest_unit {
            return Some(Target::Unit(id));
        }

        let mut nearest_building = None;
        for building in self.buildings.iter().filter(|b| b.owner != player) {
            let point = nearest_point(building, centre);
            let d = distance_sq(centre, point);
            if d > farthest_sq {
                continue;
            }
            let wall = self.rules.building(building.kind).is_some_and(|t| t.wall);
            let rank = (wall, d, building.id);
            if nearest_building.is_none_or(|best| rank < best)
                && takes(Target::Building(building.id), point, d)
            {
                nearest_building = Some(rank);
            }
        }
        nearest_building.map(|(_, _, id)| Target::Building(id))
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::super::projectiles::Shot;
    use super::super::test_support::{GUN, HARVESTER, P0, P1};
    use super::*;
    use crate::HighGround;
    use crate::map::{Map, Terrain};
    use crate::rng::Rng;
    use crate::rules::BuildingKind;
    use crate::rules::tests::{WALL, with_wall};

    /// Side of the random worlds, in tiles: three buckets and a bit.
    const SIDE: i32 = 27;

    /// A rock map with a plateau one level high in the middle and random units and buildings
    /// of both players, their targets filed.
    fn random_world(seed: u64) -> World {
        let mut map = Map::new(SIDE, SIDE);
        for (x, y) in (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y))) {
            map.set_terrain(x, y, Terrain::Rock);
        }
        for (cx, cy) in (9..=18).flat_map(|y| (9..=18).map(move |x| (x, y))) {
            map.set_corner_height(cx, cy, Map::STEPS_PER_LEVEL);
        }
        let mut rules = with_wall();
        rules.high_ground = HighGround {
            sight: 1,
            range: Fx::from_int(2),
        };
        let mut world = World::new(rules, map, seed);
        let mut rng = Rng::new(seed);
        for i in 0..24 {
            let owner = if i % 2 == 0 { P0 } else { P1 };
            let kind = if i % 3 == 0 { WALL } else { BuildingKind(2) };
            let at = (rng.range(0, SIDE), rng.range(0, SIDE));
            // Some do not fit where the dice put them.
            let _ = world.spawn_building(owner, kind, at);
        }
        for i in 0..24 {
            let (x, y) = (rng.range(0, SIDE), rng.range(0, SIDE));
            if world.map().is_passable(x, y) {
                let owner = if i % 2 == 0 { P0 } else { P1 };
                let kind = if i % 3 == 0 { HARVESTER } else { GUN };
                world.spawn_unit(owner, kind, FxVec::tile_center(x, y));
            }
        }
        world.file_targets();
        world
    }

    /// The rule of [`World::nearest_enemy`] word for word: every target there is, weighed in
    /// full.
    fn by_the_book(
        world: &World,
        player: PlayerId,
        centre: FxVec,
        reach: Fx,
        line: Line,
    ) -> Option<Target> {
        let units = world.units.iter().map(|u| (0, Target::Unit(u.id)));
        let buildings = world.buildings.iter().map(|b| {
            let class = if b.kind == WALL { 2 } else { 1 };
            (class, Target::Building(b.id))
        });
        units
            .chain(buildings)
            .filter(|&(_, t)| world.is_enemy(player, t) && world.sees(player, t))
            .map(|(class, t)| (class, t, world.target_point(t, centre).expect("it exists")))
            .filter(|&(_, t, p)| {
                in_range(centre, p, world.reach_to(reach, centre, t))
                    && world.line_allows(line, centre, t, p)
            })
            .min_by_key(|&(class, t, p)| (class, distance_sq(centre, p), t))
            .map(|(_, t, _)| t)
    }

    #[test]
    fn the_search_finds_what_weighing_every_target_would() {
        let (mut units, mut buildings, mut walls) = (0, 0, 0);
        for seed in 0..12 {
            let world = random_world(seed);
            let shot = Shot::of(&world.rules.weapons[0]);
            let centres: Vec<_> = (0..SIDE)
                .flat_map(|y| (0..SIDE).map(move |x| FxVec::tile_center(x, y)))
                .collect();
            for &centre in &centres {
                for reach in [Fx::from_ratio(3, 2), Fx::from_int(3), Fx::from_int(7)] {
                    for (player, line) in [(P0, Line::Any), (P1, Line::Clear(shot))] {
                        let found = world.nearest_enemy(player, centre, reach, line);
                        assert_eq!(
                            found,
                            by_the_book(&world, player, centre, reach, line),
                            "seed {seed}, {player:?} at {centre:?}, reach {reach:?}, {line:?}"
                        );
                        match found {
                            Some(Target::Unit(_)) => units += 1,
                            Some(Target::Building(id)) => {
                                let kind = world.building(id).expect("it exists").kind;
                                *(if kind == WALL {
                                    &mut walls
                                } else {
                                    &mut buildings
                                }) += 1;
                            }
                            None => {}
                        }
                    }
                }
            }
        }
        assert!(
            units > 100 && buildings > 100 && walls > 100,
            "every kind of target turns up: {units}, {buildings}, {walls}"
        );
    }
}
