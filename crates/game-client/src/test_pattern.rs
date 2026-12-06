//! TEMPORARY placeholder frame, drawn until real game rendering exists (M1-10 map rendering).
//! Delete this module and its call in `app::draw_frame` then.
//!
//! The pattern makes screenshots easy to check: a checker grid shows scaling, the coloured
//! corners show orientation and cropping, and the text shows the framebuffer size.

use macroquad::prelude::*;

const CELL: f32 = 32.0;
const CORNER: f32 = 64.0;
const TEXT_SIZE: f32 = 32.0;
const BACKGROUND: Color = Color::new(0.10, 0.10, 0.13, 1.0);
const CHECKER: Color = Color::new(0.17, 0.17, 0.22, 1.0);

pub fn draw() {
    let (width, height) = (screen_width(), screen_height());
    clear_background(BACKGROUND);

    let columns = (width / CELL).ceil() as u32;
    let rows = (height / CELL).ceil() as u32;
    for row in 0..rows {
        for column in (row % 2..columns).step_by(2) {
            draw_rectangle(column as f32 * CELL, row as f32 * CELL, CELL, CELL, CHECKER);
        }
    }

    draw_rectangle(0.0, 0.0, CORNER, CORNER, RED);
    draw_rectangle(width - CORNER, 0.0, CORNER, CORNER, GREEN);
    draw_rectangle(0.0, height - CORNER, CORNER, CORNER, BLUE);
    draw_rectangle(width - CORNER, height - CORNER, CORNER, CORNER, YELLOW);

    let dpi = screen_dpi_scale();
    let lines = [
        "TEST PATTERN (temporary)".to_owned(),
        format!(
            "framebuffer {} x {} px, dpi scale {dpi:.2}",
            (width * dpi).round(),
            (height * dpi).round()
        ),
        "corners: red top-left, green top-right, blue bottom-left, yellow bottom-right".to_owned(),
        "F11 / Alt+Enter: toggle fullscreen    Esc: quit".to_owned(),
    ];
    for (i, line) in lines.iter().enumerate() {
        let y = CORNER + CELL * (i as f32 + 1.0);
        draw_text(line, CORNER + CELL, y, TEXT_SIZE, WHITE);
    }
}
