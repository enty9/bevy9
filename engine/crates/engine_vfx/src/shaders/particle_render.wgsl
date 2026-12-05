struct GpuParticle {
    pos_age: vec4<f32>,
    vel_life: vec4<f32>,
    color: vec4<f32>,
    size_rot: vec4<f32>,
}

struct GpuVfxViewUniform {
    clip_from_world: mat4x4<f32>,
    camera_right: vec4<f32>,
    camera_up: vec4<f32>,
}

struct GpuVfxRenderUniform {
    world_from_local: mat4x4<f32>,
    flags: vec4<u32>, // x = is_local, y = is_2d, z = has_texture, w = blend_mode (0=alpha, 1=add, 2=premul)
}

@group(0) @binding(0) var<uniform> view: GpuVfxViewUniform;

@group(1) @binding(0) var<uniform> emitter: GpuVfxRenderUniform;
@group(1) @binding(1) var<storage, read> particles: array<GpuParticle>;
@group(1) @binding(2) var particle_tex: texture_2d<f32>;
@group(1) @binding(3) var particle_sampler: sampler;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
}

@vertex
fn vs_main(
    @builtin(vertex_index) vertex_index: u32,
    @builtin(instance_index) instance_index: u32,
) -> VsOut {
    var out: VsOut;
    let p = particles[instance_index];
    let size = p.size_rot.y;

    if (p.vel_life.w <= 0.0 || p.pos_age.w >= p.vel_life.w || size <= 1e-5 || p.color.a <= 1e-4) {
        out.clip_pos = vec4<f32>(0.0, 0.0, 2.0, 1.0);
        out.uv = vec2<f32>(0.0, 0.0);
        out.color = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        return out;
    }

    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-0.5, -0.5),
        vec2<f32>(0.5, -0.5),
        vec2<f32>(0.5, 0.5),
        vec2<f32>(-0.5, -0.5),
        vec2<f32>(0.5, 0.5),
        vec2<f32>(-0.5, 0.5),
    );
    var uvs = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 0.0),
    );

    let corner = corners[vertex_index % 6u];
    let rot = p.size_rot.z;
    let c = cos(rot);
    let s = sin(rot);
    let rotated = vec2<f32>(
        corner.x * c - corner.y * s,
        corner.x * s + corner.y * c,
    ) * size;

    var center = p.pos_age.xyz;
    if (emitter.flags.x != 0u) {
        center = (emitter.world_from_local * vec4<f32>(center, 1.0)).xyz;
    }

    var world_pos: vec3<f32>;
    if (emitter.flags.y != 0u) {
        // 2D planar billboard
        world_pos = vec3<f32>(center.x + rotated.x, center.y + rotated.y, center.z);
    } else {
        // 3D camera-facing billboard
        world_pos = center + view.camera_right.xyz * rotated.x + view.camera_up.xyz * rotated.y;
    }

    out.clip_pos = view.clip_from_world * vec4<f32>(world_pos, 1.0);
    out.uv = uvs[vertex_index % 6u];
    out.color = p.color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var tex_color = vec4<f32>(1.0, 1.0, 1.0, 1.0);
    if (emitter.flags.z != 0u) {
        tex_color = textureSample(particle_tex, particle_sampler, in.uv);
    } else {
        let dist = length(in.uv - vec2<f32>(0.5, 0.5)) * 2.0;
        let alpha = smoothstep(1.0, 0.15, dist);
        let core = smoothstep(0.65, 0.0, dist);
        tex_color = vec4<f32>(vec3<f32>(1.0 + core * 0.45), alpha);
    }

    var out_color = in.color * tex_color;
    if (out_color.a <= 0.002) {
        discard;
    }
    if (emitter.flags.w == 2u) {
        // Premultiplied alpha
        out_color = vec4<f32>(out_color.rgb * out_color.a, out_color.a);
    }
    return out_color;
}
