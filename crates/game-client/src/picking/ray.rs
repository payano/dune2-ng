//! The picking maths, free of Bevy's ECS: rays through the screen, ray against the height
//! field, ray against unit bounds, and the screen rectangle of a box select. Unit-tested below.
//!
//! Coordinates as in [`crate::camera`]: map x is world x, map y is world z, world y is up; one
//! tile is one world unit.

use bevy::math::{Affine3A, IVec2, Vec2, Vec3};
use bevy::transform::components::Transform;

use crate::camera::Lens;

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
fn slab(origin: Vec3, dir: Vec3, min: Vec3, max: Vec3) -> Option<(f32, f32)> {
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

/// A box around a unit: `local` in the unit's own space, placed in the world by `world`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub world: Affine3A,
    pub min: Vec3,
    pub max: Vec3,
}

impl Bounds {
    /// The box's centre in the world.
    pub fn centre(&self) -> Vec3 {
        self.world.transform_point3((self.min + self.max) / 2.0)
    }

    /// Distance along `ray` to where it enters the box (0 if it starts inside), in units of
    /// the ray's unit direction; `None` if it misses.
    pub fn hit(&self, ray: Ray) -> Option<f32> {
        let to_local = self.world.inverse();
        let origin = to_local.transform_point3(ray.origin);
        // Not normalised, so distances along it equal distances along the world ray, even
        // when the placement scales.
        let dir = to_local.transform_vector3(ray.direction);
        let (enter, _) = slab(origin, dir, self.min, self.max)?;
        Some(enter.max(0.0))
    }
}

/// The unit whose bounds `ray` hits first, and the distance, among `units`; only hits no
/// farther than `limit` count (the terrain hit, so units behind a hill are not picked).
pub fn nearest_unit<T>(
    ray: Ray,
    units: impl IntoIterator<Item = (T, Bounds)>,
    limit: f32,
) -> Option<(T, f32)> {
    units
        .into_iter()
        .filter_map(|(id, bounds)| Some((id, bounds.hit(ray)?)))
        .filter(|&(_, t)| t <= limit)
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Normalised device coordinates to window position (logical pixels, origin top left).
pub fn to_pixels(ndc: Vec2, viewport: Vec2) -> Vec2 {
    Vec2::new(
        (ndc.x + 1.0) / 2.0 * viewport.x,
        (1.0 - ndc.y) / 2.0 * viewport.y,
    )
}

/// The units among `units` (an id and a world point each, such as the bounds' centre) that
/// show inside the screen rectangle with corners `a` and `b` (window pixels, in any order: the
/// drag can go in every direction). Units behind the eye never count.
pub fn box_select<T>(
    eye: &Eye,
    viewport: Vec2,
    a: Vec2,
    b: Vec2,
    units: impl IntoIterator<Item = (T, Vec3)>,
) -> Vec<T> {
    let (min, max) = (a.min(b), a.max(b));
    units
        .into_iter()
        .filter(|(_, point)| {
            eye.project(*point).is_some_and(|ndc| {
                let p = to_pixels(ndc, viewport);
                p.cmpge(min).all() && p.cmple(max).all()
            })
        })
        .map(|(id, _)| id)
        .collect()
}

#[cfg(test)]
mod tests {
    use bevy::math::Quat;

    use super::*;
    use crate::camera::to_ndc;

    const LENS: Lens = Lens {
        fov: 0.698_131_7, // 40°
        aspect: 16.0 / 9.0,
    };
    const VIEWPORT: Vec2 = Vec2::new(1600.0, 900.0);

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

    fn unit_at(x: f32, z: f32, yaw: f32) -> Bounds {
        Bounds {
            world: Affine3A::from_rotation_translation(
                Quat::from_rotation_y(yaw),
                Vec3::new(x, 0.0, z),
            ),
            min: Vec3::new(-0.3, 0.0, -0.6),
            max: Vec3::new(0.3, 0.5, 0.6),
        }
    }

    #[test]
    fn unit_bounds_are_hit_or_missed() {
        let unit = unit_at(10.0, 10.0, 0.0);
        // Down onto the roof.
        let t = unit
            .hit(ray(Vec3::new(10.0, 5.0, 10.0), Vec3::new(10.0, 0.0, 10.0)))
            .unwrap();
        assert!((t - 4.5).abs() < 1e-4);
        // Beside it: 0.4 to the east, outside its half width of 0.3...
        assert_eq!(
            unit.hit(ray(Vec3::new(10.4, 5.0, 10.0), Vec3::new(10.4, 0.0, 10.0))),
            None
        );
        // ...but inside once it is turned a quarter, lengthwise east-west.
        let turned = unit_at(10.0, 10.0, std::f32::consts::FRAC_PI_2);
        assert!(
            turned
                .hit(ray(Vec3::new(10.4, 5.0, 10.0), Vec3::new(10.4, 0.0, 10.0)))
                .is_some()
        );
        // Pointing away.
        assert_eq!(
            unit.hit(ray(Vec3::new(10.0, 5.0, 10.0), Vec3::new(10.0, 9.0, 10.0))),
            None
        );
        // Over it, at a slant.
        assert_eq!(
            unit.hit(ray(Vec3::new(5.0, 3.0, 10.0), Vec3::new(15.0, 0.0, 10.0))),
            None
        );
        // Scaled placement: distances stay world distances.
        let big = Bounds {
            world: Affine3A::from_scale_rotation_translation(
                Vec3::splat(2.0),
                Quat::IDENTITY,
                Vec3::new(10.0, 0.0, 10.0),
            ),
            ..unit
        };
        let t = big
            .hit(ray(Vec3::new(10.0, 5.0, 10.0), Vec3::new(10.0, 0.0, 10.0)))
            .unwrap();
        assert!((t - 4.0).abs() < 1e-4);
    }

    #[test]
    fn bounds_centres_follow_the_placement() {
        let mut unit = unit_at(10.0, 20.0, std::f32::consts::FRAC_PI_2);
        assert!(close(unit.centre(), Vec3::new(10.0, 0.25, 20.0), 1e-5));
        // Off-centre bounds (a long gun forward, -z) turn with the unit: a quarter turn to the
        // left points -z to -x.
        unit.min.z = -1.0;
        assert!(close(unit.centre(), Vec3::new(9.8, 0.25, 20.0), 1e-5));
    }

    #[test]
    fn the_nearest_unit_wins_and_the_ground_can_hide_units() {
        // Three units in a row along x, a ray along the row from the east at roof height.
        let units = [
            ("west", unit_at(4.0, 5.0, 0.0)),
            ("east", unit_at(8.0, 5.0, 0.0)),
            ("middle", unit_at(6.0, 5.0, 0.0)),
        ];
        let r = ray(Vec3::new(20.0, 0.25, 5.0), Vec3::new(0.0, 0.25, 5.0));
        let (id, t) = nearest_unit(r, units, f32::INFINITY).unwrap();
        assert_eq!(id, "east");
        assert!((t - 11.7).abs() < 1e-4);
        // A hill nearer than all of them hides them.
        assert_eq!(nearest_unit(r, units, 10.0), None);
        // Nothing in the way of a ray elsewhere.
        let r = ray(Vec3::new(20.0, 0.25, 9.0), Vec3::new(0.0, 0.25, 9.0));
        assert_eq!(nearest_unit(r, units, f32::INFINITY), None);
    }

    #[test]
    fn box_select_takes_units_inside_a_rectangle_dragged_any_way() {
        let e = eye(Vec3::new(10.0, 20.0, 30.0), Vec3::new(10.0, 0.0, 10.0));
        let units: Vec<(u32, Vec3)> = (0..5)
            .map(|i| (i, Vec3::new(6.0 + 2.0 * i as f32, 0.25, 10.0)))
            .collect();
        let pixel = |p: Vec3| to_pixels(e.project(p).unwrap(), VIEWPORT);
        // A box around units 1 to 3, about the middle of the screen.
        let (lo, hi) = (pixel(units[1].1), pixel(units[3].1));
        let pad = Vec2::splat(10.0);
        let (top_left, bottom_right) = (lo.min(hi) - pad, lo.max(hi) + pad);
        let top_right = Vec2::new(bottom_right.x, top_left.y);
        let bottom_left = Vec2::new(top_left.x, bottom_right.y);
        for (a, b) in [
            (top_left, bottom_right),
            (bottom_right, top_left),
            (top_right, bottom_left),
            (bottom_left, top_right),
        ] {
            assert_eq!(
                box_select(&e, VIEWPORT, a, b, units.iter().copied()),
                vec![1, 2, 3],
                "{a} to {b}"
            );
        }
        // An empty box and a box elsewhere select nothing.
        assert!(box_select(&e, VIEWPORT, lo, lo, units.iter().copied()).len() <= 1);
        assert!(
            box_select(
                &e,
                VIEWPORT,
                Vec2::ZERO,
                Vec2::splat(50.0),
                units.iter().copied()
            )
            .is_empty()
        );
        // The whole screen selects all; a unit behind the camera never.
        let mut all = units.clone();
        all.push((9, Vec3::new(10.0, 0.0, 40.0)));
        assert_eq!(
            box_select(&e, VIEWPORT, Vec2::ZERO, VIEWPORT, all),
            vec![0, 1, 2, 3, 4]
        );
    }

    #[test]
    fn pixels_and_ndc_convert_both_ways() {
        for p in [Vec2::ZERO, VIEWPORT, Vec2::new(400.0, 700.0)] {
            assert!(to_pixels(to_ndc(p, VIEWPORT), VIEWPORT).distance(p) < 1e-3);
        }
        assert_eq!(to_ndc(VIEWPORT / 2.0, VIEWPORT), Vec2::ZERO);
        assert_eq!(to_ndc(Vec2::ZERO, VIEWPORT), Vec2::new(-1.0, 1.0));
    }
}
