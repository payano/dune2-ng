//! Screenshot mode: render offscreen into an image, save it as a PNG and exit.
//!
//! No window is created, so this also works without a display server (any GPU or software
//! Vulkan driver will do). The image is always [`WIDTH`] x [`HEIGHT`], on every machine.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bevy::camera::RenderTarget;
use bevy::prelude::*;
use bevy::render::render_resource::{PipelineCache, TextureFormat, TextureUsages};
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::render::{Render, RenderApp, RenderSystems};
use image::{ImageFormat, RgbaImage};

/// Size of every screenshot in pixels.
pub const WIDTH: u32 = 1600;
/// Height of a screenshot, in pixels.
pub const HEIGHT: u32 = 900;

/// Give up if no frame was saved after this long (shader compilation on a software renderer
/// can take a while).
const TIMEOUT: Duration = Duration::from_secs(300);

/// Renders until the scene is ready, then `frames` more frames (at least 1) into an offscreen
/// image, saves the last one to `path` and exits; with exit code 1 if that fails.
///
/// "Ready" means no render pipelines are waiting to compile. Bevy compiles them in the
/// background and skips what they would draw until then, so a fixed frame count could capture
/// an empty scene on a slow (or software) renderer.
pub struct ScreenshotPlugin {
    pub path: PathBuf,
    pub frames: u32,
}

/// The image the camera renders into instead of a window: in screenshot mode, and in a bench
/// with `--size`.
#[derive(Resource)]
pub struct OffscreenTarget(Handle<Image>);

impl OffscreenTarget {
    /// Adds a `width` x `height` image for the camera to render into, as this resource.
    /// Needs the asset plugins (`DefaultPlugins`) added first.
    pub fn insert(app: &mut App, width: u32, height: u32) {
        let mut target =
            Image::new_target_texture(width, height, TextureFormat::Rgba8UnormSrgb, None);
        // A screenshot copies out of the texture.
        target.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let handle = app.world_mut().resource_mut::<Assets<Image>>().add(target);
        app.insert_resource(OffscreenTarget(handle));
    }

    /// The resource for an image already added.
    #[cfg(test)]
    pub fn from_image(image: Handle<Image>) -> OffscreenTarget {
        OffscreenTarget(image)
    }

    /// The image as a camera's render target.
    pub fn render_target(&self) -> RenderTarget {
        RenderTarget::Image(self.0.clone().into())
    }

    /// The image itself, to read its size.
    pub fn image(&self) -> &Handle<Image> {
        &self.0
    }
}

/// Written by the render world each frame: true when no pipelines are waiting to compile.
#[derive(Resource, Clone, Default)]
struct PipelinesReady(Arc<AtomicBool>);

#[derive(Resource)]
struct Job {
    path: PathBuf,
    countdown: Countdown,
    deadline: Instant,
    result: Option<Result<(u32, u32), ScreenshotError>>,
}

/// Counts consecutive ready frames up to the capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Countdown {
    frames: u32,
    ready: u32,
    requested: bool,
}

impl Countdown {
    fn new(frames: u32) -> Countdown {
        Countdown {
            frames: frames.max(1),
            ready: 0,
            requested: false,
        }
    }

    /// Call once per frame; true on the frame the capture should be requested. A frame that is
    /// not ready (new pipelines appeared) starts the count again.
    fn advance(&mut self, ready: bool) -> bool {
        if self.requested {
            return false;
        }
        self.ready = if ready { self.ready + 1 } else { 0 };
        self.requested = self.ready == self.frames;
        self.requested
    }
}

impl Plugin for ScreenshotPlugin {
    fn build(&self, app: &mut App) {
        OffscreenTarget::insert(app, WIDTH, HEIGHT);
        let ready = PipelinesReady::default();
        app.insert_resource(ready.clone())
            .insert_resource(Job {
                path: self.path.clone(),
                countdown: Countdown::new(self.frames),
                deadline: Instant::now() + TIMEOUT,
                result: None,
            })
            .add_systems(Last, (count_frame, finish).chain());
        app.sub_app_mut(RenderApp)
            .insert_resource(ready)
            .add_systems(Render, report_pipelines.in_set(RenderSystems::Cleanup));
    }
}

fn report_pipelines(cache: Res<PipelineCache>, ready: Res<PipelinesReady>) {
    let waiting = cache.waiting_pipelines().next().is_some();
    ready.0.store(!waiting, Ordering::Relaxed);
}

fn count_frame(
    mut commands: Commands,
    mut job: ResMut<Job>,
    target: Res<OffscreenTarget>,
    ready: Res<PipelinesReady>,
) {
    if job.countdown.advance(ready.0.load(Ordering::Relaxed)) {
        commands
            .spawn(Screenshot::image(target.0.clone()))
            .observe(on_captured);
    }
}

fn on_captured(captured: On<ScreenshotCaptured>, mut job: ResMut<Job>) {
    let result = save_image(&job.path, captured.image.clone());
    job.result = Some(result);
}

fn finish(mut job: ResMut<Job>, mut exit: MessageWriter<AppExit>) {
    let result = match job.result.take() {
        Some(result) => result,
        None if Instant::now() > job.deadline => Err(ScreenshotError::Timeout),
        None => return,
    };
    match result {
        Ok((width, height)) => {
            println!(
                "saved {width}x{height} screenshot to {}",
                job.path.display()
            );
            exit.write(AppExit::Success);
        }
        Err(err) => {
            eprintln!("error: {err}");
            exit.write(AppExit::error());
        }
    }
}

/// Why a screenshot could not be taken.
#[derive(Debug)]
pub enum ScreenshotError {
    /// The captured image is in a format that cannot be converted to RGBA.
    Convert(String),
    /// No capture arrived.
    Timeout,
    Save {
        path: PathBuf,
        source: image::ImageError,
    },
}

impl fmt::Display for ScreenshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Convert(reason) => write!(f, "cannot convert the captured frame: {reason}"),
            Self::Timeout => write!(
                f,
                "no frame was captured within {} seconds",
                TIMEOUT.as_secs()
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
            Self::Convert(_) | Self::Timeout => None,
            Self::Save { source, .. } => Some(source),
        }
    }
}

/// Saves a captured frame as an opaque PNG at `path`, whatever its extension. Returns the
/// image size.
fn save_image(path: &Path, frame: Image) -> Result<(u32, u32), ScreenshotError> {
    let rgba = frame
        .try_into_dynamic()
        .map_err(|err| ScreenshotError::Convert(err.to_string()))?
        .into_rgba8();
    let size = rgba.dimensions();
    save_png(path, rgba)?;
    Ok(size)
}

fn save_png(path: &Path, mut image: RgbaImage) -> Result<(), ScreenshotError> {
    // What is on screen is opaque; the render target's alpha channel is not meaningful.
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
    use bevy::asset::RenderAssetUsages;
    use bevy::render::render_resource::{Extent3d, TextureDimension};

    fn scratch_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("game-client-{}-{name}", std::process::id()))
    }

    #[test]
    fn captured_frame_is_saved_upright_and_opaque() {
        // 2x2, top row first: red, green (transparent); blue, white.
        #[rustfmt::skip]
        let pixels = vec![
            255, 0, 0, 255,    0, 255, 0, 0,
            0, 0, 255, 128,    255, 255, 255, 255,
        ];
        let frame = Image::new(
            Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            pixels,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::MAIN_WORLD,
        );
        let path = scratch_path("frame.png");
        assert_eq!(save_image(&path, frame).expect("save"), (2, 2));
        let saved = image::open(&path).expect("reopen").to_rgba8();
        std::fs::remove_file(&path).expect("clean up");

        assert_eq!(saved.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(saved.get_pixel(1, 0).0, [0, 255, 0, 255]);
        assert_eq!(saved.get_pixel(0, 1).0, [0, 0, 255, 255]);
        assert_eq!(saved.get_pixel(1, 1).0, [255, 255, 255, 255]);
    }

    #[test]
    fn countdown_waits_for_consecutive_ready_frames() {
        let mut countdown = Countdown::new(3);
        let requests: Vec<bool> = [false, true, true, false, true, true, true, true, true]
            .into_iter()
            .map(|ready| countdown.advance(ready))
            .collect();
        assert_eq!(
            requests,
            [false, false, false, false, false, false, true, false, false]
        );
    }

    #[test]
    fn countdown_takes_at_least_one_frame() {
        let mut countdown = Countdown::new(0);
        assert!(!countdown.advance(false));
        assert!(countdown.advance(true));
    }

    #[test]
    fn unwritable_path_is_an_error() {
        let path = scratch_path("no-such-dir").join("shot.png");
        let err = save_png(&path, RgbaImage::new(1, 1)).unwrap_err();
        assert!(matches!(err, ScreenshotError::Save { .. }), "{err}");
        assert!(err.to_string().contains("no-such-dir"), "{err}");
    }
}
