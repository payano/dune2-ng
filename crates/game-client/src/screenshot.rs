//! Saving the current framebuffer as a PNG.

use std::fmt;
use std::path::{Path, PathBuf};

use image::{ImageFormat, RgbaImage};
use macroquad::prelude::get_screen_data;

#[derive(Debug)]
pub enum ScreenshotError {
    /// The framebuffer copy does not hold `width * height` RGBA pixels.
    BadFramebuffer { width: u32, height: u32, len: usize },
    Save {
        path: PathBuf,
        source: image::ImageError,
    },
}

impl fmt::Display for ScreenshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadFramebuffer { width, height, len } => write!(
                f,
                "framebuffer copy has {len} bytes, expected {width}x{height} RGBA pixels"
            ),
            Self::Save { path, source } => {
                write!(f, "cannot save screenshot to {}: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for ScreenshotError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::BadFramebuffer { .. } => None,
            Self::Save { source, .. } => Some(source),
        }
    }
}

/// Captures what has been drawn so far this frame (before `next_frame`) and saves it as a
/// PNG at `path`, whatever its extension. Returns the image size in pixels.
///
/// The capture is in physical pixels, so it is larger than `screen_width()` x
/// `screen_height()` when high-dpi scaling is active.
pub fn capture(path: &Path) -> Result<(u32, u32), ScreenshotError> {
    let screen = get_screen_data();
    save_png(
        path,
        u32::from(screen.width),
        u32::from(screen.height),
        screen.bytes,
    )?;
    Ok((u32::from(screen.width), u32::from(screen.height)))
}

/// Saves RGBA pixels stored bottom row first, as OpenGL returns them, as an upright,
/// opaque PNG.
fn save_png(
    path: &Path,
    width: u32,
    height: u32,
    bottom_up_rgba: Vec<u8>,
) -> Result<(), ScreenshotError> {
    let len = bottom_up_rgba.len();
    let mut image = RgbaImage::from_raw(width, height, bottom_up_rgba)
        .ok_or(ScreenshotError::BadFramebuffer { width, height, len })?;
    image::imageops::flip_vertical_in_place(&mut image);
    // What is on screen is opaque; the copied alpha channel is not meaningful.
    for pixel in image.pixels_mut() {
        pixel.0[3] = u8::MAX;
    }
    image
        .save_with_format(path, ImageFormat::Png)
        .map_err(|source| ScreenshotError::Save {
            path: path.to_owned(),
            source,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("game-client-{}-{name}", std::process::id()))
    }

    #[test]
    fn saved_png_is_flipped_upright_and_opaque() {
        // 2x2, bottom row first: bottom = red, green; top = blue, white (half transparent).
        #[rustfmt::skip]
        let bottom_up = vec![
            255, 0, 0, 255,    0, 255, 0, 255,
            0, 0, 255, 128,    255, 255, 255, 0,
        ];
        let path = scratch_path("flip.png");
        save_png(&path, 2, 2, bottom_up).expect("save");
        let saved = image::open(&path).expect("reopen").to_rgba8();
        std::fs::remove_file(&path).expect("clean up");

        assert_eq!(saved.dimensions(), (2, 2));
        assert_eq!(saved.get_pixel(0, 0).0, [0, 0, 255, 255]);
        assert_eq!(saved.get_pixel(1, 0).0, [255, 255, 255, 255]);
        assert_eq!(saved.get_pixel(0, 1).0, [255, 0, 0, 255]);
        assert_eq!(saved.get_pixel(1, 1).0, [0, 255, 0, 255]);
    }

    #[test]
    fn mismatched_buffer_is_an_error() {
        let err = save_png(&scratch_path("bad.png"), 2, 2, vec![0; 3]).unwrap_err();
        assert!(matches!(
            err,
            ScreenshotError::BadFramebuffer {
                width: 2,
                height: 2,
                len: 3
            }
        ));
    }

    #[test]
    fn unwritable_path_is_an_error() {
        let path = scratch_path("no-such-dir").join("shot.png");
        let err = save_png(&path, 1, 1, vec![0; 4]).unwrap_err();
        assert!(matches!(err, ScreenshotError::Save { .. }), "{err}");
        assert!(err.to_string().contains("no-such-dir"), "{err}");
    }
}
