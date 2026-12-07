struct GpuParticle {
    pos_age: vec4<f32>,
    vel_life: vec4<f32>,
    color: vec4<f32>,
    size_rot: vec4<f32>,
}

struct GpuSpawnCounter {
    spawned: atomic<u32>,
    alive_count: atomic<u32>,
    collision_hits: atomic<u32>,
    _pad: u32,
}

struct GpuCollider {
    a: vec4<f32>,
    b: vec4<f32>,
    rot: vec4<f32>, // inverse unit quaternion (x, y, z, w) rotating sim-space -> collider-local space
}

struct GpuEmitterParams {
    emitter_world_from_local: mat4x4<f32>,
    emitter_pos_dt: vec4<f32>,
    time_and_scales: vec4<f32>,
    counts: vec4<u32>,
    shape_params: vec4<f32>,
    init_life_speed: vec4<f32>,
    init_dir_size: vec4<f32>,
    init_size_rot: vec4<f32>,
    init_ang_drag: vec4<f32>,
    gravity_scroll: vec4<f32>,
    vortex_params: vec4<f32>,
    vortex_pull_coll: vec4<f32>,
    origin_shift: vec4<f32>,
    collider_meta: vec4<u32>,
    size_curve: array<vec4<f32>, 16>,
    vel_curve: array<vec4<f32>, 16>,
    color_curve: array<vec4<f32>, 64>,
}

@group(0) @binding(0) var<uniform> params: GpuEmitterParams;
@group(0) @binding(1) var<storage, read_write> particles: array<GpuParticle>;
@group(0) @binding(2) var<storage, read_write> counter: GpuSpawnCounter;
@group(0) @binding(3) var<storage, read> colliders: array<GpuCollider>;

const TAU: f32 = 6.28318530718;
const FLAG_LOCAL_SPACE: u32 = 1u;
const FLAG_IS_2D: u32 = 2u;
const FLAG_KILL_ON_HIT: u32 = 4u;
const FLAG_SHAPE_SHELL: u32 = 8u;
const FLAG_RESET_ALL: u32 = 16u;
const FLAG_COLLISIONS_ENABLED: u32 = 32u;

fn pcg_seed(state_in: u32) -> u32 {
    let shift = (state_in >> 28u) + 4u;
    let word = ((state_in >> shift) ^ state_in) * 277803737u;
    return (word >> 22u) ^ word;
}

fn rand01(state: ptr<function, u32>) -> f32 {
    let next_state = (*state) * 747796405u + 2891336453u;
    *state = next_state;
    let shift = (next_state >> 28u) + 4u;
    let word = ((next_state >> shift) ^ next_state) * 277803737u;
    let out = (word >> 22u) ^ word;
    return f32(out >> 8u) * (1.0 / 16777216.0);
}

fn read_curve64_elem(lut: array<vec4<f32>, 16>, idx: u32) -> f32 {
    let v = lut[idx >> 2u];
    let lane = idx & 3u;
    if (lane == 0u) {
        return v.x;
    } else if (lane == 1u) {
        return v.y;
    } else if (lane == 2u) {
        return v.z;
    }
    return v.w;
}

fn sample_curve64(lut: array<vec4<f32>, 16>, t_in: f32) -> f32 {
    let scaled = clamp(t_in, 0.0, 1.0) * 63.0;
    let i0 = min(u32(floor(scaled)), 63u);
    let i1 = min(i0 + 1u, 63u);
    let frac = scaled - f32(i0);
    let v0 = read_curve64_elem(lut, i0);
    let v1 = read_curve64_elem(lut, i1);
    return mix(v0, v1, frac);
}

fn sample_gradient64(t_in: f32) -> vec4<f32> {
    let scaled = clamp(t_in, 0.0, 1.0) * 63.0;
    let i0 = min(u32(floor(scaled)), 63u);
    let i1 = min(i0 + 1u, 63u);
    let frac = scaled - f32(i0);
    return mix(params.color_curve[i0], params.color_curve[i1], frac);
}

fn eval_curl_turbulence(pos: vec3<f32>, freq: f32, phase: f32) -> vec3<f32> {
    let p = pos * freq;
    let fx = sin(p.y * 1.3 + phase) * cos(p.z * 1.1 - phase * 0.7)
        + 0.5 * cos(p.y * 2.7 - phase * 1.3);
    let fy = sin(p.z * 1.3 + phase * 0.9) * cos(p.x * 1.1 + phase * 0.6)
        + 0.5 * cos(p.z * 2.5 + phase * 1.1);
    let fz = sin(p.x * 1.3 - phase * 0.8) * cos(p.y * 1.1 + phase)
        + 0.5 * cos(p.x * 2.9 - phase * 1.2);
    return vec3<f32>(fx, fy, fz);
}

fn safe_normalize(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let len = length(v);
    if (len > 1e-5) {
        return v / len;
    }
    return fallback;
}

fn quat_mul_vec(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

fn quat_conj(q: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(-q.xyz, q.w);
}

@compute @workgroup_size(64, 1, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    let capacity = params.counts.x;
    if (idx >= capacity) {
        return;
    }

    let flags = params.counts.w;
    let reset_all = (flags & FLAG_RESET_ALL) != 0u;
    let is_local = (flags & FLAG_LOCAL_SPACE) != 0u;
    let dt = params.emitter_pos_dt.w;
    let origin_shift = params.origin_shift.xyz;
    let has_shift = !is_local && dot(origin_shift, origin_shift) > 0.0;

    if (reset_all && dt <= 0.0) {
        particles[idx].pos_age = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        particles[idx].vel_life = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        particles[idx].color = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        particles[idx].size_rot = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        return;
    }

    if (dt <= 0.0) {
        if (has_shift) {
            var shifted = particles[idx];
            if (shifted.vel_life.w > 0.0 && shifted.pos_age.w < shifted.vel_life.w) {
                shifted.pos_age = vec4<f32>(shifted.pos_age.xyz - origin_shift, shifted.pos_age.w);
                particles[idx] = shifted;
            }
        }
        return;
    }

    let is_2d = (flags & FLAG_IS_2D) != 0u;
    let kill_on_hit = (flags & FLAG_KILL_ON_HIT) != 0u;
    let shape_shell = (flags & FLAG_SHAPE_SHELL) != 0u;
    let collisions_enabled = (flags & FLAG_COLLISIONS_ENABLED) != 0u;

    let origin = select(params.emitter_pos_dt.xyz, vec3<f32>(0.0, 0.0, 0.0), is_local);
    let total_time = params.time_and_scales.x;
    let speed_scale = params.time_and_scales.y;
    let size_scale = params.time_and_scales.z;

    var p = particles[idx];
    if (reset_all) {
        p.pos_age = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        p.vel_life = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        p.color = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        p.size_rot = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let alive = p.vel_life.w > 0.0 && p.pos_age.w < p.vel_life.w;
    if (alive && has_shift) {
        p.pos_age = vec4<f32>(p.pos_age.xyz - origin_shift, p.pos_age.w);
    }

    var rng = pcg_seed(params.counts.z + idx * 1664525u + 1013904223u);

    if (!alive) {
        let budget = params.counts.y;
        if (budget == 0u || atomicLoad(&counter.spawned) >= budget) {
            if (reset_all) {
                particles[idx] = p;
            }
            return;
        }
        let ticket = atomicAdd(&counter.spawned, 1u);
        if (ticket >= budget) {
            if (reset_all) {
                particles[idx] = p;
            }
            return;
        }

        let dir_base = safe_normalize(params.init_dir_size.xyz, vec3<f32>(0.0, 1.0, 0.0));
        let shape_kind = u32(params.shape_params.x + 0.5);
        var offset = vec3<f32>(0.0, 0.0, 0.0);
        var launch_dir = dir_base;

        if (shape_kind == 1u) {
            // Sphere
            let z = rand01(&rng) * 2.0 - 1.0;
            let phi = rand01(&rng) * TAU;
            let r_xy = sqrt(max(1.0 - z * z, 0.0));
            let unit = vec3<f32>(r_xy * cos(phi), r_xy * sin(phi), z);
            let rad = params.shape_params.y;
            let dist = select(rad * pow(rand01(&rng), 1.0 / 3.0), rad, shape_shell);
            offset = unit * dist;
            launch_dir = unit;
        } else if (shape_kind == 2u) {
            // Box
            offset = vec3<f32>(
                (rand01(&rng) * 2.0 - 1.0) * params.shape_params.y,
                (rand01(&rng) * 2.0 - 1.0) * params.shape_params.z,
                select((rand01(&rng) * 2.0 - 1.0) * params.shape_params.w, 0.0, is_2d),
            );
            launch_dir = dir_base;
        } else if (shape_kind == 3u) {
            // Cone
            let cone_angle = clamp(params.shape_params.z, 0.0, 1.56);
            let phi = rand01(&rng) * TAU;
            let cos_max = cos(cone_angle);
            let cos_theta = mix(cos_max, 1.0, rand01(&rng));
            let sin_theta = sqrt(max(1.0 - cos_theta * cos_theta, 0.0));
            let up = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(dir_base.y) < 0.99);
            let tangent = normalize(cross(up, dir_base));
            let bitangent = cross(dir_base, tangent);
            let disk_r = params.shape_params.y * sqrt(rand01(&rng));
            offset = (tangent * cos(phi) + bitangent * sin(phi)) * disk_r;
            launch_dir = normalize(
                tangent * (sin_theta * cos(phi))
                + bitangent * (sin_theta * sin(phi))
                + dir_base * cos_theta
            );
        } else if (shape_kind == 4u) {
            // Circle2D
            let phi = rand01(&rng) * TAU;
            let rad = params.shape_params.y;
            let r = select(rad * sqrt(rand01(&rng)), rad, shape_shell);
            launch_dir = vec3<f32>(cos(phi), sin(phi), 0.0);
            offset = launch_dir * r;
        }

        var spawn_pos = offset;
        if (!is_local) {
            spawn_pos = (params.emitter_world_from_local * vec4<f32>(offset, 1.0)).xyz;
            let rotated_dir = (params.emitter_world_from_local * vec4<f32>(launch_dir, 0.0)).xyz;
            launch_dir = safe_normalize(rotated_dir, dir_base);
        }

        if (is_2d) {
            spawn_pos.z = origin.z;
            launch_dir = safe_normalize(vec3<f32>(launch_dir.x, launch_dir.y, 0.0), vec3<f32>(0.0, 1.0, 0.0));
        }

        let life = max(mix(params.init_life_speed.x, params.init_life_speed.y, rand01(&rng)), 0.001);
        let speed = mix(params.init_life_speed.z, params.init_life_speed.w, rand01(&rng)) * speed_scale;
        let base_size = max(mix(params.init_dir_size.w, params.init_size_rot.x, rand01(&rng)) * size_scale, 0.001);
        let rot = mix(params.init_size_rot.y, params.init_size_rot.z, rand01(&rng));
        let ang_vel = mix(params.init_size_rot.w, params.init_ang_drag.x, rand01(&rng));

        p.pos_age = vec4<f32>(spawn_pos, 0.0);
        p.vel_life = vec4<f32>(launch_dir * speed, life);
        if (is_2d) {
            p.vel_life.z = 0.0;
        }
        let init_size = base_size * sample_curve64(params.size_curve, 0.0);
        p.size_rot = vec4<f32>(base_size, init_size, rot, ang_vel);
        p.color = sample_gradient64(0.0);
    }

    var pos = p.pos_age.xyz;
    var age = p.pos_age.w + dt;
    let lifetime = p.vel_life.w;

    if (age >= lifetime) {
        p.pos_age.w = age;
        p.vel_life.w = 0.0;
        particles[idx] = p;
        return;
    }

    let t = clamp(age / lifetime, 0.0, 1.0);
    let size_mul = sample_curve64(params.size_curve, t);
    let vel_mul = sample_curve64(params.vel_curve, t);
    let color = sample_gradient64(t);

    var vel = p.vel_life.xyz;
    // Gravity
    vel += params.gravity_scroll.xyz * dt;
    // Drag
    let drag = params.init_ang_drag.y;
    if (drag > 0.0) {
        vel *= max(0.0, 1.0 - drag * dt);
    }
    // Curl turbulence
    let turb_strength = params.init_ang_drag.z;
    if (abs(turb_strength) > 1e-6) {
        let turb = eval_curl_turbulence(
            pos,
            params.init_ang_drag.w,
            total_time * params.gravity_scroll.w,
        );
        vel += turb * (turb_strength * dt);
    }
    // Vortex
    let vortex_strength = params.vortex_params.w;
    let vortex_pull = params.vortex_pull_coll.x;
    if (abs(vortex_strength) > 1e-6 || abs(vortex_pull) > 1e-6) {
        let rel = pos - origin;
        let axis = safe_normalize(params.vortex_params.xyz, vec3<f32>(0.0, 1.0, 0.0));
        let radial = rel - axis * dot(rel, axis);
        let dist = length(radial);
        if (dist > 1e-4) {
            let radial_dir = radial / dist;
            let tangent = cross(axis, radial_dir);
            vel += (tangent * vortex_strength - radial_dir * vortex_pull) * dt;
        }
    }

    if (is_2d) {
        vel.z = 0.0;
    }

    pos += vel * (vel_mul * dt);
    if (is_2d) {
        pos.z = origin.z;
    }

    let cur_size = max(p.size_rot.x * size_mul, 0.0);
    let cur_rot = p.size_rot.z + p.size_rot.w * dt;

    // Collisions against analytical planes and synced scene colliders
    let num_colliders = params.collider_meta.x;
    if (collisions_enabled && num_colliders > 0u) {
        let radius = max(cur_size * 0.5, 0.001);
        let restitution = params.vortex_pull_coll.y;
        let friction = params.vortex_pull_coll.z;
        for (var ci = 0u; ci < num_colliders; ci = ci + 1u) {
            let col = colliders[ci];
            let kind = u32(col.b.x + 0.5);
            var hit = false;
            var hit_normal = vec3<f32>(0.0, 1.0, 0.0);
            var penetration = 0.0;

            if (kind == 0u) {
                // Plane: a = (nx, ny, nz, d)
                let dist = dot(pos, col.a.xyz) + col.a.w;
                if (dist < radius) {
                    hit = true;
                    hit_normal = col.a.xyz;
                    penetration = radius - dist;
                }
            } else if (kind == 1u) {
                // Sphere: a = (cx, cy, cz, radius)
                var delta = pos - col.a.xyz;
                if (is_2d) {
                    delta.z = 0.0;
                }
                let dist = length(delta);
                let min_d = col.a.w + radius;
                if (dist < min_d) {
                    hit = true;
                    hit_normal = safe_normalize(delta, vec3<f32>(0.0, 1.0, 0.0));
                    penetration = min_d - dist;
                }
            } else if (kind == 2u) {
                // Oriented Box: a = (cx, cy, cz, 0), b = (2.0, hx, hy, hz), rot = inv_quat
                let he = col.b.yzw;
                var delta_p = pos - col.a.xyz;
                if (is_2d) {
                    delta_p.z = 0.0;
                }
                var local_p = quat_mul_vec(col.rot, delta_p);
                if (is_2d) {
                    local_p.z = 0.0;
                }
                let clamped = clamp(local_p, -he, he);
                let diff = local_p - clamped;
                let dist = length(diff);
                if (dist < radius) {
                    hit = true;
                    var local_normal = vec3<f32>(0.0, 1.0, 0.0);
                    if (dist > 1e-5) {
                        local_normal = diff / dist;
                        penetration = radius - dist;
                    } else {
                        let pen = he - abs(local_p);
                        if (pen.x <= pen.y && (is_2d || pen.x <= pen.z)) {
                            local_normal = vec3<f32>(select(-1.0, 1.0, local_p.x >= 0.0), 0.0, 0.0);
                            penetration = pen.x + radius;
                        } else if (is_2d || pen.y <= pen.z) {
                            local_normal = vec3<f32>(0.0, select(-1.0, 1.0, local_p.y >= 0.0), 0.0);
                            penetration = pen.y + radius;
                        } else {
                            local_normal = vec3<f32>(0.0, 0.0, select(-1.0, 1.0, local_p.z >= 0.0));
                            penetration = pen.z + radius;
                        }
                    }
                    hit_normal = safe_normalize(
                        quat_mul_vec(quat_conj(col.rot), local_normal),
                        vec3<f32>(0.0, 1.0, 0.0),
                    );
                }
            }

            if (hit) {
                atomicAdd(&counter.collision_hits, 1u);
                if (kill_on_hit) {
                    p.pos_age = vec4<f32>(pos, age);
                    p.vel_life = vec4<f32>(vel, 0.0);
                    particles[idx] = p;
                    return;
                }
                pos += hit_normal * penetration;
                let vn = dot(vel, hit_normal);
                if (vn < 0.0) {
                    let v_normal = hit_normal * vn;
                    let v_tangent = vel - v_normal;
                    vel = v_tangent * (1.0 - friction) - v_normal * restitution;
                }
                if (is_2d) {
                    vel.z = 0.0;
                    pos.z = origin.z;
                }
            }
        }
    }

    p.pos_age = vec4<f32>(pos, age);
    p.vel_life = vec4<f32>(vel, lifetime);
    p.color = color;
    p.size_rot = vec4<f32>(p.size_rot.x, cur_size, cur_rot, p.size_rot.w);
    particles[idx] = p;
    atomicAdd(&counter.alive_count, 1u);
}
