//! The minimap, bottom left: the whole map from above, north up.
//!
//! Drawn into an image on the CPU: the terrain once per map (sand, dunes, rock, mountains,
//! shaded by height so plateaus and ridges read), ore on top (rebuilt every second, so fields
//! shrink as they are mined), then each refresh the fog of war (unexplored ground dark,
//! explored ground out of sight dimmed), the buildings and units the local player knows of in
//! their owners' colours (selected units white), the pings and the ground the camera sees.
//!
//! - Left click or drag: the camera looks at that point.
//! - Right click: the selected units move there (as a right click on the ground does).
//! - Ctrl+left click: a ping there.

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::RelativeCursorPosition;
use game_core::{Map, Sight, Target, Terrain, Vision, World};

use super::pings::{self, PING_COLOR, Pings};
use super::style::{MARGIN, PANEL_BG};
use super::{HudBlock, HudInput, HudPanels};
use crate::camera::{Lens, MapView};
use crate::fog::{self, Fog};
use crate::models::TeamColor;
use crate::scenario::{LOCAL_PLAYER, Roster};
use crate::selection::{Selection, move_orders};
use crate::sim::{self, PendingCommands, Sim};

/// The minimap's longest side, logical pixels; the image has as many pixels.
pub const SIZE: u32 = 220;
/// Padding around the image inside its panel.
pub const PADDING: f32 = 6.0;
/// Seconds between rebuilds of the terrain and ore layer.
const ORE_REFRESH: f32 = 1.0;
/// Seconds between redraws of units, buildings, pings and the view.
const REDRAW: f32 = 1.0 / 15.0;

const SAND: [f32; 3] = [0.84, 0.67, 0.43];
const DUNES: [f32; 3] = [0.89, 0.73, 0.49];
const ROCK: [f32; 3] = [0.50, 0.44, 0.38];
const MOUNTAIN: [f32; 3] = [0.36, 0.31, 0.26];
const ORE: [f32; 3] = [0.16, 0.68, 0.64];
const SELECTED: [u8; 4] = [255, 255, 255, 255];
const VIEW: [u8; 4] = [255, 255, 255, 230];
/// Ground never seen.
const SHROUD: [u8; 4] = [14, 12, 11, 255];

pub struct MinimapPlugin;

impl Plugin for MinimapPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn).add_systems(
            Update,
            (
                input.in_set(HudInput).in_set(HudPanels),
                redraw
                    .after(HudInput)
                    .after(crate::camera::apply)
                    .after(fog::FogSet),
            ),
        );
    }
}

/// Image size for a `width` × `height` map: the longest side [`SIZE`], the other in
/// proportion (at least one pixel); and the pixels per tile.
pub fn image_size(width: i32, height: i32) -> (u32, u32, f32) {
    let longest = width.max(height).max(1);
    #[expect(clippy::cast_precision_loss, reason = "map sides are at most 1024")]
    let scale = SIZE as f32 / longest as f32;
    let side = |tiles: i32| {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "positive and at most SIZE"
        )]
        let px = (tiles as f32 * scale).round().max(1.0) as u32;
        px
    };
    (side(width), side(height), scale)
}

/// The map point under the cursor at `normalized` (Bevy's [`RelativeCursorPosition`]: the
/// node's centre is 0, its corners ±0.5), clamped to the map.
pub fn to_map(normalized: Vec2, map_size: Vec2) -> Vec2 {
    (normalized.clamp(Vec2::splat(-0.5), Vec2::splat(0.5)) + 0.5) * map_size
}

/// A pixel's colour from its tile's terrain, its ore (`ore_full` or more is the deepest
/// tint) and a brightness `shade` around 1.
pub fn terrain_colour(terrain: Terrain, ore: u16, ore_full: u16, shade: f32) -> [u8; 4] {
    let base = match terrain {
        Terrain::Sand => SAND,
        Terrain::Dunes => DUNES,
        Terrain::Rock => ROCK,
        Terrain::Mountain => MOUNTAIN,
    };
    let tint = if ore == 0 {
        0.0
    } else {
        0.45 + 0.45 * (f32::from(ore) / f32::from(ore_full.max(1))).min(1.0)
    };
    let mut out = [0, 0, 0, 255];
    for i in 0..3 {
        let c = (base[i] * (1.0 - tint) + ORE[i] * tint) * shade;
        out[i] = to_byte(c);
    }
    out
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=255 first"
)]
fn to_byte(c: f32) -> u8 {
    (c.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// The mean corner height of a tile, in steps, clamped to the map.
fn tile_height(map: &Map, x: i32, y: i32) -> f32 {
    let x = x.clamp(0, map.width() - 1);
    let y = y.clamp(0, map.height() - 1);
    map.tile_corners(x, y)
        .map_or(0.0, |c| c.iter().map(|&h| f32::from(h)).sum::<f32>() / 4.0)
}

/// Brightness of tile `(x, y)`: higher ground a little lighter, slopes facing the sun (from
/// the south-west, as in the 3D view) lighter and those facing away darker.
pub fn shade(map: &Map, x: i32, y: i32) -> f32 {
    let h = |dx, dy| tile_height(map, x + dx, y + dy);
    let level = h(0, 0) / f32::from(Map::STEPS_PER_LEVEL);
    let toward_sun = (h(-1, 0) - h(1, 0)) + (h(0, 1) - h(0, -1));
    (0.88 + 0.05 * level - 0.07 * toward_sun).clamp(0.5, 1.3)
}

/// The terrain and ore layer: `width` × `height` pixels, row-major from the north-west.
pub fn base_pixels(map: &Map, width: u32, height: u32, scale: f32, ore_full: u16) -> Vec<[u8; 4]> {
    let ores = map.ore_layer();
    let terrains = map.terrain_layer();
    let mut out = Vec::with_capacity((width * height) as usize);
    for py in 0..height {
        for px in 0..width {
            let tile = |p: u32, side: i32| {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_precision_loss,
                    reason = "pixel to tile, both small"
                )]
                let t = ((p as f32 + 0.5) / scale).floor() as i32;
                t.clamp(0, side - 1)
            };
            let (x, y) = (tile(px, map.width()), tile(py, map.height()));
            let i = usize::try_from(y * map.width() + x).unwrap_or(0);
            out.push(terrain_colour(
                terrains[i],
                ores[i],
                ore_full,
                shade(map, x, y),
            ));
        }
    }
    out
}

/// A pixel buffer to draw the minimap's layers into.
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
}

impl Canvas {
    fn index(&self, x: i32, y: i32) -> Option<usize> {
        let w = i32::try_from(self.width).ok()?;
        let h = i32::try_from(self.height).ok()?;
        ((0..w).contains(&x) && (0..h).contains(&y)).then(|| usize::try_from(y * w + x).ok())?
    }

    /// Blends `colour` (its alpha as opacity) into the pixel, if on the canvas.
    pub fn blend(&mut self, x: i32, y: i32, colour: [u8; 4]) {
        let Some(i) = self.index(x, y) else {
            return;
        };
        let a = u32::from(colour[3]);
        let px = &mut self.pixels[i];
        for c in 0..3 {
            let mixed = (u32::from(colour[c]) * a + u32::from(px[c]) * (255 - a)) / 255;
            px[c] = u8::try_from(mixed).unwrap_or(255);
        }
    }

    /// Fills the pixels from `(x0, y0)` to `(x1, y1)`, both included.
    pub fn fill(&mut self, (x0, y0): (i32, i32), (x1, y1): (i32, i32), colour: [u8; 4]) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                self.blend(x, y, colour);
            }
        }
    }

    /// A one-pixel line from `a` to `b` (pixel coordinates).
    pub fn line(&mut self, a: Vec2, b: Vec2, colour: [u8; 4]) {
        let steps = (b - a).abs().max_element().ceil().max(1.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a pixel count"
        )]
        for i in 0..=steps as u32 {
            #[expect(clippy::cast_precision_loss, reason = "a pixel count")]
            let p = a.lerp(b, i as f32 / steps);
            let (x, y) = to_px(p);
            self.blend(x, y, colour);
        }
    }

    /// A one-pixel circle around `centre` (pixels).
    pub fn circle(&mut self, centre: Vec2, radius: f32, colour: [u8; 4]) {
        let steps = (radius * std::f32::consts::TAU).ceil().max(8.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a pixel count"
        )]
        for i in 0..steps as u32 {
            #[expect(clippy::cast_precision_loss, reason = "a pixel count")]
            let angle = i as f32 / steps * std::f32::consts::TAU;
            let (x, y) = to_px(centre + Vec2::from_angle(angle) * radius);
            self.blend(x, y, colour);
        }
    }

    fn bytes(&self) -> Vec<u8> {
        self.pixels.iter().flatten().copied().collect()
    }
}

#[expect(clippy::cast_possible_truncation, reason = "pixels on a small canvas")]
fn to_px(p: Vec2) -> (i32, i32) {
    (p.x.floor() as i32, p.y.floor() as i32)
}

fn rgba(colour: Color) -> [u8; 4] {
    colour.to_srgba().to_u8_array()
}

/// Where the camera's view meets the ground: the screen's corners on the level plane through
/// the focus, in map coordinates, those above the horizon left out.
pub fn view_outline(view: &MapView, lens: Lens) -> Vec<Vec2> {
    let pose = view.0.current();
    [
        Vec2::new(-1.0, -1.0),
        Vec2::new(1.0, -1.0),
        Vec2::new(1.0, 1.0),
        Vec2::new(-1.0, 1.0),
    ]
    .into_iter()
    .filter_map(|ndc| pose.ground_offset(lens, ndc).map(|o| pose.focus + o))
    .collect()
}

/// The minimap's state: its image, the terrain layer and when each was made.
#[derive(Resource)]
struct Minimap {
    image: Handle<Image>,
    base: Canvas,
    scale: f32,
    generation: u32,
    ore_full: u16,
    base_age: f32,
    redraw_age: f32,
}

/// The image node, which reports where the cursor is on it.
#[derive(Component)]
struct MinimapView;

fn new_image(width: u32, height: u32) -> Image {
    Image::new_fill(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    )
}

#[expect(clippy::cast_precision_loss, reason = "pixel sizes")]
fn node_size(width: u32, height: u32) -> (Val, Val) {
    (px(width as f32), px(height as f32))
}

fn spawn(mut commands: Commands, sim: Res<Sim>, images: Option<ResMut<Assets<Image>>>) {
    let Some(mut images) = images else {
        return;
    };
    let map = sim.world().map();
    let (width, height, scale) = image_size(map.width(), map.height());
    let image = images.add(new_image(width, height));
    let (w, h) = node_size(width, height);
    commands.spawn((
        Name::new("minimap"),
        HudBlock,
        Node {
            position_type: PositionType::Absolute,
            left: px(MARGIN),
            bottom: px(MARGIN),
            padding: UiRect::all(px(PADDING)),
            ..default()
        },
        BackgroundColor(PANEL_BG),
        children![(
            MinimapView,
            RelativeCursorPosition::default(),
            ImageNode::new(image.clone()),
            Node {
                width: w,
                height: h,
                ..default()
            },
        )],
    ));
    commands.insert_resource(Minimap {
        image,
        base: Canvas {
            width,
            height,
            pixels: Vec::new(),
        },
        scale,
        // Forces the first build.
        generation: u32::MAX,
        ore_full: 1,
        base_age: 0.0,
        redraw_age: f32::INFINITY,
    });
}

/// Left click or drag moves the camera, right click orders the selection, Ctrl+click pings.
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: one parameter per resource it reads"
)]
fn input(
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time<Real>>,
    sim: Res<Sim>,
    selection: Option<Res<Selection>>,
    view: Option<Single<&RelativeCursorPosition, With<MinimapView>>>,
    camera: Option<Single<&mut MapView>>,
    mut pings: ResMut<Pings>,
    mut pending: ResMut<PendingCommands>,
    mut dragging: Local<bool>,
) {
    let Some(view) = view else {
        return;
    };
    let world = sim.world();
    let map = world.map();
    #[expect(clippy::cast_precision_loss, reason = "map sides are at most 1024")]
    let map_size = Vec2::new(map.width() as f32, map.height() as f32);
    let at = view.normalized.map(|n| to_map(n, map_size));
    let over = view.cursor_over;
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    if over && buttons.just_pressed(MouseButton::Left) {
        if ctrl {
            if let Some(at) = at {
                pings.push(at, time.elapsed_secs());
            }
        } else {
            *dragging = true;
        }
    }
    if !buttons.pressed(MouseButton::Left) {
        *dragging = false;
    }
    if *dragging && let (Some(at), Some(mut camera)) = (at, camera) {
        let rig = &mut camera.0;
        rig.set_target(crate::camera::Pose {
            focus: at,
            ..rig.target()
        });
        rig.snap();
    }
    if over
        && buttons.just_pressed(MouseButton::Right)
        && let (Some(at), Some(selection)) = (at, selection)
    {
        let queue = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        pending
            .0
            .extend(move_orders(world, &selection.0, at, queue));
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: one parameter per resource it reads"
)]
fn redraw(
    time: Res<Time<Real>>,
    sim: Res<Sim>,
    selection: Option<Res<Selection>>,
    pings: Res<Pings>,
    fog: Option<Res<Fog>>,
    minimap: Option<ResMut<Minimap>>,
    mut images: Option<ResMut<Assets<Image>>>,
    mut nodes: Query<&mut Node, With<MinimapView>>,
    camera: Option<Single<(&MapView, &Projection)>>,
) {
    let (Some(mut minimap), Some(images)) = (minimap, images.as_mut()) else {
        return;
    };
    let dt = time.delta_secs();
    minimap.base_age += dt;
    minimap.redraw_age += dt;
    let world = sim.world();
    let map = world.map();
    let new_world = minimap.generation != sim.generation();
    if new_world {
        let (width, height, scale) = image_size(map.width(), map.height());
        if (width, height) != (minimap.base.width, minimap.base.height) {
            let _ = images.insert(&minimap.image, new_image(width, height));
            for mut node in &mut nodes {
                (node.width, node.height) = node_size(width, height);
            }
        }
        minimap.base.width = width;
        minimap.base.height = height;
        minimap.scale = scale;
        minimap.generation = sim.generation();
        minimap.ore_full = map.ore_layer().iter().copied().max().unwrap_or(1).max(1);
    }
    if new_world || minimap.base_age >= ORE_REFRESH {
        minimap.base_age = 0.0;
        let (w, h, s, full) = (
            minimap.base.width,
            minimap.base.height,
            minimap.scale,
            minimap.ore_full,
        );
        minimap.base.pixels = base_pixels(map, w, h, s, full);
    }
    if !new_world && minimap.redraw_age < REDRAW {
        return;
    }
    minimap.redraw_age = 0.0;
    let mut canvas = Canvas {
        width: minimap.base.width,
        height: minimap.base.height,
        pixels: minimap.base.pixels.clone(),
    };
    let fog = fog.as_deref();
    if fog.is_some_and(|f| f.enabled)
        && let Some(vision) = world.vision(LOCAL_PLAYER)
    {
        fog_pixels(&mut canvas, vision, map.width(), minimap.scale);
    } else if fog.is_some_and(|f| f.enabled) {
        canvas.pixels.fill(SHROUD);
    }
    let selected = selection.map(|s| s.0.clone()).unwrap_or_default();
    draw_world(&mut canvas, world, fog, minimap.scale, &selected);
    let now = time.elapsed_secs();
    for ping in &pings.0 {
        if let Some((size, alpha)) = pings::ring(ping.age(now)) {
            let mut colour = rgba(PING_COLOR);
            colour[3] = to_byte(alpha);
            let radius = (pings::GROUND_RADIUS * 3.0 * size * minimap.scale).max(4.0 * size);
            canvas.circle(ping.at * minimap.scale, radius, colour);
            canvas.circle(ping.at * minimap.scale, radius + 0.7, colour);
        }
    }
    if let Some(camera) = camera
        && let Projection::Perspective(p) = camera.1
    {
        let lens = Lens {
            fov: p.fov,
            aspect: p.aspect_ratio,
        };
        let outline = view_outline(camera.0, lens);
        for (i, &a) in outline.iter().enumerate() {
            let b = outline[(i + 1) % outline.len()];
            canvas.line(a * minimap.scale, b * minimap.scale, VIEW);
        }
    }
    if let Some(mut image) = images.get_mut(&minimap.image) {
        image.data = Some(canvas.bytes());
    }
}

/// Fogs the terrain layer as the local player knows it: unexplored pixels [`SHROUD`],
/// explored ones out of sight darkened and greyed (as on the ground).
pub fn fog_pixels(canvas: &mut Canvas, vision: &Vision, map_width: i32, scale: f32) {
    let tiles = vision.tiles();
    let height = i32::try_from(tiles.len()).unwrap_or(0) / map_width.max(1);
    for py in 0..canvas.height {
        for px in 0..canvas.width {
            let tile = |p: u32, side: i32| {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_precision_loss,
                    reason = "pixel to tile, both small"
                )]
                let t = ((p as f32 + 0.5) / scale).floor() as i32;
                t.clamp(0, side - 1)
            };
            let (x, y) = (tile(px, map_width), tile(py, height));
            let i = (py * canvas.width + px) as usize;
            let pixel = &mut canvas.pixels[i];
            match vision.sight(x, y) {
                Sight::Visible => {}
                Sight::Explored => {
                    let grey = (u32::from(pixel[0]) * 3
                        + u32::from(pixel[1]) * 5
                        + u32::from(pixel[2]) * 2)
                        / 10;
                    for c in pixel.iter_mut().take(3) {
                        let mixed = (u32::from(*c) * 2 + grey * 3) / 5;
                        *c = u8::try_from(mixed * 45 / 100).unwrap_or(0);
                    }
                }
                Sight::Unexplored => *pixel = SHROUD,
            }
        }
    }
}

/// Buildings as their footprints and units as small squares, in their owners' colours;
/// selected units white. Only what the local player knows of: their own, enemy units in
/// sight and enemy buildings as last seen.
fn draw_world(
    canvas: &mut Canvas,
    world: &World,
    fog: Option<&Fog>,
    scale: f32,
    selected: &std::collections::BTreeSet<game_core::UnitId>,
) {
    let team = |owner| rgba(TeamColor::color(Roster::team(owner)));
    let px_of = |tiles: f32| to_px(Vec2::splat(tiles * scale)).0;
    for b in fog::known_buildings(fog, world) {
        let (x, y) = b.origin;
        let (w, h) = b.size;
        #[expect(clippy::cast_precision_loss, reason = "tile coordinates")]
        let (x0, y0, x1, y1) = (
            px_of(x as f32),
            px_of(y as f32),
            px_of((x + w) as f32) - 1,
            px_of((y + h) as f32) - 1,
        );
        canvas.fill((x0, y0), (x1.max(x0), y1.max(y0)), team(b.owner));
    }
    // Units: a square of about a tile and a half, at least two pixels.
    let half = (scale * 0.75).max(1.0);
    for unit in world.units() {
        if !fog::sees(fog, world, Target::Unit(unit.id)) {
            continue;
        }
        let p = sim::to_vec2(unit.pos) * scale;
        let colour = if selected.contains(&unit.id) {
            SELECTED
        } else {
            team(unit.owner)
        };
        let (x0, y0) = to_px(p - half);
        let (x1, y1) = to_px(p + half - 0.01);
        canvas.fill((x0, y0), (x1.max(x0 + 1), y1.max(y0 + 1)), colour);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_side_fills_the_minimap() {
        assert_eq!(image_size(128, 128), (SIZE, SIZE, SIZE as f32 / 128.0));
        let (w, h, _) = image_size(256, 128);
        assert_eq!((w, h), (SIZE, SIZE / 2));
        let (w, h, _) = image_size(1024, 2);
        assert_eq!((w, h), (SIZE, 1), "at least a pixel");
    }

    #[test]
    fn cursor_positions_map_to_map_points() {
        let size = Vec2::new(128.0, 64.0);
        assert_eq!(to_map(Vec2::ZERO, size), Vec2::new(64.0, 32.0));
        assert_eq!(to_map(Vec2::new(-0.5, 0.5), size), Vec2::new(0.0, 64.0));
        // Dragged off the minimap: the edge of the map.
        assert_eq!(to_map(Vec2::new(2.0, -3.0), size), Vec2::new(128.0, 0.0));
    }

    #[test]
    fn terrain_reads_apart_and_ore_shows() {
        let colours: Vec<_> = Terrain::ALL
            .iter()
            .map(|&t| terrain_colour(t, 0, 100, 1.0))
            .collect();
        for (i, a) in colours.iter().enumerate() {
            for b in &colours[i + 1..] {
                assert_ne!(a, b);
            }
        }
        let sand = terrain_colour(Terrain::Sand, 0, 100, 1.0);
        let thin = terrain_colour(Terrain::Sand, 10, 100, 1.0);
        let rich = terrain_colour(Terrain::Sand, 100, 100, 1.0);
        // Ore is greener and bluer than sand; richer is more so.
        assert!(
            thin[2] > sand[2] && rich[2] > thin[2],
            "{sand:?} {thin:?} {rich:?}"
        );
        assert_eq!(rich, terrain_colour(Terrain::Sand, 500, 100, 1.0));
        let dark = terrain_colour(Terrain::Rock, 0, 100, 0.7);
        assert!(dark[0] < colours[2][0]);
    }

    #[test]
    fn slopes_toward_the_sun_are_lighter() {
        // A ridge running north-south at x = 4: its west face is lit, its east face is not.
        let mut map = Map::new(9, 9);
        for cy in 0..=9 {
            map.set_corner_height(4, cy, 4);
            map.set_corner_height(5, cy, 4);
        }
        let flat = shade(&map, 1, 4);
        assert!(shade(&map, 3, 4) > flat, "west face");
        assert!(shade(&map, 5, 4) < flat, "east face");
    }

    #[test]
    fn the_base_layer_covers_the_image() {
        let mut map = Map::new(4, 2);
        map.set_terrain(3, 1, Terrain::Rock);
        let (w, h, s) = image_size(4, 2);
        let pixels = base_pixels(&map, w, h, s, 1);
        assert_eq!(pixels.len(), (w * h) as usize);
        // The bottom-right pixel is on the rock tile.
        assert_eq!(
            pixels.last().copied(),
            Some(terrain_colour(Terrain::Rock, 0, 1, shade(&map, 3, 1)))
        );
    }

    #[test]
    fn fog_darkens_what_is_out_of_sight_and_hides_the_unexplored() {
        let rules = game_data::load_shipped_rules().expect("shipped data");
        let tank = rules.unit_kind("tank").expect("a tank");
        let mut world = World::new(rules, Map::new(30, 10), 1);
        let id = world.spawn_unit(LOCAL_PLAYER, tank, game_core::FxVec::tile_center(3, 5));
        world.step(&[game_core::Command::move_to(
            LOCAL_PLAYER,
            vec![id],
            game_core::FxVec::tile_center(20, 5),
        )]);
        for _ in 0..200 {
            world.step(&[]);
        }
        let vision = world.vision(LOCAL_PLAYER).expect("owns a tank");
        // One pixel per tile.
        let sand = terrain_colour(Terrain::Sand, 0, 1, 1.0);
        let mut canvas = Canvas {
            width: 30,
            height: 10,
            pixels: vec![sand; 300],
        };
        fog_pixels(&mut canvas, vision, 30, 1.0);
        let at = |x: usize, y: usize| canvas.pixels[y * 30 + x];
        assert_eq!(at(20, 5), sand, "in sight");
        let explored = at(3, 5);
        assert!(
            explored[0] < sand[0] / 2 && explored != SHROUD,
            "{explored:?}"
        );
        assert_eq!(at(29, 0), SHROUD, "never seen");
    }

    #[test]
    fn the_canvas_blends_and_clips() {
        let mut canvas = Canvas {
            width: 4,
            height: 4,
            pixels: vec![[0, 0, 0, 255]; 16],
        };
        canvas.blend(1, 1, [255, 255, 255, 255]);
        canvas.blend(2, 1, [200, 100, 0, 128]);
        canvas.blend(-1, 0, [255, 255, 255, 255]);
        canvas.blend(4, 0, [255, 255, 255, 255]);
        assert_eq!(canvas.pixels[5], [255, 255, 255, 255]);
        assert_eq!(canvas.pixels[6], [100, 50, 0, 255]);
        canvas.line(Vec2::new(0.5, 3.5), Vec2::new(3.5, 3.5), [9, 9, 9, 255]);
        assert!(canvas.pixels[12..16].iter().all(|p| *p == [9, 9, 9, 255]));
        canvas.fill((0, 0), (1, 0), [7, 7, 7, 255]);
        assert_eq!(canvas.pixels[0], [7, 7, 7, 255]);
        assert_eq!(canvas.pixels[1], [7, 7, 7, 255]);
        assert_eq!(canvas.bytes().len(), 64);
    }
}
