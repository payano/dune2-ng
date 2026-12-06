//! The game executable: window, input, rendering and audio around the `game-core` simulation.

use macroquad::prelude::*;

/// Working title until the game's real name is chosen.
const TITLE: &str = "Untitled RTS";

fn window_conf() -> Conf {
    Conf {
        window_title: TITLE.to_owned(),
        window_width: 1600,
        window_height: 900,
        fullscreen: true,
        high_dpi: true,
        window_resizable: true,
        ..Default::default()
    }
}

#[macroquad::main(window_conf)]
async fn main() {
    loop {
        clear_background(BLACK);
        next_frame().await;
    }
}
