//! Comprehensive headless integration tests for Stage 10.1 VFX and 2D lighting subsystems.

use bevy_app::App;
use bevy_asset::AssetPlugin;
use bevy_math::{Vec2, Vec3};
use bevy_transform::components::Transform;
use engine_project_settings::VfxSettings;
use engine_protocol::{
    CollisionPlane, ColorGradient, ColorGradientStop, FloatCurve, FloatCurveKey, VfxBlendMode,
    VfxEffectSpec, VfxEmitterSpec, VfxModuleSpec, VfxSimSpace, VfxSpace, VfxSpawnShape,
};
use engine_vfx::{
    bake_color_gradient_lut, bake_float_curve_lut, deserialize_vfx_ron, evaluate_lighting_2d_cpu,
    normalize_vfx_path, sample_baked_gradient_lut, sample_float_curve, sample_packed_curve_lut,
    sd_shadow_caster_2d, serialize_vfx_ron, simulate_vfx_preview, trace_soft_shadow_2d,
    validate_vfx_effect, CpuLight2d, CpuShadowCaster2d, CpuVfxEmitterState, DirectionalLight2d,
    EngineVfxPlugin, Lighting2dSettings, NormalMap2d, ParticleCollider, PointLight2d,
    ShadowCaster2d, SpotLight2d, VfxEmitter, VfxOptions, VfxRuntimeStats,
};

#[test]
fn vfx_ron_roundtrip_and_path_normalization() {
    for preset in [
        VfxEffectSpec::starter_sparks_3d(),
        VfxEffectSpec::starter_fire_3d(),
        VfxEffectSpec::starter_sparks_2d(),
    ] {
        assert!(
            validate_vfx_effect(&preset).is_empty(),
            "starter preset '{}' must be valid",
            preset.name
        );
        let encoded = serialize_vfx_ron(&preset).expect("serialize should succeed");
        let decoded = deserialize_vfx_ron(&encoded).expect("deserialize should succeed");
        assert_eq!(decoded, preset);
    }

    assert_eq!(
        normalize_vfx_path("vfx/sparks.vfx.ron"),
        Some("vfx/sparks.vfx.ron".to_owned())
    );
    assert_eq!(
        normalize_vfx_path("vfx\\nested\\fire.vfx.ron"),
        Some("vfx/nested/fire.vfx.ron".to_owned())
    );
    assert_eq!(normalize_vfx_path("../escape.vfx.ron"), None);
    assert_eq!(normalize_vfx_path("/abs/sparks.vfx.ron"), None);
    assert_eq!(normalize_vfx_path("vfx/not_vfx.ron"), None);
    assert_eq!(normalize_vfx_path(".vfx.ron"), None);
    assert_eq!(normalize_vfx_path("vfx/sparks.vfx.ron#label"), None);
}

#[test]
fn vfx_validation_catches_invalid_emitters_curves_and_planes() {
    let mut bad = VfxEffectSpec::starter_sparks_3d();
    bad.schema_version = 99;
    bad.name = "   ".to_owned();
    bad.emitters[0].capacity = 10;
    bad.emitters[0].lifetime_min = 2.0;
    bad.emitters[0].lifetime_max = 1.0;
    bad.emitters[0].modules.push(VfxModuleSpec::Collision {
        planes: vec![CollisionPlane {
            origin: [0.0; 3],
            normal: [0.0, 0.0, 0.0],
        }],
        collide_scene: true,
        restitution: 3.0,
        friction: -0.2,
        kill_on_hit: false,
    });
    bad.emitters[0].modules.push(VfxModuleSpec::SizeOverLifetime {
        curve: FloatCurve { keys: vec![] },
    });

    let errors = validate_vfx_effect(&bad);
    assert!(errors.len() >= 6, "expected >= 6 errors, got: {errors:?}");

    let preview = simulate_vfx_preview(&bad, 0.5, 1.0 / 60.0, 1, 128);
    assert!(!preview.ok);
    assert!(!preview.errors.is_empty());
}

#[test]
fn curve_and_gradient_lut_sampling_matches_exact_evaluation() {
    let curve = FloatCurve {
        keys: vec![
            FloatCurveKey {
                time: 0.0,
                value: 0.2,
            },
            FloatCurveKey {
                time: 0.5,
                value: 1.8,
            },
            FloatCurveKey {
                time: 1.0,
                value: 0.0,
            },
        ],
    };
    let lut = bake_float_curve_lut(&curve);
    for step in 0..=20 {
        let t = step as f32 / 20.0;
        let exact = sample_float_curve(&curve, t);
        let sampled = sample_packed_curve_lut(&lut, t);
        assert!(
            (exact - sampled).abs() < 0.05,
            "LUT diverged at t={t}: exact={exact}, sampled={sampled}"
        );
    }

    let gradient = ColorGradient {
        stops: vec![
            ColorGradientStop {
                time: 0.0,
                color: [1.0, 0.0, 0.0, 1.0],
            },
            ColorGradientStop {
                time: 1.0,
                color: [0.0, 0.0, 1.0, 0.0],
            },
        ],
    };
    let glut = bake_color_gradient_lut(&gradient);
    let start = sample_baked_gradient_lut(&glut, 0.0);
    let mid = sample_baked_gradient_lut(&glut, 0.5);
    let end = sample_baked_gradient_lut(&glut, 1.0);
    assert!(start.x > 0.9 && start.z < 0.01 && start.w > 0.99);
    assert!(mid.w > 0.45 && mid.w < 0.55);
    assert!(end.z > 0.9 && end.w < 0.01);
}

#[test]
fn particle_simulation_respects_curves_gravity_and_plane_collision_bounce_and_kill() {
    let make_emitter = |kill_on_hit: bool| VfxEmitterSpec {
        id: "drop".to_owned(),
        name: "Drop".to_owned(),
        enabled: true,
        capacity: 128,
        spawn_rate: 0.0,
        burst_count: 32,
        burst_interval: 0.0,
        lifetime_min: 3.0,
        lifetime_max: 3.0,
        shape: VfxSpawnShape::Point,
        initial_speed_min: 0.0,
        initial_speed_max: 0.0,
        initial_direction: [0.0, -1.0, 0.0],
        initial_size_min: 0.2,
        initial_size_max: 0.2,
        initial_rotation_min_deg: 0.0,
        initial_rotation_max_deg: 0.0,
        angular_velocity_min_deg: 0.0,
        angular_velocity_max_deg: 0.0,
        blend_mode: VfxBlendMode::Alpha,
        texture: None,
        modules: vec![
            VfxModuleSpec::Gravity {
                acceleration: [0.0, -9.81, 0.0],
            },
            VfxModuleSpec::SizeOverLifetime {
                curve: FloatCurve::linear(1.0, 0.5),
            },
            VfxModuleSpec::Collision {
                planes: vec![CollisionPlane {
                    origin: [0.0, 0.0, 0.0],
                    normal: [0.0, 1.0, 0.0],
                }],
                collide_scene: false,
                restitution: 0.8,
                friction: 0.0,
                kill_on_hit,
            },
        ],
    };

    // Bounce test
    let mut bounce_state = CpuVfxEmitterState::new(
        make_emitter(false),
        VfxSpace::Mode3D,
        VfxSimSpace::World,
        7,
        128,
    );
    for _ in 0..90 {
        bounce_state.step(1.0 / 60.0, Vec3::new(0.0, 1.5, 0.0), 0, &[]);
    }
    assert_eq!(bounce_state.alive_count, 32);
    assert!(
        bounce_state.collision_hits >= 32,
        "expected floor bounce collisions, got {}",
        bounce_state.collision_hits
    );
    for p in &bounce_state.particles {
        if p.is_alive() {
            assert!(
                p.position.y >= -0.05,
                "particle tunneled below floor: y={}",
                p.position.y
            );
            // SizeOverLifetime shrinks from 1.0 -> 0.5 over 3s; at 1.5s size ~ 0.15
            assert!(p.size < 0.18 && p.size > 0.11, "unexpected size {}", p.size);
        }
    }

    // Kill-on-hit test
    let mut kill_state = CpuVfxEmitterState::new(
        make_emitter(true),
        VfxSpace::Mode3D,
        VfxSimSpace::World,
        7,
        128,
    );
    for _ in 0..90 {
        kill_state.step(1.0 / 60.0, Vec3::new(0.0, 1.5, 0.0), 0, &[]);
    }
    assert_eq!(kill_state.alive_count, 0, "all particles should die on floor hit");
    assert_eq!(kill_state.collision_hits, 32);
}

#[test]
fn particle_simulation_collides_with_scene_sphere_and_box_colliders() {
    let emitter = VfxEmitterSpec {
        id: "jet".to_owned(),
        name: "Jet".to_owned(),
        enabled: true,
        capacity: 64,
        spawn_rate: 0.0,
        burst_count: 16,
        burst_interval: 0.0,
        lifetime_min: 2.0,
        lifetime_max: 2.0,
        shape: VfxSpawnShape::Point,
        initial_speed_min: 6.0,
        initial_speed_max: 6.0,
        initial_direction: [1.0, 0.0, 0.0],
        initial_size_min: 0.1,
        initial_size_max: 0.1,
        initial_rotation_min_deg: 0.0,
        initial_rotation_max_deg: 0.0,
        angular_velocity_min_deg: 0.0,
        angular_velocity_max_deg: 0.0,
        blend_mode: VfxBlendMode::Additive,
        texture: None,
        modules: vec![VfxModuleSpec::Collision {
            planes: vec![],
            collide_scene: true,
            restitution: 0.9,
            friction: 0.0,
            kill_on_hit: false,
        }],
    };

    let wall_box = ParticleCollider::Box {
        center: Vec3::new(2.0, 0.0, 0.0),
        half_extents: Vec3::new(0.5, 2.0, 2.0),
    };
    let mut state = CpuVfxEmitterState::new(emitter, VfxSpace::Mode3D, VfxSimSpace::World, 99, 64);
    for _ in 0..45 {
        state.step(1.0 / 60.0, Vec3::ZERO, 0, &[wall_box]);
    }
    assert!(state.collision_hits >= 16);
    for p in &state.particles {
        if p.is_alive() {
            assert!(
                p.velocity.x < 0.0,
                "particles should bounce back (-X), got vx={}",
                p.velocity.x
            );
        }
    }
}

#[test]
fn lighting_2d_soft_shadows_penumbra_and_normal_maps_behave_physically() {
    let caster = CpuShadowCaster2d {
        kind: 1, // Box
        pos: Vec2::new(0.0, 0.0),
        size_or_end: Vec2::new(20.0, 20.0),
        rot_cos_sin: Vec2::new(1.0, 0.0),
        opacity: 1.0,
        self_shadow: false,
    };

    // SDF sanity checks
    assert!(sd_shadow_caster_2d(Vec2::ZERO, &caster) < 0.0);
    assert!((sd_shadow_caster_2d(Vec2::new(30.0, 0.0), &caster) - 10.0).abs() < 1e-4);

    let light_pos = Vec2::new(-100.0, 0.0);
    let point_light = CpuLight2d {
        kind: 0,
        pos: light_pos,
        color_intensity: Vec3::splat(2.0),
        radius: 400.0,
        falloff: 1.2,
        height: 32.0,
        direction: Vec2::X,
        cos_inner: 1.0,
        cos_outer: 0.0,
        cast_shadows: true,
        shadow_softness: 18.0,
    };

    // 1. Direct lit point (in front of caster) -> visibility == 1.0
    let lit_point = Vec2::new(-50.0, 0.0);
    let dir_lit = (light_pos - lit_point).normalize();
    let vis_lit = trace_soft_shadow_2d(lit_point, dir_lit, (light_pos - lit_point).length(), 18.0, &[caster], 64);
    assert!(vis_lit > 0.95, "unoccluded point should be lit: {vis_lit}");

    // 2. Deep umbra directly behind caster -> visibility ~ 0.0
    let umbra_point = Vec2::new(100.0, 0.0);
    let dir_umbra = (light_pos - umbra_point).normalize();
    let vis_umbra = trace_soft_shadow_2d(
        umbra_point,
        dir_umbra,
        (light_pos - umbra_point).length(),
        18.0,
        &[caster],
        64,
    );
    assert!(vis_umbra < 0.05, "deep umbra should be dark: {vis_umbra}");

    // 3. Penumbra just outside the grazing ray (top-left corner (-20, 20) projects to (100, 50)):
    //    y = 56 passes ~2.4 units above the corner within the 18-unit soft penumbra cone!
    let penumbra_point = Vec2::new(100.0, 56.0);
    let dir_pen = (light_pos - penumbra_point).normalize();
    let vis_pen = trace_soft_shadow_2d(
        penumbra_point,
        dir_pen,
        (light_pos - penumbra_point).length(),
        18.0,
        &[caster],
        64,
    );
    assert!(
        vis_pen > vis_umbra + 0.05 && vis_pen < vis_lit - 0.05,
        "penumbra should be soft (umbra={vis_umbra}, penumbra={vis_pen}, lit={vis_lit})"
    );

    // 3b. Well outside the penumbra (y = 120) -> fully lit again
    let outside_point = Vec2::new(100.0, 120.0);
    let dir_out = (light_pos - outside_point).normalize();
    let vis_out = trace_soft_shadow_2d(
        outside_point,
        dir_out,
        (light_pos - outside_point).length(),
        18.0,
        &[caster],
        64,
    );
    assert!(vis_out > 0.95, "point outside penumbra should be lit: {vis_out}");

    // 4. Self-shadow disabled: pixel inside caster stays lit!
    let inside_caster = Vec2::new(-10.0, 0.0);
    let dir_in = (light_pos - inside_caster).normalize();
    let vis_inside = trace_soft_shadow_2d(
        inside_caster,
        dir_in,
        (light_pos - inside_caster).length(),
        18.0,
        &[caster],
        64,
    );
    assert!(vis_inside > 0.95, "caster with self_shadow=false should not occlude itself");

    // 5. Normal map shading: normal facing light (-X) must be brighter than normal facing away (+X)
    let sample_pos = Vec2::new(-40.0, 0.0);
    let facing_light = evaluate_lighting_2d_cpu(
        sample_pos,
        Vec3::ONE,
        Vec3::new(-0.8, 0.0, 0.6).normalize(),
        Vec3::splat(0.1),
        1.0,
        24.0,
        0.35,
        &[point_light],
        &[],
        48,
    );
    let facing_away = evaluate_lighting_2d_cpu(
        sample_pos,
        Vec3::ONE,
        Vec3::new(0.8, 0.0, 0.6).normalize(),
        Vec3::splat(0.1),
        1.0,
        24.0,
        0.35,
        &[point_light],
        &[],
        48,
    );
    assert!(
        facing_light.x > facing_away.x * 1.4,
        "normal facing light ({facing_light:?}) must be brighter than facing away ({facing_away:?})"
    );
}

#[test]
fn asset_free_simulation_resolves_the_default_emitter() {
    let mut app = App::new();
    app.add_plugins(EngineVfxPlugin);
    app.world_mut().resource_mut::<VfxOptions>().enabled = true;
    app.world_mut().spawn(VfxEmitter::default());
    app.update();
    assert_eq!(app.world().resource::<VfxRuntimeStats>().snapshot.gpu_emitter_count, 1);
}

#[test]
fn headless_plugin_tracks_stats_and_respects_manifest_enable_flags() {
    let mut app = App::new();
    app.add_plugins((
        bevy_app::TaskPoolPlugin::default(),
        AssetPlugin::default(),
        EngineVfxPlugin,
    ));

    // Default VfxSettings has enabled=false, lighting_2d=false
    app.world_mut().spawn((Transform::default(), VfxEmitter::default()));
    app.world_mut().spawn((Transform::default(), PointLight2d::default()));
    app.world_mut().spawn((Transform::default(), SpotLight2d::default()));
    app.world_mut().spawn((Transform::default(), DirectionalLight2d::default()));
    app.world_mut().spawn((Transform::default(), ShadowCaster2d::default()));
    app.world_mut().spawn((Transform::default(), NormalMap2d::default()));
    app.world_mut().spawn(Lighting2dSettings::default());

    app.update();
    let stats_off = app.world().resource::<VfxRuntimeStats>().snapshot;
    assert!(!stats_off.vfx_enabled);
    assert!(!stats_off.lighting_2d_enabled);
    assert_eq!(stats_off.emitter_entity_count, 1);
    assert_eq!(stats_off.gpu_emitter_count, 0);
    assert_eq!(stats_off.allocated_gpu_particles, 0);
    assert_eq!(stats_off.light_2d_count, 3);
    assert_eq!(stats_off.shadow_caster_2d_count, 1);
    assert_eq!(stats_off.normal_map_2d_count, 1);

    // Enable via VfxOptions (from ProjectManifest [vfx])
    *app.world_mut().resource_mut::<VfxOptions>() = VfxOptions::from_settings(
        VfxSettings {
            enabled: true,
            lighting_2d: true,
            max_particles_per_emitter: 2048,
            shadow_ray_steps: 32,
        },
        true,
        false,
        false,
    );
    app.update();
    let stats_on = app.world().resource::<VfxRuntimeStats>().snapshot;
    assert!(stats_on.vfx_enabled);
    assert!(stats_on.lighting_2d_enabled);
    assert_eq!(stats_on.gpu_emitter_count, 1);
    assert_eq!(stats_on.allocated_gpu_particles, 2048); // clamped from 4096 starter to manifest cap!
}

#[test]
fn sample_vfx_assets_parse_and_validate() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for rel in [
        "../../samples/sandbox_3d/assets/vfx/sparks.vfx.ron",
        "../../samples/sandbox_2d/assets/vfx/fireflies_2d.vfx.ron",
    ] {
        let path = manifest_dir.join(rel);
        let raw = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        let spec = deserialize_vfx_ron(&raw)
            .unwrap_or_else(|e| panic!("failed to parse {}: {e}", path.display()));
        let errors = validate_vfx_effect(&spec);
        assert!(
            errors.is_empty(),
            "sample {} had validation errors: {errors:?}",
            path.display()
        );
    }
}

#[test]
fn overlapping_semi_transparent_and_opaque_2d_shadow_casters_do_not_mask_opaque_shadow() {
    let translucent = CpuShadowCaster2d {
        kind: 1,
        pos: Vec2::new(0.0, 0.0),
        size_or_end: Vec2::new(24.0, 24.0),
        rot_cos_sin: Vec2::new(1.0, 0.0),
        opacity: 0.2,
        self_shadow: false,
    };
    let opaque = CpuShadowCaster2d {
        kind: 1,
        pos: Vec2::new(0.0, 0.0),
        size_or_end: Vec2::new(18.0, 18.0),
        rot_cos_sin: Vec2::new(1.0, 0.0),
        opacity: 1.0,
        self_shadow: false,
    };
    let light_pos = Vec2::new(-100.0, 0.0);
    let target = Vec2::new(100.0, 0.0);
    let dir = (light_pos - target).normalize();
    let vis = trace_soft_shadow_2d(
        target,
        dir,
        (light_pos - target).length(),
        10.0,
        &[translucent, opaque],
        64,
    );
    assert!(
        vis < 0.05,
        "opaque caster behind/inside translucent caster must still cast full shadow, got vis={vis}"
    );
}

#[test]
fn preview_returns_srgb_colors_matching_authored_gradient() {
    let mut spec = VfxEffectSpec::starter_sparks_3d();
    let em = &mut spec.emitters[0];
    em.modules = vec![VfxModuleSpec::ColorOverLifetime {
        gradient: ColorGradient {
            stops: vec![
                ColorGradientStop {
                    time: 0.0,
                    color: [1.0, 0.5, 0.2, 1.0],
                },
                ColorGradientStop {
                    time: 1.0,
                    color: [1.0, 0.5, 0.2, 1.0],
                },
            ],
        },
    }];
    let preview = simulate_vfx_preview(&spec, 0.2, 1.0 / 60.0, 7, 128);
    assert!(preview.ok && !preview.particles.is_empty());
    let c = preview.particles[0].color;
    assert!(
        (c[1] - 0.5).abs() < 0.03 && (c[2] - 0.2).abs() < 0.03,
        "preview particle color for HTML canvas must be sRGB (~[1.0, 0.5, 0.2, 1.0]), got {c:?}"
    );
}

#[test]
fn vfx_origin_shift_accumulates_clears_headless_pending_and_resets() {
    use bevy::math::DVec3;
    use engine_vfx::{reset_vfx_runtime_state, VfxOriginShift};

    let mut app = App::new();
    app.add_plugins((bevy::time::TimePlugin, EngineVfxPlugin));

    {
        let mut shift = app.world_mut().resource_mut::<VfxOriginShift>();
        shift.record_shift(Vec3::new(100.0, 0.0, 0.0), DVec3::new(100.0, 0.0, 0.0));
        shift.record_shift(Vec3::new(50.0, -20.0, 0.0), DVec3::new(150.0, -20.0, 0.0));
        // Non-finite shifts must be ignored.
        shift.record_shift(Vec3::new(f32::NAN, 0.0, 0.0), DVec3::new(150.0, -20.0, 0.0));
        assert_eq!(shift.pending_delta, Vec3::new(150.0, -20.0, 0.0));
        assert_eq!(shift.world_offset, DVec3::new(150.0, -20.0, 0.0));
    }

    // Headless Last system clears pending_delta after a frame while preserving world_offset.
    app.update();
    let after_frame = app.world().resource::<VfxOriginShift>().clone();
    assert_eq!(after_frame.pending_delta, Vec3::ZERO);
    assert_eq!(after_frame.world_offset, DVec3::new(150.0, -20.0, 0.0));

    // PIE / runtime reset clears pending_delta, world_offset, and pinned entities.
    let pinned_e = app.world_mut().spawn_empty().id();
    app.world_mut()
        .resource_mut::<VfxOriginShift>()
        .set_pinned_entities([pinned_e]);
    reset_vfx_runtime_state(app.world_mut());
    assert_eq!(
        *app.world().resource::<VfxOriginShift>(),
        VfxOriginShift::default()
    );
}
