//! Game speed: P pauses, − and + (main row or keypad) step from 0.5× to 8×.
//!
//! Speed scales Bevy's virtual time, which feeds the fixed-timestep accumulator: at 2× twice
//! as many ticks run per real second; a tick's contents never change, so the simulation stays
//! deterministic at any speed. Pausing stops virtual time, so no ticks run and units stand
//! still where they are drawn. Things that are not game time (camera, frame-time overlay)
//! use real time and keep working while paused.

use bevy::input::keyboard::Key;
use bevy::prelude::*;

/// Pauses the game and resumes it.
pub const PAUSE_KEY: KeyCode = KeyCode::KeyP;
/// The keypad's − and +, by position (in case the keypad types no character).
const KEYPAD: [(KeyCode, i32); 2] = [(KeyCode::NumpadSubtract, -1), (KeyCode::NumpadAdd, 1)];

/// The speeds − and + step through.
pub const STEPS: [f32; 8] = [0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0, 8.0];
/// Index of 1× in [`STEPS`].
const NORMAL: usize = 2;

/// Changes the game speed and pauses from the keyboard.
pub(super) struct SpeedPlugin;

impl Plugin for SpeedPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GameSpeed>().add_systems(
            Update,
            (keys, apply.run_if(resource_changed::<GameSpeed>)).chain(),
        );
    }
}

/// The chosen speed and whether the game is paused.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameSpeed {
    step: usize,
    pub paused: bool,
}

impl Default for GameSpeed {
    fn default() -> GameSpeed {
        GameSpeed {
            step: NORMAL,
            paused: false,
        }
    }
}

impl GameSpeed {
    /// Game seconds per real second while running.
    pub fn factor(self) -> f32 {
        STEPS[self.step]
    }

    /// The next speed up; the fastest stays.
    pub fn faster(self) -> GameSpeed {
        GameSpeed {
            step: (self.step + 1).min(STEPS.len() - 1),
            ..self
        }
    }

    /// The next speed down; the slowest stays.
    pub fn slower(self) -> GameSpeed {
        GameSpeed {
            step: self.step.saturating_sub(1),
            ..self
        }
    }

    /// For the overlay and the top bar: `1x`, `0.75x`, `8x paused` (a plain x: the default
    /// font has no ×).
    pub fn label(self) -> String {
        let paused = if self.paused { " paused" } else { "" };
        format!("{}x{paused}", self.factor())
    }
}

/// The speed step a key asks for: −1 slower, +1 faster, 0 none. − and + go by the character
/// they type, not their position, so they are the keys labelled − and + on any layout (on a
/// Nordic keyboard the + key sits where a US keyboard has −). `=` counts as +, since US
/// layouts put + on it with Shift.
pub fn speed_step(key: &Key) -> i32 {
    match key {
        Key::Character(c) => match c.as_str() {
            "-" => -1,
            "+" | "=" => 1,
            _ => 0,
        },
        _ => 0,
    }
}

fn keys(
    keys: Res<ButtonInput<KeyCode>>,
    typed: Option<Res<ButtonInput<Key>>>,
    mut speed: ResMut<GameSpeed>,
) {
    let mut next = *speed;
    if keys.just_pressed(PAUSE_KEY) {
        next.paused = !next.paused;
    }
    let mut step: i32 = typed.map_or(0, |t| t.get_just_pressed().map(speed_step).sum());
    if step == 0 {
        // A keypad that types a character was counted above already.
        step = KEYPAD
            .iter()
            .filter(|(code, _)| keys.just_pressed(*code))
            .map(|(_, s)| s)
            .sum();
    }
    match step.signum() {
        -1 => next = next.slower(),
        1 => next = next.faster(),
        _ => {}
    }
    speed.set_if_neq(next);
}

/// Carries the speed over to virtual time.
fn apply(speed: Res<GameSpeed>, mut time: ResMut<Time<Virtual>>) {
    time.set_relative_speed(speed.factor());
    if speed.paused {
        time.pause();
    } else {
        time.unpause();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;
    use game_core::{Map, World};

    use super::*;
    use crate::sim::{Sim, SimPlugin};

    #[test]
    fn steps_from_half_to_eight_and_stop_at_the_ends() {
        let mut speed = GameSpeed::default();
        assert_eq!(speed.factor(), 1.0);
        for _ in 0..10 {
            speed = speed.slower();
        }
        assert_eq!(speed.factor(), 0.5);
        let mut seen = vec![speed.factor()];
        for _ in 0..10 {
            speed = speed.faster();
            seen.push(speed.factor());
        }
        assert_eq!(speed.factor(), 8.0);
        seen.dedup();
        assert_eq!(seen, STEPS);
        assert!(STEPS.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn minus_and_plus_go_by_the_character_typed() {
        let char = |c: &str| Key::Character(c.into());
        assert_eq!(speed_step(&char("-")), -1);
        assert_eq!(speed_step(&char("+")), 1);
        assert_eq!(speed_step(&char("=")), 1);
        assert_eq!(speed_step(&char("p")), 0);
        assert_eq!(speed_step(&Key::Enter), 0);
    }

    #[test]
    fn labels() {
        let speed = GameSpeed::default();
        assert_eq!(speed.label(), "1x");
        assert_eq!(speed.slower().label(), "0.75x");
        let fast = GameSpeed {
            paused: true,
            ..speed.faster().faster()
        };
        assert_eq!(fast.label(), "2x paused");
    }

    /// Ticks run after `frames` frames of 10 ms real time at `speed`.
    fn ticks_after(speed: GameSpeed, frames: u32) -> u64 {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins((SimPlugin, SpeedPlugin))
            .insert_resource(Sim::new(
                World::new(game_core::Rules::default(), Map::new(4, 4), 1),
                1,
            ))
            .insert_resource(ButtonInput::<KeyCode>::default())
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                10,
            )))
            .insert_resource(speed);
        for _ in 0..frames {
            app.update();
        }
        app.world().resource::<Sim>().world().tick()
    }

    #[test]
    fn speed_scales_the_tick_rate() {
        let normal = GameSpeed::default();
        // 2 s of real time; the first frame starts the clock.
        let base = ticks_after(normal, 201);
        assert!((39..=40).contains(&base), "{base}");
        let fast = ticks_after(normal.faster().faster().faster().faster(), 201);
        assert!(
            (fast as i64 - 4 * base as i64).abs() <= 4,
            "{fast} vs {base}"
        );
        let slow = ticks_after(normal.slower().slower(), 201);
        assert!(
            (slow as i64 - base as i64 / 2).abs() <= 1,
            "{slow} vs {base}"
        );
        let paused = GameSpeed {
            paused: true,
            ..normal
        };
        assert_eq!(ticks_after(paused, 201), 0);
    }
}
