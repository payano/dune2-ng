// Terrain fragment shader: blends the ground layers by the per-vertex weights (vertex colour:
// dunes, rock, mountain, ore; sand is the rest; uv.x: ramp), maps cliffs triplanar, then lights
// the result with Bevy's standard PBR lighting.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct TerrainParams {
    map_size: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: TerrainParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var layers: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var layers_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var fog_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var fog_sampler: sampler;

const SAND: i32 = 0;
const DUNES: i32 = 1;
const ROCK: i32 = 2;
const MOUNTAIN: i32 = 3;
const CLIFF: i32 = 4;
const MACRO: i32 = 5;

/// Tiles covered by one repeat of a ground texture.
const GROUND_SCALE: f32 = 4.0;
/// World units covered by one repeat of the cliff texture.
const CLIFF_SCALE: f32 = 2.2;
/// World units of relief per unit of texture height, for the bump.
const BUMP: f32 = 0.05;

fn srgb(c: vec3<f32>) -> vec3<f32> {
    return pow(c, vec3(2.2));
}

// Fog of war: the same as in `fog/fogged.wesl`; keep them alike.

/// Visible and explored (0 to 1) at map point `p` (tile units): four taps half a tile apart,
/// so tile steps blur into soft edges.
fn fog_at(p: vec2<f32>) -> vec2<f32> {
    let size = vec2<f32>(textureDimensions(fog_texture));
    let d = 0.45;
    var s = textureSample(fog_texture, fog_sampler, (p + vec2(-d, -d)) / size).rg;
    s += textureSample(fog_texture, fog_sampler, (p + vec2(d, -d)) / size).rg;
    s += textureSample(fog_texture, fog_sampler, (p + vec2(-d, d)) / size).rg;
    s += textureSample(fog_texture, fog_sampler, (p + vec2(d, d)) / size).rg;
    return s * 0.25;
}

/// `color` as fogged at map point `p`: unexplored near black, explored but out of sight
/// darkened and desaturated.
fn apply_fog(color: vec3<f32>, p: vec2<f32>) -> vec3<f32> {
    let f = fog_at(p);
    let visible = smoothstep(0.05, 0.95, f.r);
    let explored = smoothstep(0.05, 0.95, f.g);
    let grey = vec3(dot(color, vec3(0.3, 0.55, 0.15)));
    let remembered = mix(color, grey, 0.6) * 0.12;
    let shroud = grey * 0.012;
    return mix(shroud, mix(remembered, color, visible), explored);
}

fn layer(index: i32, uv: vec2<f32>) -> vec4<f32> {
    return textureSample(layers, layers_sampler, uv, index);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    let p = in.world_position.xyz;
    let n = normalize(in.world_normal);
    let uv = p.xz / GROUND_SCALE;
    let macro_v = layer(MACRO, p.xz / 53.0).a;

    // Ground layers, blended by weight and texture height so borders look natural.
    let dunes_w = in.color.x;
    let rock_w = in.color.y;
    let mountain_w = in.color.z;
    let ore_w = in.color.w;
    let sand_w = max(1.0 - dunes_w - rock_w - mountain_w, 0.0);
    let sand = layer(SAND, uv);
    let dunes = layer(DUNES, uv * 0.8);
    let rock = layer(ROCK, uv);
    let mountain = layer(MOUNTAIN, uv * 0.7);
    let w = vec4(sand_w, dunes_w, rock_w, mountain_w);
    let h = vec4(sand.a, dunes.a, rock.a, mountain.a);
    let score = w + 0.45 * h * min(w * 12.0, vec4(1.0));
    let top = max(max(score.x, score.y), max(score.z, score.w)) - 0.14;
    var b = max(score - vec4(top), vec4(0.0));
    b = b / max(b.x + b.y + b.z + b.w, 1e-4);
    var color = sand.rgb * b.x + dunes.rgb * b.y + rock.rgb * b.z + mountain.rgb * b.w;
    var height = dot(h, b);

    // Ore stains the ground under the crystal fields, with a ragged edge.
    let ore = smoothstep(0.35, 0.65, ore_w + (macro_v - 0.5) * 0.5 + (h.x - 0.5) * 0.25);
    color = mix(color, srgb(vec3(0.36, 0.45, 0.40)) * (0.8 + 0.4 * h.x), ore * 0.7);

    // Fine detail can be switched off (debug, to measure its cost).
    let detail = params.map_size.z > 0.5;

    // Ramps: packed, darker ground with wheel ruts running downhill.
    let ramp = smoothstep(0.25, 0.75, in.uv.x);
    let slope_xz = length(n.xz);
    if detail && ramp > 0.0 && slope_xz > 0.02 {
        let down = n.xz / slope_xz;
        let across = dot(p.xz, vec2(-down.y, down.x));
        let rut = 1.0 - 0.18 * smoothstep(0.6, 1.0, sin(across * 7.0));
        color = mix(color, srgb(vec3(0.60, 0.48, 0.37)) * rut, ramp * 0.7);
    }

    // Large-scale variation so wide flat areas aren't uniform.
    color *= 0.86 + macro_v * 0.28;

    // Cliffs and steep mountain sides: strata projected from the side (triplanar on x and z).
    // (Textures are sampled outside branches: implicit derivatives need uniform control flow.)
    let steep = smoothstep(0.82, 0.55, n.y);
    var tw = pow(abs(n.xz), vec2(4.0));
    tw = tw / max(tw.x + tw.y, 1e-4);
    let cx = layer(CLIFF, vec2(p.z, -p.y) / CLIFF_SCALE);
    let cz = layer(CLIFF, vec2(p.x, -p.y) / CLIFF_SCALE);
    let cliff = cx * tw.x + cz * tw.y;
    color = mix(color, cliff.rgb * mix(1.0, 0.78, mountain_w), steep);
    height = mix(height, cliff.a, steep);

    // Dune ripples: long crests bending across the dunes, shading only.
    var bent = pbr_input.N;
    let flat_ground = smoothstep(0.9, 0.97, n.y);
    let dune_amount = b.y * flat_ground;
    let warp = layer(MACRO, p.xz / 11.0).a * 9.0;
    if detail && dune_amount > 0.0 {
        let dir = normalize(vec2(0.82, 0.57));
        let phase = dot(p.xz, dir) * 4.2 + warp;
        let slope = cos(phase) * 0.35 * dune_amount;
        bent = normalize(bent - vec3(dir.x, 0.0, dir.y) * slope);
        color *= 1.0 + 0.05 * sin(phase) * dune_amount;
    }

    // Small relief from the texture height (bump mapping with screen-space derivatives).
    // (`detail` is the same for every pixel, so the derivatives stay in uniform control flow.)
    if detail {
        let dpx = dpdx(p);
        let dpy = dpdy(p);
        let r1 = cross(dpy, bent);
        let r2 = cross(bent, dpx);
        let det = dot(dpx, r1);
        // Off on steep faces: derivatives of the triplanar height there break into stripes.
        let hb = height * BUMP * (1.0 - steep);
        let grad = sign(det) * (dpdx(hb) * r1 + dpdy(hb) * r2);
        bent = normalize(abs(det) * bent - grad);
    }

    // Outside the map: dimmed and desaturated.
    let size = params.map_size.xy;
    let outside = max(max(-p.x, p.x - size.x), max(-p.z, p.z - size.y));
    let dim = smoothstep(0.0, 2.0, outside);
    let grey = vec3(dot(color, vec3(0.3, 0.55, 0.15)));
    color = mix(color, grey, dim * 0.5) * (1.0 - dim * 0.4);

    pbr_input.material.base_color = vec4(color, 1.0);
    pbr_input.N = bent;

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = vec4(apply_fog(out.color.rgb, p.xz), out.color.a);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
