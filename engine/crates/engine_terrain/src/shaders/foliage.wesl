import bevy_pbr::render::{
    mesh_functions,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
    view_transformations::position_world_to_clip,
};

@if(PREPASS_PIPELINE)
import bevy_pbr::{
    prepass::io::{VertexOutput, FragmentOutput},
    deferred::functions::deferred_output,
};
@else
import bevy_pbr::render::{
    forward_io::{Vertex, VertexOutput, FragmentOutput, decompress_vertex},
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct FoliageMaterialUniform {
    variation_color: vec4<f32>,
    // x = wind_strength, y = wind_frequency, z = elapsed_time, w = has_variation (0/1)
    wind_params: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> foliage: FoliageMaterialUniform;

fn compute_wind_offset(local_pos: vec3<f32>, instance_index: u32) -> vec3<f32> {
    let strength = foliage.wind_params.x;
    if strength <= 0.0001 {
        return vec3<f32>(0.0, 0.0, 0.0);
    }
    let tag = mesh_functions::get_tag(instance_index);
    let phase = f32((tag >> 8u) & 255u) * (6.2831853 / 255.0);
    let height_weight = clamp(max(local_pos.y, 0.0), 0.0, 4.0);
    let t = foliage.wind_params.z * foliage.wind_params.y * 6.2831853 + phase;
    let sway_x = sin(t + local_pos.y * 0.7) * strength * height_weight;
    let sway_z = cos(t * 0.73 + phase * 0.5) * strength * 0.55 * height_weight;
    return vec3<f32>(sway_x, 0.0, sway_z);
}

@if(!PREPASS_PIPELINE)
@vertex
fn vertex(vertex_no_morph: Vertex) -> VertexOutput {
    var out: VertexOutput;
    var vertex = decompress_vertex(vertex_no_morph, vertex_no_morph.instance_index);
    let world_from_local = mesh_functions::get_world_from_local(vertex_no_morph.instance_index);

@if(VERTEX_POSITIONS) {
    let wind = compute_wind_offset(vertex.position, vertex_no_morph.instance_index);
    var world_pos = mesh_functions::mesh_position_local_to_world(
        world_from_local,
        vec4<f32>(vertex.position, 1.0),
    );
    world_pos = vec4<f32>(world_pos.xyz + wind, world_pos.w);
    out.world_position = world_pos;
    out.position = position_world_to_clip(out.world_position.xyz);
}

@if(VERTEX_NORMALS)
    out.world_normal = mesh_functions::mesh_normal_local_to_world(
        vertex.normal,
        vertex_no_morph.instance_index,
    );

@if(VERTEX_UVS_A)
    out.uv = vertex.uv;
@if(VERTEX_UVS_B)
    out.uv_b = vertex.uv_b;

@if(VERTEX_TANGENTS)
    out.world_tangent = mesh_functions::mesh_tangent_local_to_world(
        world_from_local,
        vertex.tangent,
        vertex_no_morph.instance_index,
    );

@if(VERTEX_COLORS)
    out.color = vertex.color;

@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = vertex_no_morph.instance_index;

@if(VISIBILITY_RANGE_DITHER)
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        vertex_no_morph.instance_index,
        world_from_local[3],
    );

    return out;
}

@fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

@if(VERTEX_OUTPUT_INSTANCE_INDEX) {
    if foliage.wind_params.w > 0.5 {
        let tag = mesh_functions::get_tag(in.instance_index);
        let tint_t = f32(tag & 255u) / 255.0;
        let tinted = mix(vec3<f32>(1.0, 1.0, 1.0), foliage.variation_color.rgb, tint_t);
        pbr_input.material.base_color = vec4<f32>(
            pbr_input.material.base_color.rgb * tinted,
            pbr_input.material.base_color.a,
        );
    }
}

    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color,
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
