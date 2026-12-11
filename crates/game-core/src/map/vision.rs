//! Vision: what each player has explored and sees now (fog of war, M3-04).
//!
//! # Sight
//! Every unit and building sees the tiles within its type's sight radius
//! ([`UnitType::sight`](crate::UnitType::sight), [`BuildingType::sight`](crate::BuildingType::sight))
//! that are in its *line of sight*: a tile at offset `(dx, dy)` is within radius `r` when
//! `dx² + dy² ≤ r(r + 1)` (a rounder disc than `r²`). A unit looks from its tile; a building
//! from the middle tile of its footprint (the north-west one of the middle four for even
//! sides), and it always sees its own footprint.
//!
//! # Line of sight over terrain
//! Heights are a tile's *ground height*: the sum of its four corner heights, in quarter
//! steps (four times the average; a plateau level is 16). The eye is [`EYE`] above the
//! viewer's tile and the point looked at is [`TARGET`] above the far tile. The line between
//! them is sampled at the tiles it passes on the way: one per step along the longer axis,
//! `n = max(|dx|, |dy|)` steps, the `i`-th at `(dx·i/n, dy·i/n)` rounded half away from zero.
//! The far tile is in sight unless a sampled tile's ground height rises above the line
//! there: `ground·n > eye·n + (target − eye)·i`, all in integers. So ridges, mountains and
//! the rim of a plateau hide what lies behind them, and from high ground the foot of a
//! cliff is hidden unless the viewer stands near the edge. Neighbouring tiles are always in
//! sight (no tiles between).
//!
//! # Explored and visible
//! Each player's [`Vision`] marks every tile [`Sight::Unexplored`], [`Sight::Explored`] (seen
//! before, not now) or [`Sight::Visible`]. It is recomputed from scratch at the end of every
//! step (and after each setup spawn), so it always matches where units and buildings stand:
//! visible tiles from the previous step fade to explored, then everything seen now becomes
//! visible. The explored part is state (in [`World::checksum`]); the visible part follows
//! from the hashed units, buildings and map.
//!
//! An enemy unit is visible to a player when its tile is; a building when any tile of its
//! footprint is. Armed units only pick targets their owner sees, and an attack order on a
//! target its player does not see is ignored (see [`combat`](crate::units::combat)).
//!
//! # Remembered buildings
//! Each vision also keeps the enemy buildings its player has seen, as last seen
//! ([`Vision::remembered`]): a building is recorded whenever it is visible, and forgotten
//! once it is gone while any tile of its footprint is in sight. So a building destroyed out
//! of sight stays known until someone looks. Clients draw these out of sight (instead of
//! the live building, which would give away what happened to it), and AI players will plan
//! with them. They are state, in the checksum.

use alloc::vec;
use alloc::vec::Vec;

use crate::base::building::{BuildingId, Footprint};
use crate::map::Map;
use crate::map::grid;
use crate::rules::{BuildingKind, PlayerId, Rules};
use crate::units::combat::Target;
use crate::world::World;

/// How high a viewer's eye is above its tile's ground height, in quarter steps (about 0.4
/// tiles with the client's drawn height of a step).
pub const EYE: i32 = 7;

/// How high above its tile's ground height the point looked at is, in quarter steps.
pub const TARGET: i32 = 4;

/// What a player knows of one tile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Sight {
    /// Never seen.
    #[default]
    Unexplored = 0,
    /// Seen before, not now.
    Explored = 1,
    /// In sight of one of the player's units or buildings.
    Visible = 2,
}

/// An enemy building as a player last saw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remembered {
    /// The building's id; it may be gone.
    pub id: BuildingId,
    /// Its owner.
    pub owner: PlayerId,
    /// Its type.
    pub kind: BuildingKind,
    /// The north-west tile of its footprint.
    pub origin: (i32, i32),
    /// Its footprint size in tiles.
    pub size: (i32, i32),
}

/// What one player has explored and sees now, per tile, and the enemy buildings it has seen
/// (see the module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Vision {
    width: i32,
    height: i32,
    pub(crate) tiles: Vec<Sight>,
    /// Sorted by id.
    pub(crate) remembered: Vec<Remembered>,
}

impl Vision {
    fn new(width: i32, height: i32) -> Vision {
        Vision {
            width,
            height,
            tiles: vec![Sight::Unexplored; grid::len(width, height)],
            remembered: Vec::new(),
        }
    }

    /// The enemy buildings the player has seen and not yet seen gone, as last seen, by id.
    #[must_use]
    pub fn remembered(&self) -> &[Remembered] {
        &self.remembered
    }

    /// What the player knows of tile `(x, y)`; [`Sight::Unexplored`] off the map.
    #[must_use]
    pub fn sight(&self, x: i32, y: i32) -> Sight {
        self.index(x, y)
            .map_or(Sight::Unexplored, |i| self.tiles[i])
    }

    /// Whether tile `(x, y)` is in sight now.
    #[must_use]
    pub fn is_visible(&self, x: i32, y: i32) -> bool {
        self.sight(x, y) == Sight::Visible
    }

    /// Whether tile `(x, y)` has ever been seen (it may be in sight now).
    #[must_use]
    pub fn is_explored(&self, x: i32, y: i32) -> bool {
        self.sight(x, y) != Sight::Unexplored
    }

    /// Every tile, row-major.
    #[must_use]
    pub fn tiles(&self) -> &[Sight] {
        &self.tiles
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        grid::index(self.width, self.height, x, y)
    }

    /// Visible tiles become explored.
    fn fade(&mut self) {
        for tile in &mut self.tiles {
            if *tile == Sight::Visible {
                *tile = Sight::Explored;
            }
        }
    }
}

/// One tile within a sight radius, and where its line's steps are in [`Shape::steps`].
#[derive(Clone, Copy, Debug)]
struct Ray {
    dx: i8,
    dy: i8,
    /// Steps along the longer axis, `max(|dx|, |dy|)`.
    n: u8,
    /// Index of the first tile between in [`Shape::steps`]; there are `n - 1`.
    first: u32,
}

/// Every tile within one sight radius and the tiles its line passes.
#[derive(Clone, Debug, Default)]
struct Shape {
    rays: Vec<Ray>,
    steps: Vec<(i8, i8)>,
}

impl Shape {
    /// # Panics
    /// If `radius` is outside `0..=Rules::MAX_SIGHT` (rules are validated before a world uses
    /// them).
    #[expect(
        clippy::expect_used,
        reason = "a radius of at most Rules::MAX_SIGHT (16) keeps offsets inside an i8 and the \
                  shape far below 2^32 steps"
    )]
    fn new(radius: i32) -> Shape {
        let mut shape = Shape::default();
        let small = |v: i32| i8::try_from(v).expect("sight radius is at most 16");
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                if dx * dx + dy * dy > radius * (radius + 1) {
                    continue;
                }
                let n = dx.abs().max(dy.abs());
                let first = u32::try_from(shape.steps.len()).expect("small shapes");
                for i in 1..n {
                    shape
                        .steps
                        .push((small(div_round(dx * i, n)), small(div_round(dy * i, n))));
                }
                shape.rays.push(Ray {
                    dx: small(dx),
                    dy: small(dy),
                    n: u8::try_from(n).expect("sight radius is at most 16"),
                    first,
                });
            }
        }
        shape
    }
}

/// Where the shape for sight `radius` is kept in `Sighting::shapes`. Validated rules keep sight
/// in `1..=Rules::MAX_SIGHT`; the clamp only keeps an unchecked radius from reaching past the end.
fn shape_slot(radius: i32) -> usize {
    radius.clamp(0, Rules::MAX_SIGHT).unsigned_abs() as usize
}

/// `a / b` rounded to the nearest integer, halves away from zero; `b` positive.
fn div_round(a: i32, b: i32) -> i32 {
    if a >= 0 {
        (2 * a + b) / (2 * b)
    } else {
        -((-2 * a + b) / (2 * b))
    }
}

/// What line of sight is worked out with: the map's ground heights and a [`Shape`] per sight
/// radius in the rules. Rebuilt when the rules change ([`Command::SetRules`](crate::Command::SetRules)); heights never change.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sighting {
    width: i32,
    height: i32,
    /// Ground height per tile (sum of its corners), row-major.
    ground: Vec<i32>,
    /// Indexed by radius; empty where no type has that sight.
    shapes: Vec<Shape>,
}

impl Sighting {
    pub(crate) fn new(rules: &Rules, map: &Map) -> Sighting {
        let (width, height) = (map.width(), map.height());
        let ground = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .filter_map(|(x, y)| map.tile_corners(x, y))
            .map(|corners| corners.iter().map(|&c| i32::from(c)).sum())
            .collect();
        let mut shapes = vec![Shape::default(); shape_slot(Rules::MAX_SIGHT) + 1];
        let radii = rules
            .units
            .iter()
            .map(|u| u.sight)
            .chain(rules.buildings.iter().map(|b| b.sight));
        for r in radii {
            let i = shape_slot(r);
            if shapes[i].rays.is_empty() {
                shapes[i] = Shape::new(r);
            }
        }
        Sighting {
            width,
            height,
            ground,
            shapes,
        }
    }

    /// The ground height of tile `(x, y)`; 0 off the map.
    fn ground(&self, x: i32, y: i32) -> i32 {
        grid::index(self.width, self.height, x, y).map_or(0, |i| self.ground[i])
    }

    /// Marks what a viewer on tile `(x, y)` with sight `radius` sees.
    fn look(&self, vision: &mut Vision, (x, y): (i32, i32), radius: i32) {
        let inside = |x: i32, y: i32| (0..self.width).contains(&x) && (0..self.height).contains(&y);
        if !inside(x, y) {
            return;
        }
        let shape = &self.shapes[shape_slot(radius)];
        let eye = self.ground(x, y) + EYE;
        for ray in &shape.rays {
            let (tx, ty) = (x + i32::from(ray.dx), y + i32::from(ray.dy));
            let Some(i) = vision.index(tx, ty) else {
                continue;
            };
            if vision.tiles[i] == Sight::Visible {
                continue;
            }
            let n = i32::from(ray.n);
            let rise = self.ground(tx, ty) + TARGET - eye;
            let first = ray.first as usize;
            let between = &shape.steps[first..first + usize::from(ray.n.saturating_sub(1))];
            // The line stays inside the box spanned by the two tiles, so on the map.
            let clear = between.iter().zip(1..).all(|(&(sx, sy), i)| {
                let ground = self.ground(x + i32::from(sx), y + i32::from(sy));
                ground * n <= eye * n + rise * i
            });
            if clear {
                vision.tiles[i] = Sight::Visible;
            }
        }
    }
}

impl World {
    /// What `player` has explored and sees now; `None` for a player who has never owned a
    /// unit or building.
    #[must_use]
    pub fn vision(&self, player: PlayerId) -> Option<&Vision> {
        self.visions.get(usize::from(player.0))
    }

    /// Whether `player` sees tile `(x, y)` now.
    #[must_use]
    pub fn sees_tile(&self, player: PlayerId, x: i32, y: i32) -> bool {
        self.vision(player).is_some_and(|v| v.is_visible(x, y))
    }

    /// Whether `target` exists and `player` sees it now: a unit's tile, or any tile of a
    /// building's footprint, is visible. Players always see their own.
    #[must_use]
    pub fn sees(&self, player: PlayerId, target: Target) -> bool {
        match target {
            Target::Unit(id) => self.unit(id).is_some_and(|u| {
                let (x, y) = u.pos.tile();
                u.owner == player || self.sees_tile(player, x, y)
            }),
            Target::Building(id) => self.building(id).is_some_and(|b| {
                b.owner == player
                    || Footprint::new(b.origin, b.size)
                        .tiles()
                        .any(|(x, y)| self.sees_tile(player, x, y))
            }),
        }
    }

    /// Recomputes every player's vision from where their units and buildings stand (see the
    /// module docs).
    pub(crate) fn update_vision(&mut self) {
        let players = self
            .units
            .iter()
            .map(|u| u.owner)
            .chain(self.buildings.iter().map(|b| b.owner))
            .map(|p| usize::from(p.0) + 1)
            .max()
            .unwrap_or(0);
        let (width, height) = (self.map.width(), self.map.height());
        while self.visions.len() < players {
            self.visions.push(Vision::new(width, height));
        }
        for vision in &mut self.visions {
            vision.fade();
        }
        for unit in &self.units {
            let sight = self.rules.unit(unit.kind).map_or(1, |t| t.sight);
            let vision = &mut self.visions[usize::from(unit.owner.0)];
            self.sighting.look(vision, unit.pos.tile(), sight);
        }
        for building in &self.buildings {
            let sight = self.rules.building(building.kind).map_or(1, |t| t.sight);
            let vision = &mut self.visions[usize::from(building.owner.0)];
            let ((x, y), (w, h)) = (building.origin, building.size);
            self.sighting
                .look(vision, (x + (w - 1) / 2, y + (h - 1) / 2), sight);
            for (fx, fy) in Footprint::new(building.origin, building.size).tiles() {
                if let Some(i) = vision.index(fx, fy) {
                    vision.tiles[i] = Sight::Visible;
                }
            }
        }
        // One vision per player id, so there are at most 256.
        for (player, vision) in (0..=u8::MAX).map(PlayerId).zip(&mut self.visions) {
            remember(vision, player, &self.buildings);
        }
    }
}

/// Updates `vision`'s remembered buildings of players other than `player` from `buildings`
/// (all buildings standing, sorted by id).
fn remember(vision: &mut Vision, player: PlayerId, buildings: &[crate::Building]) {
    let footprint_seen = |vision: &Vision, origin, size| {
        Footprint::new(origin, size)
            .tiles()
            .any(|(x, y)| vision.is_visible(x, y))
    };
    for b in buildings.iter().filter(|b| b.owner != player) {
        if !footprint_seen(vision, b.origin, b.size) {
            continue;
        }
        let record = Remembered {
            id: b.id,
            owner: b.owner,
            kind: b.kind,
            origin: b.origin,
            size: b.size,
        };
        match vision.remembered.binary_search_by_key(&b.id, |r| r.id) {
            Ok(i) => vision.remembered[i] = record,
            Err(i) => vision.remembered.insert(i, record),
        }
    }
    let mut kept = core::mem::take(&mut vision.remembered);
    kept.retain(|r| {
        buildings.binary_search_by_key(&r.id, |b| b.id).is_ok()
            || !footprint_seen(vision, r.origin, r.size)
    });
    vision.remembered = kept;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::FxVec;
    use crate::rules::tests::rules;
    use crate::rules::{BuildingKind, UnitKind};

    const P0: PlayerId = PlayerId(0);
    const P1: PlayerId = PlayerId(1);
    /// The test rules' armed unit: sight 5.
    const UNIT: UnitKind = UnitKind(0);

    fn world(map: Map) -> World {
        World::new(rules(), map, 1)
    }

    /// Raises tiles `x0..=x1` by `y0..=y1` to `level` plateau levels (all their corners).
    fn raise(map: &mut Map, (x0, y0): (i32, i32), (x1, y1): (i32, i32), level: u8) {
        for cy in y0..=y1 + 1 {
            for cx in x0..=x1 + 1 {
                map.set_corner_height(cx, cy, level * Map::STEPS_PER_LEVEL);
            }
        }
    }

    fn visible(world: &World, player: PlayerId) -> Vec<(i32, i32)> {
        let vision = world.vision(player).expect("has a vision");
        let mut out = Vec::new();
        for y in 0..world.map().height() {
            for x in 0..world.map().width() {
                if vision.is_visible(x, y) {
                    out.push((x, y));
                }
            }
        }
        out
    }

    #[test]
    fn lines_round_half_away_from_zero() {
        assert_eq!(div_round(1, 2), 1);
        assert_eq!(div_round(-1, 2), -1);
        assert_eq!(div_round(4, 3), 1);
        assert_eq!(div_round(-5, 3), -2);
        assert_eq!(div_round(0, 5), 0);
        // A ray to (5, 2) passes (1, 0), (2, 1), (3, 1), (4, 2).
        let shape = Shape::new(5);
        let ray = shape.rays.iter().find(|r| (r.dx, r.dy) == (5, 2)).unwrap();
        let first = ray.first as usize;
        assert_eq!(
            shape.steps[first..first + 4],
            [(1, 0), (2, 1), (3, 1), (4, 2)]
        );
    }

    #[test]
    fn flat_ground_shows_a_disc_of_the_sight_radius() {
        let mut world = world(Map::new(20, 20));
        world.spawn_unit(P0, UNIT, FxVec::tile_center(10, 10));
        let seen = visible(&world, P0);
        // r(r + 1) = 30: (5, 0) and (5, 2) are in, (5, 3) and (4, 4) are out.
        for tile in [(15, 10), (5, 10), (15, 12), (10, 15), (13, 13)] {
            assert!(seen.contains(&tile), "{tile:?}");
        }
        for tile in [(16, 10), (15, 13), (14, 14), (10, 4)] {
            assert!(!seen.contains(&tile), "{tile:?}");
        }
        let disc = (-5..=5_i32)
            .flat_map(|dy| (-5..=5_i32).map(move |dx| (dx, dy)))
            .filter(|(dx, dy)| dx * dx + dy * dy <= 30)
            .count();
        assert_eq!(seen.len(), disc);
        // Other players see nothing; a player with nothing has no vision at all.
        assert!(world.vision(P1).is_none());
    }

    #[test]
    fn a_ridge_blocks_sight() {
        // A mountain ridge (two levels) across x = 12; the unit stands at x = 9.
        let mut map = Map::new(24, 20);
        raise(&mut map, (12, 0), (12, 19), 2);
        let mut world = world(map);
        world.spawn_unit(P0, UNIT, FxVec::tile_center(9, 10));
        let vision = world.vision(P0).unwrap();
        // The ridge itself is in sight, the ground right behind it is not.
        assert!(vision.is_visible(11, 10));
        assert!(vision.is_visible(12, 10));
        for x in 13..=14 {
            assert!(!vision.is_visible(x, 10), "({x}, 10) behind the ridge");
        }
        // Without the ridge, all of them are.
        let mut flat = World::new(rules(), Map::new(24, 20), 1);
        flat.spawn_unit(P0, UNIT, FxVec::tile_center(9, 10));
        assert!((11..=14).all(|x| flat.sees_tile(P0, x, 10)));
    }

    #[test]
    fn a_plateau_hides_its_top_from_below_but_not_its_rim() {
        // A plateau (one level) from x = 10 east. Its outer ring of tiles is the cliff: the
        // corners on x = 10 stay low.
        let mut map = Map::new(24, 20);
        raise(&mut map, (11, 0), (23, 19), 1);
        let mut world = world(map);
        world.spawn_unit(P0, UNIT, FxVec::tile_center(8, 10));
        let vision = world.vision(P0).unwrap();
        // The cliff and the first tiles on top are in sight; deeper in, the rim hides them.
        assert!((10..=12).all(|x| vision.is_visible(x, 10)));
        assert!(!vision.is_visible(13, 10));
        // From on top, the low ground near the cliff's foot is in sight.
        let mut map = Map::new(24, 20);
        raise(&mut map, (11, 0), (23, 19), 1);
        let mut world = World::new(rules(), map, 1);
        world.spawn_unit(P0, UNIT, FxVec::tile_center(12, 10));
        assert!((8..=10).all(|x| world.sees_tile(P0, x, 10)));
    }

    #[test]
    fn moving_away_leaves_explored_ground_behind() {
        let mut world = world(Map::new(30, 10));
        let id = world.spawn_unit(P0, UNIT, FxVec::tile_center(3, 5));
        world.step(&[crate::Command::move_to(
            P0,
            vec![id],
            FxVec::tile_center(25, 5),
        )]);
        for _ in 0..200 {
            world.step(&[]);
        }
        let vision = world.vision(P0).unwrap();
        assert_eq!(vision.sight(3, 5), Sight::Explored);
        assert_eq!(vision.sight(25, 5), Sight::Visible);
        assert_eq!(vision.sight(25, 0), Sight::Visible);
        assert_eq!(vision.sight(29, 9), Sight::Unexplored);
        assert_eq!(vision.sight(-1, 5), Sight::Unexplored);
    }

    #[test]
    fn buildings_see_from_their_middle_and_cover_their_footprint() {
        let mut map = Map::new(20, 20);
        for y in 0..20 {
            for x in 0..20 {
                map.set_terrain(x, y, crate::map::Terrain::Rock);
            }
        }
        let mut world = world(map);
        // The yard (3×3, sight 4) looks from (6, 6).
        let yard = world.spawn_building(P1, BuildingKind(0), (5, 5)).unwrap();
        assert!(world.sees_tile(P1, 10, 6));
        assert!(!world.sees_tile(P1, 11, 6));
        assert!(world.sees(P1, Target::Building(yard)));
        // Another player sees it once any footprint tile is in sight.
        let scout = world.spawn_unit(P0, UNIT, FxVec::tile_center(12, 5));
        assert!(world.sees_tile(P0, 7, 5));
        assert!(world.sees(P0, Target::Building(yard)));
        assert!(!world.sees(P1, Target::Unit(scout)));
        assert!(world.sees(P0, Target::Unit(scout)));
    }

    #[test]
    fn enemy_buildings_are_remembered_until_seen_gone() {
        let mut map = Map::new(40, 10);
        for y in 0..10 {
            for x in 0..40 {
                map.set_terrain(x, y, crate::map::Terrain::Rock);
            }
        }
        let mut world = world(map);
        let scout = world.spawn_unit(P0, UNIT, FxVec::tile_center(30, 5));
        let seen = world.spawn_building(P1, BuildingKind(2), (33, 5)).unwrap();
        let unseen = world.spawn_building(P1, BuildingKind(2), (2, 5)).unwrap();
        let ids = |w: &World| -> Vec<BuildingId> {
            w.vision(P0)
                .unwrap()
                .remembered()
                .iter()
                .map(|r| r.id)
                .collect()
        };
        assert_eq!(ids(&world), [seen]);
        let record = world.vision(P0).unwrap().remembered()[0];
        assert_eq!(
            (record.owner, record.origin, record.size),
            (P1, (33, 5), (1, 1))
        );
        // Players never remember their own.
        assert!(world.vision(P1).unwrap().remembered().is_empty());
        // The scout drives off; the building is destroyed out of sight: still remembered.
        world.step(&[crate::Command::move_to(
            P0,
            vec![scout],
            FxVec::tile_center(15, 5),
        )]);
        for _ in 0..120 {
            world.step(&[]);
        }
        assert!(!world.sees(P0, Target::Building(seen)));
        world.buildings[0].health = 0;
        world.step(&[]);
        assert!(world.building(seen).is_none());
        assert_eq!(ids(&world), [seen]);
        assert!(!ids(&world).contains(&unseen));
        // Back in sight of its footprint: forgotten.
        world.step(&[crate::Command::move_to(
            P0,
            vec![scout],
            FxVec::tile_center(30, 5),
        )]);
        for _ in 0..120 {
            world.step(&[]);
        }
        assert!(world.sees_tile(P0, 33, 5));
        assert!(ids(&world).is_empty());
    }

    #[test]
    fn vision_never_reaches_off_the_map() {
        let mut world = world(Map::new(6, 6));
        world.spawn_unit(P0, UNIT, FxVec::tile_center(0, 0));
        let vision = world.vision(P0).unwrap();
        assert_eq!(vision.tiles().len(), 36);
        assert!(vision.is_visible(5, 0));
        assert!(!vision.is_visible(-1, 0));
    }
}
