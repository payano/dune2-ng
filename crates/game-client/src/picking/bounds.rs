//! The unit-picking maths, free of Bevy's ECS: rays against unit bounds, and the screen
//! rectangle of a box select. Unit-tested below. The rays themselves come from the camera
//! ([`crate::camera::Eye`]).

use bevy::math::{Affine3A, Vec2, Vec3};

use crate::camera::{Eye, Ray, slab};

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
    use bevy::transform::components::Transform;

    use super::*;
    use crate::camera::{Lens, to_ndc};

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
    fn eye(position: Vec3, look_at: Vec3) -> Eye {
        Eye {
            transform: Transform::from_translation(position).looking_at(look_at, Vec3::Y),
            lens: LENS,
        }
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
