//! Dedicated Stage 10.1 performance benchmark:
//! - High-particle-count simulation throughput (up to 100,000+ particles with forces, LUT curves, and collisions)
//! - 64-sample curve/gradient LUT baking throughput
//! - 2D lighting + normal-map + soft-penumbra 2D shadow raymarching throughput

use std::time::Instant;

use bevy_math::{ops, Vec2, Vec3};
use engine_protocol::{
    CollisionPlane, ColorGradient, FloatCurve, VfxEffectSpec, VfxModuleSpec, VfxSimSpace, VfxSpace,
};
use engine_vfx::{
    bake_color_gradient_lut, bake_float_curve_lut, evaluate_lighting_2d_cpu, CpuLight2d,
    CpuShadowCaster2d, CpuVfxEmitterState, ParticleCollider,
};

fn main() {
    println!("=== Bevy9 Stage 10.1 VFX & 2D Lighting Performance Benchmark ===");

    // 1. Particle simulation scaling benchmark (10k, 50k, 100k particles)
    for &particle_count in &[10_000u32, 50_000, 100_000] {
        let mut spec = VfxEffectSpec::starter_sparks_3d();
        let em = &mut spec.emitters[0];
        em.capacity = particle_count;
        em.burst_count = particle_count;
        em.spawn_rate = 0.0;
        em.lifetime_min = 5.0;
        em.lifetime_max = 10.0;

        let mut state = CpuVfxEmitterState::new(
            em.clone(),
            VfxSpace::Mode3D,
            VfxSimSpace::World,
            42,
            particle_count,
        );
        let extra_colliders = [
            ParticleCollider::Sphere {
                center: Vec3::new(0.0, 1.5, 0.0),
                radius: 0.5,
            },
            ParticleCollider::Box {
                center: Vec3::new(2.0, 0.5, 0.0),
                half_extents: Vec3::splat(0.5),
            },
        ];

        // Warmup step spawns all `particle_count` particles.
        state.step(1.0 / 60.0, Vec3::new(0.0, 2.0, 0.0), 0, &extra_colliders);
        assert_eq!(state.alive_count, particle_count);

        let frames = 10;
        let t0 = Instant::now();
        for _ in 0..frames {
            state.step(1.0 / 60.0, Vec3::new(0.0, 2.0, 0.0), 0, &extra_colliders);
        }
        let elapsed = t0.elapsed();
        let ms_per_frame = elapsed.as_secs_f64() * 1000.0 / f64::from(frames);
        let m_particles_per_sec =
            (f64::from(particle_count) * f64::from(frames)) / elapsed.as_secs_f64() / 1_000_000.0;
        println!(
            "Particles (CPU ref) {:>7} alive: {:>7.2} ms/frame | {:>6.2} M particles/sec | hits={}",
            state.alive_count, ms_per_frame, m_particles_per_sec, state.collision_hits
        );
    }

    // 2. Curve + Gradient 64-entry LUT baking benchmark
    let curve = FloatCurve::linear(0.1, 2.0);
    let gradient = ColorGradient::default();
    let lut_iters = 50_000u32;
    let t0 = Instant::now();
    let mut acc = 0.0f32;
    for _ in 0..lut_iters {
        let s = bake_float_curve_lut(&curve);
        let c = bake_color_gradient_lut(&gradient);
        acc += s[0].x + c[63].w;
    }
    let lut_ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "Curve+Gradient 64-LUT bake x{lut_iters}: {lut_ms:.2} ms ({:.2} ns/bake, checksum={acc:.1})",
        lut_ms * 1_000_000.0 / f64::from(lut_iters)
    );

    // 3. 2D Lighting + Normal Map + Soft 2D Shadow SDF Raymarching benchmark
    let lights = vec![
        CpuLight2d {
            kind: 0,
            pos: Vec2::new(-120.0, 80.0),
            color_intensity: Vec3::new(1.5, 1.2, 0.9),
            radius: 400.0,
            falloff: 1.5,
            height: 48.0,
            direction: Vec2::X,
            cos_inner: 1.0,
            cos_outer: 0.0,
            cast_shadows: true,
            shadow_softness: 14.0,
        },
        CpuLight2d {
            kind: 1,
            pos: Vec2::new(160.0, 120.0),
            color_intensity: Vec3::new(0.8, 1.1, 1.6),
            radius: 460.0,
            falloff: 1.2,
            height: 56.0,
            direction: Vec2::new(-0.7, -0.7).normalize(),
            cos_inner: ops::cos(20.0f32.to_radians()),
            cos_outer: ops::cos(42.0f32.to_radians()),
            cast_shadows: true,
            shadow_softness: 10.0,
        },
        CpuLight2d {
            kind: 2,
            pos: Vec2::ZERO,
            color_intensity: Vec3::new(0.5, 0.55, 0.7),
            radius: 420.0,
            falloff: 1.0,
            height: 0.55,
            direction: Vec2::new(0.6, -0.8).normalize(),
            cos_inner: 1.0,
            cos_outer: 0.0,
            cast_shadows: true,
            shadow_softness: 12.0,
        },
    ];
    let casters = vec![
        CpuShadowCaster2d {
            kind: 1,
            pos: Vec2::new(-20.0, 20.0),
            size_or_end: Vec2::new(32.0, 24.0),
            rot_cos_sin: Vec2::new(1.0, 0.0),
            opacity: 1.0,
            self_shadow: false,
        },
        CpuShadowCaster2d {
            kind: 0,
            pos: Vec2::new(75.0, -30.0),
            size_or_end: Vec2::new(28.0, 0.0),
            rot_cos_sin: Vec2::new(1.0, 0.0),
            opacity: 1.0,
            self_shadow: false,
        },
        CpuShadowCaster2d {
            kind: 2,
            pos: Vec2::new(-90.0, -70.0),
            size_or_end: Vec2::new(40.0, -90.0),
            rot_cos_sin: Vec2::new(1.0, 0.0),
            opacity: 0.9,
            self_shadow: false,
        },
    ];

    let grid = 128u32;
    let total_pixels = grid * grid;
    let t0 = Instant::now();
    let mut rgb_sum = Vec3::ZERO;
    for y in 0..grid {
        for x in 0..grid {
            let p = Vec2::new(
                (x as f32 / grid as f32) * 512.0 - 256.0,
                (y as f32 / grid as f32) * 512.0 - 256.0,
            );
            let n = Vec3::new(0.2, 0.15, 0.96).normalize();
            rgb_sum += evaluate_lighting_2d_cpu(
                p,
                Vec3::splat(0.8),
                n,
                Vec3::new(0.05, 0.06, 0.09),
                0.92,
                24.0,
                0.35,
                &lights,
                &casters,
                48,
            );
        }
    }
    let light_ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "2D Lighting+SoftShadows (3 lights, 3 casters, 48 steps) {grid}x{grid} ({total_pixels} px): {light_ms:.2} ms | {:.2} Mpx/s | sum={:.1}",
        f64::from(total_pixels) / (light_ms / 1000.0) / 1_000_000.0,
        rgb_sum.x + rgb_sum.y + rgb_sum.z
    );

    // Ensure collision plane module stays referenced in bench
    let _ = VfxModuleSpec::Collision {
        planes: vec![CollisionPlane::default()],
        collide_scene: false,
        restitution: 0.5,
        friction: 0.1,
        kill_on_hit: false,
    };
}
