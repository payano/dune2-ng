//! The frame loop for each run mode.

use std::path::Path;

use game_core::Map;
use game_core::mapgen::{self, MapGenParams};
use macroquad::prelude::*;

use crate::args::{Mode, View};
use crate::camera::{Camera, Zoom};
use crate::camera_control::{self, CameraControl};
use crate::display::Display;
use crate::map_view::MapView;
use crate::screenshot;

/// Shown around the map where it does not fill the screen.
const BACKGROUND: Color = Color::new(0.06, 0.05, 0.05, 1.0);

pub async fn run(mode: Mode) {
    let map = mapgen::generate(&MapGenParams::default());
    match mode {
        Mode::Play { fullscreen, view } => play(&map, fullscreen, view).await,
        Mode::Screenshot { path, frames, view } => {
            take_screenshot(&map, &path, frames, view).await;
        }
    }
}

async fn play(map: &Map, fullscreen: bool, view: View) {
    let mut display = Display::new(fullscreen);
    let map_view = MapView::new(map);
    let mut camera = initial_camera(map, view);
    let mut control = CameraControl::new();
    loop {
        if is_key_pressed(KeyCode::Escape) {
            return;
        }
        display.handle_input();
        control.update(&mut camera, display.is_fullscreen());
        draw_frame(&map_view, &camera);
        next_frame().await;
    }
}

/// Renders `frames` frames (at least 1) and saves the last one.
async fn take_screenshot(map: &Map, path: &Path, frames: u32, view: View) {
    let map_view = MapView::new(map);
    let mut camera = initial_camera(map, view);
    for _ in 1..frames {
        camera_control::sync_viewport(&mut camera);
        draw_frame(&map_view, &camera);
        next_frame().await;
    }
    camera_control::sync_viewport(&mut camera);
    draw_frame(&map_view, &camera);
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

fn initial_camera(map: &Map, view: View) -> Camera {
    let map_size = vec2(map.width() as f32, map.height() as f32);
    let zoom = view
        .zoom
        .unwrap_or_else(|| Zoom::default_for(screen_dpi_scale()));
    let focus = view.center.map_or(map_size / 2.0, |(x, y)| {
        vec2(x as f32 + 0.5, y as f32 + 0.5)
    });
    Camera::new(
        map_size,
        camera_control::physical_screen_size(),
        zoom,
        focus,
    )
}

/// Draws one frame of whatever the client currently shows.
fn draw_frame(map_view: &MapView, camera: &Camera) {
    clear_background(BACKGROUND);
    map_view.draw(camera);
}
