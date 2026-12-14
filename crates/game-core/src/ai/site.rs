//! Where the AI puts a building: the free site nearest its base that walls nothing off, or
//! for an armed building, by the refinery or yard it guards least.

use alloc::vec::Vec;

use super::Ai;
use super::area::Area;
use crate::base::building::{Building, Footprint};
use crate::map::tile_distance_sq;
use crate::rules::BuildingKind;
use crate::world::World;

/// How far from the base centre [`Ai::find_site`] looks, in tiles.
pub const SITE_RADIUS: i32 = 16;

/// A new building may wall off pockets of ground smaller than this many tiles
/// ([`Ai::find_site`]).
const POCKET: u32 = 8;

/// Armed buildings within this many tiles of a refinery or yard's middle guard it
/// ([`Ai::guard_site`]).
pub const GUARD_RADIUS: i32 = 6;

/// How far from the middle of the building it guards, toward the map centre, an armed
/// building is sought, in tiles ([`Ai::guard_site`]).
pub const GUARD_OFFSET: i32 = 3;

/// The middle tile of `b`'s footprint.
fn middle(b: &Building) -> (i32, i32) {
    Footprint::new(b.origin, b.size).middle_tile()
}

impl Ai {
    /// Where to put a `kind` building, among the origins within [`SITE_RADIUS`] of `home`
    /// that pass [`World::can_place`]: the one whose footprint centre is nearest `home` (ties
    /// to the lower row, then column) that leaves a free tile between it and every other
    /// building and cuts no ground near the base off from the rest of the map (pockets under
    /// `POCKET` tiles aside) nor splits the open ground around it (a one-tile neck); else the
    /// nearest that cuts nothing off; else the one that cuts least off. Rock is scarce on some
    /// maps.
    #[must_use]
    pub fn find_site(
        &self,
        world: &World,
        kind: BuildingKind,
        home: (i32, i32),
    ) -> Option<(i32, i32)> {
        let ty = world.rules().building(kind)?;
        let (w, h) = (ty.width, ty.height);
        let mut offsets: Vec<(i32, i32)> = (-SITE_RADIUS..=SITE_RADIUS)
            .flat_map(|dy| (-SITE_RADIUS..=SITE_RADIUS).map(move |dx| (dx, dy)))
            .collect();
        offsets.sort_by_key(|&(dx, dy)| (dx * dx + dy * dy, dy, dx));
        let map = world.map();
        let area = Area::around(world, home, SITE_RADIUS + 6);
        let outside = area.outside(None);
        // The nearest site that splits nothing and keeps a lane, else the nearest that splits
        // nothing, else the one that splits least.
        let mut fallback: Option<(u32, (i32, i32))> = None;
        for (dx, dy) in offsets {
            let origin = (home.0 + dx - w / 2, home.1 + dy - h / 2);
            if world.can_place(self.player, kind, origin).is_err() {
                continue;
            }
            let lane = (origin.1 - 1..=origin.1 + h).all(|y| {
                (origin.0 - 1..=origin.0 + w).all(|x| !map.in_bounds(x, y) || !map.is_blocked(x, y))
            });
            if !lane && fallback.is_some_and(|(split, _)| split == 0) {
                continue;
            }
            // Ground no longer connected to the outside, besides the footprint itself.
            let cut = outside.saturating_sub(
                area.outside(Some((origin, (w, h)))) + area.covered(origin, (w, h)),
            );
            let split = if cut < POCKET { 0 } else { cut };
            // Splitting the ground around it is as bad as cutting off the whole square.
            let split = if area.ring_groups(origin, (w, h), true)
                > area.ring_groups(origin, (w, h), false)
            {
                split.max(area.open.len().try_into().unwrap_or(u32::MAX))
            } else {
                split
            };
            if lane && split == 0 {
                return Some(origin);
            }
            if fallback.is_none_or(|(least, _)| split < least) {
                fallback = Some((split, origin));
            }
        }
        fallback.map(|(_, origin)| origin)
    }

    /// Where to put an armed `kind` building (see the module docs): by the refinery, else the
    /// building that makes buildings, with the fewest of the player's armed buildings within
    /// [`GUARD_RADIUS`] of its middle (refineries first, then by id), at the site
    /// [`Ai::find_site`] picks around the point [`GUARD_OFFSET`] tiles from that middle toward
    /// the map centre; else around `home`.
    #[must_use]
    pub fn guard_site(
        &self,
        world: &World,
        kind: BuildingKind,
        home: (i32, i32),
    ) -> Option<(i32, i32)> {
        let rules = world.rules();
        let armed: Vec<(i32, i32)> = self
            .own_buildings(world)
            .filter(|b| rules.building_weapon(b.kind).is_some())
            .map(middle)
            .collect();
        let refinery = |b: &&Building| rules.building(b.kind).is_some_and(|t| t.refinery);
        let builder = |b: &&Building| rules.is_builder(b.kind);
        let guards = |b: &Building| {
            let r2 = GUARD_RADIUS * GUARD_RADIUS;
            armed
                .iter()
                .filter(|&&t| tile_distance_sq(t, middle(b)) <= r2)
                .count()
        };
        let guarded = (self.own_buildings(world).filter(refinery))
            .chain(self.own_buildings(world).filter(builder))
            .enumerate()
            .min_by_key(|&(rank, b)| (guards(b), rank))
            .map(|(_, b)| middle(b));
        let point = guarded.map(|(x, y)| {
            let map = world.map();
            let (dx, dy) = (map.width() / 2 - x, map.height() / 2 - y);
            let len = (dx * dx + dy * dy).isqrt().max(1);
            (x + dx * GUARD_OFFSET / len, y + dy * GUARD_OFFSET / len)
        });
        point
            .and_then(|point| self.find_site(world, kind, point))
            .or_else(|| self.find_site(world, kind, home))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::tests::{P0, POST, REFINERY, YARD, base, config, rock_map, rules};
    use crate::base::building::BuildingId;
    use crate::map::Terrain;
    use crate::rules::BuildingType;
    use alloc::string::ToString;

    #[test]
    fn armed_buildings_guard_the_refinery_then_the_yard() {
        // The test rules plus a 1×1 turret (kind 4) made at the yard, using 5 power.
        let mut rules = rules();
        let turret = BuildingKind(4);
        rules.buildings.push(BuildingType {
            name: "turret".to_string(),
            power: -5,
            weapon: Some(crate::rules::WeaponKind(0)),
            ..rules.buildings[usize::from(POST.0)].clone()
        });
        let mut world = World::new(rules, rock_map(40, 40), 1);
        world.spawn_building(P0, YARD, (4, 4)).expect("rock");
        // Ten tiles east of the yard: its guards do not count for the yard.
        world.spawn_building(P0, REFINERY, (14, 4)).expect("rock");
        world.set_credits(P0, 100_000);
        let mut ai = Ai::new(P0, config(&[turret, turret, turret]));
        for _ in 0..400 {
            let commands = ai.think(&world);
            world.step(&commands);
        }
        let turrets: Vec<(i32, i32)> = (world.buildings().iter())
            .filter(|b| b.kind == turret)
            .map(|b| b.origin)
            .collect();
        assert_eq!(turrets.len(), 3, "{:?}", world.buildings());
        let near =
            |t: (i32, i32), c: (i32, i32)| tile_distance_sq(t, c) <= GUARD_RADIUS * GUARD_RADIUS;
        let (yard, refinery) = ((5, 5), (15, 5));
        // First the refinery, then the yard, then the refinery again (a tie, refinery first);
        // each on the side toward the map centre (20, 20).
        assert!(
            near(turrets[0], refinery) && !near(turrets[0], yard),
            "{turrets:?}"
        );
        assert!(
            near(turrets[1], yard) && !near(turrets[1], refinery),
            "{turrets:?}"
        );
        assert!(near(turrets[2], refinery), "{turrets:?}");
        assert!(
            turrets[0].1 > 5 && turrets[1].0 > 5 && turrets[1].1 > 5,
            "{turrets:?}"
        );
    }

    #[test]
    fn sites_never_close_a_one_tile_neck() {
        // A mountain wall at x = 10 with one gap at (10, 5), beside the yard: both sides
        // still reach the edge of the search square, but a post in the gap would part them.
        let mut map = rock_map(40, 40);
        for y in (0..40).filter(|&y| y != 5) {
            map.set_terrain(10, y, Terrain::Mountain);
        }
        let mut world = World::new(rules(), map, 1);
        world.spawn_building(P0, YARD, (6, 4)).expect("rock");
        let ai = Ai::new(P0, config(&[]));
        let site = ai.find_site(&world, POST, (10, 5)).expect("room");
        assert_ne!(site, (10, 5));
        world.spawn_building(P0, POST, site).expect("valid");
        let pathfinder = crate::units::path::Pathfinder::new(world.map());
        assert_eq!(pathfinder.region(5, 20), pathfinder.region(20, 20));
    }

    #[test]
    fn sites_keep_a_lane_around_buildings() {
        let mut world = base();
        let ai = Ai::new(P0, config(&[]));
        let site = ai.find_site(&world, POST, (5, 5)).expect("room");
        assert_eq!(world.can_place(P0, POST, site), Ok(()));
        let yard = world.building(BuildingId(0)).expect("yard");
        let gap = |(x, y): (i32, i32)| {
            let dx = (yard.origin.0 - x - 1).max(x - (yard.origin.0 + yard.size.0));
            let dy = (yard.origin.1 - y - 1).max(y - (yard.origin.1 + yard.size.1));
            dx.max(dy)
        };
        assert_eq!(gap(site), 1, "{site:?}: one free tile, then the yard");
        // Placed, the next one keeps its lane too.
        world.step(&[]);
        assert!(ai.find_site(&world, POST, (5, 5)).is_some());
    }

    #[test]
    fn sites_never_wall_off_the_base() {
        // A 5×5 rock room around the yard, its only way out a corridor at (5, 2) into a big
        // room east; mountains everywhere else.
        let mut map = rock_map(30, 5);
        for y in 0..5 {
            map.set_terrain(5, y, Terrain::Mountain);
        }
        map.set_terrain(5, 2, Terrain::Rock);
        let mut world = World::new(rules(), map, 1);
        world.spawn_building(P0, YARD, (1, 1)).expect("rock");
        let ai = Ai::new(P0, config(&[]));
        // (6, 2), just past the corridor, is the nearest site that keeps a lane, but it
        // would shut the base in.
        assert_eq!(ai.find_site(&world, POST, (2, 2)), Some((6, 1)));
    }
}
