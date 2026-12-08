//! The terrain material: `StandardMaterial` lighting with a fragment shader that blends
//! ground textures by the per-vertex weights, maps cliffs triplanar, and marks ramps and ore;
//! then the fog of war darkens it (see `fog/mod.rs`).
//!
//! The textures are made in code at startup (tileable fractal noise), one layer each in a 2D
//! array texture with mipmaps.

use bevy::asset::{RenderAssetUsages, embedded_asset, embedded_path};
use bevy::image::{
    ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor, TextureFormatPixelInfo,
};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat, TextureViewDescriptor,
    TextureViewDimension,
};
use bevy::shader::ShaderRef;

use crate::noise;

pub type TerrainMaterial = ExtendedMaterial<StandardMaterial, TerrainExtension>;

/// Side of each texture layer in pixels.
const TEXTURE_SIZE: u32 = 256;

/// The texture layers, in the order the shader expects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layer {
    Sand,
    Dunes,
    Rock,
    Mountain,
    /// Strata, mapped onto steep faces from the side.
    Cliff,
    /// Large-scale variation (alpha only), sampled at low frequency.
    Macro,
}

const LAYERS: [Layer; 6] = [
    Layer::Sand,
    Layer::Dunes,
    Layer::Rock,
    Layer::Mountain,
    Layer::Cliff,
    Layer::Macro,
];

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct TerrainExtension {
    #[uniform(100)]
    pub params: TerrainParams,
    #[texture(101, dimension = "2d_array")]
    #[sampler(102)]
    pub layers: Handle<Image>,
    /// The fog of war ([`crate::fog::FOG_TEXTURE`]).
    #[texture(103)]
    #[sampler(104)]
    pub fog: Handle<Image>,
}

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct TerrainParams {
    /// Map width and height in tiles; outside it the ground is dimmed. `z`: 1 draws the
    /// fine detail (bump, dune ripples, ramp ruts), 0 leaves it out (debug, to measure its
    /// cost). `w` unused.
    pub map_size: Vec4,
}

impl MaterialExtension for TerrainExtension {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(
            bevy::asset::AssetPath::from_path_buf(embedded_path!("terrain.wesl"))
                .with_source("embedded"),
        )
    }
}

/// Registers the material and its shader.
pub struct TerrainMaterialPlugin;

impl Plugin for TerrainMaterialPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "terrain.wesl");
        app.add_plugins(MaterialPlugin::<TerrainMaterial>::default());
    }
}

/// Creates the terrain material for a map of `map_size` tiles.
pub fn create(
    map_size: Vec2,
    images: &mut Assets<Image>,
    materials: &mut Assets<TerrainMaterial>,
) -> Handle<TerrainMaterial> {
    let layers = images.add(layer_textures());
    materials.add(ExtendedMaterial {
        base: StandardMaterial {
            perceptual_roughness: 0.93,
            reflectance: 0.18,
            ..default()
        },
        extension: TerrainExtension {
            params: TerrainParams {
                map_size: map_size.extend(1.0).extend(0.0),
            },
            layers,
            fog: crate::fog::FOG_TEXTURE,
        },
    })
}

/// All layers as one array texture with a full mip chain, repeating.
fn layer_textures() -> Image {
    let levels = TEXTURE_SIZE.ilog2() + 1;
    let mut data = Vec::new();
    // Layer-major: every mip of layer 0, then layer 1, ...
    for layer in LAYERS {
        let mut mip = paint(layer, TEXTURE_SIZE);
        let mut size = TEXTURE_SIZE;
        data.extend_from_slice(&mip);
        for _ in 1..levels {
            mip = downsample(&mip, size);
            size /= 2;
            data.extend_from_slice(&mip);
        }
    }
    let format = TextureFormat::Rgba8UnormSrgb;
    let mut image = Image::new_uninit(
        Extent3d {
            width: TEXTURE_SIZE,
            height: TEXTURE_SIZE,
            depth_or_array_layers: LAYERS.len() as u32,
        },
        TextureDimension::D2,
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    debug_assert_eq!(format.pixel_size().ok(), Some(4));
    image.data = Some(data);
    image.texture_descriptor.mip_level_count = levels;
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..default()
    });
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 8,
        ..default()
    });
    image
}

/// Halves an RGBA8 image with a 2×2 box filter.
fn downsample(src: &[u8], size: u32) -> Vec<u8> {
    let (s, half) = (size as usize, (size / 2) as usize);
    let mut out = Vec::with_capacity(half * half * 4);
    for y in 0..half {
        for x in 0..half {
            for c in 0..4 {
                let at =
                    |dx: usize, dy: usize| u32::from(src[((2 * y + dy) * s + 2 * x + dx) * 4 + c]);
                out.push(((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8);
            }
        }
    }
    out
}

/// One layer as sRGB colour with a height (or data) value in alpha.
fn paint(layer: Layer, size: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    let scale = 1.0 / size as f32;
    for y in 0..size {
        for x in 0..size {
            // Texture coordinates in 0..1; noise periods divide the texture so it tiles.
            let (u, v) = (x as f32 * scale, y as f32 * scale);
            let (rgb, height) = texel(layer, u, v, x as i32, y as i32);
            out.extend(rgb.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8));
            out.push((height.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    out
}

/// Colour (sRGB) and height of one texel of `layer` at `(u, v)` in `0..1`.
fn texel(layer: Layer, u: f32, v: f32, px: i32, py: i32) -> ([f32; 3], f32) {
    let fbm = |f: i32, octaves, seed| noise::fbm(u * f as f32, v * f as f32, octaves, seed, (f, f));
    let grain = noise::cell(px, py, layer as u32 + 100);
    let tint = |c: [f32; 3], k: f32| c.map(|x| x * k);
    match layer {
        Layer::Sand => {
            let blotch = fbm(4, 4, 1);
            let h = blotch * 0.7 + grain * 0.3;
            let base = mix3([0.78, 0.60, 0.39], [0.84, 0.66, 0.44], blotch);
            (tint(base, 0.94 + grain * 0.1), h)
        }
        Layer::Dunes => {
            let blotch = fbm(3, 3, 2);
            let h = blotch * 0.8 + grain * 0.2;
            let base = mix3([0.85, 0.67, 0.44], [0.91, 0.74, 0.50], blotch);
            (tint(base, 0.97 + grain * 0.05), h)
        }
        Layer::Rock | Layer::Mountain => {
            let mountain = layer == Layer::Mountain;
            let seed = if mountain { 30 } else { 20 };
            let blotch = fbm(4, 5, seed);
            // Cracks: thin dark valleys where a ridged noise is near its middle.
            let ridge = 1.0 - (fbm(6, 4, seed + 1) - 0.5).abs() * 2.0;
            // Broken into separate runs rather than closed loops.
            let runs = surface_smoothstep(0.45, 0.7, fbm(3, 3, seed + 3));
            let crack = surface_smoothstep(0.93, 0.99, ridge) * runs;
            let pebble = surface_smoothstep(
                0.72,
                0.9,
                noise::fbm(u * 32.0, v * 32.0, 2, seed + 2, (32, 32)),
            );
            let (dark, light) = if mountain {
                ([0.30, 0.24, 0.22], [0.46, 0.37, 0.33])
            } else {
                ([0.45, 0.38, 0.32], [0.60, 0.51, 0.43])
            };
            let mut c = mix3(dark, light, blotch);
            c = tint(c, 1.0 - crack * 0.25 + pebble * 0.1);
            c = tint(c, 0.93 + grain * 0.14);
            let h = (blotch * 0.6 + pebble * 0.3 + grain * 0.1) * (1.0 - crack * 0.8);
            (c, h)
        }
        Layer::Cliff => {
            // A few uneven horizontal layers (v runs up the cliff) of rough rock, with
            // vertical runnels.
            let warp = fbm(2, 3, 40) * 1.4;
            let band = noise::value(0.5, v * 4.0 + warp, 41, (0, 4));
            let rough = fbm(8, 4, 43);
            let streak = noise::fbm(u * 16.0, v * 2.0, 3, 42, (16, 2));
            let ridge = 1.0 - (fbm(5, 3, 44) - 0.5).abs() * 2.0;
            let crack = surface_smoothstep(0.9, 0.98, ridge);
            let mut c = mix3(
                [0.42, 0.33, 0.26],
                [0.58, 0.46, 0.36],
                band * 0.6 + rough * 0.4,
            );
            c = tint(c, 0.84 + streak * 0.26 - crack * 0.3);
            c = tint(c, 0.94 + grain * 0.12);
            (
                c,
                (rough * 0.5 + streak * 0.3 + band * 0.2) * (1.0 - crack * 0.6),
            )
        }
        Layer::Macro => {
            let m = fbm(4, 5, 50);
            ([m; 3], m)
        }
    }
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

fn surface_smoothstep(a: f32, b: f32, x: f32) -> f32 {
    super::surface::smoothstep(a, b, x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn array_texture_has_every_layer_and_mip() {
        let image = layer_textures();
        let mut expected = 0;
        let mut size = TEXTURE_SIZE as usize;
        while size >= 1 {
            expected += size * size * 4;
            size /= 2;
        }
        assert_eq!(image.data.as_ref().unwrap().len(), expected * LAYERS.len());
        assert_eq!(image.texture_descriptor.mip_level_count, 9);
    }

    #[test]
    fn layers_tile_seamlessly() {
        // The first and last columns differ no more than neighbouring columns do.
        for layer in LAYERS {
            let n = 64;
            let img = paint(layer, n);
            let px = |x: u32, y: u32, c: usize| f32::from(img[((y * n + x) * 4) as usize + c]);
            let (mut seam, mut inner) = (0.0, 0.0);
            for y in 0..n {
                seam += (px(n - 1, y, 3) - px(0, y, 3)).abs();
                inner += (px(n / 2, y, 3) - px(n / 2 + 1, y, 3)).abs();
            }
            assert!(
                seam < inner * 2.0 + n as f32 * 8.0,
                "{layer:?}: {seam} vs {inner}"
            );
        }
    }
}
