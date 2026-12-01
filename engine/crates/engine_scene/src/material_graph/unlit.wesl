import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, view_bindings::{globals, view}};
@if(TONEMAP_IN_SHADER)
import bevy_core_pipeline::tonemapping;
@if(SRGB_OUTPUT)
import bevy_render::color_operations::linear_to_srgb;
@if(OKLAB_OUTPUT)
import bevy_render::color_operations::linear_rgb_to_oklab;
// GRAPH_IMPORTS

// GRAPH_BINDINGS

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let graph_uv = in.uv;
    // GRAPH_NODES
    // GRAPH_OUTPUTS
    @if(TONEMAP_IN_SHADER)
    color = tonemapping::tone_mapping(color, view.color_grading);
    @if(SRGB_OUTPUT)
    color = vec4<f32>(linear_to_srgb(color.rgb), color.a);
    @if(OKLAB_OUTPUT)
    color = vec4<f32>(linear_rgb_to_oklab(color.rgb), color.a);
    return color;
}
