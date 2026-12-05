struct GpuLighting2dCameraUniform {
    clip_from_world: mat4x4<f32>,
    world_from_clip: mat4x4<f32>,
    viewport_rect: vec4<f32>, // (min_u, min_v, size_u, size_v) in [0, 1]
}

struct GpuLighting2dUniform {
    ambient_and_shadow: vec4<f32>,   // rgb = linear ambient * intensity, w = shadow_strength
    specular_and_bg: vec4<f32>,      // x = spec_power, y = spec_intensity, z = affect_bg (0/1), w = unused
    counts: vec4<u32>,               // x = light_count, y = caster_count, z = shadow_ray_steps, w = enabled
}

struct GpuLight2d {
    pos_radius_falloff: vec4<f32>,   // xy = pos, z = radius (or shadow dist), w = falloff
    color_height: vec4<f32>,         // rgb = linear color * intensity, w = height (or elevation)
    dir_cone: vec4<f32>,             // xy = unit dir, z = cos_inner, w = cos_outer
    flags_soft: vec4<f32>,           // x = kind (0=point, 1=spot, 2=dir), y = cast_shadows (0/1), z = softness, w = unused
}

struct GpuShadowCaster2d {
    pos_size: vec4<f32>,             // xy = center (or seg start), zw = half_extents (or radius,0 or seg end)
    rot_meta: vec4<f32>,             // x = cos, y = sin, z = opacity, w = kind + self_shadow*4
}

@group(0) @binding(0) var scene_tex: texture_2d<f32>;
@group(0) @binding(1) var normal_tex: texture_2d<f32>;
@group(0) @binding(2) var tex_sampler: sampler;
@group(0) @binding(3) var<uniform> camera: GpuLighting2dCameraUniform;
@group(0) @binding(4) var<uniform> settings: GpuLighting2dUniform;
@group(0) @binding(5) var<storage, read> lights: array<GpuLight2d>;
@group(0) @binding(6) var<storage, read> casters: array<GpuShadowCaster2d>;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let x = f32(i32(vi & 1u) * 4 - 1);
    let y = f32(i32(vi & 2u) * 2 - 1);
    var out: VsOut;
    out.clip_pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>((x + 1.0) * 0.5, (1.0 - y) * 0.5);
    return out;
}

fn sd_shadow_caster_2d(p: vec2<f32>, caster: GpuShadowCaster2d) -> f32 {
    let packed_flags = u32(caster.rot_meta.w + 0.5);
    let kind = packed_flags & 3u;
    if (kind == 0u) {
        return length(p - caster.pos_size.xy) - caster.pos_size.z;
    } else if (kind == 1u) {
        let d = p - caster.pos_size.xy;
        let c = caster.rot_meta.x;
        let s = caster.rot_meta.y;
        let local_p = vec2<f32>(d.x * c + d.y * s, -d.x * s + d.y * c);
        let q = abs(local_p) - caster.pos_size.zw;
        return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0);
    }
    let pa = p - caster.pos_size.xy;
    let ba = caster.pos_size.zw - caster.pos_size.xy;
    let denom = max(dot(ba, ba), 1e-6);
    let h = clamp(dot(pa, ba) / denom, 0.0, 1.0);
    return length(pa - ba * h) - 1.5;
}

fn trace_soft_shadow_2d(
    origin: vec2<f32>,
    ray_dir: vec2<f32>,
    max_dist: f32,
    softness_in: f32,
) -> f32 {
    let caster_count = settings.counts.y;
    if (caster_count == 0u || max_dist <= 1e-3) {
        return 1.0;
    }

    let max_steps = clamp(settings.counts.z, 8u, 256u);
    let softness = max(softness_in, 0.5);
    let min_step = max(max_dist / (f32(max_steps) * 2.0), 0.5);
    var t = 1.5;
    var visibility = 1.0;

    for (var step = 0u; step < max_steps; step = step + 1u) {
        if (t >= max_dist) {
            break;
        }
        let sample_p = origin + ray_dir * t;
        var min_dist = max_dist - t;
        var hit_opacity = 0.0;

        for (var ci = 0u; ci < caster_count; ci = ci + 1u) {
            let caster = casters[ci];
            let opacity = clamp(caster.rot_meta.z, 0.0, 1.0);
            if (opacity <= 0.001) {
                continue;
            }
            let packed_flags = u32(caster.rot_meta.w + 0.5);
            let self_shadow = (packed_flags & 4u) != 0u;
            if (!self_shadow && sd_shadow_caster_2d(origin, caster) <= 0.0) {
                continue;
            }
            let d = sd_shadow_caster_2d(sample_p, caster);
            if (d <= 0.0) {
                hit_opacity = max(hit_opacity, opacity);
                min_dist = 0.0;
                if (hit_opacity >= 0.999) {
                    break;
                }
                continue;
            }
            let penumbra_radius = softness * (t / max(max_dist, 1.0));
            let pen = clamp(d / max(penumbra_radius, 0.001), 0.0, 1.0);
            let smooth_pen = pen * pen * (3.0 - 2.0 * pen);
            let caster_vis = mix(1.0 - opacity, 1.0, smooth_pen);
            visibility = min(visibility, caster_vis);
            min_dist = min(min_dist, d);
        }

        if (hit_opacity > 0.0) {
            visibility = min(visibility, 1.0 - hit_opacity);
            if (visibility <= 0.001) {
                return 0.0;
            }
        }

        t += max(min_dist, min_step);
    }

    return clamp(visibility, 0.0, 1.0);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let albedo = textureSample(scene_tex, tex_sampler, in.uv);
    let normal_sample = textureSample(normal_tex, tex_sampler, in.uv);
    if (settings.counts.w == 0u) {
        return albedo;
    }

    let vp_min = camera.viewport_rect.xy;
    let vp_size = max(camera.viewport_rect.zw, vec2<f32>(1e-5, 1e-5));
    let vp_uv = (in.uv - vp_min) / vp_size;
    if (vp_uv.x < 0.0 || vp_uv.x > 1.0 || vp_uv.y < 0.0 || vp_uv.y > 1.0) {
        return albedo;
    }

    let affect_bg = settings.specular_and_bg.z > 0.5;
    if (!affect_bg && albedo.a <= 0.001) {
        return albedo;
    }

    let ndc = vec2<f32>(vp_uv.x * 2.0 - 1.0, (1.0 - vp_uv.y) * 2.0 - 1.0);
    let world_h = camera.world_from_clip * vec4<f32>(ndc, 0.0, 1.0);
    let world_pos = world_h.xy / max(abs(world_h.w), 1e-6);

    var n = vec3<f32>(0.0, 0.0, 1.0);
    let normal_coverage = clamp(normal_sample.a, 0.0, 1.0);
    if (normal_coverage > 0.01) {
        n = normalize(normal_sample.rgb * 2.0 - vec3<f32>(1.0, 1.0, 1.0));
    }

    let view_dir = vec3<f32>(0.0, 0.0, 1.0);
    let shadow_strength = clamp(settings.ambient_and_shadow.w, 0.0, 1.0);
    let spec_power = max(settings.specular_and_bg.x, 1.0);
    // Apply Blinn-Phong specular strictly to normal-mapped 2D surfaces (normal G-buffer coverage > 0)
    // so empty background void and flat un-normal-mapped pixels never show fake glare spots.
    let spec_intensity = max(settings.specular_and_bg.y, 0.0) * normal_coverage;

    var diffuse_sum = settings.ambient_and_shadow.rgb;
    var spec_sum = vec3<f32>(0.0, 0.0, 0.0);

    let light_count = settings.counts.x;
    for (var li = 0u; li < light_count; li = li + 1u) {
        let light = lights[li];
        let kind = u32(light.flags_soft.x + 0.5);
        let cast_shadows = light.flags_soft.y > 0.5;
        let softness = light.flags_soft.z;

        var light_vec = vec3<f32>(0.0, 0.0, 1.0);
        var atten = 1.0;
        var shadow_vis = 1.0;

        if (kind == 0u || kind == 1u) {
            let radius = light.pos_radius_falloff.z;
            let delta = light.pos_radius_falloff.xy - world_pos;
            let dist = length(delta);
            if (dist >= radius || radius <= 1e-4) {
                continue;
            }
            let u = clamp(dist / radius, 0.0, 1.0);
            let falloff = max(light.pos_radius_falloff.w, 0.1);
            let one_minus_u2 = 1.0 - u * u;
            atten = (one_minus_u2 * one_minus_u2) / (1.0 + pow(u, falloff));

            let dir_2d = select(vec2<f32>(1.0, 0.0), delta / dist, dist > 1e-4);
            if (kind == 1u && dist > 1e-4) {
                let cos_a = dot(-dir_2d, light.dir_cone.xy);
                let denom = max(light.dir_cone.z - light.dir_cone.w, 1e-4);
                let cone = clamp((cos_a - light.dir_cone.w) / denom, 0.0, 1.0);
                let smooth_cone = cone * cone * (3.0 - 2.0 * cone);
                atten *= smooth_cone;
                if (atten <= 1e-5) {
                    continue;
                }
            }

            if (cast_shadows) {
                let raw = trace_soft_shadow_2d(world_pos, dir_2d, dist, softness);
                shadow_vis = 1.0 - shadow_strength * (1.0 - raw);
            }

            light_vec = normalize(vec3<f32>(delta.x, delta.y, max(light.color_height.w, 1.0)));
        } else {
            let ray_dir = normalize(-light.dir_cone.xy);
            if (cast_shadows) {
                let raw = trace_soft_shadow_2d(world_pos, ray_dir, max(light.pos_radius_falloff.z, 1.0), softness);
                shadow_vis = 1.0 - shadow_strength * (1.0 - raw);
            }
            light_vec = normalize(vec3<f32>(ray_dir.x, ray_dir.y, max(light.color_height.w, 0.05)));
        }

        let ndotl = max(dot(n, light_vec), 0.0);
        let contrib = light.color_height.rgb * (atten * shadow_vis);
        diffuse_sum += contrib * ndotl;

        if (ndotl > 0.0 && spec_intensity > 0.0) {
            let half_vec = normalize(light_vec + view_dir);
            let spec = pow(max(dot(n, half_vec), 0.0), spec_power) * spec_intensity;
            spec_sum += contrib * spec;
        }
    }

    let lit_rgb = albedo.rgb * diffuse_sum + spec_sum;
    return vec4<f32>(lit_rgb, albedo.a);
}
