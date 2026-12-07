//! Game speed (M1-14): P pauses, − and + (main row or keypad) step from 0.5× to 8×.
//!
//! Speed scales Bevy's virtual time, which feeds the fixed-timestep accumulator: at 2× twice
//! as many ticks run per real second; a tick's contents never change, so the simulation stays
//! deterministic at any speed. Pausing stops virtual time, so no ticks run and units stand
//! still where they are drawn. Things that are not game time (camera, frame-time overlay)
//! use real time and keep working while paused.

use bevy::prelude::*;

pub const PAUSE_KEY: KeyCode = KeyCode::KeyP;
pub const SLOWER_KEYS: [KeyCode; 2] = [KeyCode::Minus, KeyCode::NumpadSubtract];
/// `=` is the key `+` is on without Shift on most layouts.
pub const FASTER_KEYS: [KeyCode; 2] = [KeyCode::Equal, KeyCode::NumpadAdd];

/// The speeds − and + step through.
pub const STEPS: [f32; 8] = [0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0, 8.0];
/// Index of 1× in [`STEPS`].
const NORMAL: usize = 2;

pub struct SpeedPlugin;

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

    pub fn faster(self) -> GameSpeed {
        GameSpeed {
            step: (self.step + 1).min(STEPS.len() - 1),
            ..self
        }
    }

    pub fn slower(self) -> GameSpeed {
        GameSpeed {
            step: self.step.saturating_sub(1),
            ..self
        }
    }

    /// For the overlay: `1×`, `0.75×`, `8× paused`.
    pub fn label(self) -> String {
        let paused = if self.paused { " paused" } else { "" };
        format!("{}×{paused}", self.factor())
    }
}

fn keys(keys: Res<ButtonInput<KeyCode>>, mut speed: ResMut<GameSpeed>) {
    let mut next = *speed;
    if keys.just_pressed(PAUSE_KEY) {
        next.paused = !next.paused;
    }
    if keys.any_just_pressed(SLOWER_KEYS) {
        next = next.slower();
    }
    if keys.any_just_pressed(FASTER_KEYS) {
        next = next.faster();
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
    fn labels() {
        let speed = GameSpeed::default();
        assert_eq!(speed.label(), "1×");
        assert_eq!(speed.slower().label(), "0.75×");
        let fast = GameSpeed {
            paused: true,
            ..speed.faster().faster()
        };
        assert_eq!(fast.label(), "2× paused");
    }

    /// Ticks run after `frames` frames of 10 ms real time at `speed`.
    fn ticks_after(speed: GameSpeed, frames: u32) -> u64 {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins((SimPlugin, SpeedPlugin))
            .insert_resource(Sim::new(World::new(Map::new(4, 4), 1), 1))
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
