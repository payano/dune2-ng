//! Mouse and keyboard control of the [`Camera`].
//!
//! - WASD or the arrow keys scroll, and so does pushing the cursor against a screen edge
//!   (fullscreen only, see [`CameraControl::update`]).
//! - Dragging with the middle mouse button moves the map with the cursor.
//! - The mouse wheel zooms in steps toward the cursor.
//!
//! The decisions are pure functions, unit-tested below; [`CameraControl::update`] only reads
//! macroquad's input and feeds them.

use macroquad::input::utils::{register_input_subscriber, repeat_all_miniquad_input};
use macroquad::miniquad::{EventHandler, KeyMods};
use macroquad::prelude::*;

use crate::camera::Camera;

/// Keyboard and edge scroll speed in logical pixels per second: the same on screen at every
/// zoom, so scrolling always feels alike.
const SCROLL_SPEED: f32 = 1400.0;

/// Width of the band along each screen edge that scrolls, in logical pixels.
const EDGE_MARGIN: f32 = 4.0;

/// Longest frame time applied to scrolling, in seconds, so a stall does not jump the view.
const MAX_FRAME_TIME: f32 = 0.1;

/// Shortest time between zoom steps while the wheel keeps turning the same way, in seconds.
const WHEEL_REPEAT_INTERVAL: f32 = 0.12;

/// Applies input to the camera each frame.
pub struct CameraControl {
    focus: FocusTracker,
    wheel: WheelSteps,
    /// The world point held by a middle-button drag in progress.
    grabbed: Option<Vec2>,
}

impl CameraControl {
    #[must_use]
    pub fn new() -> CameraControl {
        CameraControl {
            focus: FocusTracker::new(),
            wheel: WheelSteps::default(),
            grabbed: None,
        }
    }

    /// Call once per frame, before drawing. `edge_scroll` enables scrolling at the screen
    /// edges; pass it only in fullscreen: macroquad does not report the cursor leaving a
    /// window, so a cursor left outside a window's edge would scroll forever. It is also
    /// paused while the window has lost focus.
    pub fn update(&mut self, camera: &mut Camera, edge_scroll: bool) {
        self.focus.poll();
        sync_viewport(camera);
        let dpi = screen_dpi_scale();
        let dt = get_frame_time().min(MAX_FRAME_TIME);
        let cursor = Vec2::from(mouse_position()) * dpi;

        let steps = self.wheel.update(mouse_wheel().1, dt);
        if steps != 0 {
            camera.zoom_at(steps, cursor);
        }

        if is_mouse_button_pressed(MouseButton::Middle) {
            self.grabbed = Some(camera.screen_to_world(cursor));
        }
        if !is_mouse_button_down(MouseButton::Middle) {
            self.grabbed = None;
        }
        if let Some(grabbed) = self.grabbed {
            camera.drag(grabbed, cursor);
            return;
        }

        let keys = key_direction(
            is_key_down(KeyCode::A) || is_key_down(KeyCode::Left),
            is_key_down(KeyCode::D) || is_key_down(KeyCode::Right),
            is_key_down(KeyCode::W) || is_key_down(KeyCode::Up),
            is_key_down(KeyCode::S) || is_key_down(KeyCode::Down),
        );
        let edge = if edge_scroll && self.focus.focused {
            let logical_cursor = cursor / dpi;
            edge_direction(
                logical_cursor,
                vec2(screen_width(), screen_height()),
                EDGE_MARGIN,
            )
        } else {
            Vec2::ZERO
        };
        let direction = (keys + edge)
            .clamp(Vec2::NEG_ONE, Vec2::ONE)
            .normalize_or_zero();
        camera.scroll(direction * SCROLL_SPEED * dpi * dt);
    }
}

/// Tells the camera the current window size, which changes on resize and fullscreen toggles.
pub fn sync_viewport(camera: &mut Camera) {
    camera.set_viewport(physical_screen_size());
}

/// The window size in physical pixels.
#[must_use]
pub fn physical_screen_size() -> Vec2 {
    (vec2(screen_width(), screen_height()) * screen_dpi_scale()).round()
}

/// Unit-length-or-less direction from the held arrow keys: x grows east, y grows south.
/// Opposite keys cancel out.
fn key_direction(left: bool, right: bool, up: bool, down: bool) -> Vec2 {
    let axis = |negative: bool, positive: bool| f32::from(i8::from(positive) - i8::from(negative));
    vec2(axis(left, right), axis(up, down)).normalize_or_zero()
}

/// Scroll direction from a cursor at `cursor` within the `screen` rectangle: toward each edge
/// whose `margin`-wide band the cursor is in. Zero for a cursor outside the screen, which
/// some platforms report while the cursor is elsewhere.
fn edge_direction(cursor: Vec2, screen: Vec2, margin: f32) -> Vec2 {
    let inside = cursor.cmpge(Vec2::ZERO).all() && cursor.cmplt(screen).all();
    if !inside {
        return Vec2::ZERO;
    }
    let axis = |p: f32, len: f32| {
        if p < margin {
            -1.0
        } else if p >= len - margin {
            1.0
        } else {
            0.0
        }
    };
    vec2(axis(cursor.x, screen.x), axis(cursor.y, screen.y))
}

/// Turns raw wheel movement into zoom steps.
///
/// Platforms report wheel movement in different units: 1 per notch on X11, 120 on Windows,
/// fractional and continuous from touchpads and macOS. Only the direction is used: the first
/// movement after a pause, or a reversal, is one step right away; while the wheel keeps turning
/// the same way, there is at most one step per [`WHEEL_REPEAT_INTERVAL`]. A notch is one step,
/// and a touchpad swipe streaming events every frame cannot run away.
#[derive(Debug, Default)]
struct WheelSteps {
    /// Time until another step in the same direction is allowed.
    cooldown: f32,
    /// Sign of the last step.
    last_direction: i32,
}

impl WheelSteps {
    /// Feeds one frame's vertical wheel movement (positive is away from the user, zooming in)
    /// and the frame time. Returns the zoom steps to apply: -1, 0 or 1.
    fn update(&mut self, wheel_y: f32, dt: f32) -> i32 {
        self.cooldown = (self.cooldown - dt).max(0.0);
        let direction = if wheel_y > 0.0 {
            1
        } else if wheel_y < 0.0 {
            -1
        } else {
            return 0;
        };
        if direction == self.last_direction && self.cooldown > 0.0 {
            return 0;
        }
        self.last_direction = direction;
        self.cooldown = WHEEL_REPEAT_INTERVAL;
        direction
    }
}

/// Whether the window has keyboard focus, from miniquad's events.
///
/// Focus loss arrives as a "minimized" event on X11, Windows, macOS and the web. Focus gain is
/// reported only on X11 and the web, so a key press or mouse click, which only a focused window
/// receives, also counts as regained focus.
struct FocusTracker {
    subscriber: usize,
    focused: bool,
}

impl FocusTracker {
    fn new() -> FocusTracker {
        FocusTracker {
            subscriber: register_input_subscriber(),
            focused: true,
        }
    }

    /// Processes the events since the last call. Call once per frame.
    fn poll(&mut self) {
        let subscriber = self.subscriber;
        repeat_all_miniquad_input(self, subscriber);
    }
}

impl EventHandler for FocusTracker {
    fn update(&mut self) {}

    fn draw(&mut self) {}

    fn window_minimized_event(&mut self) {
        self.focused = false;
    }

    fn window_restored_event(&mut self) {
        self.focused = true;
    }

    fn key_down_event(&mut self, _keycode: KeyCode, _keymods: KeyMods, _repeat: bool) {
        self.focused = true;
    }

    fn mouse_button_down_event(&mut self, _button: MouseButton, _x: f32, _y: f32) {
        self.focused = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f32 = 1.0 / 60.0;

    #[test]
    fn keys_give_unit_directions() {
        assert_eq!(key_direction(false, false, false, false), Vec2::ZERO);
        assert_eq!(key_direction(true, false, false, false), vec2(-1.0, 0.0));
        assert_eq!(key_direction(false, false, false, true), vec2(0.0, 1.0));
        assert_eq!(key_direction(true, true, true, true), Vec2::ZERO);
        let diagonal = key_direction(false, true, true, false);
        assert!((diagonal.length() - 1.0).abs() < 1e-6, "{diagonal}");
        assert!(diagonal.x > 0.0 && diagonal.y < 0.0);
    }

    #[test]
    fn edges_scroll_toward_themselves() {
        let screen = vec2(1600.0, 900.0);
        let dir = |x: f32, y: f32| edge_direction(vec2(x, y), screen, 4.0);
        assert_eq!(dir(800.0, 450.0), Vec2::ZERO);
        assert_eq!(dir(0.0, 450.0), vec2(-1.0, 0.0));
        assert_eq!(dir(3.9, 450.0), vec2(-1.0, 0.0));
        assert_eq!(dir(4.0, 450.0), Vec2::ZERO);
        assert_eq!(dir(1599.0, 450.0), vec2(1.0, 0.0));
        assert_eq!(dir(1595.9, 450.0), Vec2::ZERO);
        assert_eq!(dir(800.0, 0.0), vec2(0.0, -1.0));
        assert_eq!(dir(800.0, 899.0), vec2(0.0, 1.0));
        assert_eq!(dir(0.0, 899.0), vec2(-1.0, 1.0));
    }

    #[test]
    fn cursor_outside_the_screen_does_not_scroll() {
        let screen = vec2(1600.0, 900.0);
        for cursor in [
            vec2(-1.0, 450.0),
            vec2(1600.0, 450.0),
            vec2(800.0, -5.0),
            vec2(800.0, 900.0),
        ] {
            assert_eq!(edge_direction(cursor, screen, 4.0), Vec2::ZERO, "{cursor}");
        }
    }

    #[test]
    fn one_notch_is_one_step_whatever_its_size() {
        for delta in [1.0, 120.0, 0.05, 3.7] {
            let mut wheel = WheelSteps::default();
            assert_eq!(wheel.update(delta, FRAME), 1, "{delta}");
            assert_eq!(wheel.update(0.0, FRAME), 0);
            let mut wheel = WheelSteps::default();
            assert_eq!(wheel.update(-delta, FRAME), -1, "{delta}");
        }
    }

    #[test]
    fn separate_notches_each_step() {
        let mut wheel = WheelSteps::default();
        let mut steps = 0;
        // A notch every 0.2 s for two seconds.
        for frame in 0..120 {
            let delta = if frame % 12 == 0 { 1.0 } else { 0.0 };
            steps += wheel.update(delta, FRAME);
        }
        assert_eq!(steps, 10);
    }

    #[test]
    fn continuous_scrolling_is_rate_limited() {
        let mut wheel = WheelSteps::default();
        // A touchpad streaming small deltas every frame for one second.
        let steps: i32 = (0..60).map(|_| wheel.update(0.3, FRAME)).sum();
        let most = (1.0 / WHEEL_REPEAT_INTERVAL).ceil() as i32;
        assert!((1..=most).contains(&steps), "{steps} steps");
    }

    #[test]
    fn reversing_steps_right_away() {
        let mut wheel = WheelSteps::default();
        assert_eq!(wheel.update(1.0, FRAME), 1);
        assert_eq!(wheel.update(1.0, FRAME), 0);
        assert_eq!(wheel.update(-1.0, FRAME), -1);
        assert_eq!(wheel.update(1.0, FRAME), 1);
    }

    #[test]
    fn the_same_direction_steps_again_after_the_interval() {
        let mut wheel = WheelSteps::default();
        assert_eq!(wheel.update(1.0, FRAME), 1);
        assert_eq!(wheel.update(1.0, WHEEL_REPEAT_INTERVAL / 2.0), 0);
        assert_eq!(wheel.update(1.0, WHEEL_REPEAT_INTERVAL / 2.0), 1);
    }
}
