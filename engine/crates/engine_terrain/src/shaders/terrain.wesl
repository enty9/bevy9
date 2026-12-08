import bevy_pbr::render::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
};

@if(PREPASS_PIPELINE)
import bevy_pbr::{
    prepass::io::{VertexOutput, FragmentOutput},
    deferred::functions::deferred_output,
};
@else
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct TerrainMaterialUniform {
    layer_colors: array<vec4<f32>, 4>,
    layer_uv_scales: array<vec4<f32>, 2>,
    layer_roughness: vec4<f32>,
    layer_metallic: vec4<f32>,
    splat_info: vec4<f32>,
    terrain_size: vec4<f32>,
    brush_local_pos_radius: vec4<f32>,
    brush_color: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> terrain: TerrainMaterialUniform;
@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var splat_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102)
var splat_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103)
var layer0_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104)
var layer0_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(105)
var layer1_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(106)
var layer1_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(107)
var layer2_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(108)
var layer2_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(109)
var layer3_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(110)
var layer3_sampler: sampler;

fn sample_tiled(tex: texture_2d<f32>, samp: sampler, uv: vec2<f32>) -> vec4<f32> {
    // Explicit continuous gradients with `fract(uv)` ensure seamless UV tiling across
    // `layer_uv_scales` even when an imported image uses `ClampToEdge` sampler mode.
    let ddx = dpdx(uv);
    let ddy = dpdy(uv);
    return textureSampleGrad(tex, samp, fract(uv), ddx, ddy);
}

@fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    @if(VERTEX_UVS_A)
    let base_uv = in.uv;
    @else
    let base_uv = vec2<f32>(0.0, 0.0);

    // Half-texel correction so grid vertex (r, c) aligns exactly with splat texel center (c, r).
    let dims = max(terrain.splat_info.xy, vec2<f32>(2.0, 2.0));
    let splat_uv = (base_uv * (dims - vec2<f32>(1.0)) + vec2<f32>(0.5)) / dims;
    var w = textureSample(splat_tex, splat_sampler, splat_uv);

    let layer_count = u32(clamp(terrain.splat_info.z, 1.0, 4.0));
    if layer_count < 2u {
        w.y = 0.0;
    }
    if layer_count < 3u {
        w.z = 0.0;
    }
    if layer_count < 4u {
        w.w = 0.0;
    }
    let w_sum = w.x + w.y + w.z + w.w;
    if w_sum > 1e-5 {
        w = w / w_sum;
    } else {
        w = vec4<f32>(1.0, 0.0, 0.0, 0.0);
    }

    let c0 = sample_tiled(layer0_tex, layer0_sampler, base_uv * terrain.layer_uv_scales[0].xy) * terrain.layer_colors[0];
    let c1 = sample_tiled(layer1_tex, layer1_sampler, base_uv * terrain.layer_uv_scales[0].zw) * terrain.layer_colors[1];
    let c2 = sample_tiled(layer2_tex, layer2_sampler, base_uv * terrain.layer_uv_scales[1].xy) * terrain.layer_colors[2];
    let c3 = sample_tiled(layer3_tex, layer3_sampler, base_uv * terrain.layer_uv_scales[1].zw) * terrain.layer_colors[3];

    var blended_color = c0 * w.x + c1 * w.y + c2 * w.z + c3 * w.w;
    let blended_roughness = clamp(dot(w, terrain.layer_roughness), 0.04, 1.0);
    let blended_metallic = clamp(dot(w, terrain.layer_metallic), 0.0, 1.0);

    // Live editor brush ring overlay evaluated in terrain-local XZ so it matches
    // `apply_terrain_brush` and the 3D gizmo ring under arbitrary rotation, scale, and Floating Origin.
    let brush_radius = terrain.brush_local_pos_radius.w;
    if terrain.splat_info.w > 0.5 && brush_radius > 0.0 {
        let local_xz = (base_uv - vec2<f32>(0.5, 0.5)) * terrain.terrain_size.xy;
        let dist = length(local_xz - terrain.brush_local_pos_radius.xz);
        let ring_width = max(brush_radius * 0.035, 0.06);
        let edge_dist = abs(dist - brush_radius);
        let ring_alpha = (1.0 - smoothstep(ring_width * 0.35, ring_width, edge_dist)) * terrain.brush_color.a;
        let fill_alpha = (1.0 - smoothstep(0.0, brush_radius, dist)) * terrain.brush_color.a * 0.14;
        let overlay = clamp(max(ring_alpha, fill_alpha), 0.0, 0.9);
        blended_color = vec4<f32>(mix(blended_color.rgb, terrain.brush_color.rgb, overlay), 1.0);
    }

    pbr_input.material.base_color = vec4<f32>(blended_color.rgb, 1.0);
    pbr_input.material.perceptual_roughness = blended_roughness;
    pbr_input.material.metallic = blended_metallic;

    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color
    );

    var out: FragmentOutput;
@if(PREPASS_PIPELINE) {
    out = deferred_output(in, pbr_input);
} @else {
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
}
    return out;
}
