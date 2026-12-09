//! Rays through the camera's lens and where they meet the ground, free of Bevy's ECS. The
//! camera uses them to keep the point under the cursor fixed while zooming; picking
//! ([`crate::picking`]) uses them for what is under the cursor. Unit-tested below.
//!
//! Coordinates as in [`crate::camera`]: map x is world x, map y is world z, world y is up; one
//! tile is one world unit.

use bevy::math::{IVec2, Vec2, Vec3};
use bevy::transform::components::Transform;
use game_core::World;

use super::rig::Lens;
use crate::terrain::{self, STEP_HEIGHT};

/// Horizontal length of one ray-march step, in tiles. The ground is bilinear within each tile
/// (at most one bump per tile), so a ray can only cross it twice within a step when it grazes
/// a corner within an eighth of a tile; the step before the first crossing is then refined.
const MARCH_STEP: f32 = 0.125;
/// Bisection stops when the bracket is this short along the ray, in world units.
const REFINE_TOLERANCE: f32 = 1e-4;
/// Most bisection steps (a 150-tile ray halves below the tolerance in about 21).
const REFINE_STEPS: u32 = 32;

/// A half-line: from `origin` along the unit vector `direction`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ray {
    pub origin: Vec3,
    pub direction: Vec3,
}

impl Ray {
    /// The ray from `origin` along `direction` (any length but zero; normalised here).
    pub fn new(origin: Vec3, direction: Vec3) -> Ray {
        Ray {
            origin,
            direction: direction.normalize(),
        }
    }

    /// The point `distance` along the ray.
    pub fn at(&self, distance: f32) -> Vec3 {
        self.origin + self.direction * distance
    }
}

/// A perspective camera: where it is and how it looks, and its lens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Eye {
    pub transform: Transform,
    pub lens: Lens,
}

impl Eye {
    /// The ray from the eye through `ndc` (normalised device coordinates: -1 to 1, y up).
    pub fn ray(&self, ndc: Vec2) -> Ray {
        let half = (self.lens.fov / 2.0).tan();
        let local = Vec3::new(ndc.x * half * self.lens.aspect, ndc.y * half, -1.0);
        Ray::new(self.transform.translation, self.transform.rotation * local)
    }

    /// Where `point` shows on screen, in normalised device coordinates; `None` behind the eye
    /// (or in its plane).
    pub fn project(&self, point: Vec3) -> Option<Vec2> {
        let local = self.transform.rotation.inverse() * (point - self.transform.translation);
        let depth = -local.z;
        if depth <= 1e-6 {
            return None;
        }
        let half = (self.lens.fov / 2.0).tan();
        Some(Vec2::new(
            local.x / depth / (half * self.lens.aspect),
            local.y / depth / half,
        ))
    }
}

/// Where a ray meets the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainHit {
    /// The world point.
    pub point: Vec3,
    /// The tile it lies in.
    pub tile: IVec2,
    /// Distance along the ray (in units of the ray's unit direction).
    pub distance: f32,
}

/// The ground a ray can hit: a `size` map (in tiles) whose heights lie in `heights` (lowest,
/// highest; world units), with `height` giving the ground height at a map position.
pub struct Ground<F: Fn(Vec2) -> f32> {
    pub size: Vec2,
    pub heights: (f32, f32),
    pub height: F,
}

impl<F: Fn(Vec2) -> f32> Ground<F> {
    /// The first point where `ray` meets the ground over the map, or `None` if it leaves the
    /// map first (or misses it altogether).
    ///
    /// Marches along the ray in steps of [`MARCH_STEP`] tiles across the part of the ray over
    /// the map and within the height range, until it is at or below the ground, then bisects
    /// the last step: the hit lands on the ground to [`REFINE_TOLERANCE`] on slopes and cliff
    /// faces as on flat ground. A ray that enters the map's box through a side below the
    /// ground there hits that side.
    pub fn hit(&self, ray: Ray) -> Option<TerrainHit> {
        let (low, high) = self.heights;
        // The box reaches a little below the lowest ground, so a ray that enters it through a
        // side under the ground there hits the side (it has gone into the ground at the map's
        // edge). Not down to minus infinity: a ray straight down would never leave the box.
        let min = Vec3::new(0.0, low - 1.0, 0.0);
        let max = Vec3::new(self.size.x, high, self.size.y);
        let (enter, exit) = slab(ray.origin, ray.direction, min, max)?;
        let enter = enter.max(0.0);
        if exit < enter {
            return None;
        }
        // Height of the ray above the ground at distance `t`.
        let above = |t: f32| {
            let p = ray.at(t);
            p.y - (self.height)(Vec2::new(p.x, p.z))
        };
        let horizontal = Vec2::new(ray.direction.x, ray.direction.z).length();
        // Straight down needs no steps: the whole span is one bracket.
        let step = if horizontal > 1e-6 {
            (MARCH_STEP / horizontal).min(exit - enter)
        } else {
            exit - enter
        };

        let mut t = enter;
        if above(t) <= 0.0 {
            return Some(self.hit_at(ray, t));
        }
        while t < exit {
            let next = (t + step).min(exit);
            if above(next) <= 0.0 {
                return Some(self.hit_at(ray, refine(&above, t, next)));
            }
            t = next;
        }
        None
    }

    fn hit_at(&self, ray: Ray, distance: f32) -> TerrainHit {
        let point = ray.at(distance);
        TerrainHit {
            point,
            tile: tile_at(Vec2::new(point.x, point.z), self.size),
            distance,
        }
    }
}

/// Bisects `[above_t, below_t]`, where `above(above_t) > 0 >= above(below_t)`, down to the
/// crossing; returns the end on or below the ground.
fn refine(above: &impl Fn(f32) -> f32, mut above_t: f32, mut below_t: f32) -> f32 {
    for _ in 0..REFINE_STEPS {
        if below_t - above_t <= REFINE_TOLERANCE {
            break;
        }
        let mid = (above_t + below_t) / 2.0;
        if above(mid) <= 0.0 {
            below_t = mid;
        } else {
            above_t = mid;
        }
    }
    below_t
}

/// The tile holding map position `p`, the far edges counted to the last tile like the
/// simulation does.
pub fn tile_at(p: Vec2, size: Vec2) -> IVec2 {
    let max = (size - Vec2::ONE).max(Vec2::ZERO);
    p.floor().clamp(Vec2::ZERO, max).as_ivec2()
}

/// Where a ray from `origin` along `dir` is inside the box `min`..`max`: entry and exit
/// distances in units of `dir` (the entry is negative when the ray starts inside). `None` if
/// it misses the box or the box lies behind.
pub(crate) fn slab(origin: Vec3, dir: Vec3, min: Vec3, max: Vec3) -> Option<(f32, f32)> {
    let (mut enter, mut exit) = (f32::NEG_INFINITY, f32::INFINITY);
    for axis in 0..3 {
        if dir[axis].abs() < 1e-9 {
            if origin[axis] < min[axis] || origin[axis] > max[axis] {
                return None;
            }
            continue;
        }
        let (a, b) = (
            (min[axis] - origin[axis]) / dir[axis],
            (max[axis] - origin[axis]) / dir[axis],
        );
        enter = enter.max(a.min(b));
        exit = exit.min(a.max(b));
    }
    (enter <= exit && exit >= 0.0).then_some((enter, exit))
}

/// The ground the simulation stands on, for [`Ground::hit`]: heights in world units.
pub fn ground(world: &World) -> Ground<impl Fn(Vec2) -> f32 + '_> {
    let map = world.map();
    let layer = map.height_layer();
    let step = |h: Option<&u8>| f32::from(h.copied().unwrap_or(0)) * STEP_HEIGHT;
    #[expect(clippy::cast_precision_loss, reason = "map sizes are small")]
    let size = Vec2::new(map.width() as f32, map.height() as f32);
    Ground {
        size,
        heights: (step(layer.iter().min()), step(layer.iter().max())),
        height: move |p: Vec2| terrain::ground_height(world, p),
    }
}

#[cfg(test)]
mod tests {
    use game_core::Map;

    use super::*;

    const LENS: Lens = Lens {
        fov: 0.698_131_7, // 40°
        aspect: 16.0 / 9.0,
    };

    fn ray(origin: Vec3, toward: Vec3) -> Ray {
        Ray::new(origin, toward - origin)
    }

    fn close(a: Vec3, b: Vec3, tolerance: f32) -> bool {
        a.distance(b) < tolerance
    }

    fn flat(height: f32) -> Ground<impl Fn(Vec2) -> f32> {
        Ground {
            size: Vec2::new(64.0, 32.0),
            heights: (height, height),
            height: move |_| height,
        }
    }

    /// A ramp rising 1 per 4 tiles eastward from x = 10 to x = 14, a plateau 1 high beyond.
    fn ramp() -> Ground<impl Fn(Vec2) -> f32> {
        Ground {
            size: Vec2::new(32.0, 32.0),
            heights: (0.0, 1.0),
            height: |p: Vec2| ((p.x - 10.0) / 4.0).clamp(0.0, 1.0),
        }
    }

    /// A cliff 2 high: low ground west of x = 10, the face from x = 10 to x = 11 (as steep as
    /// the simulation makes it: the whole level in one tile), plateau east of x = 11.
    fn cliff() -> Ground<impl Fn(Vec2) -> f32> {
        Ground {
            size: Vec2::new(32.0, 32.0),
            heights: (0.0, 2.0),
            height: |p: Vec2| (p.x - 10.0).clamp(0.0, 1.0) * 2.0,
        }
    }

    #[test]
    fn hits_flat_ground_where_the_ray_meets_it() {
        let ground = flat(0.5);
        let hit = ground
            .hit(ray(Vec3::new(3.0, 10.5, 2.0), Vec3::new(13.0, 0.5, 7.0)))
            .unwrap();
        assert!(close(hit.point, Vec3::new(13.0, 0.5, 7.0), 1e-3), "{hit:?}");
        assert_eq!(hit.tile, IVec2::new(13, 7));
        // Straight down.
        let hit = ground
            .hit(ray(
                Vec3::new(20.25, 30.0, 5.75),
                Vec3::new(20.25, 0.0, 5.75),
            ))
            .unwrap();
        assert!(
            close(hit.point, Vec3::new(20.25, 0.5, 5.75), 1e-3),
            "{hit:?}"
        );
        assert!((hit.distance - 29.5).abs() < 1e-3);
        assert_eq!(hit.tile, IVec2::new(20, 5));
    }

    #[test]
    fn hits_slopes_on_the_surface() {
        let ground = ramp();
        for (from, toward) in [
            (Vec3::new(5.0, 8.0, 5.0), Vec3::new(12.0, 0.0, 6.0)),
            (Vec3::new(20.0, 8.0, 5.0), Vec3::new(12.5, 0.0, 9.0)),
            (Vec3::new(11.0, 30.0, 1.0), Vec3::new(13.0, 0.0, 30.0)),
        ] {
            let hit = ground.hit(ray(from, toward)).unwrap();
            let p = hit.point;
            assert!(p.x > 10.0 && p.x < 14.0, "on the ramp: {p}");
            let ground_y = (ground.height)(Vec2::new(p.x, p.z));
            assert!((p.y - ground_y).abs() < 1e-3, "{p} vs ground {ground_y}");
            assert_eq!(hit.tile, Vec2::new(p.x, p.z).floor().as_ivec2());
        }
    }

    #[test]
    fn a_cliff_top_is_hit_and_a_ray_over_it_reaches_the_foot() {
        let ground = cliff();
        // Looking east at the cliff from the low side, aimed at its top: lands on the top.
        let hit = ground
            .hit(ray(Vec3::new(4.0, 8.0, 5.0), Vec3::new(11.5, 2.0, 5.0)))
            .unwrap();
        assert!(close(hit.point, Vec3::new(11.5, 2.0, 5.0), 1e-3), "{hit:?}");
        assert_eq!(hit.tile, IVec2::new(11, 5));
        // Aimed lower, at the foot: hits the face of the cliff, not the plateau behind.
        let hit = ground
            .hit(ray(Vec3::new(4.0, 8.0, 5.0), Vec3::new(10.5, 0.0, 5.0)))
            .unwrap();
        assert_eq!(hit.tile, IVec2::new(10, 5), "{hit:?}");
        assert!(hit.point.y > 0.0 && hit.point.y < 2.0);
        assert!((hit.point.y - (ground.height)(Vec2::new(hit.point.x, hit.point.z))).abs() < 1e-3);

        // Looking west from above the plateau, over the edge: the top is passed over and the
        // ray comes down on the low ground at the foot, past the face.
        let hit = ground
            .hit(ray(Vec3::new(16.0, 6.0, 5.0), Vec3::new(8.3, 0.0, 5.0)))
            .unwrap();
        assert!(close(hit.point, Vec3::new(8.3, 0.0, 5.0), 1e-3), "{hit:?}");
        assert_eq!(hit.tile, IVec2::new(8, 5));
        // A steeper one from the same place lands on the top just before the edge.
        let hit = ground
            .hit(ray(Vec3::new(16.0, 6.0, 5.0), Vec3::new(11.2, 2.0, 5.0)))
            .unwrap();
        assert!(close(hit.point, Vec3::new(11.2, 2.0, 5.0), 1e-3), "{hit:?}");
        assert_eq!(hit.tile, IVec2::new(11, 5));
    }

    #[test]
    fn rays_that_miss_the_map_hit_nothing() {
        let ground = flat(0.0);
        // Up into the sky.
        assert_eq!(
            ground.hit(ray(Vec3::new(5.0, 3.0, 5.0), Vec3::new(9.0, 4.0, 5.0))),
            None
        );
        // Down, but beside the map.
        assert_eq!(
            ground.hit(ray(Vec3::new(-5.0, 10.0, 5.0), Vec3::new(-6.0, 0.0, 5.0))),
            None
        );
        // Leaves the map over the far edge before coming down.
        assert_eq!(
            ground.hit(ray(Vec3::new(60.0, 10.0, 5.0), Vec3::new(80.0, 0.0, 5.0))),
            None
        );
        // Pointing away from the map.
        assert_eq!(
            ground.hit(ray(Vec3::new(10.0, 5.0, -5.0), Vec3::new(10.0, 0.0, -9.0))),
            None
        );
        // From off the map, coming down onto it: a hit.
        let hit = ground
            .hit(ray(Vec3::new(-10.0, 10.0, 5.0), Vec3::new(10.0, 0.0, 5.0)))
            .unwrap();
        assert!(close(hit.point, Vec3::new(10.0, 0.0, 5.0), 1e-3));
    }

    #[test]
    fn a_ray_entering_through_the_map_side_below_the_ground_hits_the_side() {
        let ground = flat(1.0);
        let hit = ground
            .hit(ray(Vec3::new(-4.0, 0.5, 5.0), Vec3::new(4.0, 0.5, 5.0)))
            .unwrap();
        assert!(close(hit.point, Vec3::new(0.0, 0.5, 5.0), 1e-4), "{hit:?}");
        assert_eq!(hit.tile, IVec2::new(0, 5));
    }

    #[test]
    fn the_far_edge_belongs_to_the_last_tile() {
        let size = Vec2::new(64.0, 32.0);
        assert_eq!(tile_at(Vec2::new(64.0, 32.0), size), IVec2::new(63, 31));
        assert_eq!(tile_at(Vec2::new(0.0, 0.0), size), IVec2::ZERO);
        assert_eq!(tile_at(Vec2::new(5.99, 7.01), size), IVec2::new(5, 7));
    }

    fn eye(position: Vec3, look_at: Vec3) -> Eye {
        Eye {
            transform: Transform::from_translation(position).looking_at(look_at, Vec3::Y),
            lens: LENS,
        }
    }

    #[test]
    fn the_screen_centre_ray_goes_where_the_camera_looks() {
        let e = eye(Vec3::new(10.0, 20.0, 30.0), Vec3::new(14.0, 0.0, 12.0));
        let r = e.ray(Vec2::ZERO);
        let expected = Vec3::new(4.0, -20.0, -18.0).normalize();
        assert!(r.direction.dot(expected) > 0.99999);
        let hit = flat(0.0).hit(r).unwrap();
        assert!(
            close(hit.point, Vec3::new(14.0, 0.0, 12.0), 1e-3),
            "{hit:?}"
        );
    }

    #[test]
    fn rays_from_a_rotated_camera_go_back_through_the_pixels_they_come_from() {
        // Yawed and pitched, looking south-west: the ray through any pixel lands on the
        // ground point that projects back to that pixel.
        let ground = Ground {
            size: Vec2::splat(500.0),
            heights: (0.0, 0.0),
            height: |_| 0.0,
        };
        let middle = Vec3::new(200.0, 0.0, 200.0);
        for (position, look_at) in [
            (Vec3::new(40.0, 25.0, 4.0), Vec3::new(20.0, 0.0, 20.0)),
            (Vec3::new(5.0, 12.0, 28.0), Vec3::new(30.0, 0.0, 10.0)),
        ] {
            let (position, look_at) = (position + middle, look_at + middle);
            let e = eye(position, look_at);
            for ndc in [
                Vec2::new(0.5, -0.5),
                Vec2::new(-0.8, 0.3),
                Vec2::new(0.9, 0.9),
            ] {
                let hit = ground.hit(e.ray(ndc)).unwrap();
                let back = e.project(hit.point).unwrap();
                assert!(
                    back.distance(ndc) < 1e-4,
                    "{ndc} -> {} -> {back}",
                    hit.point
                );
            }
            // Screen right is the camera's right.
            let right = e.ray(Vec2::new(1.0, 0.0)).direction;
            let left = e.ray(Vec2::new(-1.0, 0.0)).direction;
            let camera_right = e.transform.rotation * Vec3::X;
            assert!((right - left).dot(camera_right) > 0.0);
        }
    }

    #[test]
    fn points_behind_the_eye_do_not_project() {
        let e = eye(Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, 0.0, -10.0));
        assert!(e.project(Vec3::new(0.0, 0.0, -10.0)).is_some());
        assert_eq!(e.project(Vec3::new(0.0, 10.0, 10.0)), None);
    }

    #[test]
    fn rays_hit_the_simulation_ground_at_a_cliff() {
        // Low ground in the west, a plateau one level up from corner x = 8: tile 7 is the
        // cliff, tile 8 the first one on top.
        let mut map = Map::new(16, 16);
        for cy in 0..=16 {
            for cx in 8..=16 {
                map.set_corner_height(cx, cy, Map::STEPS_PER_LEVEL);
            }
        }
        let world = World::new(game_core::Rules::default(), map, 1);
        let g = ground(&world);
        let top = f32::from(Map::STEPS_PER_LEVEL) * STEP_HEIGHT;
        assert_eq!(g.heights, (0.0, top));
        let eye = Vec3::new(2.0, 6.0, 12.5);
        let at = |target: Vec3| g.hit(Ray::new(eye, target - eye)).unwrap();
        // Aimed at the top just past the edge: on top.
        let hit = at(Vec3::new(8.2, top, 4.5));
        assert_eq!(hit.tile, IVec2::new(8, 4), "{hit:?}");
        assert!((hit.point.y - top).abs() < 1e-3);
        // Aimed at the foot: the low tile in front.
        let hit = at(Vec3::new(6.5, 0.0, 4.5));
        assert_eq!(hit.tile, IVec2::new(6, 4), "{hit:?}");
        // From above the plateau looking west, over the edge: down at the foot.
        let eye = Vec3::new(14.0, 6.0, 4.5);
        let hit = g
            .hit(Ray::new(eye, Vec3::new(5.5, 0.0, 4.5) - eye))
            .unwrap();
        assert_eq!(hit.tile, IVec2::new(5, 4), "{hit:?}");
    }
}
