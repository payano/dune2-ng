//! Render scale: the map camera draws the 3D scene into an image, and the screen camera
//! stretches that image over the screen (the window, or the offscreen target of a screenshot or
//! a `--bench --size` run), with the HUD and egui on top at the screen's full resolution.
//!
//! Drawing the scene costs per pixel: the main pass is most of the frame (M1-27, 3440×1440 on
//! an Iris Xe). With [`RenderScale::Auto`] a screen with more than [`PIXEL_BUDGET`] pixels gets
//! a scene of about that many, scaled up with linear filtering; smaller screens get it at full
//! resolution.
//!
//! The cursor stays in the screen's logical pixels; [`Screen`] gives their extent, so picking
//! does not depend on the scene's size.

use bevy::camera::RenderTarget;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::picking::Pickable;
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy::window::PrimaryWindow;

use crate::screenshot::OffscreenTarget;

/// Screens with more pixels than this get the scene at about this many ([`RenderScale::Auto`]):
/// 1920×1200, where the Iris Xe draws the game well within a 60 FPS frame.
pub const PIXEL_BUDGET: u32 = 1920 * 1200;

/// How many pixels the scene has, compared with the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderScale {
    /// Full resolution up to [`PIXEL_BUDGET`] pixels; a larger screen gets the scene at about
    /// that many.
    Auto,
    /// This percentage of the screen's width and of its height.
    Percent(u8),
}

impl RenderScale {
    /// The settings F12 goes through, in order.
    pub const CHOICES: [RenderScale; 4] = [
        RenderScale::Auto,
        RenderScale::Percent(100),
        RenderScale::Percent(85),
        RenderScale::Percent(70),
    ];

    /// The next setting in [`Self::CHOICES`], back to the first after the last.
    pub fn next(self) -> RenderScale {
        let i = Self::CHOICES.iter().position(|&c| c == self).unwrap_or(0);
        Self::CHOICES[(i + 1) % Self::CHOICES.len()]
    }

    /// The setting as the overlay and the debug panel show it: `auto` or `85%`.
    pub fn label(self) -> String {
        match self {
            RenderScale::Auto => "auto".to_owned(),
            RenderScale::Percent(p) => format!("{p}%"),
        }
    }

    /// The scene's size in pixels for a screen of `screen` pixels: never larger than the
    /// screen, at least one pixel a side.
    pub fn scene_size(self, screen: UVec2) -> UVec2 {
        let pixels = f64::from(screen.x) * f64::from(screen.y);
        let factor = match self {
            RenderScale::Auto if pixels > f64::from(PIXEL_BUDGET) => {
                (f64::from(PIXEL_BUDGET) / pixels).sqrt()
            }
            RenderScale::Auto => 1.0,
            RenderScale::Percent(p) => (f64::from(p) / 100.0).min(1.0),
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a positive size no larger than the screen's"
        )]
        let side = |s: u32| ((f64::from(s) * factor).round() as u32).max(1);
        UVec2::new(side(screen.x), side(screen.y))
    }
}

/// The screen the player sees: its size in logical pixels, the unit of cursor positions.
/// Zero until the first frame has measured it.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Default)]
pub struct Screen {
    /// Width and height in logical pixels.
    pub size: Vec2,
}

/// The camera that draws the scene image, the HUD and egui onto the screen.
#[derive(Component)]
pub struct ScreenCamera;

/// The image the map camera draws the 3D scene into.
#[derive(Resource)]
pub struct SceneImage(Handle<Image>);

impl SceneImage {
    /// The image as the map camera's render target.
    pub fn render_target(&self) -> RenderTarget {
        RenderTarget::Image(self.0.clone().into())
    }
}

/// The UI node showing the scene image, under the rest of the interface.
#[derive(Component)]
struct SceneView;

/// The scene image, the screen camera and what [`RenderScale`] the scene is drawn at
/// (`scale`, read each frame so the debug keys and the bench can change it).
pub struct ScalePlugin;

impl Plugin for ScalePlugin {
    fn build(&self, app: &mut App) {
        let image = target_image(UVec2::ONE);
        let handle = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        app.insert_resource(SceneImage(handle))
            .init_resource::<Screen>()
            .init_resource::<CurrentScale>()
            .add_systems(Startup, spawn_screen)
            // Before `Update`, so picking and the camera input see this frame's screen.
            .add_systems(PreUpdate, fit_scene);
    }
}

/// The render scale in force; the debug toggles set it.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurrentScale(pub RenderScale);

impl Default for CurrentScale {
    fn default() -> CurrentScale {
        CurrentScale(RenderScale::Auto)
    }
}

fn target_image(size: UVec2) -> Image {
    Image::new_target_texture(size.x, size.y, TextureFormat::Rgba8UnormSrgb, None)
}

fn spawn_screen(
    mut commands: Commands,
    scene: Res<SceneImage>,
    offscreen: Option<Res<OffscreenTarget>>,
) {
    let mut camera = commands.spawn((
        Name::new("screen camera"),
        Camera2d,
        Camera {
            // After the map camera, whose image it shows.
            order: 1,
            ..default()
        },
        // The map camera has tone-mapped the scene already.
        Tonemapping::None,
        Msaa::Off,
        IsDefaultUiCamera,
        ScreenCamera,
    ));
    if let Some(target) = offscreen {
        camera.insert(target.render_target());
    }
    commands.spawn((
        Name::new("scene"),
        Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        },
        ImageNode::new(scene.0.clone()),
        // Under every other node, and not in the way of the HUD's hover checks.
        GlobalZIndex(i32::MIN),
        Pickable::IGNORE,
        SceneView,
    ));
}

/// Measures the screen and sizes the scene image to it at the current scale, making a new
/// image when the size changes (window resized, scale switched).
fn fit_scene(
    scale: Res<CurrentScale>,
    window: Option<Single<&Window, With<PrimaryWindow>>>,
    offscreen: Option<Res<OffscreenTarget>>,
    scene: Res<SceneImage>,
    mut images: ResMut<Assets<Image>>,
    mut screen: ResMut<Screen>,
) {
    // An offscreen target is the screen even when there is a window (`--bench --size`).
    let (physical, logical) = if let Some(target) = &offscreen {
        let Some(size) = images.get(target.image()).map(Image::size) else {
            return;
        };
        (size, size.as_vec2())
    } else if let Some(window) = &window {
        (window.physical_size(), window.size())
    } else {
        return;
    };
    screen.set_if_neq(Screen { size: logical });
    if physical.x == 0 || physical.y == 0 {
        // Minimised.
        return;
    }
    let want = scale.0.scene_size(physical);
    if images.get(&scene.0).map(Image::size) != Some(want) {
        // A new texture of the new size, under the same handle the cameras and the node hold.
        let _ = images.insert(&scene.0, target_image(want));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An app with the scene image fitted to an offscreen screen of `screen` pixels.
    fn app_with_screen(screen: UVec2) -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .add_plugins(ScalePlugin);
        let handle = app
            .world_mut()
            .resource_mut::<Assets<Image>>()
            .add(target_image(screen));
        app.insert_resource(OffscreenTarget::from_image(handle));
        app
    }

    fn scene_size(app: &App) -> UVec2 {
        let scene = app.world().resource::<SceneImage>();
        app.world()
            .resource::<Assets<Image>>()
            .get(&scene.0)
            .unwrap()
            .size()
    }

    #[test]
    fn the_scene_follows_the_screen_and_the_scale() {
        let mut app = app_with_screen(UVec2::new(1000, 500));
        app.update();
        assert_eq!(
            *app.world().resource::<Screen>(),
            Screen {
                size: Vec2::new(1000.0, 500.0)
            }
        );
        // Within the budget: full resolution.
        assert_eq!(scene_size(&app), UVec2::new(1000, 500));

        app.insert_resource(CurrentScale(RenderScale::Percent(50)));
        app.update();
        assert_eq!(scene_size(&app), UVec2::new(500, 250));
        // The cursor's screen does not change with the scale.
        assert_eq!(
            app.world().resource::<Screen>().size,
            Vec2::new(1000.0, 500.0)
        );

        // The same handle, so the cameras and the screen's node keep showing it.
        let before = app.world().resource::<SceneImage>().0.id();
        app.insert_resource(CurrentScale(RenderScale::Auto));
        app.update();
        assert_eq!(scene_size(&app), UVec2::new(1000, 500));
        assert_eq!(app.world().resource::<SceneImage>().0.id(), before);
    }

    #[test]
    fn the_screen_camera_draws_on_the_offscreen_target_under_the_ui() {
        let mut app = app_with_screen(UVec2::new(640, 360));
        app.update();
        let world = app.world_mut();
        let mut cameras = world.query_filtered::<&RenderTarget, With<ScreenCamera>>();
        let targets: Vec<_> = cameras.iter(world).collect();
        assert_eq!(targets.len(), 1);
        assert!(matches!(targets[0], RenderTarget::Image(_)));
        let mut nodes = world.query_filtered::<&GlobalZIndex, With<SceneView>>();
        assert_eq!(nodes.single(world).unwrap().0, i32::MIN);
    }

    #[test]
    fn auto_keeps_screens_within_the_budget_sharp() {
        for screen in [
            UVec2::new(1600, 900),
            UVec2::new(1920, 1080),
            UVec2::new(1920, 1200),
        ] {
            assert_eq!(RenderScale::Auto.scene_size(screen), screen);
        }
    }

    #[test]
    fn auto_draws_larger_screens_at_about_the_budget() {
        for screen in [
            UVec2::new(3440, 1440),
            UVec2::new(2560, 1440),
            UVec2::new(3840, 2160),
        ] {
            let scene = RenderScale::Auto.scene_size(screen);
            let pixels = f64::from(scene.x) * f64::from(scene.y);
            let budget = f64::from(PIXEL_BUDGET);
            assert!((pixels / budget - 1.0).abs() < 0.01, "{screen} → {scene}");
            // Same shape as the screen.
            let aspect = |s: UVec2| f64::from(s.x) / f64::from(s.y);
            assert!(
                (aspect(scene) - aspect(screen)).abs() < 0.01,
                "{screen} → {scene}"
            );
        }
        assert_eq!(
            RenderScale::Auto.scene_size(UVec2::new(3440, 1440)),
            UVec2::new(2346, 982)
        );
    }

    #[test]
    fn percent_scales_each_side() {
        let screen = UVec2::new(3440, 1440);
        assert_eq!(RenderScale::Percent(100).scene_size(screen), screen);
        assert_eq!(
            RenderScale::Percent(70).scene_size(screen),
            UVec2::new(2408, 1008)
        );
        assert_eq!(RenderScale::Percent(150).scene_size(screen), screen);
        assert_eq!(RenderScale::Percent(0).scene_size(screen), UVec2::new(1, 1));
    }

    #[test]
    fn f12_cycles_through_every_choice() {
        let mut scale = RenderScale::Auto;
        let mut seen = vec![scale];
        for _ in 0..RenderScale::CHOICES.len() {
            scale = scale.next();
            seen.push(scale);
        }
        assert_eq!(seen[..4], RenderScale::CHOICES);
        assert_eq!(seen[4], RenderScale::Auto);
    }
}
