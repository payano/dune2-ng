//! Window configuration, fullscreen switching and quitting.

use bevy::prelude::*;
use bevy::window::{ExitCondition, MonitorSelection, PrimaryWindow, WindowMode, WindowResolution};

/// Working title until the game's real name is chosen.
const TITLE: &str = "Untitled RTS";

/// Size of the window when not fullscreen, in logical pixels.
const WINDOW_WIDTH: u32 = 1600;
const WINDOW_HEIGHT: u32 = 900;

/// The window for interactive play.
pub fn window_plugin(fullscreen: bool) -> WindowPlugin {
    WindowPlugin {
        primary_window: Some(Window {
            title: TITLE.to_owned(),
            resolution: WindowResolution::new(WINDOW_WIDTH, WINDOW_HEIGHT),
            mode: window_mode(fullscreen, MonitorSelection::Primary),
            ..default()
        }),
        ..default()
    }
}

/// No window at all (screenshot mode). The app exits only when told to.
pub fn headless_window_plugin() -> WindowPlugin {
    WindowPlugin {
        primary_window: None,
        exit_condition: ExitCondition::DontExit,
        ..default()
    }
}

fn window_mode(fullscreen: bool, monitor: MonitorSelection) -> WindowMode {
    if fullscreen {
        WindowMode::BorderlessFullscreen(monitor)
    } else {
        WindowMode::Windowed
    }
}

/// F11 or Alt+Enter toggles fullscreen on the monitor the window is on.
pub fn toggle_fullscreen(
    keys: Res<ButtonInput<KeyCode>>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
) {
    if !toggle_requested(&keys) {
        return;
    }
    let fullscreen = matches!(window.mode, WindowMode::Windowed);
    window.mode = window_mode(fullscreen, MonitorSelection::Current);
    if !fullscreen {
        // Window managers may keep the window screen-sized after leaving fullscreen; ask for
        // the windowed size explicitly.
        window
            .resolution
            .set(WINDOW_WIDTH as f32, WINDOW_HEIGHT as f32);
    }
}

fn toggle_requested(keys: &ButtonInput<KeyCode>) -> bool {
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    let enter = keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter]);
    keys.just_pressed(KeyCode::F11) || (alt && enter)
}

/// Esc quits.
pub fn quit_on_escape(keys: Res<ButtonInput<KeyCode>>, mut exit: MessageWriter<AppExit>) {
    if keys.just_pressed(KeyCode::Escape) {
        exit.write(AppExit::Success);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pressed(held: &[KeyCode], just: &[KeyCode]) -> bool {
        let mut keys = ButtonInput::<KeyCode>::default();
        for &key in held {
            keys.press(key);
            // Not "just pressed" any more after the frame it went down.
            keys.clear_just_pressed(key);
        }
        for &key in just {
            keys.press(key);
        }
        toggle_requested(&keys)
    }

    #[test]
    fn toggle_keys() {
        assert!(pressed(&[], &[KeyCode::F11]));
        assert!(pressed(&[KeyCode::AltLeft], &[KeyCode::Enter]));
        assert!(pressed(&[KeyCode::AltRight], &[KeyCode::NumpadEnter]));
        assert!(!pressed(&[], &[KeyCode::Enter]));
        assert!(!pressed(&[KeyCode::Enter], &[KeyCode::AltLeft]));
        assert!(!pressed(&[KeyCode::F11], &[]));
    }

    #[test]
    fn window_follows_mode() {
        let window = |fullscreen| window_plugin(fullscreen).primary_window.expect("window");
        assert_eq!(
            window(true).mode,
            WindowMode::BorderlessFullscreen(MonitorSelection::Primary)
        );
        assert_eq!(window(false).mode, WindowMode::Windowed);
        assert!(headless_window_plugin().primary_window.is_none());
    }
}
