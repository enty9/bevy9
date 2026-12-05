struct GpuLighting2dCameraUniform {
    clip_from_world: mat4x4<f32>,
    world_from_clip: mat4x4<f32>,
    viewport_rect: vec4<f32>, // (min_u, min_v, size_u, size_v) in [0, 1]
}

struct GpuNormalQuad2dUniform {
    pos_size: vec4<f32>,   // xy = world center, zw = half_size (scaled)
    rot_params: vec4<f32>, // x = cos(rot), y = sin(rot), z = strength, w = z_depth
    flags: vec4<u32>,      // x = tex mode (0=dome, 1=linear tex, 2=srgb tex), y = flip_y, z = sprite_flip_x, w = sprite_flip_y
}

@group(0) @binding(0) var<uniform> camera: GpuLighting2dCameraUniform;

@group(1) @binding(0) var<uniform> quad: GpuNormalQuad2dUniform;
@group(1) @binding(1) var normal_tex: texture_2d<f32>;
@group(1) @binding(2) var normal_sampler: sampler;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    var uvs = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 0.0),
    );

    let local = corners[vi % 6u] * quad.pos_size.zw;
    let c = quad.rot_params.x;
    let s = quad.rot_params.y;
    let world_xy = quad.pos_size.xy + vec2<f32>(
        local.x * c - local.y * s,
        local.x * s + local.y * c,
    );

    var uv = uvs[vi % 6u];
    if (quad.flags.z != 0u) {
        uv.x = 1.0 - uv.x;
    }
    if (quad.flags.w != 0u) {
        uv.y = 1.0 - uv.y;
    }

    var out: VsOut;
    out.clip_pos = camera.clip_from_world * vec4<f32>(world_xy, quad.rot_params.w, 1.0);
    out.uv = uv;
    return out;
}

fn linear_channel_to_srgb(c: f32) -> f32 {
    let x = clamp(c, 0.0, 1.0);
    if (x <= 0.0031308) {
        return x * 12.92;
    }
    return 1.055 * pow(x, 1.0 / 2.4) - 0.055;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var ts_n: vec3<f32>;
    if (quad.flags.x != 0u) {
        let texel = textureSample(normal_tex, normal_sampler, in.uv);
        if (texel.a < 0.05) {
            discard;
        }
        var encoded = texel.rgb;
        if (quad.flags.x == 2u) {
            // Re-encode hardware-linearized sRGB normal textures back to raw [0, 1] tangent space.
            encoded = vec3<f32>(
                linear_channel_to_srgb(encoded.r),
                linear_channel_to_srgb(encoded.g),
                linear_channel_to_srgb(encoded.b),
            );
        }
        ts_n = encoded * 2.0 - vec3<f32>(1.0, 1.0, 1.0);
        if (quad.flags.y != 0u) {
            ts_n.y = -ts_n.y;
        }
    } else {
        // Procedural spherical dome / rounded bevel normal when no texture is assigned.
        let p = vec2<f32>(in.uv.x * 2.0 - 1.0, (1.0 - in.uv.y) * 2.0 - 1.0);
        let r2 = dot(p, p);
        let nz = sqrt(max(1.0 - min(r2, 0.92), 0.08));
        ts_n = vec3<f32>(p.x * 0.75, p.y * 0.75, nz);
    }

    if (quad.flags.z != 0u) {
        ts_n.x = -ts_n.x;
    }
    if (quad.flags.w != 0u) {
        ts_n.y = -ts_n.y;
    }

    let strength = clamp(quad.rot_params.z, 0.0, 4.0);
    let scaled = normalize(vec3<f32>(ts_n.xy * strength, max(ts_n.z, 0.05)));

    let c = quad.rot_params.x;
    let s = quad.rot_params.y;
    let world_n = normalize(vec3<f32>(
        scaled.x * c - scaled.y * s,
        scaled.x * s + scaled.y * c,
        scaled.z,
    ));

    return vec4<f32>(world_n * 0.5 + vec3<f32>(0.5, 0.5, 0.5), 1.0);
}
