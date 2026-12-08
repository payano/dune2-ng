// Fogged standard material: Bevy's PBR lighting, then the fog of war of the ground under the
// fragment (see `fog/mod.rs`). The fog part matches `terrain/terrain.wesl`; keep them alike.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
};

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var fog_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var fog_sampler: sampler;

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

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color
    );
    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = vec4(apply_fog(out.color.rgb, in.world_position.xz), out.color.a);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
