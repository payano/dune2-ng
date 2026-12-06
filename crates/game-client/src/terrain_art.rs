//! Placeholder terrain pixel art, generated in code and baked on the CPU.
//!
//! Every art pixel is a pure function of the map and the pixel's global coordinate, so a given
//! map always looks the same, and any rectangle of tiles can be baked on its own: chunks baked
//! separately line up seamlessly. The look, per terrain:
//!
//! - **Sand**: warm grain with soft patches and scattered dark and light grains.
//! - **Dunes**: the same sand, more saturated, with wavy ripple bands (lit crest, shaded trough)
//!   and slow undulation.
//! - **Rock**: cool grey-brown with blotches, fine grain and thin dark cracks.
//! - **Mountain**: darker rugged rock, embossed so bumps are lit from the top-left.
//! - **Ore**: crystals scattered on sand and dunes over a darker stain; both grow denser with the
//!   amount, blended between tile centres so fields fade out instead of ending in squares.
//!
//! Terrain shapes are blended between tile centres and nudged by noise, so tile corners are
//! rounded, staircases become slopes and borders wander instead of following the tile grid;
//! sand/dune borders are additionally dithered. Raised terrain (rock, and mountains even more)
//! gets a lit top-left rim, a darker east edge, a shaded cliff face along its south edge and a
//! shadow cast onto lower ground to the south-east. Light comes from the top-left.

use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use game_core::{Map, Terrain};
use image::{Rgba, RgbaImage};

use crate::noise::{self, lerp};

/// Art pixels per tile side. 16 leaves room for texture detail while keeping a 256-tile map
/// at a manageable 4096 pixels per side.
pub const TILE_PX: i32 = 16;

/// Resolutions baked per area: full, half and quarter. Zoomed-out views draw a box-filtered
/// smaller copy at 1:1 instead of letting nearest filtering skip pixels, which would alias.
pub const MIP_LEVELS: usize = 3;

/// How far, in tiles, a terrain or ore change can alter the art: a tile's pixels depend on
/// its neighbours through the border warp, the relief and the ore blend, never further.
pub const REACH_TILES: i32 = 1;

/// A rectangle of tiles: `x..x + width` by `y..y + height`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl TileRect {
    /// Every tile of `map`.
    #[must_use]
    pub fn of_map(map: &Map) -> TileRect {
        TileRect {
            x: 0,
            y: 0,
            width: map.width(),
            height: map.height(),
        }
    }

    /// Whether the rectangle holds no tiles.
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    /// Whether the two rectangles share at least one tile.
    #[must_use]
    pub fn intersects(self, other: TileRect) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && self.x < other.x + other.width
            && other.x < self.x + self.width
            && self.y < other.y + other.height
            && other.y < self.y + self.height
    }

    /// The rectangle extended by `by` tiles on every side.
    #[must_use]
    pub fn grown(self, by: i32) -> TileRect {
        TileRect {
            x: self.x - by,
            y: self.y - by,
            width: self.width + 2 * by,
            height: self.height + 2 * by,
        }
    }
}

/// Bakes `tiles` (which must lie inside `map`) into an image of `TILE_PX` pixels per tile.
///
/// # Panics
/// If `tiles` is empty or not inside `map`.
#[must_use]
pub fn bake(map: &Map, tiles: TileRect) -> RgbaImage {
    assert!(
        !tiles.is_empty()
            && tiles.x >= 0
            && tiles.y >= 0
            && tiles.x + tiles.width <= map.width()
            && tiles.y + tiles.height <= map.height(),
        "terrain_art::bake: {tiles:?} is not inside the {}x{} map",
        map.width(),
        map.height()
    );
    let (x0, y0) = (tiles.x * TILE_PX, tiles.y * TILE_PX);
    let (width, height) = (tiles.width * TILE_PX, tiles.height * TILE_PX);
    let ground = Ground::classify(
        map,
        x0 - RELIEF_MARGIN_PX,
        y0 - RELIEF_MARGIN_PX,
        width + 2 * RELIEF_MARGIN_PX,
        height + 2 * RELIEF_MARGIN_PX,
    );
    let mut image = RgbaImage::new(width.cast_unsigned(), height.cast_unsigned());
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        let (gx, gy) = (x0 + x.cast_signed(), y0 + y.cast_signed());
        *pixel = art_pixel(map, &ground, gx, gy).to_rgba8();
    }
    image
}

/// [`bake`] followed by its smaller copies: [`MIP_LEVELS`] images, largest first.
#[must_use]
pub fn bake_levels(map: &Map, tiles: TileRect) -> Vec<RgbaImage> {
    let mut levels = Vec::with_capacity(MIP_LEVELS);
    levels.push(bake(map, tiles));
    while levels.len() < MIP_LEVELS {
        let smaller = half_size(&levels[levels.len() - 1]);
        levels.push(smaller);
    }
    levels
}

/// [`bake_levels`] for each rectangle, spread over all CPU cores. Results are in input order.
///
/// Work is split into strips of [`STRIP_TILES`] rows, so even a single rectangle keeps every
/// core busy.
#[must_use]
pub fn bake_levels_parallel(map: &Map, rects: &[TileRect]) -> Vec<Vec<RgbaImage>> {
    let strips_of = |rect: &TileRect| {
        let rect = *rect;
        (0..rect.height)
            .step_by(STRIP_TILES.cast_unsigned() as usize)
            .map(move |dy| TileRect {
                y: rect.y + dy,
                height: STRIP_TILES.min(rect.height - dy),
                ..rect
            })
    };
    let strips: Vec<TileRect> = rects.iter().flat_map(strips_of).collect();
    let mut baked = parallel_map(&strips, |&strip| bake_levels(map, strip)).into_iter();
    rects
        .iter()
        .map(|rect| {
            let parts: Vec<Vec<RgbaImage>> = baked.by_ref().take(strips_of(rect).count()).collect();
            (0..MIP_LEVELS)
                .map(|level| stack(parts.iter().map(|levels| &levels[level])))
                .collect()
        })
        .collect()
}

/// Rows of tiles per unit of parallel work. Strips span their rectangle's full width and
/// whole tiles, which every level halves evenly, so strip images stack into the rectangle's.
const STRIP_TILES: i32 = 4;

/// `f` applied to every item on all CPU cores, results in input order.
fn parallel_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let workers = thread::available_parallelism()
        .map_or(1, NonZeroUsize::get)
        .min(items.len());
    let next = AtomicUsize::new(0);
    let mut results: Vec<Option<R>> = (0..items.len()).map(|_| None).collect();
    thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(i) else {
                            return done;
                        };
                        done.push((i, f(item)));
                    }
                })
            })
            .collect();
        for handle in handles {
            let done = handle
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            for (i, result) in done {
                results[i] = Some(result);
            }
        }
    });
    results
        .into_iter()
        .map(|result| result.expect("every index is claimed by exactly one worker"))
        .collect()
}

/// Images of equal width stacked top to bottom.
fn stack<'a>(images: impl Iterator<Item = &'a RgbaImage>) -> RgbaImage {
    let (mut width, mut height, mut pixels) = (0, 0, Vec::new());
    for image in images {
        width = image.width();
        height += image.height();
        pixels.extend_from_slice(image.as_raw());
    }
    RgbaImage::from_raw(width, height, pixels).expect("stacked images share a width")
}

/// Halves both sides of `image` with a 2×2 box filter.
///
/// # Panics
/// If a side is odd.
#[must_use]
pub fn half_size(image: &RgbaImage) -> RgbaImage {
    let (width, height) = image.dimensions();
    assert!(
        width % 2 == 0 && height % 2 == 0,
        "half_size: {width}x{height} has an odd side"
    );
    RgbaImage::from_fn(width / 2, height / 2, |x, y| {
        let mut sum = [0u32; 4];
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let Rgba(px) = image.get_pixel(2 * x + dx, 2 * y + dy);
            for (total, &channel) in sum.iter_mut().zip(px) {
                *total += u32::from(channel);
            }
        }
        // Rounded mean of four values: at most 255, so the narrowing is lossless.
        Rgba(sum.map(|total| ((total + 2) / 4) as u8))
    })
}

// --- Layout of the art ------------------------------------------------------------------------

/// How far noise shifts the membership threshold of a terrain (see [`shown_terrain`]), coarse
/// and fine. Membership falls by one per tile, so 0.25 moves a border by a quarter tile.
const BORDER_WOBBLE: f32 = 0.25;
const BORDER_JITTER: f32 = 0.06;
/// Noise cell sizes for the wobble and the jitter, in pixels.
const BORDER_WOBBLE_CELL_PX: i32 = 9;
const BORDER_JITTER_CELL_PX: i32 = 3;
/// Extra per-pixel noise on the sand/dune threshold, which dithers that border.
const SOFT_DITHER: f32 = 0.1;

/// Height of a cliff face below raised ground, per elevation level, in pixels.
const FACE_PX_PER_LEVEL: [i32; 3] = [0, 2, 5];
/// Length of the shadow cast to the south-east per elevation level of difference, in pixels.
const SHADOW_PX_PER_LEVEL: i32 = 2;
/// The longest cast shadow: from a mountain onto sand.
const MAX_SHADOW_PX: i32 = SHADOW_PX_PER_LEVEL * (MOUNTAIN_LEVEL as i32);
/// Pixels around a baked area whose terrain the relief looks at.
const RELIEF_MARGIN_PX: i32 = {
    let face = FACE_PX_PER_LEVEL[MOUNTAIN_LEVEL as usize];
    if face > MAX_SHADOW_PX {
        face
    } else {
        MAX_SHADOW_PX
    }
};
const MOUNTAIN_LEVEL: u8 = 2;

// A pixel's terrain depends on the tiles of the four nearest tile centres, so within one tile.
// The relief looks at other pixels up to RELIEF_MARGIN_PX away; within half a tile, their
// tile centres are still those of the pixel's own tile and its neighbours.
const _: () = assert!(
    REACH_TILES == 1 && RELIEF_MARGIN_PX <= TILE_PX / 2,
    "terrain art reaches further than REACH_TILES"
);

/// Ore amount drawn at full density; larger amounts look the same. Matches the richest tiles the
/// map generator places (the core of a field); revisit when balance data defines ore amounts.
const ORE_FULL_AMOUNT: u16 = 900;
/// Density of the smallest non-zero amount, so even nearly harvested tiles stay visible.
const ORE_MIN_DENSITY: f32 = 0.2;
/// Side of the grid cells that hold at most one crystal each, in pixels: fits the largest of
/// [`CRYSTALS`] with room to shift it around.
const CRYSTAL_CELL_PX: i32 = 5;
/// Share of grid cells holding a crystal at full density.
const CRYSTAL_COVERAGE: f32 = 0.8;
/// Share of crystals at full density that are large; the rest are medium. Thinner ore has
/// fewer large and more small ones.
const LARGE_CRYSTAL_SHARE: f32 = 0.6;
/// How strongly the ground under ore is tinted at full density, on average.
const ORE_STAIN_STRENGTH: f32 = 0.5;

/// Crystal sprites, small to large: `L` lit facet, `B` body, `S` shaded facet, `.` ground.
const CRYSTALS: [&[&[u8]]; 3] = [
    &[b"LB", b"BS"],
    &[b".L.", b"LBS", b".S."],
    &[b"..L..", b".LBS.", b"LBBBS", b".BBS.", b"..S.."],
];

/// Independent noise streams, one per use.
mod salt {
    pub const BORDER_WOBBLE: u32 = 1;
    pub const BORDER_JITTER: u32 = 2;
    pub const SOFT_DITHER: u32 = 3;
    pub const GRAIN: u32 = 5;
    pub const SPECK: u32 = 6;
    pub const PATCH: u32 = 7;
    pub const UNDULATION: u32 = 8;
    pub const RIPPLE_WOBBLE: u32 = 9;
    pub const BLOTCH: u32 = 10;
    pub const FINE: u32 = 11;
    pub const CRACK: u32 = 12;
    pub const RELIEF_COARSE: u32 = 13;
    pub const RELIEF_FINE: u32 = 14;
    pub const STRIATION: u32 = 15;
    pub const CRYSTAL: u32 = 16;
    pub const CRYSTAL_SPOT: u32 = 17;
    pub const CRYSTAL_SIZE: u32 = 18;
    pub const CRYSTAL_TINT: u32 = 19;
    pub const STAIN: u32 = 20;
    pub const PLATE: u32 = 21;
    pub const PLATE_SHADE: u32 = 22;
    pub const RELIEF_MID: u32 = 23;
}

// --- Palette ----------------------------------------------------------------------------------

const SAND: Rgb = Rgb::from_u8(212, 178, 124);
const DUNES: Rgb = Rgb::from_u8(222, 170, 102);
const ROCK: Rgb = Rgb::from_u8(124, 112, 100);
const MOUNTAIN: Rgb = Rgb::from_u8(104, 88, 76);
const ORE_STAIN: Rgb = Rgb::from_u8(92, 104, 96);
const CRYSTAL_BODY: Rgb = Rgb::from_u8(46, 170, 172);
const CRYSTAL_LIGHT: Rgb = Rgb::from_u8(196, 252, 240);
const CRYSTAL_SHADE: Rgb = Rgb::from_u8(22, 84, 98);
/// Sunlit top edges of raised terrain blend toward this.
const RIM_LIGHT: Rgb = Rgb::from_u8(240, 220, 186);
/// How strongly sunlit edges blend toward [`RIM_LIGHT`].
const RIM_STRENGTH: f32 = 0.4;

/// A colour with channels in `0..=1`, possibly out of range during shading.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rgb([f32; 3]);

impl Rgb {
    const fn from_u8(r: u8, g: u8, b: u8) -> Rgb {
        Rgb([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0])
    }

    fn scaled(self, factor: f32) -> Rgb {
        Rgb(self.0.map(|c| c * factor))
    }

    fn mixed(self, other: Rgb, t: f32) -> Rgb {
        let [r, g, b] = self.0;
        let [r2, g2, b2] = other.0;
        Rgb([lerp(r, r2, t), lerp(g, g2, t), lerp(b, b2, t)])
    }

    fn to_rgba8(self) -> Rgba<u8> {
        let [r, g, b] = self.0.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
        Rgba([r, g, b, u8::MAX])
    }
}

// --- Terrain shapes ---------------------------------------------------------------------------

/// The terrain shown at each pixel of a rectangle (see [`shown_terrain`]).
struct Ground {
    x0: i32,
    y0: i32,
    width: i32,
    terrain: Vec<Terrain>,
}

impl Ground {
    fn classify(map: &Map, x0: i32, y0: i32, width: i32, height: i32) -> Ground {
        let mut terrain = Vec::with_capacity((width * height).cast_unsigned() as usize);
        for gy in y0..y0 + height {
            for gx in x0..x0 + width {
                terrain.push(shown_terrain(map, gx, gy));
            }
        }
        Ground {
            x0,
            y0,
            width,
            terrain,
        }
    }

    fn terrain(&self, gx: i32, gy: i32) -> Terrain {
        let i = (gy - self.y0) * self.width + (gx - self.x0);
        self.terrain[i.cast_unsigned() as usize]
    }

    fn level(&self, gx: i32, gy: i32) -> u8 {
        elevation(self.terrain(gx, gy))
    }
}

/// The terrain drawn at pixel `(gx, gy)`.
///
/// Each terrain's membership is the share of the four nearest tile centres that have it,
/// blended bilinearly: 1 deep inside an area, 0.5 on a straight tile border, less at convex
/// corners. A pixel shows a terrain where its membership exceeds one half, give or take some
/// noise. Raised terrain is checked first, and mountains count as rock, so they rise from a
/// rock base.
fn shown_terrain(map: &Map, gx: i32, gy: i32) -> Terrain {
    let corners = Bilinear::at(gx, gy);
    let terrain = corners.tiles.map(|(x, y)| {
        let x = x.clamp(0, map.width() - 1);
        let y = y.clamp(0, map.height() - 1);
        map.terrain_layer()[(y * map.width() + x).cast_unsigned() as usize]
    });
    let membership = |has: fn(Terrain) -> bool| -> f32 {
        terrain
            .iter()
            .zip(corners.weights)
            .filter(|&(&t, _)| has(t))
            .map(|(_, weight)| weight)
            .sum()
    };
    let signed = |n: f32| n * 2.0 - 1.0;
    let threshold = 0.5
        + signed(noise::value(
            gx,
            gy,
            BORDER_WOBBLE_CELL_PX,
            salt::BORDER_WOBBLE,
        )) * BORDER_WOBBLE
        + signed(noise::value(
            gx,
            gy,
            BORDER_JITTER_CELL_PX,
            salt::BORDER_JITTER,
        )) * BORDER_JITTER;
    if membership(|t| t == Terrain::Mountain) > threshold {
        Terrain::Mountain
    } else if membership(|t| elevation(t) > 0) > threshold {
        Terrain::Rock
    } else if membership(|t| t == Terrain::Dunes)
        > threshold + signed(noise::unit(gx, gy, salt::SOFT_DITHER)) * SOFT_DITHER
    {
        Terrain::Dunes
    } else {
        Terrain::Sand
    }
}

/// The four tile centres around an art pixel and their bilinear weights, which sum to 1.
struct Bilinear {
    /// North-west, north-east, south-west, south-east. May lie outside the map.
    tiles: [(i32, i32); 4],
    weights: [f32; 4],
}

impl Bilinear {
    fn at(gx: i32, gy: i32) -> Bilinear {
        let tile_px = TILE_PX as f32;
        let fx = (gx as f32 + 0.5) / tile_px - 0.5;
        let fy = (gy as f32 + 0.5) / tile_px - 0.5;
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let (x, y) = (x0 as i32, y0 as i32);
        Bilinear {
            tiles: [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)],
            weights: [
                (1.0 - tx) * (1.0 - ty),
                tx * (1.0 - ty),
                (1.0 - tx) * ty,
                tx * ty,
            ],
        }
    }
}

/// Sand and dunes blend into each other; harder terrain keeps crisp (if wavy) edges.
fn is_soft(terrain: Terrain) -> bool {
    matches!(terrain, Terrain::Sand | Terrain::Dunes)
}

/// Visual height: ground, raised rock, high mountains.
fn elevation(terrain: Terrain) -> u8 {
    match terrain {
        Terrain::Sand | Terrain::Dunes => 0,
        Terrain::Rock => 1,
        Terrain::Mountain => MOUNTAIN_LEVEL,
    }
}

// --- Pixels -----------------------------------------------------------------------------------

fn art_pixel(map: &Map, ground: &Ground, gx: i32, gy: i32) -> Rgb {
    let terrain = ground.terrain(gx, gy);
    let colour = match terrain {
        Terrain::Sand => sand(gx, gy),
        Terrain::Dunes => dunes(gx, gy),
        Terrain::Rock => rock(gx, gy),
        Terrain::Mountain => mountain(gx, gy),
    };
    let colour = if is_soft(terrain) {
        with_ore(map, colour, gx, gy)
    } else {
        colour
    };
    relief(ground, colour, gx, gy)
}

/// Multiplies brightness by `1 + amount * (n - 0.5) * 2`, i.e. by up to `±amount`.
fn vary(colour: Rgb, n: f32, amount: f32) -> Rgb {
    colour.scaled(1.0 + amount * (n * 2.0 - 1.0))
}

fn grainy(colour: Rgb, gx: i32, gy: i32) -> Rgb {
    let colour = vary(colour, noise::unit(gx, gy, salt::GRAIN), 0.05);
    match noise::unit(gx, gy, salt::SPECK) {
        s if s < 0.04 => colour.scaled(0.84),
        s if s > 0.985 => colour.scaled(1.1),
        _ => colour,
    }
}

fn sand(gx: i32, gy: i32) -> Rgb {
    let colour = vary(SAND, noise::value(gx, gy, 12, salt::PATCH), 0.05);
    grainy(colour, gx, gy)
}

fn dunes(gx: i32, gy: i32) -> Rgb {
    const RIPPLE_PERIOD_PX: f32 = 5.0;
    const RIPPLE_WOBBLE_PX: f32 = 5.0;
    // Ripples run across this direction: mostly vertical, so bands lie roughly horizontal.
    const RIPPLE_SLANT: f32 = 0.45;
    let wobble = noise::value(gx, gy, 16, salt::RIPPLE_WOBBLE) * RIPPLE_WOBBLE_PX;
    let phase =
        ((gx as f32 * RIPPLE_SLANT + gy as f32 + wobble) / RIPPLE_PERIOD_PX).rem_euclid(1.0);
    // Wind-side slope lit, a bright crest, then the lee side in shade.
    let ripple = match phase {
        p if p < 0.2 => 1.12,
        p if p < 0.55 => 1.0,
        p if p < 0.8 => 0.88,
        _ => 0.95,
    };
    let colour = vary(DUNES, noise::value(gx, gy, 28, salt::UNDULATION), 0.07).scaled(ripple);
    grainy(colour, gx, gy)
}

fn rock(gx: i32, gy: i32) -> Rgb {
    const PLATE_PX: i32 = 14;
    const CRACK_PX: f32 = 0.7;
    let plate = noise::cellular(gx, gy, PLATE_PX, salt::PLATE);
    let (px, py) = plate.id;
    let colour = vary(ROCK, noise::unit(px, py, salt::PLATE_SHADE), 0.06);
    let colour = vary(colour, noise::value(gx, gy, 14, salt::BLOTCH), 0.08);
    let colour = vary(colour, noise::value(gx, gy, 3, salt::FINE), 0.05);
    let colour = vary(colour, noise::unit(gx, gy, salt::GRAIN), 0.04);
    // Plates are cracked apart along part of their borders.
    let cracked = plate.border_distance < CRACK_PX && noise::value(gx, gy, 8, salt::CRACK) > 0.5;
    if cracked { colour.scaled(0.7) } else { colour }
}

fn mountain(gx: i32, gy: i32) -> Rgb {
    const EMBOSS: f32 = 5.0;
    const MAX_SLOPE_SHADE: f32 = 0.35;
    // Folding noise at its midpoint makes sharp crests: craggy ridges instead of round bumps.
    let ridged = |n: f32| 1.0 - (2.0 * n - 1.0).abs();
    let height = |x: i32, y: i32| {
        0.5 * ridged(noise::value(x, y, 12, salt::RELIEF_COARSE))
            + 0.3 * noise::value(x, y, 6, salt::RELIEF_MID)
            + 0.2 * noise::value(x, y, 3, salt::RELIEF_FINE)
    };
    let here = height(gx, gy);
    // Rising toward the bottom-right means facing the top-left light.
    let slope = here - height(gx - 1, gy - 1);
    let lit = 1.0 + (slope * EMBOSS).clamp(-MAX_SLOPE_SHADE, MAX_SLOPE_SHADE);
    let colour = MOUNTAIN.scaled((0.65 + 0.5 * here) * lit);
    vary(colour, noise::unit(gx, gy, salt::GRAIN), 0.04)
}

/// Shading that makes rock and mountains read as raised: see the module docs.
fn relief(ground: &Ground, colour: Rgb, gx: i32, gy: i32) -> Rgb {
    let level = ground.level(gx, gy);
    if level > 0 {
        let face = FACE_PX_PER_LEVEL[usize::from(level)];
        if let Some(depth) = (1..=face).find(|&k| ground.level(gx, gy + k) < level) {
            // Darkest at the foot, with vertical streaks.
            let foot = depth as f32 / face as f32;
            let streak = 0.88 + 0.16 * noise::unit(gx, 0, salt::STRIATION);
            return colour.scaled((0.45 + 0.2 * foot) * streak);
        }
        if ground.level(gx - 1, gy) < level || ground.level(gx, gy - 1) < level {
            return colour.mixed(RIM_LIGHT, RIM_STRENGTH);
        }
        if ground.level(gx + 1, gy) < level {
            return colour.scaled(0.78);
        }
    }
    let casts_shadow = (1..=MAX_SHADOW_PX).any(|k| {
        let caster = ground.level(gx - k, gy - k);
        caster > level && k <= SHADOW_PX_PER_LEVEL * i32::from(caster - level)
    });
    if casts_shadow {
        colour.scaled(0.66)
    } else {
        colour
    }
}

/// Ore density of a tile in `0..=1`: zero without ore, at least [`ORE_MIN_DENSITY`] with any.
fn tile_ore_density(map: &Map, x: i32, y: i32) -> f32 {
    match map.get(x, y) {
        Some(tile) if tile.ore > 0 => {
            let amount = f32::from(tile.ore.min(ORE_FULL_AMOUNT)) / f32::from(ORE_FULL_AMOUNT);
            lerp(ORE_MIN_DENSITY, 1.0, amount)
        }
        _ => 0.0,
    }
}

/// Ore density at art pixel `(gx, gy)`, blended bilinearly between tile centres.
fn ore_density(map: &Map, gx: i32, gy: i32) -> f32 {
    let corners = Bilinear::at(gx, gy);
    corners
        .tiles
        .iter()
        .zip(corners.weights)
        .map(|(&(x, y), weight)| tile_ore_density(map, x, y) * weight)
        .sum()
}

/// Ore stain and crystals over the ground colour at `(gx, gy)`.
fn with_ore(map: &Map, ground: Rgb, gx: i32, gy: i32) -> Rgb {
    let density = ore_density(map, gx, gy);
    if density == 0.0 {
        return ground;
    }
    let patchiness = 0.6 + 0.8 * noise::value(gx, gy, 5, salt::STAIN);
    let stain = (density * ORE_STAIN_STRENGTH * patchiness).min(1.0);
    let ground = ground.mixed(ORE_STAIN, stain);

    let (cx, cy) = (
        gx.div_euclid(CRYSTAL_CELL_PX),
        gy.div_euclid(CRYSTAL_CELL_PX),
    );
    let centre = |c: i32| c * CRYSTAL_CELL_PX + CRYSTAL_CELL_PX / 2;
    let cell_density = ore_density(map, centre(cx), centre(cy));
    if noise::unit(cx, cy, salt::CRYSTAL) >= cell_density * CRYSTAL_COVERAGE {
        return ground;
    }
    let size = noise::unit(cx, cy, salt::CRYSTAL_SIZE);
    let sprite = if size < cell_density * LARGE_CRYSTAL_SHARE {
        CRYSTALS[2]
    } else if size < cell_density {
        CRYSTALS[1]
    } else {
        CRYSTALS[0]
    };
    // The sprite sits at a random spot in its cell.
    let side = sprite.len() as i32;
    let room = (CRYSTAL_CELL_PX - side + 1).cast_unsigned();
    let spot = noise::hash(cx, cy, salt::CRYSTAL_SPOT);
    let (ox, oy) = (
        (spot % room).cast_signed(),
        (spot / room % room).cast_signed(),
    );
    let sprite_px = |local: i32| usize::try_from(local).ok().filter(|&l| l < sprite.len());
    let (Some(x), Some(y)) = (
        sprite_px(gx.rem_euclid(CRYSTAL_CELL_PX) - ox),
        sprite_px(gy.rem_euclid(CRYSTAL_CELL_PX) - oy),
    ) else {
        return ground;
    };
    let colour = match sprite[y][x] {
        b'L' => CRYSTAL_LIGHT,
        b'B' => CRYSTAL_BODY,
        b'S' => CRYSTAL_SHADE,
        _ => return ground,
    };
    vary(colour, noise::unit(cx, cy, salt::CRYSTAL_TINT), 0.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map with every terrain and some ore, so tests exercise every code path.
    fn sample_map() -> Map {
        let mut map = Map::new(12, 9);
        for y in 0..9 {
            for x in 0..12 {
                let terrain = match (x, y) {
                    (6..=10, 1..=5) => Terrain::Mountain,
                    (5..=11, 0..=7) => Terrain::Rock,
                    (0..=3, _) => Terrain::Dunes,
                    _ => Terrain::Sand,
                };
                map.set_terrain(x, y, terrain);
            }
        }
        for (x, y, ore) in [(1, 2, 50), (2, 2, 400), (1, 3, 1000), (3, 7, 5000)] {
            map.set_ore(x, y, ore);
        }
        map
    }

    fn mean_luma(image: &RgbaImage) -> f32 {
        let total: f32 = image
            .pixels()
            .map(|Rgba([r, g, b, _])| {
                0.299 * f32::from(*r) + 0.587 * f32::from(*g) + 0.114 * f32::from(*b)
            })
            .sum();
        total / image.pixels().len() as f32
    }

    fn crop(image: &RgbaImage, tiles: TileRect) -> RgbaImage {
        let px = |n: i32| (n * TILE_PX).cast_unsigned();
        image::imageops::crop_imm(
            image,
            px(tiles.x),
            px(tiles.y),
            px(tiles.width),
            px(tiles.height),
        )
        .to_image()
    }

    #[test]
    fn bake_has_tile_px_per_tile_and_is_opaque() {
        let map = sample_map();
        let image = bake(&map, TileRect::of_map(&map));
        assert_eq!(image.dimensions(), (12 * 16, 9 * 16));
        assert!(image.pixels().all(|p| p.0[3] == u8::MAX));
    }

    #[test]
    fn bake_is_deterministic() {
        let map = sample_map();
        assert_eq!(
            bake(&map, TileRect::of_map(&map)),
            bake(&map, TileRect::of_map(&map))
        );
    }

    #[test]
    fn separately_baked_areas_match_the_whole() {
        let map = sample_map();
        let whole = bake(&map, TileRect::of_map(&map));
        for part in [
            TileRect {
                x: 0,
                y: 0,
                width: 5,
                height: 4,
            },
            TileRect {
                x: 5,
                y: 4,
                width: 7,
                height: 5,
            },
            TileRect {
                x: 3,
                y: 2,
                width: 1,
                height: 1,
            },
            TileRect {
                x: 11,
                y: 0,
                width: 1,
                height: 9,
            },
        ] {
            assert!(bake(&map, part) == crop(&whole, part), "{part:?}");
        }
    }

    #[test]
    fn a_change_stays_within_reach() {
        let map = sample_map();
        let before = bake(&map, TileRect::of_map(&map));
        let mut changed = map.clone();
        changed.set_terrain(8, 6, Terrain::Mountain);
        changed.set_ore(8, 6, 700);
        let after = bake(&changed, TileRect::of_map(&changed));
        let reach = TileRect {
            x: 8,
            y: 6,
            width: 1,
            height: 1,
        }
        .grown(REACH_TILES);
        let mut differs = false;
        for (x, y, pixel) in after.enumerate_pixels() {
            if pixel != before.get_pixel(x, y) {
                differs = true;
                let tile = |p: u32| p.cast_signed() / TILE_PX;
                let hit = TileRect {
                    x: tile(x),
                    y: tile(y),
                    width: 1,
                    height: 1,
                };
                assert!(
                    hit.intersects(reach),
                    "pixel ({x}, {y}) changed outside reach"
                );
            }
        }
        assert!(differs, "the change must be visible");
    }

    #[test]
    fn terrains_are_told_apart_by_brightness() {
        // Raised, rougher terrain is darker: sand and dunes > rock > mountain.
        let luma_of = |terrain: Terrain| {
            let mut map = Map::new(4, 4);
            for y in 0..4 {
                for x in 0..4 {
                    map.set_terrain(x, y, terrain);
                }
            }
            mean_luma(&bake(&map, TileRect::of_map(&map)))
        };
        let [sand, dunes, rock, mountain] = Terrain::ALL.map(luma_of);
        assert!(
            sand.min(dunes) > rock + 30.0,
            "sand {sand}, dunes {dunes}, rock {rock}"
        );
        assert!(rock > mountain + 10.0, "rock {rock}, mountain {mountain}");
    }

    #[test]
    fn terrain_textures_are_not_flat() {
        for terrain in Terrain::ALL {
            let mut map = Map::new(2, 2);
            for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                map.set_terrain(x, y, terrain);
            }
            let image = bake(&map, TileRect::of_map(&map));
            let mut colours: Vec<_> = image.pixels().map(|p| p.0).collect();
            colours.sort_unstable();
            colours.dedup();
            assert!(
                colours.len() > 40,
                "{terrain:?} has only {} colours",
                colours.len()
            );
        }
    }

    #[test]
    fn mountains_have_a_lit_rim_a_dark_south_face_and_cast_a_shadow() {
        let mut map = Map::new(3, 5);
        for x in 0..3 {
            map.set_terrain(x, 2, Terrain::Mountain);
        }
        let image = bake(&map, TileRect::of_map(&map));
        let height = image.height().cast_signed();
        let ground = Ground::classify(&map, 0, 0, image.width().cast_signed(), height);
        let luma = |x: i32, y: i32| {
            let Rgba([r, g, b, _]) = *image.get_pixel(x.cast_unsigned(), y.cast_unsigned());
            0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)
        };
        let (mut rim, mut body, mut face, mut shadow, mut open_sand) = (0.0, 0.0, 0.0, 0.0, 0.0);
        // Borders wobble, so find the ridge in each column of the middle tile.
        let columns = 16..32;
        for x in columns.clone() {
            let ridge: Vec<i32> = (0..height)
                .filter(|&y| ground.terrain(x, y) == Terrain::Mountain)
                .collect();
            let (top, bottom) = (ridge[0], ridge[ridge.len() - 1]);
            assert_eq!(
                ridge.len(),
                (bottom - top + 1).cast_unsigned() as usize,
                "column {x}"
            );
            rim += luma(x, top);
            body += luma(x, (top + bottom) / 2);
            face += luma(x, bottom);
            shadow += luma(x, bottom + 1);
            open_sand += luma(x, bottom + 12);
        }
        assert!(rim > body * 1.1, "rim {rim} vs body {body}");
        assert!(face < body * 0.75, "south face {face} vs body {body}");
        assert!(
            shadow < open_sand * 0.8,
            "shadow {shadow} vs open sand {open_sand}"
        );
    }

    #[test]
    fn more_ore_draws_more_crystals() {
        // Crystals are the only cyan-dominant pixels.
        let crystal_pixels = |ore: u16| {
            let mut map = Map::new(5, 5);
            for y in 0..5 {
                for x in 0..5 {
                    map.set_ore(x, y, ore);
                }
            }
            bake(&map, TileRect::of_map(&map))
                .pixels()
                .filter(|Rgba([r, g, b, _])| b > r && g > r)
                .count()
        };
        let counts = [0, 1, 300, 600, ORE_FULL_AMOUNT, u16::MAX].map(crystal_pixels);
        assert_eq!(counts[0], 0);
        assert!(counts[1] > 0, "a trace of ore stays visible");
        for pair in counts[1..5].windows(2) {
            assert!(pair[0] < pair[1], "{counts:?}");
        }
        assert_eq!(counts[4], counts[5], "amounts above full look full");
    }

    #[test]
    fn ore_is_not_drawn_on_rock() {
        let mut map = Map::new(3, 3);
        for y in 0..3 {
            for x in 0..3 {
                map.set_terrain(x, y, Terrain::Rock);
                map.set_ore(x, y, 1000);
            }
        }
        let with_ore = bake(&map, TileRect::of_map(&map));
        for y in 0..3 {
            for x in 0..3 {
                map.set_ore(x, y, 0);
            }
        }
        assert!(with_ore == bake(&map, TileRect::of_map(&map)));
    }

    #[test]
    fn levels_halve_each_time() {
        let map = sample_map();
        let levels = bake_levels(
            &map,
            TileRect {
                x: 2,
                y: 1,
                width: 4,
                height: 6,
            },
        );
        assert_eq!(levels.len(), MIP_LEVELS);
        for (i, level) in levels.iter().enumerate() {
            assert_eq!(
                level.dimensions(),
                ((4 * 16) >> i, (6 * 16) >> i),
                "level {i}"
            );
        }
    }

    #[test]
    fn parallel_bake_matches_sequential_in_order() {
        let map = sample_map();
        // Heights below, at and above STRIP_TILES, including a ragged last strip.
        let rects: Vec<_> = (1..=9)
            .map(|height| TileRect {
                x: height % 4,
                y: 9 - height,
                width: 12 - height % 4,
                height,
            })
            .collect();
        let parallel = bake_levels_parallel(&map, &rects);
        assert_eq!(parallel.len(), rects.len());
        for (rect, levels) in rects.iter().zip(&parallel) {
            assert!(*levels == bake_levels(&map, *rect), "{rect:?}");
        }
        assert!(bake_levels_parallel(&map, &[]).is_empty());
    }

    #[test]
    fn half_size_averages_and_rounds() {
        let image = RgbaImage::from_raw(
            2,
            2,
            vec![
                0, 10, 255, 255, 1, 10, 255, 255, 2, 10, 255, 255, 2, 11, 255, 255,
            ],
        )
        .expect("2x2 image");
        assert_eq!(half_size(&image).into_raw(), vec![1, 10, 255, 255]);
    }

    #[test]
    #[should_panic(expected = "half_size: 3x2 has an odd side")]
    fn half_size_rejects_odd_sides() {
        let _ = half_size(&RgbaImage::new(3, 2));
    }

    #[test]
    #[should_panic(expected = "is not inside the 12x9 map")]
    fn bake_rejects_areas_outside_the_map() {
        let _ = bake(
            &sample_map(),
            TileRect {
                x: 10,
                y: 0,
                width: 3,
                height: 1,
            },
        );
    }

    #[test]
    fn tile_rect_intersection_and_growth() {
        let a = TileRect {
            x: 0,
            y: 0,
            width: 4,
            height: 4,
        };
        assert!(a.intersects(TileRect {
            x: 3,
            y: 3,
            width: 1,
            height: 1
        }));
        assert!(!a.intersects(TileRect {
            x: 4,
            y: 0,
            width: 1,
            height: 4
        }));
        assert!(!a.intersects(TileRect {
            x: 1,
            y: 1,
            width: 0,
            height: 1
        }));
        assert_eq!(
            a.grown(1),
            TileRect {
                x: -1,
                y: -1,
                width: 6,
                height: 6
            }
        );
        assert!(a.grown(1).intersects(TileRect {
            x: 4,
            y: 4,
            width: 2,
            height: 2
        }));
    }
}
