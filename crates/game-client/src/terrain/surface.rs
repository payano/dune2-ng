//! The drawn ground: heights and blend weights on a vertex grid finer than the tiles.
//!
//! # Exact where units walk
//! Every vertex that touches a walkable tile (slope up to [`Map::MAX_WALK_SLOPE`]) lies
//! exactly on the simulation's ground ([`Map::height_at`]: bilinear over the tile's corners),
//! so units sit on what is drawn. Flat mountain tiles count too, so their plateau stays put.
//!
//! # Free on cliffs and mountains
//! The other vertices (inside cliff tiles, which nobody can enter) are reshaped so cliffs
//! don't follow the tile grid in steps (a lesson of the look prototype):
//! 1. **Rounded outlines:** they take the height of the Gaussian-blurred ground, so a
//!    staircase of cliff tiles becomes a smooth band.
//! 2. **Steep faces:** within each plateau level that height is pushed through a smoothstep
//!    (terracing), so the cliff gets a flat top, a flat foot and a steep face between, along
//!    the blurred half-level contour moved a little by noise. Next to ramps, whose edges lie between levels, terracing fades out so
//!    the ramp's side walls fall smoothly.
//! 3. **Peaks:** vertices deep inside mountain terrain are raised by fractal noise.
//!
//! Each step only looks a few tiles around a vertex, so a region can be recomputed alone
//! with the same result as the whole map ([`Surface::update`]).
//!
//! # Margin
//! The grid extends [`MARGIN`] tiles beyond the map on every side, continuing the edge tiles
//! outward, so the map doesn't end in a void.

use bevy::math::IRect;
use game_core::{Map, Terrain, Tile};

use super::noise;

/// Grid vertices per tile side.
pub const SUB: i32 = 4;
/// Tiles drawn beyond the map edge on every side.
pub const MARGIN: i32 = 32;
/// World units per height step. One plateau level ([`Map::STEPS_PER_LEVEL`] steps) is 0.9
/// tiles high, as confirmed with the look prototype (M1-18).
pub const STEP_HEIGHT: f32 = 0.9 / Map::STEPS_PER_LEVEL as f32;

/// Gaussian blur that rounds cliff outlines: its reach and width in vertices.
const BLUR_RADIUS: i32 = 8;
const BLUR_SIGMA: f32 = 3.0;
/// Half the width, in levels, of the steep part of a terraced cliff.
const FACE_HALF_WIDTH: f32 = 0.22;
/// How far noise moves a cliff's face, in levels.
const FACE_JITTER: f32 = 0.12;
/// Over how many tiles inside a mountain area the peaks rise to full height.
const PEAK_FADE_TILES: f32 = 2.0;
/// Peak height above the mountain plateau at most, in world units.
const PEAK_HEIGHT: f32 = 2.6;
/// How far, in tiles, a changed tile can change the surface: blur reach and peak fade.
pub const INFLUENCE: i32 = 4;
const _: () = assert!(INFLUENCE * SUB >= BLUR_RADIUS && INFLUENCE as f32 >= PEAK_FADE_TILES);

/// Blend weights of one vertex for the terrain material.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Splat {
    /// Dunes, rock, mountain, ore; sand is what's left (`1 - dunes - rock - mountain`).
    pub layers: [f32; 4],
    /// How much the vertex lies on a ramp (walkable sloped ground).
    pub ramp: f32,
}

/// Heights and blend weights on the vertex grid. Vertex `(gx, gz)` sits at map point
/// `(gx / SUB, gz / SUB)` in tile units; `gx` runs over `-MARGIN * SUB ..= (width + MARGIN) * SUB`.
pub struct Surface {
    map_size: (i32, i32),
    /// Vertices per row and per column.
    cols: i32,
    rows: i32,
    /// World units, row-major.
    heights: Vec<f32>,
    splat: Vec<Splat>,
}

impl Surface {
    /// Computes the surface of the whole map and its margin.
    pub fn build(map: &Map) -> Surface {
        let cols = (map.width() + 2 * MARGIN) * SUB + 1;
        let rows = (map.height() + 2 * MARGIN) * SUB + 1;
        let mut surface = Surface {
            map_size: (map.width(), map.height()),
            cols,
            rows,
            heights: vec![0.0; (cols * rows) as usize],
            splat: vec![Splat::default(); (cols * rows) as usize],
        };
        let all = surface.vertex_bounds();
        surface.compute(map, all);
        surface
    }

    /// Recomputes the surface around the tiles in `tiles` (inclusive), which changed in `map`.
    /// Returns the vertices that may have changed (inclusive).
    pub fn update(&mut self, map: &Map, tiles: IRect) -> IRect {
        assert_eq!(
            self.map_size,
            (map.width(), map.height()),
            "map size changed"
        );
        let (w, h) = self.map_size;
        let mut reach = tiles.inflate(INFLUENCE);
        // Edge tiles continue into the margin, so a change there reaches the grid's edge.
        if tiles.min.x <= 0 {
            reach.min.x = -MARGIN;
        }
        if tiles.min.y <= 0 {
            reach.min.y = -MARGIN;
        }
        if tiles.max.x >= w - 1 {
            reach.max.x = w + MARGIN;
        }
        if tiles.max.y >= h - 1 {
            reach.max.y = h + MARGIN;
        }
        let vertices = IRect::new(
            reach.min.x * SUB,
            reach.min.y * SUB,
            (reach.max.x + 1) * SUB,
            (reach.max.y + 1) * SUB,
        )
        .intersect(self.vertex_bounds());
        self.compute(map, vertices);
        vertices
    }

    /// All vertices of the grid (inclusive).
    pub fn vertex_bounds(&self) -> IRect {
        let lo = -MARGIN * SUB;
        IRect::new(lo, lo, lo + self.cols - 1, lo + self.rows - 1)
    }

    /// Height in world units of vertex `(gx, gz)`, which must lie on the grid.
    pub fn height(&self, gx: i32, gz: i32) -> f32 {
        self.heights[self.index(gx, gz)]
    }

    /// Blend weights of vertex `(gx, gz)`, which must lie on the grid.
    pub fn splat(&self, gx: i32, gz: i32) -> Splat {
        self.splat[self.index(gx, gz)]
    }

    /// The drawn height at map point `(x, z)` in tile units: bilinear on the vertex grid,
    /// clamped to it.
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        let b = self.vertex_bounds();
        let (gx, gz) = (x * SUB as f32, z * SUB as f32);
        let x0 = (gx.floor() as i32).clamp(b.min.x, b.max.x - 1);
        let z0 = (gz.floor() as i32).clamp(b.min.y, b.max.y - 1);
        let tx = (gx - x0 as f32).clamp(0.0, 1.0);
        let tz = (gz - z0 as f32).clamp(0.0, 1.0);
        let top = lerp(self.height(x0, z0), self.height(x0 + 1, z0), tx);
        let bottom = lerp(self.height(x0, z0 + 1), self.height(x0 + 1, z0 + 1), tx);
        lerp(top, bottom, tz)
    }

    fn index(&self, gx: i32, gz: i32) -> usize {
        let lo = -MARGIN * SUB;
        debug_assert!(
            self.vertex_bounds()
                .contains(bevy::math::IVec2::new(gx, gz))
        );
        ((gz - lo) * self.cols + (gx - lo)) as usize
    }

    /// Recomputes the vertices in `out` (inclusive) from a work area large enough that the
    /// result doesn't depend on what lies outside it.
    fn compute(&mut self, map: &Map, out: IRect) {
        let work = Patch::compute(
            &Ground::new(map),
            out.inflate(INFLUENCE * SUB).intersect(self.vertex_bounds()),
        );
        for gz in out.min.y..=out.max.y {
            for gx in out.min.x..=out.max.x {
                let i = self.index(gx, gz);
                let j = work.index(gx, gz);
                self.heights[i] = work.heights[j];
                self.splat[i] = work.splat[j];
            }
        }
    }
}

/// The map seen from the vertex grid: tiles outside the map repeat the nearest edge tile.
struct Ground<'a> {
    map: &'a Map,
}

impl Ground<'_> {
    fn new(map: &Map) -> Ground<'_> {
        Ground { map }
    }

    /// The tile at `(x, y)`, or the nearest edge tile without ore outside the map.
    fn tile(&self, x: i32, y: i32) -> Tile {
        let (cx, cy) = (
            x.clamp(0, self.map.width() - 1),
            y.clamp(0, self.map.height() - 1),
        );
        let tile = self.map.get(cx, cy).expect("clamped onto the map");
        if (cx, cy) == (x, y) {
            tile
        } else {
            Tile { ore: 0, ..tile }
        }
    }

    /// Height in steps of corner `(cx, cy)`, clamped onto the map.
    fn corner(&self, cx: i32, cy: i32) -> u8 {
        self.map
            .corner_height(
                cx.clamp(0, self.map.width()),
                cy.clamp(0, self.map.height()),
            )
            .expect("clamped onto the map")
    }

    /// Steepness of tile `(x, y)` in steps, like [`Map::slope`].
    fn slope(&self, x: i32, y: i32) -> u8 {
        let first = self.corner(x, y);
        let (low, high) = [(x + 1, y), (x, y + 1), (x + 1, y + 1)]
            .map(|(cx, cy)| self.corner(cx, cy))
            .into_iter()
            .fold((first, first), |(low, high), c| (low.min(c), high.max(c)));
        high - low
    }

    /// The simulation's ground height in steps at vertex `(gx, gz)`.
    fn steps(&self, gx: i32, gz: i32) -> f32 {
        let (tx, tz) = (gx.div_euclid(SUB), gz.div_euclid(SUB));
        let (fx, fz) = (
            gx.rem_euclid(SUB) as f32 / SUB as f32,
            gz.rem_euclid(SUB) as f32 / SUB as f32,
        );
        let c = |dx, dz| f32::from(self.corner(tx + dx, tz + dz));
        lerp(lerp(c(0, 0), c(1, 0), fx), lerp(c(0, 1), c(1, 1), fx), fz)
    }

    /// The tiles whose closed square contains vertex `(gx, gz)`: one, two or four.
    fn touching(gx: i32, gz: i32) -> impl Iterator<Item = (i32, i32)> {
        let span = |g: i32| {
            let t = g.div_euclid(SUB);
            if g.rem_euclid(SUB) == 0 {
                t - 1..=t
            } else {
                t..=t
            }
        };
        let xs = span(gx);
        span(gz).flat_map(move |z| xs.clone().map(move |x| (x, z)))
    }
}

/// Scratch grid for one computation over a rectangle of vertices.
struct Patch {
    rect: IRect,
    cols: i32,
    heights: Vec<f32>,
    splat: Vec<Splat>,
}

impl Patch {
    fn index(&self, gx: i32, gz: i32) -> usize {
        ((gz - self.rect.min.y) * self.cols + (gx - self.rect.min.x)) as usize
    }

    fn compute(ground: &Ground<'_>, rect: IRect) -> Patch {
        let cols = rect.width() + 1;
        let len = (cols * (rect.height() + 1)) as usize;
        let mut patch = Patch {
            rect,
            cols,
            heights: Vec::with_capacity(len),
            splat: Vec::with_capacity(len),
        };
        let coords: Vec<(i32, i32)> = (rect.min.y..=rect.max.y)
            .flat_map(|gz| (rect.min.x..=rect.max.x).map(move |gx| (gx, gz)))
            .collect();

        // Ground height in steps; which vertices are fixed; how strongly to terrace.
        let mut steps = Vec::with_capacity(len);
        let mut fixed = Vec::with_capacity(len);
        let mut terrace = Vec::with_capacity(len);
        // 1 where the ground lies on whole levels, 0 on ramps.
        let level = f32::from(Map::STEPS_PER_LEVEL);
        for &(gx, gz) in &coords {
            let s = ground.steps(gx, gz);
            let pinned =
                Ground::touching(gx, gz).any(|(x, z)| ground.slope(x, z) <= Map::MAX_WALK_SLOPE);
            steps.push(s);
            fixed.push(pinned);
            terrace.push(if !pinned || s % level == 0.0 {
                1.0
            } else {
                0.0
            });
        }

        let smooth = patch.blur(&steps);
        let terrace = patch.blur(&terrace);

        // Terrace the free vertices, then convert to world units.
        for (i, &(gx, gz)) in coords.iter().enumerate() {
            let mut h = steps[i];
            if !fixed[i] {
                h = smooth[i];
                let (x, z) = (gx as f32 / SUB as f32, gz as f32 / SUB as f32);
                let jitter = (noise::fbm(x * 0.9, z * 0.9, 2, 5, (0, 0)) - 0.5) * 2.0 * FACE_JITTER;
                let t = h / level + jitter;
                let base = t.floor();
                let face = smoothstep(0.5 - FACE_HALF_WIDTH, 0.5 + FACE_HALF_WIDTH, t - base);
                let terraced = (base + face) * level;
                h = lerp(h, terraced, smoothstep(0.5, 1.0, terrace[i]));
                // Never above or below the tiles it lies on (near ramps terracing could be).
                let (lo, hi) = Ground::touching(gx, gz)
                    .flat_map(|(x, z)| {
                        [(0, 0), (1, 0), (0, 1), (1, 1)]
                            .map(|(dx, dz)| f32::from(ground.corner(x + dx, z + dz)))
                    })
                    .fold((f32::MAX, f32::MIN), |(lo, hi), c| (lo.min(c), hi.max(c)));
                h = h.clamp(lo, hi);
            }
            patch.heights.push(h * STEP_HEIGHT);
        }

        patch.raise_peaks(ground, &coords);

        for &(gx, gz) in &coords {
            patch.splat.push(splat_at(ground, gx, gz));
        }
        patch
    }

    /// Gaussian blur of `field` (separable, [`BLUR_RADIUS`] vertices each way). Outside the
    /// patch the nearest vertex repeats.
    fn blur(&self, field: &[f32]) -> Vec<f32> {
        let (cols, rows) = (self.cols, self.rect.height() + 1);
        let kernel: Vec<f32> = (-BLUR_RADIUS..=BLUR_RADIUS)
            .map(|d| (-(d * d) as f32 / (2.0 * BLUR_SIGMA * BLUR_SIGMA)).exp())
            .collect();
        let norm: f32 = kernel.iter().sum();
        let pass = |src: &[f32], horizontal: bool| -> Vec<f32> {
            let mut out = Vec::with_capacity(src.len());
            for z in 0..rows {
                for x in 0..cols {
                    let mut sum = 0.0;
                    for (k, d) in kernel.iter().zip(-BLUR_RADIUS..=BLUR_RADIUS) {
                        let (nx, nz) = if horizontal {
                            ((x + d).clamp(0, cols - 1), z)
                        } else {
                            (x, (z + d).clamp(0, rows - 1))
                        };
                        sum += k * src[(nz * cols + nx) as usize];
                    }
                    out.push(sum / norm);
                }
            }
            out
        };
        pass(&pass(field, true), false)
    }

    /// Raises vertices deep inside mountain terrain by noise, fading in from its edge.
    fn raise_peaks(&mut self, ground: &Ground<'_>, coords: &[(i32, i32)]) {
        // Chamfer distance (3 per straight step, 4 per diagonal) to the nearest vertex that
        // touches a tile other than mountain.
        let cap = (PEAK_FADE_TILES * SUB as f32 * 3.0) as i32;
        let mut dist: Vec<i32> = coords
            .iter()
            .map(|&(gx, gz)| {
                let inside = Ground::touching(gx, gz)
                    .all(|(x, z)| ground.tile(x, z).terrain == Terrain::Mountain);
                if inside { cap } else { 0 }
            })
            .collect();
        let (cols, rows) = (self.cols, self.rect.height() + 1);
        let n = cols * rows;
        // Forward over the rows with the already visited neighbours, then backward.
        for (order, sign) in [(0..n).collect::<Vec<_>>(), (0..n).rev().collect()]
            .into_iter()
            .zip([1, -1])
        {
            for i in order {
                let (x, z) = (i % cols, i / cols);
                for (dx, dz, cost) in [(-1, 0, 3), (0, -1, 3), (-1, -1, 4), (1, -1, 4)] {
                    let (nx, nz) = (x + dx * sign, z + dz * sign);
                    if nx >= 0 && nz >= 0 && nx < cols && nz < rows {
                        let d = dist[(nz * cols + nx) as usize] + cost;
                        let i = i as usize;
                        dist[i] = dist[i].min(d);
                    }
                }
            }
        }

        for (i, &(gx, gz)) in coords.iter().enumerate() {
            if dist[i] == 0 {
                continue;
            }
            let fade = smoothstep(0.0, 1.0, dist[i] as f32 / cap as f32);
            let (x, z) = (gx as f32 / SUB as f32, gz as f32 / SUB as f32);
            let peak = noise::fbm(x * 0.3, z * 0.3, 3, 9, (0, 0));
            self.heights[i] += fade * (0.15 + peak * peak) * PEAK_HEIGHT;
        }
    }
}

/// Blend weights at vertex `(gx, gz)`: bilinear between the tile centres around it.
fn splat_at(ground: &Ground<'_>, gx: i32, gz: i32) -> Splat {
    // Offset by half a tile so tile centres sit on whole numbers.
    let (px, pz) = (2 * gx - SUB, 2 * gz - SUB);
    let (x0, z0) = (px.div_euclid(2 * SUB), pz.div_euclid(2 * SUB));
    let (tx, tz) = (
        px.rem_euclid(2 * SUB) as f32 / (2 * SUB) as f32,
        pz.rem_euclid(2 * SUB) as f32 / (2 * SUB) as f32,
    );
    let mut out = Splat::default();
    for (dx, dz, weight) in [
        (0, 0, (1.0 - tx) * (1.0 - tz)),
        (1, 0, tx * (1.0 - tz)),
        (0, 1, (1.0 - tx) * tz),
        (1, 1, tx * tz),
    ] {
        let (x, z) = (x0 + dx, z0 + dz);
        let tile = ground.tile(x, z);
        let layer = match tile.terrain {
            Terrain::Sand => None,
            Terrain::Dunes => Some(0),
            Terrain::Rock => Some(1),
            Terrain::Mountain => Some(2),
        };
        if let Some(layer) = layer {
            out.layers[layer] += weight;
        }
        if tile.ore > 0 {
            out.layers[3] += weight;
        }
        let slope = ground.slope(x, z);
        if tile.terrain.is_passable() && slope > 0 && slope <= Map::MAX_WALK_SLOPE {
            out.ramp += weight;
        }
    }
    out
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::map::mapgen::{self, MapGenParams};
    use game_core::{Fx, FxVec};

    /// A 20×16 map with a level-1 plateau over tiles 3..15 × 3..12 (cliff ring included).
    fn plateau_map() -> Map {
        let mut map = Map::new(20, 16);
        for cy in 4..=12 {
            for cx in 4..=15 {
                map.set_corner_height(cx, cy, Map::STEPS_PER_LEVEL);
            }
        }
        for y in 3..13 {
            for x in 3..16 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        map
    }

    fn sim_height(map: &Map, x: f32, z: f32) -> f32 {
        let fx = |v: f32| Fx::from_raw((v * 65536.0) as i32);
        map.height_at(FxVec::new(fx(x), fx(z))).raw() as f32 / 65536.0 * STEP_HEIGHT
    }

    #[test]
    fn walkable_ground_matches_the_simulation() {
        let map = mapgen::generate(&MapGenParams {
            width: 48,
            height: 40,
            ..MapGenParams::default()
        });
        let surface = Surface::build(&map);
        let mut checked = 0;
        for y in 0..map.height() {
            for x in 0..map.width() {
                if !map.is_passable(x, y) {
                    continue;
                }
                for sz in 0..=SUB {
                    for sx in 0..=SUB {
                        let (gx, gz) = (x * SUB + sx, y * SUB + sz);
                        let (px, pz) = (gx as f32 / SUB as f32, gz as f32 / SUB as f32);
                        let want = sim_height(&map, px, pz);
                        let got = surface.height(gx, gz);
                        assert!((got - want).abs() < 1e-4, "({px}, {pz}): {got} vs {want}");
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 1000);
    }

    #[test]
    fn cliffs_get_a_steep_face_and_stay_within_their_tiles() {
        let map = plateau_map();
        let surface = Surface::build(&map);
        let top = f32::from(Map::STEPS_PER_LEVEL) * STEP_HEIGHT;
        // Straight cliff on the plateau's west side, tile x = 3, row y = 8.
        let row: Vec<f32> = (0..=SUB)
            .map(|s| surface.height(3 * SUB + s, 8 * SUB + SUB / 2))
            .collect();
        assert_eq!(row[0], 0.0);
        assert!((row[SUB as usize] - top).abs() < 1e-5);
        for pair in row.windows(2) {
            assert!(pair[0] <= pair[1] + 1e-5, "cliff not monotone: {row:?}");
        }
        // Steeper than the straight bilinear slope somewhere in the middle.
        let steepest = row.windows(2).map(|p| p[1] - p[0]).fold(0.0, f32::max);
        assert!(steepest > top / SUB as f32 * 1.2, "{row:?}");
        for gz in surface.vertex_bounds().min.y..=surface.vertex_bounds().max.y {
            for gx in surface.vertex_bounds().min.x..=surface.vertex_bounds().max.x {
                let h = surface.height(gx, gz);
                assert!((0.0..=top + 1e-5).contains(&h), "({gx}, {gz}): {h}");
            }
        }
    }

    #[test]
    fn plateau_corners_are_rounded() {
        let map = plateau_map();
        let surface = Surface::build(&map);
        // The north-west corner tile (3, 3) has one high corner. Its centre lies on the
        // diagonal; the bilinear surface puts it at a quarter of the height.
        let bilinear = sim_height(&map, 3.5, 3.5);
        let drawn = surface.height(3 * SUB + SUB / 2, 3 * SUB + SUB / 2);
        assert!(
            (drawn - bilinear).abs() > 1e-3,
            "corner left as is: {drawn} vs {bilinear}"
        );
    }

    #[test]
    fn mountains_rise_inside_and_meet_the_ground_at_their_edge() {
        let mut map = Map::new(16, 16);
        for y in 2..14 {
            for x in 2..14 {
                map.set_terrain(x, y, Terrain::Mountain);
            }
        }
        let surface = Surface::build(&map);
        let centre = surface.height(8 * SUB, 8 * SUB);
        assert!(centre > 0.1, "{centre}");
        for s in 0..=12 * SUB {
            // The mountain's outline: walkable sand next to it is still at 0.
            assert_eq!(surface.height(2 * SUB + s, 2 * SUB), 0.0);
            assert_eq!(surface.height(2 * SUB, 2 * SUB + s), 0.0);
        }
    }

    #[test]
    fn margin_continues_the_edge() {
        let map = plateau_map();
        let surface = Surface::build(&map);
        let b = surface.vertex_bounds();
        assert_eq!(b.min.x, -MARGIN * SUB);
        assert_eq!(b.max.x, (map.width() + MARGIN) * SUB);
        assert_eq!(surface.height(b.min.x, 8 * SUB), surface.height(0, 8 * SUB));
    }

    #[test]
    fn updating_a_region_matches_a_full_rebuild() {
        let params = MapGenParams {
            width: 40,
            height: 36,
            seed: 7,
            ..MapGenParams::default()
        };
        let mut map = mapgen::generate(&params);
        let mut surface = Surface::build(&map);
        // Raise a block and change some terrain and ore, near an edge and in the middle.
        for cy in 10..=14 {
            for cx in 15..=20 {
                map.set_corner_height(cx, cy, 8);
            }
        }
        map.set_terrain(0, 3, Terrain::Mountain);
        map.set_ore(17, 12, 0);
        surface.update(&map, IRect::new(14, 9, 20, 14));
        surface.update(&map, IRect::new(0, 3, 0, 3));
        let full = Surface::build(&map);
        assert!(surface.heights == full.heights, "heights differ");
        assert!(surface.splat == full.splat, "splat differs");
    }

    #[test]
    fn splat_blends_between_tile_centres() {
        let mut map = Map::new(4, 4);
        map.set_terrain(1, 1, Terrain::Rock);
        map.set_ore(1, 1, 500);
        let surface = Surface::build(&map);
        // Centre of tile (1, 1): all rock.
        let centre = surface.splat(SUB + SUB / 2, SUB + SUB / 2);
        assert_eq!(centre.layers, [0.0, 1.0, 0.0, 1.0]);
        // Its corner: a quarter.
        assert_eq!(surface.splat(SUB, SUB).layers[1], 0.25);
        assert_eq!(surface.splat(0, 0).layers, [0.0; 4]);
    }
}
