//! The camera maths, free of Bevy's ECS: plain structs and functions, unit-tested below.
//!
//! A [`Rig`] holds two [`Pose`]s. The *target* is what input (or, later, a cutscene script)
//! asks for; the *current* pose eases toward it every frame and is what gets rendered. Direct
//! manipulation (grabbing the ground with a drag, Alt+drag rotation) moves both, so the ground
//! stays under the cursor without lag.
//!
//! Coordinates: map positions are `Vec2` in tile units, x east and y south. In the 3D world the
//! map's x is world x, the map's y is world z, and world y is up.

use std::f32::consts::TAU;

use bevy::math::{Vec2, Vec3};
use bevy::transform::components::Transform;

/// Closest and farthest camera distance from the focus, in tiles.
pub const MIN_DISTANCE: f32 = 5.0;
/// The furthest the camera zooms out, in world units from its focus.
pub const MAX_DISTANCE: f32 = 150.0;
/// Starting distance unless `--zoom` says otherwise.
pub const DEFAULT_DISTANCE: f32 = 40.0;

/// Pitch below the horizon when closest and when farthest away; it steepens in between.
pub const PITCH_NEAR_DEGREES: f32 = 38.0;
pub const PITCH_FAR_DEGREES: f32 = 62.0;
/// Panning speed in camera distances per second, so it feels the same at every zoom.
const PAN_SPEED: f32 = 0.9;
/// Distance factor per wheel notch toward the map.
pub const ZOOM_PER_NOTCH: f32 = 0.88;
/// How fast the current pose catches up with the target: the remaining gap shrinks by a factor
/// e every `1 / FOLLOW_RATE` seconds (about 0.3 s to settle).
const FOLLOW_RATE: f32 = 12.0;
/// The same for the terrain height under the focus and under the eye: slower, so stepping
/// over a cliff lifts the view gently instead of jumping.
const GROUND_RATE: f32 = 5.0;
/// Radius of the area averaged for the ground height, as a fraction of the distance, and its
/// limits in tiles. Averaging an area rather than one point keeps the height from following
/// every ramp and cliff edge the focus crosses.
const GROUND_RADIUS_PER_DISTANCE: f32 = 0.06;
const GROUND_RADIUS_MIN: f32 = 0.75;
const GROUND_RADIUS_MAX: f32 = 5.0;
/// Least height of the eye above the terrain under it, so it never dips into a cliff behind.
const EYE_CLEARANCE: f32 = 1.2;
/// Gaps smaller than these count as caught up.
const SETTLED_POSITION: f32 = 1e-3;
const SETTLED_ANGLE: f32 = 1e-4;

/// Angle below the horizon at `distance`: shallow close up, steeper from far away.
pub fn pitch_at(distance: f32) -> f32 {
    let k = ((distance - MIN_DISTANCE) / (MAX_DISTANCE - MIN_DISTANCE)).clamp(0.0, 1.0);
    let (near, far) = (
        PITCH_NEAR_DEGREES.to_radians(),
        PITCH_FAR_DEGREES.to_radians(),
    );
    near + (far - near) * k.sqrt()
}

/// Panning speed at `distance`, in tiles per second.
pub fn pan_speed(distance: f32) -> f32 {
    distance * PAN_SPEED
}

/// The camera's field of view and the viewport's width / height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lens {
    /// Vertical field of view in radians.
    pub fov: f32,
    pub aspect: f32,
}

impl Lens {
    /// The lens of a perspective projection; `None` for any other kind.
    pub fn of(projection: &bevy::camera::Projection) -> Option<Lens> {
        match projection {
            bevy::camera::Projection::Perspective(p) => Some(Lens {
                fov: p.fov,
                aspect: p.aspect_ratio,
            }),
            _ => None,
        }
    }
}

/// Where the camera looks and from where.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// The point looked at, in map coordinates.
    pub focus: Vec2,
    /// Distance from the eye to the focus, in tiles.
    pub distance: f32,
    /// Compass direction the camera looks in, clockwise from north, in radians. 0 looks north,
    /// with the camera south of the focus.
    pub yaw: f32,
}

impl Pose {
    /// How steeply the camera looks down, in radians below the horizon.
    pub fn pitch(&self) -> f32 {
        pitch_at(self.distance)
    }

    /// Unit map direction the camera looks along (up the screen).
    pub fn forward(&self) -> Vec2 {
        let (sin, cos) = self.yaw.sin_cos();
        Vec2::new(sin, -cos)
    }

    /// Unit map direction to the right of the screen.
    pub fn right(&self) -> Vec2 {
        let (sin, cos) = self.yaw.sin_cos();
        Vec2::new(cos, sin)
    }

    /// Map position right below the eye.
    pub fn eye_ground(&self) -> Vec2 {
        self.focus - self.forward() * self.pitch().cos() * self.distance
    }

    /// The camera transform when the focus sits at height `ground`, with the eye at least at
    /// height `eye_floor` (it then looks down more steeply at the same point).
    pub fn transform(&self, ground: f32, eye_floor: f32) -> Transform {
        let target = Vec3::new(self.focus.x, ground, self.focus.y);
        let eye = self.eye_ground();
        let height = (ground + self.pitch().sin() * self.distance).max(eye_floor);
        Transform::from_xyz(eye.x, height, eye.y).looking_at(target, Vec3::Y)
    }

    /// Where the ray through `ndc` (normalised device coordinates: -1 to 1, y up) meets the
    /// level plane through the focus, as an offset from the focus. `None` above the horizon.
    pub fn ground_offset(&self, lens: Lens, ndc: Vec2) -> Option<Vec2> {
        self.offset_at_height(lens, ndc, 0.0)
    }

    /// Like [`Pose::ground_offset`], for the level plane `height` above the focus. `None` if
    /// the ray doesn't come down to it.
    pub fn offset_at_height(&self, lens: Lens, ndc: Vec2, height: f32) -> Option<Vec2> {
        let camera = self.transform(0.0, f32::NEG_INFINITY);
        let half = (lens.fov / 2.0).tan();
        let dir = camera.rotation * Vec3::new(ndc.x * half * lens.aspect, ndc.y * half, -1.0);
        if dir.y >= -1e-6 || camera.translation.y <= height {
            return None;
        }
        let hit = camera.translation + dir * ((height - camera.translation.y) / dir.y);
        Some(Vec2::new(hit.x, hit.z) - self.focus)
    }
}

/// What a wheel zoom keeps under the cursor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomAnchor {
    pub lens: Lens,
    /// The cursor in normalised device coordinates.
    pub ndc: Vec2,
    /// Height of the point under the cursor above the ground the focus rests on: 0 for the
    /// level plane through the focus.
    pub height: f32,
}

/// The camera state: a target pose, the current pose easing toward it, and the smoothed
/// terrain heights it rests on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rig {
    target: Pose,
    current: Pose,
    map_size: Vec2,
    /// Smoothed terrain height under the focus and under the eye; `None` until the first
    /// [`Rig::update`], which takes them as they are.
    ground: Option<f32>,
    eye_ground: Option<f32>,
}

impl Rig {
    /// A rig on a `map_size` map, already resting at `pose` (clamped to the map and the
    /// distance range).
    pub fn new(map_size: Vec2, pose: Pose) -> Rig {
        let pose = clamp_pose(pose, map_size);
        Rig {
            target: pose,
            current: pose,
            map_size,
            ground: None,
            eye_ground: None,
        }
    }

    /// The pose the camera is heading for.
    pub fn target(&self) -> Pose {
        self.target
    }

    /// The pose the camera is at.
    pub fn current(&self) -> Pose {
        self.current
    }

    /// The smoothed terrain height the focus rests on: the height of the focus in the world.
    /// `None` before the first [`Rig::update`].
    pub fn ground(&self) -> Option<f32> {
        self.ground
    }

    /// Sets where the camera heads for; it eases there. Clamped like [`Rig::new`].
    pub fn set_target(&mut self, pose: Pose) {
        self.target = clamp_pose(pose, self.map_size);
    }

    /// Jumps straight to the target (a cut).
    pub fn snap(&mut self) {
        self.current = self.target;
    }

    /// Whether the current pose has caught up with the target (for cutscene scripts, later).
    pub fn is_settled(&self) -> bool {
        self.current == self.target
    }

    /// Pans the target by `amount` tiles in screen directions: x to the right, y down.
    pub fn pan(&mut self, amount: Vec2) {
        let delta = self.target.right() * amount.x - self.target.forward() * amount.y;
        self.target.focus = clamp_focus(self.target.focus + delta, self.map_size);
    }

    /// Zooms the target by wheel `notches` (positive moves closer). With a cursor, the point
    /// under it in the target view stays under it: the point where its ray meets the level
    /// plane at the anchor's height (the terrain hit under the cursor, when there is one).
    pub fn zoom(&mut self, notches: f32, cursor: Option<ZoomAnchor>) {
        let distance =
            (self.target.distance * ZOOM_PER_NOTCH.powf(notches)).clamp(MIN_DISTANCE, MAX_DISTANCE);
        let mut zoomed = Pose {
            distance,
            ..self.target
        };
        if let Some(ZoomAnchor { lens, ndc, height }) = cursor
            && let (Some(before), Some(after)) = (
                self.target.offset_at_height(lens, ndc, height),
                zoomed.offset_at_height(lens, ndc, height),
            )
        {
            zoomed.focus += before - after;
        }
        self.set_target(zoomed);
    }

    /// Turns the target by `angle` radians (positive turns the view to the right); the view
    /// eases there. [`Rig::turn_now`] turns with no lag.
    pub fn rotate(&mut self, angle: f32) {
        self.target.yaw += angle;
    }

    /// Turns the target back to looking north, the short way round.
    pub fn reset_north(&mut self) {
        self.target.yaw = (self.target.yaw / TAU).round() * TAU;
    }

    /// Moves the view so the ground point under `from` is under `to` (both in normalised
    /// device coordinates): grabbing the ground with the mouse. Moves the current pose and the
    /// target alike, so there is no lag.
    pub fn drag(&mut self, lens: Lens, from: Vec2, to: Vec2) {
        let (Some(a), Some(b)) = (
            self.current.ground_offset(lens, from),
            self.current.ground_offset(lens, to),
        ) else {
            return;
        };
        let delta = a - b;
        self.current.focus = clamp_focus(self.current.focus + delta, self.map_size);
        self.target.focus = clamp_focus(self.target.focus + delta, self.map_size);
    }

    /// Turns the current pose and the target alike by `angle` radians, with no lag.
    pub fn turn_now(&mut self, angle: f32) {
        self.current.yaw += angle;
        self.target.yaw += angle;
    }

    /// Advances the easing by `dt` seconds and returns the camera transform. `height` gives the
    /// terrain height at a map position.
    pub fn update(&mut self, dt: f32, height: impl Fn(Vec2) -> f32) -> Transform {
        let k = 1.0 - (-FOLLOW_RATE * dt).exp();
        let (current, target) = (&mut self.current, self.target);
        current.focus = ease_vec(current.focus, target.focus, k);
        // In proportion, so zooming feels the same near and far.
        let ratio = ease(current.distance.ln(), target.distance.ln(), k, 1e-5);
        current.distance = if ratio == target.distance.ln() {
            target.distance
        } else {
            ratio.exp()
        };
        current.yaw = ease(current.yaw, target.yaw, k, SETTLED_ANGLE);
        // Keep the angles small without changing the gap between them.
        let turns = (current.yaw / TAU).round() * TAU;
        current.yaw -= turns;
        self.target.yaw -= turns;

        let pose = self.current;
        let k = 1.0 - (-GROUND_RATE * dt).exp();
        let radius = (pose.distance * GROUND_RADIUS_PER_DISTANCE)
            .clamp(GROUND_RADIUS_MIN, GROUND_RADIUS_MAX);
        let ground = area_height(&height, pose.focus, radius);
        let ground = ease_option(&mut self.ground, ground, k);
        let eye = area_height(&height, pose.eye_ground(), GROUND_RADIUS_MIN);
        let eye = ease_option(&mut self.eye_ground, eye, k);
        pose.transform(ground, eye + EYE_CLEARANCE)
    }
}

fn clamp_focus(focus: Vec2, map_size: Vec2) -> Vec2 {
    focus.clamp(Vec2::ZERO, map_size)
}

fn clamp_pose(pose: Pose, map_size: Vec2) -> Pose {
    Pose {
        focus: clamp_focus(pose.focus, map_size),
        distance: pose.distance.clamp(MIN_DISTANCE, MAX_DISTANCE),
        yaw: pose.yaw,
    }
}

/// Moves `from` the fraction `k` toward `to`; lands on `to` once closer than `settled`.
fn ease(from: f32, to: f32, k: f32, settled: f32) -> f32 {
    let next = from + (to - from) * k;
    if (to - next).abs() < settled {
        to
    } else {
        next
    }
}

fn ease_vec(from: Vec2, to: Vec2, k: f32) -> Vec2 {
    let next = from.lerp(to, k);
    if next.distance(to) < SETTLED_POSITION {
        to
    } else {
        next
    }
}

/// Eases the remembered value toward `to`, starting at `to` if there is none yet.
fn ease_option(value: &mut Option<f32>, to: f32, k: f32) -> f32 {
    let next = value.map_or(to, |v| v + (to - v) * k);
    *value = Some(next);
    next
}

/// Terrain height averaged over a disc of `radius` around `centre`: a 5×5 grid weighted by a
/// tent, heaviest in the middle.
fn area_height(height: &impl Fn(Vec2) -> f32, centre: Vec2, radius: f32) -> f32 {
    let (mut sum, mut weights) = (0.0, 0.0);
    for i in -2..=2_i32 {
        for j in -2..=2_i32 {
            let weight = (3 - i.abs()) as f32 * (3 - j.abs()) as f32;
            let offset = Vec2::new(i as f32, j as f32) * (radius / 2.0);
            sum += height(centre + offset) * weight;
            weights += weight;
        }
    }
    sum / weights
}

/// Screen direction to scroll in when the cursor is within `margin` pixels of the window's
/// edge: x -1 left, 1 right; y -1 up, 1 down (window coordinates, y down).
pub fn edge_direction(cursor: Vec2, window: Vec2, margin: f32) -> Vec2 {
    let axis = |pos: f32, size: f32| {
        if pos < margin {
            -1.0
        } else if pos > size - margin {
            1.0
        } else {
            0.0
        }
    };
    Vec2::new(axis(cursor.x, window.x), axis(cursor.y, window.y))
}

/// Window position (logical pixels, origin top left) to normalised device coordinates.
pub fn to_ndc(cursor: Vec2, window: Vec2) -> Vec2 {
    Vec2::new(
        cursor.x / window.x * 2.0 - 1.0,
        1.0 - cursor.y / window.y * 2.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: Vec2 = Vec2::new(128.0, 64.0);
    const LENS: Lens = Lens {
        fov: 0.698_131_7, // 40°
        aspect: 16.0 / 9.0,
    };

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn close_vec(a: Vec2, b: Vec2) -> bool {
        a.distance(b) < 1e-3
    }

    fn pose(x: f32, y: f32, distance: f32, yaw_degrees: f32) -> Pose {
        Pose {
            focus: Vec2::new(x, y),
            distance,
            yaw: yaw_degrees.to_radians(),
        }
    }

    fn flat(_: Vec2) -> f32 {
        0.0
    }

    /// Runs `seconds` of frames at 60 Hz.
    fn run(rig: &mut Rig, seconds: f32, height: impl Fn(Vec2) -> f32) -> Transform {
        let mut transform = Transform::IDENTITY;
        for _ in 0..(seconds * 60.0) as usize {
            transform = rig.update(1.0 / 60.0, &height);
        }
        transform
    }

    /// The ground point under `ndc` in `pose`, on a flat map at height 0.
    fn under(pose: Pose, ndc: Vec2) -> Vec2 {
        pose.focus + pose.ground_offset(LENS, ndc).unwrap()
    }

    #[test]
    fn new_clamps_focus_and_distance() {
        let rig = Rig::new(MAP, pose(-5.0, 100.0, 1000.0, 0.0));
        assert_eq!(rig.current().focus, Vec2::new(0.0, 64.0));
        assert_eq!(rig.current().distance, MAX_DISTANCE);
        assert_eq!(rig.target(), rig.current());
        let rig = Rig::new(MAP, pose(0.0, 0.0, 0.0, 0.0));
        assert_eq!(rig.current().distance, MIN_DISTANCE);
    }

    #[test]
    fn pitch_steepens_with_distance() {
        let pitch = |d: f32| pitch_at(d).to_degrees();
        assert!(close(pitch(MIN_DISTANCE), PITCH_NEAR_DEGREES));
        assert!(close(pitch(MAX_DISTANCE), PITCH_FAR_DEGREES));
        assert!(pitch(10.0) < pitch(20.0) && pitch(20.0) < pitch(40.0));
        assert!(pitch(40.0) < pitch(80.0) && pitch(80.0) < pitch(150.0));
        // Changes fastest close up, where a small zoom covers a large share of the view.
        assert!(pitch(15.0) - pitch(5.0) > pitch(150.0) - pitch(140.0));
    }

    #[test]
    fn pan_speed_scales_with_distance() {
        assert!(close(pan_speed(80.0), 2.0 * pan_speed(40.0)));
        assert!(close(pan_speed(10.0) / 10.0, pan_speed(150.0) / 150.0));
        // About one screen height per second or so at every zoom.
        assert!(pan_speed(DEFAULT_DISTANCE) > 20.0 && pan_speed(DEFAULT_DISTANCE) < 60.0);
    }

    #[test]
    fn pan_follows_the_screen_axes_when_rotated() {
        let mut rig = Rig::new(MAP, pose(40.0, 30.0, 40.0, 0.0));
        rig.pan(Vec2::new(5.0, -3.0)); // right and up the screen: east and north
        assert!(close_vec(rig.target().focus, Vec2::new(45.0, 27.0)));
        // Looking east, up the screen is east and right is south.
        let mut rig = Rig::new(MAP, pose(40.0, 30.0, 40.0, 90.0));
        rig.pan(Vec2::new(5.0, -3.0));
        assert!(close_vec(rig.target().focus, Vec2::new(43.0, 35.0)));
    }

    #[test]
    fn pan_stays_on_the_map() {
        let mut rig = Rig::new(MAP, pose(10.0, 10.0, 40.0, 0.0));
        rig.pan(Vec2::new(500.0, -500.0));
        assert_eq!(rig.target().focus, Vec2::new(128.0, 0.0));
        run(&mut rig, 2.0, flat);
        assert_eq!(rig.current().focus, Vec2::new(128.0, 0.0));
    }

    #[test]
    fn current_eases_to_the_target_without_overshoot() {
        let mut rig = Rig::new(MAP, pose(10.0, 10.0, 40.0, 0.0));
        rig.set_target(pose(50.0, 10.0, 20.0, 90.0));
        let mut last = rig.current();
        for _ in 0..15 {
            rig.update(1.0 / 60.0, flat);
            let now = rig.current();
            assert!(now.focus.x > last.focus.x && now.focus.x <= 50.0);
            assert!(now.distance < last.distance && now.distance >= 20.0);
            assert!(now.yaw > last.yaw && now.yaw <= 90f32.to_radians());
            last = now;
        }
        assert!(!rig.is_settled());
        run(&mut rig, 2.0, flat);
        assert!(rig.is_settled());
        assert_eq!(rig.current(), rig.target());
    }

    #[test]
    fn easing_does_not_depend_on_the_frame_rate() {
        let mut a = Rig::new(MAP, pose(10.0, 10.0, 40.0, 0.0));
        a.set_target(pose(50.0, 20.0, 20.0, 45.0));
        let mut b = a;
        a.update(0.1, flat);
        for _ in 0..10 {
            b.update(0.01, flat);
        }
        assert!(close_vec(a.current().focus, b.current().focus));
        assert!(close(a.current().distance, b.current().distance));
        assert!(close(a.current().yaw, b.current().yaw));
    }

    #[test]
    fn snap_cuts_to_the_target() {
        let mut rig = Rig::new(MAP, pose(10.0, 10.0, 40.0, 0.0));
        rig.set_target(pose(60.0, 30.0, 90.0, 30.0));
        rig.snap();
        assert!(rig.is_settled());
        assert_eq!(rig.current().focus, Vec2::new(60.0, 30.0));
    }

    #[test]
    fn zoom_moves_closer_and_clamps() {
        let mut rig = Rig::new(MAP, pose(64.0, 32.0, 40.0, 0.0));
        rig.zoom(1.0, None);
        assert!(close(rig.target().distance, 40.0 * ZOOM_PER_NOTCH));
        assert_eq!(rig.target().focus, Vec2::new(64.0, 32.0));
        rig.zoom(-1.0, None);
        assert!(close(rig.target().distance, 40.0));
        rig.zoom(100.0, None);
        assert_eq!(rig.target().distance, MIN_DISTANCE);
        rig.zoom(-100.0, None);
        assert_eq!(rig.target().distance, MAX_DISTANCE);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_cursor() {
        for yaw in [0.0, 37.0, -120.0] {
            for ndc in [Vec2::new(0.6, 0.7), Vec2::new(-0.9, -0.8), Vec2::ZERO] {
                for notches in [3.0, -2.0, 0.5] {
                    let mut rig = Rig::new(MAP, pose(64.0, 32.0, 40.0, yaw));
                    let before = under(rig.target(), ndc);
                    rig.zoom(
                        notches,
                        Some(ZoomAnchor {
                            lens: LENS,
                            ndc,
                            height: 0.0,
                        }),
                    );
                    let after = under(rig.target(), ndc);
                    assert!(
                        close_vec(before, after),
                        "yaw {yaw} ndc {ndc} notches {notches}: {before} -> {after}"
                    );
                    // And once the view has caught up, it is there on screen too.
                    run(&mut rig, 3.0, flat);
                    assert!(close_vec(under(rig.current(), ndc), before));
                }
            }
        }
    }

    #[test]
    fn zoom_keeps_a_raised_point_under_the_cursor() {
        // The cursor is on a plateau 1.8 above the focus: that point stays under it, where the
        // plane through the focus would have drifted.
        let height = 1.8;
        for yaw in [0.0, 70.0] {
            for ndc in [Vec2::new(0.5, 0.6), Vec2::new(-0.7, -0.4)] {
                let mut rig = Rig::new(MAP, pose(64.0, 32.0, 30.0, yaw));
                let raised = |p: Pose| p.focus + p.offset_at_height(LENS, ndc, height).unwrap();
                let before = raised(rig.target());
                let anchor = ZoomAnchor {
                    lens: LENS,
                    ndc,
                    height,
                };
                rig.zoom(2.0, Some(anchor));
                assert!(close_vec(raised(rig.target()), before), "{yaw} {ndc}");
                // The plane through the focus has moved under the cursor.
                let mut level = Rig::new(MAP, pose(64.0, 32.0, 30.0, yaw));
                level.zoom(
                    2.0,
                    Some(ZoomAnchor {
                        height: 0.0,
                        ..anchor
                    }),
                );
                assert!(!close_vec(raised(level.target()), before));
            }
        }
        // A plane above the eye is never under the cursor.
        let p = pose(64.0, 32.0, 10.0, 0.0);
        assert_eq!(p.offset_at_height(LENS, Vec2::ZERO, 50.0), None);
    }

    #[test]
    fn rotation_turns_and_resets_to_north_the_short_way() {
        let mut rig = Rig::new(MAP, pose(64.0, 32.0, 40.0, 0.0));
        rig.rotate(1.0);
        assert!(close(rig.target().yaw, 1.0));
        run(&mut rig, 3.0, flat);
        assert!(close(rig.current().yaw, 1.0));
        // Turned most of the way round to the right: back to north goes on to the right.
        rig.rotate(4.0);
        rig.reset_north();
        assert!(close(rig.target().yaw, TAU));
        run(&mut rig, 3.0, flat);
        // Angles are kept small once settled.
        assert!(close(rig.current().yaw, 0.0) && close(rig.target().yaw, 0.0));
        rig.rotate(-0.5);
        rig.reset_north();
        assert!(close(rig.target().yaw, 0.0));
    }

    #[test]
    fn rotation_orbits_the_focus() {
        let at = |yaw| {
            let pose = pose(64.0, 32.0, 40.0, yaw);
            (pose.eye_ground(), pose.transform(0.0, f32::NEG_INFINITY))
        };
        let (north, _) = at(0.0);
        let (east, east_camera) = at(90.0);
        let focus = Vec2::new(64.0, 32.0);
        assert!(north.y > focus.y && close(north.x, focus.x)); // south of the focus
        assert!(east.x < focus.x && close(east.y, focus.y)); // west of it, looking east
        assert!(close(north.distance(focus), east.distance(focus)));
        let forward = east_camera.forward();
        assert!(forward.x > 0.0 && close(forward.z, 0.0));
        // The screen's right is south when looking east.
        assert!(east_camera.right().z > 0.99);
    }

    #[test]
    fn camera_looks_at_the_focus_from_the_distance() {
        let pose = pose(30.0, 20.0, 40.0, 0.0);
        let transform = pose.transform(2.0, f32::NEG_INFINITY);
        let target = Vec3::new(30.0, 2.0, 20.0);
        assert!(close(transform.translation.distance(target), 40.0));
        assert!(transform.translation.z > target.z && transform.translation.y > target.y);
        let to_target = (target - transform.translation).normalize();
        assert!(transform.forward().dot(to_target) > 0.9999);
        assert!(close(
            to_target.y.asin().to_degrees(),
            -pitch_at(40.0).to_degrees()
        ));
        // The centre of the screen is the focus.
        assert!(close_vec(
            pose.ground_offset(LENS, Vec2::ZERO).unwrap(),
            Vec2::ZERO
        ));
    }

    #[test]
    fn eye_floor_lifts_the_eye_but_keeps_the_focus() {
        let pose = pose(30.0, 20.0, 10.0, 0.0);
        let low = pose.transform(0.0, f32::NEG_INFINITY);
        let high = pose.transform(0.0, 50.0);
        assert!(close(high.translation.y, 50.0));
        assert!(close(high.translation.x, low.translation.x));
        let to_target = (Vec3::new(30.0, 0.0, 20.0) - high.translation).normalize();
        assert!(high.forward().dot(to_target) > 0.9999);
    }

    #[test]
    fn drag_keeps_the_grabbed_point_under_the_cursor() {
        for yaw in [0.0, 70.0, 200.0] {
            let mut rig = Rig::new(MAP, pose(64.0, 32.0, 30.0, yaw));
            let (from, to) = (Vec2::new(0.2, -0.3), Vec2::new(-0.4, 0.5));
            let grabbed = under(rig.current(), from);
            rig.drag(LENS, from, to);
            assert!(close_vec(under(rig.current(), to), grabbed), "yaw {yaw}");
            assert!(rig.is_settled(), "drag has no lag");
        }
        // Clamped at the map's edge.
        let mut rig = Rig::new(MAP, pose(1.0, 32.0, 30.0, 0.0));
        rig.drag(LENS, Vec2::new(-0.5, 0.0), Vec2::new(0.5, 0.0));
        assert_eq!(rig.current().focus.x, 0.0);
        assert_eq!(rig.target().focus.x, 0.0);
    }

    #[test]
    fn turn_has_no_lag() {
        let mut rig = Rig::new(MAP, pose(64.0, 32.0, 30.0, 0.0));
        rig.turn_now(0.3);
        assert!(rig.is_settled());
        assert!(close(rig.current().yaw, 0.3));
    }

    #[test]
    fn follows_the_terrain_height() {
        let plateau = |p: Vec2| if p.x > 50.0 { 3.0 } else { 0.0 };
        let mut rig = Rig::new(MAP, pose(40.0, 32.0, 20.0, 0.0));
        let start = rig.update(1.0 / 60.0, plateau);
        // Starts resting on the ground as it is, at the right distance.
        assert!(close(
            start.translation.distance(Vec3::new(40.0, 0.0, 32.0)),
            20.0
        ));
        rig.set_target(pose(60.0, 32.0, 20.0, 0.0));
        rig.snap();
        // Lifts gradually, never jumping a large step in one frame.
        let mut last = start.translation.y;
        for _ in 0..30 {
            let y = rig.update(1.0 / 60.0, plateau).translation.y;
            assert!(y >= last && y - last < 0.3, "{last} -> {y}");
            last = y;
        }
        assert!(last < 3.0 + pitch_at(20.0).sin() * 20.0 - 0.1);
        // And settles at the plateau's height.
        let end = run(&mut rig, 3.0, plateau);
        assert!(close(
            end.translation.distance(Vec3::new(60.0, 3.0, 32.0)),
            20.0
        ));
    }

    #[test]
    fn ground_height_is_averaged_over_an_area() {
        let step = |p: Vec2| if p.x > 50.0 { 1.0 } else { 0.0 };
        let at_edge = area_height(&step, Vec2::new(50.0, 0.0), 2.0);
        assert!(at_edge > 0.2 && at_edge < 0.8);
        assert!(close(area_height(&step, Vec2::new(60.0, 0.0), 2.0), 1.0));
        assert!(close(area_height(&|_| 2.5, Vec2::ZERO, 5.0), 2.5));
    }

    #[test]
    fn eye_stays_above_a_cliff_behind_it() {
        // A high cliff south of the focus, right under a close camera.
        let cliff = |p: Vec2| if p.y > 33.5 { 6.0 } else { 0.0 };
        let mut rig = Rig::new(MAP, pose(64.0, 32.0, MIN_DISTANCE, 0.0));
        let transform = run(&mut rig, 3.0, cliff);
        assert!(transform.translation.y >= 6.0 + EYE_CLEARANCE - 0.01);
    }

    #[test]
    fn edge_scroll_direction() {
        let window = Vec2::new(800.0, 600.0);
        assert_eq!(
            edge_direction(Vec2::new(400.0, 300.0), window, 4.0),
            Vec2::ZERO
        );
        assert_eq!(
            edge_direction(Vec2::new(0.0, 300.0), window, 4.0),
            Vec2::new(-1.0, 0.0)
        );
        assert_eq!(
            edge_direction(Vec2::new(799.0, 0.0), window, 4.0),
            Vec2::new(1.0, -1.0)
        );
        assert_eq!(
            edge_direction(Vec2::new(10.0, 599.5), window, 4.0),
            Vec2::new(0.0, 1.0)
        );
    }

    #[test]
    fn window_to_ndc() {
        let window = Vec2::new(800.0, 600.0);
        assert_eq!(to_ndc(Vec2::new(400.0, 300.0), window), Vec2::ZERO);
        assert_eq!(to_ndc(Vec2::ZERO, window), Vec2::new(-1.0, 1.0));
        assert_eq!(to_ndc(window, window), Vec2::new(1.0, -1.0));
    }
}
