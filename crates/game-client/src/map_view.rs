//! Draws the terrain: the map's art baked into textures once, drawn through the [`Camera`].
//!
//! The map is cut into square chunks of [`CHUNK_TILES`] tiles, each baked into its own set of
//! textures, so no texture exceeds 1024 pixels per side (safely below every GPU's limit), a
//! terrain change re-bakes only the chunks it touches, and only chunks on screen are drawn.

use game_core::Map;
use macroquad::prelude::*;

use crate::camera::Camera;
use crate::terrain_art::{self, MIP_LEVELS, REACH_TILES, TILE_PX, TileRect};

/// Chunk side in tiles: 64 tiles of 16 pixels make 1024-pixel textures.
const CHUNK_TILES: i32 = 64;
const _: () = assert!(
    CHUNK_TILES * TILE_PX <= 1024,
    "chunk textures must stay small"
);

/// The baked terrain of one map.
pub struct MapView {
    map_width: i32,
    map_height: i32,
    chunks: Vec<Chunk>,
}

struct Chunk {
    tiles: TileRect,
    /// One texture per [`MIP_LEVELS`], largest first; empty until first baked.
    levels: Vec<Texture2D>,
}

impl MapView {
    /// Bakes all of `map`.
    #[must_use]
    pub fn new(map: &Map) -> MapView {
        let (map_width, map_height) = (map.width(), map.height());
        let mut chunks = Vec::new();
        for y in (0..map_height).step_by(CHUNK_TILES as usize) {
            for x in (0..map_width).step_by(CHUNK_TILES as usize) {
                let tiles = TileRect {
                    x,
                    y,
                    width: CHUNK_TILES.min(map_width - x),
                    height: CHUNK_TILES.min(map_height - y),
                };
                chunks.push(Chunk {
                    tiles,
                    levels: Vec::new(),
                });
            }
        }
        let mut view = MapView {
            map_width,
            map_height,
            chunks,
        };
        view.rebake(map, TileRect::of_map(map));
        view
    }

    /// Re-bakes the art after the tiles in `changed` were altered in `map`, which must be the
    /// map this view was made for (same size). Chunks whose art the change can reach are
    /// rebuilt; others keep their textures.
    ///
    /// # Panics
    /// If `map` has a different size than the one this view was made for.
    pub fn rebake(&mut self, map: &Map, changed: TileRect) {
        assert_eq!(
            (map.width(), map.height()),
            (self.map_width, self.map_height),
            "MapView::rebake: map size changed; make a new MapView instead"
        );
        let reach = changed.grown(REACH_TILES);
        let dirty: Vec<usize> = (0..self.chunks.len())
            .filter(|&i| self.chunks[i].tiles.intersects(reach))
            .collect();
        let rects: Vec<TileRect> = dirty.iter().map(|&i| self.chunks[i].tiles).collect();
        let baked = terrain_art::bake_levels_parallel(map, &rects);
        for (i, images) in dirty.into_iter().zip(baked) {
            self.chunks[i].upload(&images);
        }
    }

    /// Draws the chunks on screen.
    pub fn draw(&self, camera: &Camera) {
        let px_per_tile = camera.zoom().px_per_tile();
        let level = mip_level(px_per_tile);
        // Positions are in physical pixels; macroquad draws in logical ones.
        let to_logical = 1.0 / screen_dpi_scale();
        let visible = camera.visible_tiles();
        for chunk in self.chunks.iter().filter(|c| c.tiles.intersects(visible)) {
            let tiles = chunk.tiles;
            let top_left = camera.world_to_screen(vec2(tiles.x as f32, tiles.y as f32));
            let size = vec2(tiles.width as f32, tiles.height as f32) * px_per_tile as f32;
            draw_texture_ex(
                &chunk.levels[level],
                top_left.x * to_logical,
                top_left.y * to_logical,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(size * to_logical),
                    ..Default::default()
                },
            );
        }
    }
}

impl Chunk {
    fn upload(&mut self, images: &[image::RgbaImage]) {
        if self.levels.is_empty() {
            self.levels = images
                .iter()
                .map(|image| {
                    let (width, height) = image.dimensions();
                    let texture = Texture2D::from_rgba8(
                        u16::try_from(width).expect("chunk textures are at most 1024 wide"),
                        u16::try_from(height).expect("chunk textures are at most 1024 high"),
                        image.as_raw(),
                    );
                    texture.set_filter(FilterMode::Nearest);
                    texture
                })
                .collect();
        } else {
            for (texture, image) in self.levels.iter().zip(images) {
                let (width, height) = image.dimensions();
                texture.update_from_bytes(width, height, image.as_raw());
            }
        }
    }
}

/// The baked level to draw at `px_per_tile` physical pixels per tile: the largest one that is
/// not bigger than the screen size, so it is shown at 1:1 or magnified, never minified.
fn mip_level(px_per_tile: u32) -> usize {
    (0..MIP_LEVELS)
        .find(|&level| (TILE_PX >> level).cast_unsigned() <= px_per_tile)
        .unwrap_or(MIP_LEVELS - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Zoom;

    #[test]
    fn mip_level_per_zoom() {
        assert_eq!(mip_level(4), 2);
        assert_eq!(mip_level(8), 1);
        for px in [16, 32, 48, 64, 96] {
            assert_eq!(mip_level(px), 0, "{px}");
        }
    }

    #[test]
    fn every_zoom_draws_its_level_at_one_to_one_or_magnified_by_whole_numbers() {
        for zoom in Zoom::all() {
            let px = zoom.px_per_tile();
            let level_px = (TILE_PX >> mip_level(px)).cast_unsigned();
            assert_eq!(px % level_px, 0, "{zoom:?}");
        }
    }
}
