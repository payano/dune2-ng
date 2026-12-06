//! The frame loop for each run mode.

use std::path::Path;

use macroquad::prelude::*;

use crate::args::Mode;
use crate::display::Display;
use crate::{screenshot, test_pattern};

pub async fn run(mode: Mode) {
    match mode {
        Mode::Play { fullscreen } => play(fullscreen).await,
        Mode::Screenshot { path, frames } => take_screenshot(&path, frames).await,
    }
}

async fn play(fullscreen: bool) {
    let mut display = Display::new(fullscreen);
    loop {
        if is_key_pressed(KeyCode::Escape) {
            return;
        }
        display.handle_input();
        draw_frame();
        next_frame().await;
    }
}

/// Renders `frames` frames (at least 1) and saves the last one.
async fn take_screenshot(path: &Path, frames: u32) {
    for _ in 1..frames {
        draw_frame();
        next_frame().await;
    }
    draw_frame();
    match screenshot::capture(path) {
        Ok((width, height)) => {
            println!("saved {width}x{height} screenshot to {}", path.display());
        }
        Err(err) => {
            eprintln!("error: {err}");
            // Exiting here is the only portable way to report failure: on macOS the event
            // loop never hands control back to `main`.
            std::process::exit(1);
        }
    }
}

/// Draws one frame of whatever the client currently shows.
fn draw_frame() {
    test_pattern::draw();
}
