//! Window configuration and fullscreen switching.

use macroquad::miniquad;
use macroquad::prelude::*;

use crate::args::Mode;

/// Working title until the game's real name is chosen.
const TITLE: &str = "Untitled RTS";

/// Size of the window when not fullscreen, and of every screenshot, in physical pixels.
const WINDOW_WIDTH: u32 = 1600;
const WINDOW_HEIGHT: u32 = 900;

/// Window settings for `mode`.
///
/// Screenshot mode uses a fixed-size, non-resizable window without high-dpi scaling,
/// so the captured framebuffer is `WINDOW_WIDTH` x `WINDOW_HEIGHT` on every machine
/// (unless a tiling window manager overrides the size; the capture reports the real size).
pub fn conf(mode: &Mode) -> Conf {
    let (fullscreen, interactive) = match mode {
        Mode::Play { fullscreen, .. } => (*fullscreen, true),
        Mode::Screenshot { .. } => (false, false),
    };
    Conf {
        window_title: TITLE.to_owned(),
        window_width: WINDOW_WIDTH as i32,
        window_height: WINDOW_HEIGHT as i32,
        fullscreen,
        high_dpi: interactive,
        window_resizable: interactive,
        ..Default::default()
    }
}

/// Tracks the fullscreen state and switches it on F11 or Alt+Enter.
///
/// macroquad cannot report whether the window is fullscreen, so the state is tracked here.
pub struct Display {
    fullscreen: bool,
}

impl Display {
    pub fn new(fullscreen: bool) -> Self {
        Self { fullscreen }
    }

    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    /// Call once per frame, before drawing.
    pub fn handle_input(&mut self) {
        if toggle_requested() {
            self.set_fullscreen(!self.fullscreen);
        }
    }

    fn set_fullscreen(&mut self, fullscreen: bool) {
        self.fullscreen = fullscreen;
        set_fullscreen(fullscreen);
        if !fullscreen {
            // On X11, miniquad leaves fullscreen by unmapping and remapping the window, after
            // which the window manager can keep it screen-sized (GNOME's mutter does). Ask for
            // the windowed size explicitly, in physical pixels like the window from `conf`.
            miniquad::window::set_window_size(WINDOW_WIDTH, WINDOW_HEIGHT);
        }
    }
}

fn toggle_requested() -> bool {
    let alt = is_key_down(KeyCode::LeftAlt) || is_key_down(KeyCode::RightAlt);
    let enter = is_key_pressed(KeyCode::Enter) || is_key_pressed(KeyCode::KpEnter);
    is_key_pressed(KeyCode::F11) || (alt && enter)
}
