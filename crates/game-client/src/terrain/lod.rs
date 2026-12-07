//! Which level of detail a chunk is drawn at.
//!
//! Two rules, and the coarser of their answers wins:
//! - **Error:** the coarsest level whose [error](super::mesh::level_error) covers at most
//!   [`MAX_ERROR_PIXELS`] on screen at the chunk's nearest point. Flat ground turns coarse
//!   early; cliffs and mountains keep their detail.
//! - **Cell size:** no level whose cells cover less than [`MIN_CELL_PIXELS`]: smaller
//!   triangles add no visible detail but cost a lot (the GPU shades pixels in 2×2 blocks, so
//!   pixel-sized triangles are shaded several times over). This rule only reaches up to
//!   [`FAITHFUL_LEVEL`], the coarsest level that still has every tile's centre and corners
//!   and so draws the same outlines and blend weights; beyond it the error decides alone.
//!
//! Measuring in pixels keeps the choice the same at every window size. A chunk only turns
//! finer again once it is [`HYSTERESIS`] times closer than where it would turn coarser, so a
//! chunk at a boundary doesn't switch back and forth as the camera moves a little.

use super::mesh::{LEVELS, step};
use super::surface::SUB;

/// Largest on-screen error, in pixels, a level may show.
pub const MAX_ERROR_PIXELS: f32 = 1.0;
/// Smallest on-screen cell size, in pixels, worth drawing.
pub const MIN_CELL_PIXELS: f32 = 5.0;
/// The coarsest level the cell-size rule may choose.
pub const FAITHFUL_LEVEL: usize = 1;
const _: () = assert!(
    SUB / step(FAITHFUL_LEVEL) == 2,
    "level must keep tile centres"
);
/// How much closer a chunk must come before it turns finer again.
pub const HYSTERESIS: f32 = 1.15;
/// Ore crystals switch to their far mesh where a tile covers fewer pixels than this: single
/// crystals are then 1–2 px wide.
pub const ORE_FAR_TILE_PIXELS: f32 = 16.0;
/// Viewport height assumed before the camera knows its size.
pub const FALLBACK_VIEWPORT_HEIGHT: f32 = 1080.0;

/// Screen pixels covered by one world unit at distance 1, for a perspective camera with
/// vertical field of view `fov` (radians) drawing `viewport_height` pixels.
pub fn pixels_per_unit(viewport_height: f32, fov: f32) -> f32 {
    viewport_height / (2.0 * (fov / 2.0).tan())
}

/// The level for a chunk with per-level `errors` (world units, finest first) whose nearest
/// point is `distance` from the camera, given [`pixels_per_unit`] and the level it is drawn
/// at now.
pub fn choose(
    distance: f32,
    pixels_per_unit: f32,
    errors: &[f32; LEVELS],
    current: usize,
) -> usize {
    let at = |scale: f32| level_for(pixels_per_unit / distance.max(1e-3) * scale, errors);
    let target = at(1.0);
    if target >= current {
        target
    } else {
        // Turn finer only if that holds even from a little farther away.
        at(1.0 / HYSTERESIS).min(current)
    }
}

/// Whether a chunk's ore, `distance` away, uses its far mesh, given [`pixels_per_unit`] and
/// whether it does now. Turns near again only once [`HYSTERESIS`] times closer.
pub fn ore_far(distance: f32, pixels_per_unit: f32, far_now: bool) -> bool {
    let tile_pixels = pixels_per_unit / distance.max(1e-3);
    let limit = if far_now {
        ORE_FAR_TILE_PIXELS * HYSTERESIS
    } else {
        ORE_FAR_TILE_PIXELS
    };
    tile_pixels < limit
}

/// The level for a chunk drawn at `pixels` per world unit.
fn level_for(pixels: f32, errors: &[f32; LEVELS]) -> usize {
    let by_error = (0..LEVELS)
        .rev()
        .find(|&level| errors[level] * pixels <= MAX_ERROR_PIXELS)
        .unwrap_or(0);
    let cell_pixels = |level: usize| step(level) as f32 / SUB as f32 * pixels;
    let by_cells = (0..FAITHFUL_LEVEL)
        .find(|&level| cell_pixels(level) >= MIN_CELL_PIXELS)
        .unwrap_or(FAITHFUL_LEVEL);
    by_error.max(by_cells)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1080 pixels high, 40° field of view: about 1484 pixels per unit at distance 1.
    fn ppu() -> f32 {
        pixels_per_unit(1080.0, 40f32.to_radians())
    }

    const FLAT: [f32; LEVELS] = [0.0; LEVELS];
    const ROUGH: [f32; LEVELS] = [0.0, 0.1, 0.5];

    /// The distance at which `level`'s cells cover exactly `pixels`.
    fn cell_distance(level: usize, pixels: f32) -> f32 {
        step(level) as f32 / SUB as f32 * ppu() / pixels
    }

    /// The distance at which `error` covers exactly [`MAX_ERROR_PIXELS`].
    fn error_distance(error: f32) -> f32 {
        error * ppu() / MAX_ERROR_PIXELS
    }

    #[test]
    fn pixels_per_unit_matches_the_projection() {
        // A 90° field of view shows 2 units at distance 1 over the full height.
        assert!((pixels_per_unit(1000.0, 90f32.to_radians()) - 500.0).abs() < 1e-3);
    }

    #[test]
    fn flat_ground_is_coarsest_everywhere() {
        assert_eq!(choose(1.0, ppu(), &FLAT, 0), LEVELS - 1);
        assert_eq!(choose(1000.0, ppu(), &FLAT, 0), LEVELS - 1);
    }

    #[test]
    fn rough_ground_turns_coarser_where_its_error_shrinks() {
        assert_eq!(choose(1.0, ppu(), &ROUGH, 0), 0);
        // Level 1 is chosen by cell size before its error allows it.
        let cells = cell_distance(0, MIN_CELL_PIXELS);
        assert!(cells < error_distance(ROUGH[1]));
        assert_eq!(choose(cells * 0.99, ppu(), &ROUGH, 0), 0);
        assert_eq!(choose(cells * 1.01, ppu(), &ROUGH, 0), 1);
        // Level 2 only where its error is small enough.
        let far = error_distance(ROUGH[2]);
        assert_eq!(choose(far * 0.99, ppu(), &ROUGH, 1), 1);
        assert_eq!(choose(far * 1.01, ppu(), &ROUGH, 1), 2);
    }

    #[test]
    fn cell_size_alone_never_goes_past_the_faithful_level() {
        let cliffs = [0.0, 0.0, 100.0];
        assert_eq!(choose(10_000.0, ppu(), &cliffs, 0), FAITHFUL_LEVEL);
    }

    #[test]
    fn turning_finer_needs_a_margin() {
        let far = error_distance(ROUGH[2]);
        // Just inside the limit, a chunk at level 2 stays there...
        assert_eq!(choose(far * 0.99, ppu(), &ROUGH, 2), 2);
        // ...until it is clearly closer.
        assert_eq!(choose(far / HYSTERESIS * 0.99, ppu(), &ROUGH, 2), 1);
        // A camera jump can skip a level.
        assert_eq!(choose(1.0, ppu(), &ROUGH, 2), 0);
    }

    #[test]
    fn ore_turns_far_where_tiles_get_small_with_a_margin_back() {
        let edge = ppu() / ORE_FAR_TILE_PIXELS;
        assert!(!ore_far(edge * 0.99, ppu(), false));
        assert!(ore_far(edge * 1.01, ppu(), false));
        // Far ore stays far until clearly closer.
        assert!(ore_far(edge * 0.99, ppu(), true));
        assert!(!ore_far(edge / HYSTERESIS * 0.99, ppu(), true));
    }

    #[test]
    fn larger_viewports_keep_detail_farther_out() {
        let small = pixels_per_unit(720.0, 40f32.to_radians());
        let large = pixels_per_unit(2160.0, 40f32.to_radians());
        let d = error_distance(ROUGH[2]) * 1.2;
        assert_eq!(choose(d, small, &ROUGH, 1), 2);
        assert_eq!(choose(d, large, &ROUGH, 1), 1);
    }
}
