//! Deterministic CPU reference simulation matching the GPU compute particle shader
//! and 2D lighting/soft-shadow math (used for editor previews, headless tests, and benchmarks).

use bevy_color::{ColorToComponents, LinearRgba, Srgba};
use bevy_math::{ops, Vec2, Vec3, Vec4};
use engine_protocol::{
    ColorGradient, FloatCurve, VfxEffectSpec, VfxEmitterSpec, VfxModuleSpec, VfxPreviewParticle,
    VfxPreviewResult, VfxSimSpace, VfxSpace, VfxSpawnShape,
};

use crate::{
    asset::validate_vfx_effect,
    curves::{
        bake_color_gradient_lut, bake_float_curve_lut, sample_baked_gradient_lut,
        sample_packed_curve_lut, CURVE_LUT_SAMPLES, CURVE_LUT_VEC4S,
    },
};

/// Analytical GPU-compatible collider primitive shared by CPU and GPU particle simulations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParticleCollider {
    /// Infinite plane defined by unit `normal` and `distance = -dot(normal, origin)`.
    Plane {
        /// Outward unit surface normal.
        normal: Vec3,
        /// Signed plane offset `d` such that `dot(p, normal) + d == 0` on the plane.
        d: f32,
    },
    /// Sphere (or 2D circle when `is_2d == true`) centered at `center` with `radius`.
    Sphere {
        /// World-space center.
        center: Vec3,
        /// Radius in world units.
        radius: f32,
    },
    /// Axis-aligned bounding box centered at `center` with `half_extents`.
    Box {
        /// World-space box center.
        center: Vec3,
        /// Half-size along `[x, y, z]`.
        half_extents: Vec3,
    },
}

/// Flattened, GPU-ready module summary extracted from a [`VfxEmitterSpec`].
#[derive(Debug, Clone)]
pub struct CompiledEmitterModules {
    /// Summed gravity acceleration.
    pub gravity: Vec3,
    /// Summed linear drag coefficient.
    pub drag: f32,
    /// Curl-like turbulence strength.
    pub turbulence_strength: f32,
    /// Spatial frequency of turbulence.
    pub turbulence_frequency: f32,
    /// Temporal scroll speed of turbulence.
    pub turbulence_scroll: f32,
    /// Normalized vortex axis.
    pub vortex_axis: Vec3,
    /// Tangential vortex swirl strength.
    pub vortex_strength: f32,
    /// Radial inward vortex pull strength.
    pub vortex_pull: f32,
    /// Baked 64-entry `SizeOverLifetime` LUT.
    pub size_curve: [Vec4; CURVE_LUT_VEC4S],
    /// Baked 64-entry `VelocityOverLifetime` LUT.
    pub velocity_curve: [Vec4; CURVE_LUT_VEC4S],
    /// Baked 64-entry linear RGBA `ColorOverLifetime` LUT.
    pub color_curve: [Vec4; CURVE_LUT_SAMPLES],
    /// Whether collision evaluation is enabled on this emitter.
    pub collision_enabled: bool,
    /// Whether scene `Collider3D` / `Collider2D` shapes should be merged into collisions.
    pub collide_scene: bool,
    /// Collision bounce restitution.
    pub restitution: f32,
    /// Collision tangential friction.
    pub friction: f32,
    /// Despawn particle immediately upon collision contact.
    pub kill_on_hit: bool,
    /// Effect-authored analytical collision planes.
    pub planes: Vec<ParticleCollider>,
}

impl CompiledEmitterModules {
    /// Compiles an emitter's ordered module stack into GPU-uniform parameters and baked LUTs.
    #[must_use]
    pub fn compile(emitter: &VfxEmitterSpec) -> Self {
        let mut gravity = Vec3::ZERO;
        let mut drag = 0.0f32;
        let mut turbulence_strength = 0.0f32;
        let mut turbulence_frequency = 1.0f32;
        let mut turbulence_scroll = 1.0f32;
        let mut vortex_axis = Vec3::Y;
        let mut vortex_strength = 0.0f32;
        let mut vortex_pull = 0.0f32;
        let mut size_curve = bake_float_curve_lut(&FloatCurve::constant(1.0));
        let mut velocity_curve = bake_float_curve_lut(&FloatCurve::constant(1.0));
        let mut color_curve = bake_color_gradient_lut(&ColorGradient {
            stops: vec![engine_protocol::ColorGradientStop {
                time: 0.0,
                color: [1.0, 1.0, 1.0, 1.0],
            }],
        });
        let mut collision_enabled = false;
        let mut collide_scene = false;
        let mut restitution = 0.5f32;
        let mut friction = 0.1f32;
        let mut kill_on_hit = false;
        let mut planes = Vec::new();

        for module in &emitter.modules {
            match module {
                VfxModuleSpec::Gravity { acceleration } => {
                    gravity += Vec3::from_array(*acceleration);
                }
                VfxModuleSpec::Drag { coefficient } => {
                    drag += coefficient.max(0.0);
                }
                VfxModuleSpec::Turbulence {
                    strength,
                    frequency,
                    scroll_speed,
                } => {
                    turbulence_strength += *strength;
                    turbulence_frequency = frequency.max(0.0001);
                    turbulence_scroll = *scroll_speed;
                }
                VfxModuleSpec::Vortex {
                    axis,
                    strength,
                    pull,
                } => {
                    let a = Vec3::from_array(*axis);
                    vortex_axis = a.try_normalize().unwrap_or(Vec3::Y);
                    vortex_strength += *strength;
                    vortex_pull += *pull;
                }
                VfxModuleSpec::SizeOverLifetime { curve } => {
                    size_curve = bake_float_curve_lut(curve);
                }
                VfxModuleSpec::VelocityOverLifetime { curve } => {
                    velocity_curve = bake_float_curve_lut(curve);
                }
                VfxModuleSpec::ColorOverLifetime { gradient } => {
                    color_curve = bake_color_gradient_lut(gradient);
                }
                VfxModuleSpec::Collision {
                    planes: spec_planes,
                    collide_scene: cs,
                    restitution: r,
                    friction: f,
                    kill_on_hit: k,
                } => {
                    collision_enabled = true;
                    collide_scene |= *cs;
                    restitution = r.clamp(0.0, 1.5);
                    friction = f.clamp(0.0, 1.0);
                    kill_on_hit |= *k;
                    for p in spec_planes {
                        if let Some(n) = Vec3::from_array(p.normal).try_normalize() {
                            let origin = Vec3::from_array(p.origin);
                            planes.push(ParticleCollider::Plane {
                                normal: n,
                                d: -n.dot(origin),
                            });
                        }
                    }
                }
            }
        }

        Self {
            gravity,
            drag,
            turbulence_strength,
            turbulence_frequency,
            turbulence_scroll,
            vortex_axis,
            vortex_strength,
            vortex_pull,
            size_curve,
            velocity_curve,
            color_curve,
            collision_enabled,
            collide_scene,
            restitution,
            friction,
            kill_on_hit,
            planes,
        }
    }
}

/// Single particle state mirroring `GpuParticle` in `particle_compute.wgsl`.
#[derive(Debug, Clone, Copy, Default)]
pub struct CpuParticle {
    /// Particle position.
    pub position: Vec3,
    /// Current age in seconds.
    pub age: f32,
    /// Current velocity.
    pub velocity: Vec3,
    /// Total lifetime in seconds (`<= 0.0` means dead slot).
    pub lifetime: f32,
    /// Current linear RGBA color.
    pub color: Vec4,
    /// Initial spawned base size.
    pub base_size: f32,
    /// Current effective size after `SizeOverLifetime`.
    pub size: f32,
    /// Current Z rotation in radians.
    pub rotation: f32,
    /// Angular velocity in radians/sec.
    pub angular_velocity: f32,
}

impl CpuParticle {
    /// Returns `true` when this slot holds a live particle.
    #[inline]
    #[must_use]
    pub fn is_alive(&self) -> bool {
        self.lifetime > 0.0 && self.age < self.lifetime
    }
}

/// Deterministic CPU reference emitter simulator mirroring `particle_compute.wgsl`.
#[derive(Debug, Clone)]
pub struct CpuVfxEmitterState {
    /// Emitter specification.
    pub spec: VfxEmitterSpec,
    /// Compiled module parameters and LUTs.
    pub compiled: CompiledEmitterModules,
    /// Dimensional space (`Mode3D` / `Mode2D`).
    pub space: VfxSpace,
    /// Simulation frame (`World` / `Local`).
    pub sim_space: VfxSimSpace,
    /// Particle slot pool.
    pub particles: Vec<CpuParticle>,
    /// Fractional spawn accumulator.
    pub spawn_accum: f32,
    /// Repeating burst timer.
    pub burst_timer: f32,
    /// Whether the initial burst has been emitted.
    pub initial_burst_fired: bool,
    /// Accumulated simulation time.
    pub elapsed: f32,
    /// Frame step counter used for deterministic PRNG seeding.
    pub step_index: u32,
    /// Base PRNG seed.
    pub seed: u32,
    /// Alive particle count after the latest step.
    pub alive_count: u32,
    /// Cumulative collision hits recorded.
    pub collision_hits: u32,
}

impl CpuVfxEmitterState {
    /// Allocates a new CPU reference simulator with `capacity.min(max_capacity)` particle slots.
    #[must_use]
    pub fn new(
        spec: VfxEmitterSpec,
        space: VfxSpace,
        sim_space: VfxSimSpace,
        seed: u32,
        max_capacity: u32,
    ) -> Self {
        let cap = spec.capacity.min(max_capacity).max(1) as usize;
        let compiled = CompiledEmitterModules::compile(&spec);
        Self {
            spec,
            compiled,
            space,
            sim_space,
            particles: vec![CpuParticle::default(); cap],
            spawn_accum: 0.0,
            burst_timer: 0.0,
            initial_burst_fired: false,
            elapsed: 0.0,
            step_index: 0,
            seed,
            alive_count: 0,
            collision_hits: 0,
        }
    }

    /// Advances simulation by `dt` seconds at `emitter_origin` with optional extra colliders.
    pub fn step(
        &mut self,
        dt: f32,
        emitter_origin: Vec3,
        extra_burst: u32,
        extra_colliders: &[ParticleCollider],
    ) {
        if !self.spec.enabled || dt <= 0.0 {
            return;
        }
        let dt = dt.min(0.1);
        self.elapsed += dt;
        self.step_index = self.step_index.wrapping_add(1);

        let mut spawn_budget = extra_burst;
        if !self.initial_burst_fired {
            self.initial_burst_fired = true;
            spawn_budget = spawn_budget.saturating_add(self.spec.burst_count);
        }
        if self.spec.burst_interval > 0.0 && self.spec.burst_count > 0 {
            self.burst_timer += dt;
            while self.burst_timer >= self.spec.burst_interval {
                self.burst_timer -= self.spec.burst_interval;
                spawn_budget = spawn_budget.saturating_add(self.spec.burst_count);
            }
        }
        self.spawn_accum += self.spec.spawn_rate.max(0.0) * dt;
        let whole = self.spawn_accum.floor() as u32;
        self.spawn_accum -= whole as f32;
        spawn_budget = spawn_budget.saturating_add(whole);

        let is_2d = self.space == VfxSpace::Mode2D;
        let local_origin = if self.sim_space == VfxSimSpace::Local {
            Vec3::ZERO
        } else {
            emitter_origin
        };
        let mut spawned = 0u32;
        let mut alive = 0u32;
        let mut hits = 0u32;

        let colliders_active = self.compiled.collision_enabled;

        for (idx, p) in self.particles.iter_mut().enumerate() {
            let mut rng = pcg_seed(
                self.seed
                    .wrapping_mul(747_796_405)
                    .wrapping_add(self.step_index.wrapping_mul(2_891_336_453))
                    .wrapping_add((idx as u32).wrapping_mul(1_664_525)),
            );

            if !p.is_alive() {
                if spawned < spawn_budget {
                    spawned += 1;
                    spawn_particle(p, &self.spec, &self.compiled, local_origin, is_2d, &mut rng);
                } else {
                    continue;
                }
            }

            p.age += dt;
            if p.age >= p.lifetime {
                p.lifetime = 0.0;
                continue;
            }

            let t = (p.age / p.lifetime).clamp(0.0, 1.0);
            let size_mul = sample_packed_curve_lut(&self.compiled.size_curve, t);
            let vel_mul = sample_packed_curve_lut(&self.compiled.velocity_curve, t);
            p.color = sample_baked_gradient_lut(&self.compiled.color_curve, t);
            p.size = (p.base_size * size_mul).max(0.0);

            // Forces: gravity, drag, curl turbulence, vortex
            p.velocity += self.compiled.gravity * dt;
            if self.compiled.drag > 0.0 {
                p.velocity *= (1.0 - self.compiled.drag * dt).max(0.0);
            }
            if self.compiled.turbulence_strength.abs() > 1e-6 {
                let turb = eval_curl_turbulence(
                    p.position,
                    self.compiled.turbulence_frequency,
                    self.elapsed * self.compiled.turbulence_scroll,
                );
                p.velocity += turb * (self.compiled.turbulence_strength * dt);
            }
            if self.compiled.vortex_strength.abs() > 1e-6 || self.compiled.vortex_pull.abs() > 1e-6
            {
                let rel = p.position - local_origin;
                let axis = self.compiled.vortex_axis;
                let radial = rel - axis * rel.dot(axis);
                let dist = radial.length();
                if dist > 1e-4 {
                    let radial_dir = radial / dist;
                    let tangent = axis.cross(radial_dir);
                    p.velocity += (tangent * self.compiled.vortex_strength
                        - radial_dir * self.compiled.vortex_pull)
                        * dt;
                }
            }

            if is_2d {
                p.velocity.z = 0.0;
            }

            p.position += p.velocity * (vel_mul * dt);
            p.rotation += p.angular_velocity * dt;
            if is_2d {
                p.position.z = local_origin.z;
            }

            if colliders_active {
                let radius = (p.size * 0.5).max(0.001);
                let mut hit_any = false;
                let all_colliders = self.compiled.planes.iter().chain(
                    if self.compiled.collide_scene {
                        extra_colliders.iter()
                    } else {
                        [].iter()
                    },
                );
                for &collider in all_colliders {
                    if resolve_particle_collision(
                        p,
                        collider,
                        radius,
                        self.compiled.restitution,
                        self.compiled.friction,
                        is_2d,
                    ) {
                        hit_any = true;
                        hits += 1;
                        if self.compiled.kill_on_hit {
                            p.lifetime = 0.0;
                            break;
                        }
                    }
                }
                if hit_any && self.compiled.kill_on_hit {
                    continue;
                }
            }

            alive += 1;
        }

        self.alive_count = alive;
        self.collision_hits = self.collision_hits.saturating_add(hits);
    }
}

fn spawn_particle(
    p: &mut CpuParticle,
    spec: &VfxEmitterSpec,
    compiled: &CompiledEmitterModules,
    origin: Vec3,
    is_2d: bool,
    rng: &mut u32,
) {
    let dir_base = Vec3::from_array(spec.initial_direction)
        .try_normalize()
        .unwrap_or(Vec3::Y);
    let (offset, mut launch_dir) = sample_spawn_shape(&spec.shape, dir_base, is_2d, rng);
    if is_2d {
        launch_dir.z = 0.0;
        launch_dir = launch_dir.try_normalize().unwrap_or(Vec3::Y);
    }
    let speed = lerp(spec.initial_speed_min, spec.initial_speed_max, rand01(rng));
    let life = lerp(spec.lifetime_min, spec.lifetime_max, rand01(rng)).max(0.001);
    let base_size = lerp(spec.initial_size_min, spec.initial_size_max, rand01(rng)).max(0.001);
    let rot = lerp(
        spec.initial_rotation_min_deg,
        spec.initial_rotation_max_deg,
        rand01(rng),
    )
    .to_radians();
    let ang_vel = lerp(
        spec.angular_velocity_min_deg,
        spec.angular_velocity_max_deg,
        rand01(rng),
    )
    .to_radians();

    p.position = origin + offset;
    if is_2d {
        p.position.z = origin.z;
    }
    p.velocity = launch_dir * speed;
    if is_2d {
        p.velocity.z = 0.0;
    }
    p.age = 0.0;
    p.lifetime = life;
    p.base_size = base_size;
    p.size = base_size * sample_packed_curve_lut(&compiled.size_curve, 0.0);
    p.color = sample_baked_gradient_lut(&compiled.color_curve, 0.0);
    p.rotation = rot;
    p.angular_velocity = ang_vel;
}

fn sample_spawn_shape(
    shape: &VfxSpawnShape,
    dir_base: Vec3,
    is_2d: bool,
    rng: &mut u32,
) -> (Vec3, Vec3) {
    match *shape {
        VfxSpawnShape::Point => (Vec3::ZERO, dir_base),
        VfxSpawnShape::Sphere { radius, shell_only } => {
            let z = rand01(rng) * 2.0 - 1.0;
            let phi = rand01(rng) * core::f32::consts::TAU;
            let r_xy = (1.0 - z * z).max(0.0).sqrt();
            let unit = Vec3::new(r_xy * ops::cos(phi), r_xy * ops::sin(phi), z);
            let dist = if shell_only {
                radius
            } else {
                radius * ops::cbrt(rand01(rng))
            };
            let mut offset = unit * dist;
            let mut dir = unit;
            if is_2d {
                offset.z = 0.0;
                dir.z = 0.0;
                dir = dir.try_normalize().unwrap_or(dir_base);
            }
            (offset, dir)
        }
        VfxSpawnShape::Box { half_extents } => {
            let he = Vec3::from_array(half_extents);
            let offset = Vec3::new(
                (rand01(rng) * 2.0 - 1.0) * he.x,
                (rand01(rng) * 2.0 - 1.0) * he.y,
                if is_2d {
                    0.0
                } else {
                    (rand01(rng) * 2.0 - 1.0) * he.z
                },
            );
            (offset, dir_base)
        }
        VfxSpawnShape::Cone { angle_deg, radius } => {
            let angle = angle_deg.clamp(0.0, 89.5).to_radians();
            let phi = rand01(rng) * core::f32::consts::TAU;
            let cos_max = ops::cos(angle);
            let cos_theta = lerp(cos_max, 1.0, rand01(rng));
            let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();

            let up = if dir_base.y.abs() < 0.99 {
                Vec3::Y
            } else {
                Vec3::X
            };
            let tangent = up.cross(dir_base).normalize();
            let bitangent = dir_base.cross(tangent);

            let disk_r = radius * rand01(rng).sqrt();
            let (sin_phi, cos_phi) = (ops::sin(phi), ops::cos(phi));
            let offset = (tangent * cos_phi + bitangent * sin_phi) * disk_r;
            let dir = (tangent * (sin_theta * cos_phi)
                + bitangent * (sin_theta * sin_phi)
                + dir_base * cos_theta)
                .normalize();
            (offset, dir)
        }
        VfxSpawnShape::Circle2D { radius, edge_only } => {
            let phi = rand01(rng) * core::f32::consts::TAU;
            let r = if edge_only {
                radius
            } else {
                radius * rand01(rng).sqrt()
            };
            let dir = Vec3::new(ops::cos(phi), ops::sin(phi), 0.0);
            (dir * r, dir)
        }
    }
}

/// Evaluates the smooth 3D trigonometric curl-like turbulence vector field matching WGSL.
#[inline]
#[must_use]
pub fn eval_curl_turbulence(pos: Vec3, freq: f32, phase: f32) -> Vec3 {
    let p = pos * freq;
    let fx = ops::sin(p.y * 1.3 + phase) * ops::cos(p.z * 1.1 - phase * 0.7)
        + 0.5 * ops::cos(p.y * 2.7 - phase * 1.3);
    let fy = ops::sin(p.z * 1.3 + phase * 0.9) * ops::cos(p.x * 1.1 + phase * 0.6)
        + 0.5 * ops::cos(p.z * 2.5 + phase * 1.1);
    let fz = ops::sin(p.x * 1.3 - phase * 0.8) * ops::cos(p.y * 1.1 + phase)
        + 0.5 * ops::cos(p.x * 2.9 - phase * 1.2);
    Vec3::new(fx, fy, fz)
}

fn resolve_particle_collision(
    p: &mut CpuParticle,
    collider: ParticleCollider,
    radius: f32,
    restitution: f32,
    friction: f32,
    is_2d: bool,
) -> bool {
    let hit = match collider {
        ParticleCollider::Plane { normal, d } => {
            let dist = p.position.dot(normal) + d;
            if dist < radius {
                Some((normal, radius - dist))
            } else {
                None
            }
        }
        ParticleCollider::Sphere { center, radius: sr } => {
            let mut delta = p.position - center;
            if is_2d {
                delta.z = 0.0;
            }
            let dist = delta.length();
            let min_dist = sr + radius;
            if dist < min_dist {
                let n = if dist > 1e-5 { delta / dist } else { Vec3::Y };
                Some((n, min_dist - dist))
            } else {
                None
            }
        }
        ParticleCollider::Box {
            center,
            half_extents,
        } => {
            let mut local = p.position - center;
            if is_2d {
                local.z = 0.0;
            }
            let clamped = local.clamp(-half_extents, half_extents);
            let diff = local - clamped;
            let dist = diff.length();
            if dist < radius {
                let n = if dist > 1e-5 {
                    diff / dist
                } else {
                    // Inside box: push out along shallowest axis
                    let pen = half_extents - local.abs();
                    if pen.x <= pen.y && (is_2d || pen.x <= pen.z) {
                        Vec3::new(if local.x >= 0.0 { 1.0 } else { -1.0 }, 0.0, 0.0)
                    } else if is_2d || pen.y <= pen.z {
                        Vec3::new(0.0, if local.y >= 0.0 { 1.0 } else { -1.0 }, 0.0)
                    } else {
                        Vec3::new(0.0, 0.0, if local.z >= 0.0 { 1.0 } else { -1.0 })
                    }
                };
                let penetration = if dist > 1e-5 {
                    radius - dist
                } else {
                    let pen = half_extents - local.abs();
                    pen.x.min(pen.y).min(if is_2d { f32::MAX } else { pen.z }) + radius
                };
                Some((n, penetration))
            } else {
                None
            }
        }
    };

    if let Some((normal, penetration)) = hit {
        p.position += normal * penetration;
        let vn = p.velocity.dot(normal);
        if vn < 0.0 {
            let v_normal = normal * vn;
            let v_tangent = p.velocity - v_normal;
            p.velocity = v_tangent * (1.0 - friction) - v_normal * restitution;
        }
        if is_2d {
            p.velocity.z = 0.0;
        }
        true
    } else {
        false
    }
}

/// Runs a deterministic CPU preview simulation of `spec` for the VFX Editor UI.
#[must_use]
pub fn simulate_vfx_preview(
    spec: &VfxEffectSpec,
    duration_secs: f32,
    dt_secs: f32,
    seed: u32,
    max_particles: usize,
) -> VfxPreviewResult {
    let errors = validate_vfx_effect(spec);
    if !errors.is_empty() {
        return VfxPreviewResult {
            ok: false,
            errors,
            simulated_secs: 0.0,
            alive_count: 0,
            collision_hits: 0,
            bounds_min: [0.0; 3],
            bounds_max: [0.0; 3],
            particles: Vec::new(),
        };
    }

    let duration = duration_secs.clamp(0.05, 5.0);
    let dt = dt_secs.clamp(1.0 / 240.0, 1.0 / 15.0);
    let steps = ((duration / dt).round() as usize).clamp(1, 600);
    let cap_limit = max_particles.clamp(64, 4096) as u32;

    let mut states: Vec<CpuVfxEmitterState> = spec
        .emitters
        .iter()
        .enumerate()
        .map(|(idx, em)| {
            CpuVfxEmitterState::new(
                em.clone(),
                spec.space,
                spec.sim_space,
                seed.wrapping_add((idx as u32).wrapping_mul(1013)),
                cap_limit,
            )
        })
        .collect();

    for _ in 0..steps {
        for state in &mut states {
            state.step(dt, Vec3::ZERO, 0, &[]);
        }
    }

    let mut total_alive = 0u32;
    let mut total_hits = 0u32;
    let mut bounds_min = Vec3::splat(f32::MAX);
    let mut bounds_max = Vec3::splat(f32::MIN);
    let mut particles = Vec::new();
    let sample_cap = max_particles.min(2048);

    for (emitter_idx, state) in states.iter().enumerate() {
        total_alive = total_alive.saturating_add(state.alive_count);
        total_hits = total_hits.saturating_add(state.collision_hits);
        for p in &state.particles {
            if !p.is_alive() {
                continue;
            }
            bounds_min = bounds_min.min(p.position);
            bounds_max = bounds_max.max(p.position);
            if particles.len() < sample_cap {
                let srgb: Srgba = LinearRgba::from_f32_array(p.color.to_array()).into();
                particles.push(VfxPreviewParticle {
                    position: p.position.to_array(),
                    velocity: p.velocity.to_array(),
                    color: srgb.to_f32_array(),
                    size: p.size,
                    age_ratio: (p.age / p.lifetime).clamp(0.0, 1.0),
                    emitter_index: emitter_idx as u32,
                });
            }
        }
    }

    if total_alive == 0 {
        bounds_min = Vec3::ZERO;
        bounds_max = Vec3::ZERO;
    }

    VfxPreviewResult {
        ok: true,
        errors: Vec::new(),
        simulated_secs: steps as f32 * dt,
        alive_count: total_alive,
        collision_hits: total_hits,
        bounds_min: bounds_min.to_array(),
        bounds_max: bounds_max.to_array(),
        particles,
    }
}

#[inline]
fn pcg_seed(state: u32) -> u32 {
    let word = ((state >> ((state >> 28).wrapping_add(4))) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

#[inline]
fn rand01(state: &mut u32) -> f32 {
    *state = state.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((*state >> ((*state >> 28).wrapping_add(4))) ^ *state).wrapping_mul(277_803_737);
    let out = (word >> 22) ^ word;
    (out >> 8) as f32 * (1.0 / 16_777_216.0)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

// ---------------------------------------------------------------------------
// 2D Lighting + Normal Map + Soft 2D Shadow SDF CPU Reference Evaluator
// ---------------------------------------------------------------------------

/// Analytical 2D shadow caster record mirrored on GPU (`GpuShadowCaster2d`) and CPU tests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CpuShadowCaster2d {
    /// `0` = Circle, `1` = Oriented Box, `2` = Segment.
    pub kind: u32,
    /// Center position `(x, y)` (or segment start for `kind == 2`).
    pub pos: Vec2,
    /// Half-extents `(hx, hy)` for Box, `(radius, 0)` for Circle, or segment end for Segment.
    pub size_or_end: Vec2,
    /// Rotation `(cos_theta, sin_theta)` for oriented boxes.
    pub rot_cos_sin: Vec2,
    /// Shadow opacity `0..=1`.
    pub opacity: f32,
    /// When `false`, pixels inside this caster skip self-occlusion.
    pub self_shadow: bool,
}

/// Analytical 2D light record mirrored on GPU (`GpuLight2d`) and CPU tests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CpuLight2d {
    /// `0` = Point, `1` = Spot, `2` = Directional.
    pub kind: u32,
    /// World XY position (unused for directional lights).
    pub pos: Vec2,
    /// Linear RGB color * intensity.
    pub color_intensity: Vec3,
    /// Maximum attenuation radius (or directional shadow distance).
    pub radius: f32,
    /// Falloff exponent.
    pub falloff: f32,
    /// Virtual Z height (or elevation for directional lights).
    pub height: f32,
    /// Unit 2D direction (for Spot and Directional lights).
    pub direction: Vec2,
    /// Cosine of inner spot cone half-angle.
    pub cos_inner: f32,
    /// Cosine of outer spot cone half-angle.
    pub cos_outer: f32,
    /// Whether this light casts shadows.
    pub cast_shadows: bool,
    /// Penumbra softness radius.
    pub shadow_softness: f32,
}

/// Evaluates the exact signed distance from 2D point `p` to `caster` (identical to `lighting_2d.wgsl`).
#[inline]
#[must_use]
pub fn sd_shadow_caster_2d(p: Vec2, caster: &CpuShadowCaster2d) -> f32 {
    match caster.kind {
        0 => (p - caster.pos).length() - caster.size_or_end.x,
        1 => {
            let d = p - caster.pos;
            let c = caster.rot_cos_sin.x;
            let s = caster.rot_cos_sin.y;
            let local = Vec2::new(d.x * c + d.y * s, -d.x * s + d.y * c);
            let q = local.abs() - caster.size_or_end;
            q.max(Vec2::ZERO).length() + q.x.max(q.y).min(0.0)
        }
        _ => {
            let pa = p - caster.pos;
            let ba = caster.size_or_end - caster.pos;
            let denom = ba.dot(ba).max(1e-6);
            let h = (pa.dot(ba) / denom).clamp(0.0, 1.0);
            (pa - ba * h).length() - 1.5
        }
    }
}

/// Evaluates soft-penumbra 2D shadow visibility in `[0.0, 1.0]` matching `lighting_2d.wgsl`.
#[must_use]
pub fn trace_soft_shadow_2d(
    origin: Vec2,
    ray_dir: Vec2,
    max_dist: f32,
    softness: f32,
    casters: &[CpuShadowCaster2d],
    max_steps: u32,
) -> f32 {
    if casters.is_empty() || max_dist <= 1e-3 {
        return 1.0;
    }
    let softness = softness.max(0.5);
    let min_step = (max_dist / (max_steps.max(8) as f32 * 2.0)).max(0.5);
    let mut t = 1.5f32;
    let mut visibility = 1.0f32;

    for _ in 0..max_steps.max(8) {
        if t >= max_dist {
            break;
        }
        let sample_p = origin + ray_dir * t;
        let mut min_dist = max_dist - t;
        let mut hit_opacity = 0.0f32;

        for caster in casters {
            let opacity = caster.opacity.clamp(0.0, 1.0);
            if opacity <= 0.001 {
                continue;
            }
            if !caster.self_shadow && sd_shadow_caster_2d(origin, caster) <= 0.0 {
                continue;
            }
            let d = sd_shadow_caster_2d(sample_p, caster);
            if d <= 0.0 {
                hit_opacity = hit_opacity.max(opacity);
                min_dist = 0.0;
                if hit_opacity >= 0.999 {
                    break;
                }
                continue;
            }
            let penumbra_radius = softness * (t / max_dist.max(1.0));
            let pen = (d / penumbra_radius.max(0.001)).clamp(0.0, 1.0);
            let smooth = pen * pen * (3.0 - 2.0 * pen);
            let caster_vis = (1.0 - opacity) + opacity * smooth;
            visibility = visibility.min(caster_vis);
            min_dist = min_dist.min(d);
        }

        if hit_opacity > 0.0 {
            visibility = visibility.min(1.0 - hit_opacity);
            if visibility <= 0.001 {
                return 0.0;
            }
        }
        t += min_dist.max(min_step);
    }

    visibility.clamp(0.0, 1.0)
}

/// Evaluates final lit linear RGB color at 2D world point `world_pos` with `albedo` and `world_normal`.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn evaluate_lighting_2d_cpu(
    world_pos: Vec2,
    albedo: Vec3,
    world_normal: Vec3,
    ambient: Vec3,
    shadow_strength: f32,
    specular_power: f32,
    specular_intensity: f32,
    lights: &[CpuLight2d],
    casters: &[CpuShadowCaster2d],
    shadow_steps: u32,
) -> Vec3 {
    let n = world_normal.try_normalize().unwrap_or(Vec3::Z);
    let view_dir = Vec3::Z;
    let mut diffuse_sum = ambient;
    let mut spec_sum = Vec3::ZERO;

    for light in lights {
        let (light_vec, atten, shadow_vis) = match light.kind {
            0 | 1 => {
                let delta = light.pos - world_pos;
                let dist = delta.length();
                if dist >= light.radius || light.radius <= 1e-4 {
                    continue;
                }
                let u = (dist / light.radius).clamp(0.0, 1.0);
                let w = 1.0 - u * u;
                let mut att = (w * w) / (1.0 + ops::powf(u, light.falloff.max(0.1)));
                let dir_2d = if dist > 1e-4 {
                    delta / dist
                } else {
                    Vec2::X
                };
                if light.kind == 1 && dist > 1e-4 {
                    let cos_a = (-dir_2d).dot(light.direction);
                    let denom = (light.cos_inner - light.cos_outer).max(1e-4);
                    let cone = ((cos_a - light.cos_outer) / denom).clamp(0.0, 1.0);
                    let cone_smooth = cone * cone * (3.0 - 2.0 * cone);
                    att *= cone_smooth;
                    if att <= 1e-5 {
                        continue;
                    }
                }
                let vis = if light.cast_shadows {
                    let raw = trace_soft_shadow_2d(
                        world_pos,
                        dir_2d,
                        dist,
                        light.shadow_softness,
                        casters,
                        shadow_steps,
                    );
                    1.0 - shadow_strength * (1.0 - raw)
                } else {
                    1.0
                };
                let lv = Vec3::new(delta.x, delta.y, light.height.max(1.0)).normalize();
                (lv, att, vis)
            }
            _ => {
                let ray_dir = (-light.direction).try_normalize().unwrap_or(Vec2::Y);
                let vis = if light.cast_shadows {
                    let raw = trace_soft_shadow_2d(
                        world_pos,
                        ray_dir,
                        light.radius.max(1.0),
                        light.shadow_softness,
                        casters,
                        shadow_steps,
                    );
                    1.0 - shadow_strength * (1.0 - raw)
                } else {
                    1.0
                };
                let lv = Vec3::new(ray_dir.x, ray_dir.y, light.height.max(0.05)).normalize();
                (lv, 1.0, vis)
            }
        };

        let ndotl = n.dot(light_vec).max(0.0);
        let contrib = light.color_intensity * (atten * shadow_vis);
        diffuse_sum += contrib * ndotl;

        if ndotl > 0.0 && specular_intensity > 0.0 {
            let half_vec = (light_vec + view_dir).normalize();
            let spec =
                ops::powf(n.dot(half_vec).max(0.0), specular_power.max(1.0)) * specular_intensity;
            spec_sum += contrib * spec;
        }
    }

    albedo * diffuse_sum + spec_sum
}
