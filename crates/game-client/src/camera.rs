//! The view onto the map: position, zoom, world↔screen transforms and clamping.
//!
//! Pure maths without macroquad calls, so all of it is unit-tested. Screen positions are in
//! physical pixels with `(0, 0)` at the top-left of the window; world positions are in tiles,
//! like the simulation's (tile `(x, y)` covers `[x, x + 1) × [y, y + 1)`).
//!
//! Every zoom step is a whole number of physical pixels per tile, and the map's screen offset
//! is rounded to a whole pixel, so tile and art-pixel edges land on pixel boundaries and
//! pixel art does not shimmer while the view moves.

use macroquad::math::Vec2;

use crate::terrain_art::{MIP_LEVELS, TILE_PX, TileRect};

/// Zoom steps in physical pixels per tile, smallest first. With 16-pixel art these are 1/4,
/// 1/2, 1, 2, 3, 4 and 6 screen pixels per art pixel: the steps below 1 show a box-filtered
/// smaller bake at 1:1, the ones above scale art pixels by whole numbers, so every step is
/// crisp. Doubling at first gets from a whole-map overview to normal play in few notches;
/// from 2 on, single-unit steps keep the jumps gentle where units and details matter.
/// 6 serves high-dpi screens, whose default is twice as large in physical pixels.
const PX_PER_TILE_STEPS: [u32; 7] = [4, 8, 16, 32, 48, 64, 96];

/// Screen pixels per art pixel of the default zoom on a normal-dpi screen: tiles 32 pixels
/// wide, a common RTS scale for a 1080p screen.
const DEFAULT_ART_SCALE: f32 = 2.0;

// The smallest step must have a baked level to draw at 1:1.
const _: () = assert!(PX_PER_TILE_STEPS[0] == (TILE_PX >> (MIP_LEVELS - 1)).cast_unsigned());

/// One of the camera's zoom steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Zoom(usize);

impl Zoom {
    /// Every zoom step, smallest first.
    pub fn all() -> impl Iterator<Item = Zoom> {
        (0..PX_PER_TILE_STEPS.len()).map(Zoom)
    }

    /// The step showing exactly `scale` screen pixels per art pixel, if there is one.
    #[must_use]
    pub fn from_art_scale(scale: f32) -> Option<Zoom> {
        Zoom::all().find(|zoom| zoom.art_scale() == scale)
    }

    /// The default for a screen with `dpi_scale` physical pixels per logical pixel: the step
    /// closest to [`DEFAULT_ART_SCALE`] logical pixels per art pixel.
    #[must_use]
    pub fn default_for(dpi_scale: f32) -> Zoom {
        let wanted = DEFAULT_ART_SCALE * dpi_scale;
        Zoom::all()
            .min_by(|a, b| {
                let distance = |zoom: &Zoom| (zoom.art_scale() / wanted).ln().abs();
                distance(a).total_cmp(&distance(b))
            })
            .expect("there are zoom steps")
    }

    /// Physical pixels per tile.
    #[must_use]
    pub fn px_per_tile(self) -> u32 {
        PX_PER_TILE_STEPS[self.0]
    }

    /// Physical pixels per art pixel.
    #[must_use]
    pub fn art_scale(self) -> f32 {
        self.px_per_tile() as f32 / TILE_PX as f32
    }

    /// The step `steps` further in (positive) or out (negative), stopping at the ends.
    #[must_use]
    pub fn stepped(self, steps: i32) -> Zoom {
        let last = PX_PER_TILE_STEPS.len() - 1;
        let index = self.0.saturating_add_signed(steps as isize).min(last);
        Zoom(index)
    }
}

/// What part of the map is on screen, and how large.
#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    /// World position at the top-left corner of the viewport, before pixel snapping.
    origin: Vec2,
    zoom: Zoom,
    /// Viewport size in physical pixels.
    viewport: Vec2,
    /// Map size in tiles.
    map_size: Vec2,
}

impl Camera {
    /// A camera on a `map_size`-tile map, showing a `viewport`-pixel window centred on world
    /// position `focus` as far as the map allows.
    #[must_use]
    pub fn new(map_size: Vec2, viewport: Vec2, zoom: Zoom, focus: Vec2) -> Camera {
        let mut camera = Camera {
            origin: Vec2::ZERO,
            zoom,
            viewport,
            map_size,
        };
        camera.origin = focus - camera.view_size() / 2.0;
        camera.clamp();
        camera
    }

    #[must_use]
    pub fn zoom(&self) -> Zoom {
        self.zoom
    }

    /// Screen position of world `(0, 0)`, the map's top-left corner, in whole pixels.
    #[must_use]
    pub fn offset(&self) -> Vec2 {
        -(self.origin * self.scale()).round()
    }

    #[must_use]
    pub fn world_to_screen(&self, world: Vec2) -> Vec2 {
        world * self.scale() + self.offset()
    }

    #[must_use]
    pub fn screen_to_world(&self, screen: Vec2) -> Vec2 {
        (screen - self.offset()) / self.scale()
    }

    /// The map tiles at least partly on screen.
    #[must_use]
    pub fn visible_tiles(&self) -> TileRect {
        let min = self.screen_to_world(Vec2::ZERO).floor().max(Vec2::ZERO);
        let max = self
            .screen_to_world(self.viewport)
            .ceil()
            .min(self.map_size);
        TileRect {
            x: min.x as i32,
            y: min.y as i32,
            width: (max.x - min.x) as i32,
            height: (max.y - min.y) as i32,
        }
    }

    /// Moves the view by `delta` screen pixels: positive x shows more of the east.
    pub fn scroll(&mut self, delta: Vec2) {
        self.origin += delta / self.scale();
        self.clamp();
    }

    /// Moves the view so that world point `grabbed` lies under screen point `cursor`, as far
    /// as the map allows. Called every frame of a drag, it keeps the grabbed point under the
    /// cursor.
    pub fn drag(&mut self, grabbed: Vec2, cursor: Vec2) {
        self.origin = grabbed - cursor / self.scale();
        self.clamp();
    }

    /// Zooms `steps` in (positive) or out (negative), keeping the world point under screen
    /// point `anchor` in place as far as the map allows. Returns whether the zoom changed.
    pub fn zoom_at(&mut self, steps: i32, anchor: Vec2) -> bool {
        let zoom = self.zoom.stepped(steps);
        if zoom == self.zoom {
            return false;
        }
        let anchored = self.screen_to_world(anchor);
        self.zoom = zoom;
        self.origin = anchored - anchor / self.scale();
        self.clamp();
        true
    }

    /// Adapts to a new viewport size in physical pixels, keeping the centre of the view.
    pub fn set_viewport(&mut self, viewport: Vec2) {
        if viewport == self.viewport {
            return;
        }
        let centre = self.origin + self.view_size() / 2.0;
        self.viewport = viewport;
        self.origin = centre - self.view_size() / 2.0;
        self.clamp();
    }

    fn scale(&self) -> f32 {
        self.zoom.px_per_tile() as f32
    }

    /// Viewport size in tiles.
    fn view_size(&self) -> Vec2 {
        self.viewport / self.scale()
    }

    /// Keeps the view inside the map; centres the map along an axis where it is smaller than
    /// the view.
    fn clamp(&mut self) {
        let view = self.view_size();
        let axis = |origin: f32, view: f32, map: f32| {
            if view >= map {
                (map - view) / 2.0
            } else {
                origin.clamp(0.0, map - view)
            }
        };
        self.origin = Vec2::new(
            axis(self.origin.x, view.x, self.map_size.x),
            axis(self.origin.y, view.y, self.map_size.y),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: Vec2 = Vec2::new(256.0, 192.0);
    /// Large enough to exceed the screen at every zoom, so nothing is clamped in its middle.
    const BIG_MAP: Vec2 = Vec2::splat(1024.0);
    const SCREEN: Vec2 = Vec2::new(1600.0, 900.0);

    const MIN: Zoom = Zoom(0);
    const MAX: Zoom = Zoom(PX_PER_TILE_STEPS.len() - 1);

    fn zoom(art_scale: f32) -> Zoom {
        Zoom::from_art_scale(art_scale).expect("a zoom step")
    }

    /// A camera in the middle of a big map, far from every edge.
    fn centred(zoom: Zoom) -> Camera {
        Camera::new(BIG_MAP, SCREEN, zoom, BIG_MAP / 2.0)
    }

    fn assert_near(actual: Vec2, expected: Vec2, tolerance: f32, what: &str) {
        assert!(
            (actual - expected).abs().max_element() <= tolerance,
            "{what}: {actual} vs {expected}"
        );
    }

    #[test]
    fn steps_are_whole_pixels_and_ascending() {
        let steps: Vec<u32> = Zoom::all().map(Zoom::px_per_tile).collect();
        assert_eq!(steps, PX_PER_TILE_STEPS);
        assert!(steps.windows(2).all(|pair| pair[0] < pair[1]));
        // Above 1:1, art pixels scale by whole numbers.
        for step in steps.iter().filter(|&&px| px >= TILE_PX.cast_unsigned()) {
            assert_eq!(step % TILE_PX.cast_unsigned(), 0, "{step}");
        }
    }

    #[test]
    fn art_scale_lookup() {
        assert_eq!(zoom(0.25).px_per_tile(), 4);
        assert_eq!(zoom(1.0).px_per_tile(), 16);
        assert_eq!(zoom(3.0).px_per_tile(), 48);
        assert_eq!(Zoom::from_art_scale(1.5), None);
        assert_eq!(Zoom::from_art_scale(0.0), None);
        for z in Zoom::all() {
            assert_eq!(Zoom::from_art_scale(z.art_scale()), Some(z));
        }
    }

    #[test]
    fn default_zoom_follows_dpi() {
        assert_eq!(Zoom::default_for(1.0), zoom(2.0));
        assert_eq!(Zoom::default_for(1.5), zoom(3.0));
        assert_eq!(Zoom::default_for(2.0), zoom(4.0));
        assert_eq!(Zoom::default_for(3.0), zoom(6.0));
        assert_eq!(Zoom::default_for(0.5), zoom(1.0));
    }

    #[test]
    fn stepping_saturates_at_both_ends() {
        assert_eq!(MIN.stepped(-1), MIN);
        assert_eq!(MAX.stepped(1), MAX);
        assert_eq!(MIN.stepped(i32::MAX), MAX);
        assert_eq!(MAX.stepped(i32::MIN), MIN);
        assert_eq!(zoom(1.0).stepped(1), zoom(2.0));
        assert_eq!(zoom(1.0).stepped(-2), zoom(0.25));
    }

    #[test]
    fn screen_and_world_round_trip_at_every_zoom() {
        for z in Zoom::all() {
            let camera = centred(z);
            for world in [
                Vec2::ZERO,
                Vec2::new(500.25, 480.5),
                BIG_MAP,
                Vec2::new(-3.0, 300.0),
            ] {
                let back = camera.screen_to_world(camera.world_to_screen(world));
                assert_near(back, world, 1e-3, &format!("{z:?} {world}"));
            }
            for screen in [Vec2::ZERO, Vec2::new(17.0, 899.0), SCREEN] {
                let back = camera.world_to_screen(camera.screen_to_world(screen));
                assert_near(back, screen, 1e-3, &format!("{z:?} {screen}"));
            }
        }
    }

    #[test]
    fn offset_is_whole_pixels() {
        for z in Zoom::all() {
            let mut camera = centred(z);
            for _ in 0..20 {
                camera.scroll(Vec2::new(0.37, -1.61));
                assert_eq!(camera.offset(), camera.offset().round(), "{z:?}");
                // Tile edges land on whole pixels.
                let edge = camera.world_to_screen(Vec2::new(101.0, 77.0));
                assert_eq!(edge, edge.round(), "{z:?}");
            }
        }
    }

    #[test]
    fn new_centres_on_focus() {
        let focus = Vec2::new(100.5, 90.5);
        let camera = Camera::new(MAP, SCREEN, zoom(2.0), focus);
        assert_near(camera.world_to_screen(focus), SCREEN / 2.0, 0.5, "focus");
    }

    #[test]
    fn zoom_keeps_the_anchor_fixed_at_every_step() {
        for anchor in [SCREEN / 2.0, Vec2::new(3.0, 5.0), Vec2::new(1599.0, 450.0)] {
            let mut camera = centred(MIN);
            let anchored = camera.screen_to_world(anchor);
            // All the way in, then all the way out.
            for steps in [1, -1] {
                while camera.zoom_at(steps, anchor) {
                    let what = format!("{anchor} at {:?}", camera.zoom());
                    assert_near(camera.world_to_screen(anchored), anchor, 0.5, &what);
                }
            }
        }
    }

    #[test]
    fn zoom_at_the_limits_changes_nothing() {
        let mut camera = centred(MAX);
        let before = camera.clone();
        assert!(!camera.zoom_at(1, Vec2::new(10.0, 10.0)));
        assert_eq!(camera, before);
        let mut camera = centred(MIN);
        let before = camera.clone();
        assert!(!camera.zoom_at(-3, Vec2::new(10.0, 10.0)));
        assert_eq!(camera, before);
    }

    #[test]
    fn zoom_out_near_an_edge_stays_clamped() {
        let mut camera = Camera::new(MAP, SCREEN, zoom(6.0), Vec2::ZERO);
        assert_eq!(camera.world_to_screen(Vec2::ZERO), Vec2::ZERO);
        camera.zoom_at(-2, SCREEN / 2.0);
        assert_eq!(camera.world_to_screen(Vec2::ZERO), Vec2::ZERO);
    }

    #[test]
    fn scroll_moves_by_screen_pixels_at_every_zoom() {
        for z in Zoom::all() {
            let mut camera = centred(z);
            let mark = BIG_MAP / 2.0;
            let before = camera.world_to_screen(mark);
            camera.scroll(Vec2::new(30.0, -20.0));
            let moved = camera.world_to_screen(mark) - before;
            assert_near(moved, Vec2::new(-30.0, 20.0), 1.0, &format!("{z:?}"));
        }
    }

    #[test]
    fn clamped_at_every_edge() {
        for z in Zoom::all().filter(|z| z.px_per_tile() >= 16) {
            let mut camera = Camera::new(MAP, SCREEN, z, MAP / 2.0);
            camera.scroll(Vec2::splat(-1e6));
            assert_eq!(
                camera.world_to_screen(Vec2::ZERO),
                Vec2::ZERO,
                "{z:?} top-left"
            );
            camera.scroll(Vec2::splat(1e6));
            assert_eq!(camera.world_to_screen(MAP), SCREEN, "{z:?} bottom-right");
        }
    }

    #[test]
    fn small_map_is_centred() {
        let map = Vec2::new(10.0, 10.0);
        let mut camera = Camera::new(map, SCREEN, zoom(2.0), Vec2::ZERO);
        // 10 tiles of 32 px = 320 px, centred in 1600 x 900.
        assert_eq!(camera.world_to_screen(Vec2::ZERO), Vec2::new(640.0, 290.0));
        camera.scroll(Vec2::new(500.0, -500.0));
        camera.drag(Vec2::ZERO, Vec2::ZERO);
        assert_eq!(camera.world_to_screen(Vec2::ZERO), Vec2::new(640.0, 290.0));
    }

    #[test]
    fn map_smaller_than_the_view_on_one_axis_only() {
        // 96 x 20 tiles at 32 px: 3072 px wide (scrolls), 640 px high (centred).
        let map = Vec2::new(96.0, 20.0);
        let mut camera = Camera::new(map, SCREEN, zoom(2.0), Vec2::ZERO);
        assert_eq!(camera.world_to_screen(Vec2::ZERO), Vec2::new(0.0, 130.0));
        camera.scroll(Vec2::new(1e6, 1e6));
        assert_eq!(camera.world_to_screen(map), Vec2::new(1600.0, 770.0));
    }

    #[test]
    fn resize_keeps_the_centre_and_stays_clamped() {
        let mut camera = centred(zoom(2.0));
        let centre = camera.screen_to_world(SCREEN / 2.0);
        let bigger = Vec2::new(2560.0, 1440.0);
        camera.set_viewport(bigger);
        assert_near(camera.screen_to_world(bigger / 2.0), centre, 0.05, "centre");

        // Growing at the map edge pushes the view back inside.
        let mut camera = Camera::new(MAP, SCREEN, zoom(2.0), MAP);
        camera.set_viewport(bigger);
        assert_eq!(camera.world_to_screen(MAP), bigger);

        // Growing beyond the whole map centres it.
        let mut camera = Camera::new(MAP, SCREEN, zoom(0.5), MAP);
        let huge = Vec2::new(3000.0, 2000.0);
        camera.set_viewport(huge);
        // 256 x 192 tiles at 8 px = 2048 x 1536 px.
        assert_eq!(camera.world_to_screen(Vec2::ZERO), Vec2::new(476.0, 232.0));
    }

    #[test]
    fn drag_keeps_the_grabbed_point_under_the_cursor() {
        for z in Zoom::all() {
            let mut camera = centred(z);
            let start = Vec2::new(800.0, 450.0);
            let grabbed = camera.screen_to_world(start);
            for cursor in [Vec2::new(810.0, 440.0), Vec2::new(500.0, 700.0), start] {
                camera.drag(grabbed, cursor);
                // Exact up to float rounding: no half-pixel snapping error for whole-pixel
                // cursor positions.
                assert_near(
                    camera.world_to_screen(grabbed),
                    cursor,
                    1e-3,
                    &format!("{z:?}"),
                );
            }
        }
    }

    #[test]
    fn drag_past_the_edge_stops_at_the_edge() {
        let mut camera = Camera::new(MAP, SCREEN, zoom(2.0), Vec2::ZERO);
        let grabbed = camera.screen_to_world(Vec2::new(100.0, 100.0));
        camera.drag(grabbed, Vec2::new(900.0, 800.0));
        assert_eq!(camera.world_to_screen(Vec2::ZERO), Vec2::ZERO);
    }

    #[test]
    fn visible_tiles_cover_the_viewport_within_the_map() {
        let camera = Camera::new(MAP, SCREEN, zoom(2.0), Vec2::new(100.0, 100.0));
        let tiles = camera.visible_tiles();
        // 1600 / 32 = 50 tiles exactly, 900 / 32 = 28.125: partial tiles count.
        assert_eq!((tiles.x, tiles.y), (75, 85));
        assert_eq!(tiles.width, 50);
        assert!((29..=30).contains(&tiles.height), "{tiles:?}");
        let top_left = camera.world_to_screen(Vec2::new(tiles.x as f32, tiles.y as f32));
        assert!(top_left.x <= 0.0 && top_left.y <= 0.0, "{top_left}");

        let small = Camera::new(Vec2::new(10.0, 8.0), SCREEN, zoom(1.0), Vec2::ZERO);
        let tiles = small.visible_tiles();
        assert_eq!((tiles.x, tiles.y, tiles.width, tiles.height), (0, 0, 10, 8));
    }
}
