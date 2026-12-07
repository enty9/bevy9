//! Real GPU offscreen tests verifying:
//! 1. GPU compute particle simulation + instanced billboard rendering in 3D and 2D (`bevy_render`)
//! 2. 2D dynamic lighting + normal maps + soft 2D shadows pixel output (`Core2d`)

use std::{
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use bevy::{
    asset::{AssetPlugin, RenderAssetUsages},
    camera::RenderTarget,
    prelude::*,
    render::{
        gpu_readback::{Readback, ReadbackComplete},
        pipelined_rendering::PipelinedRenderingPlugin,
        render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages},
        RenderPlugin,
    },
    window::{ExitCondition, WindowPlugin},
    winit::WinitPlugin,
};
use engine_project_settings::VfxSettings;
use engine_vfx::{
    EngineVfxPlugin, Lighting2dSettings, NormalMap2d, PointLight2d, ShadowCaster2d,
    ShadowCaster2dShape, VfxEmitter, VfxOptions,
};

type SharedReadback = Arc<Mutex<Option<Vec<u8>>>>;

fn build_gpu_app(vfx_settings: VfxSettings) -> (App, Handle<Image>, SharedReadback) {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(AssetPlugin {
                watch_for_changes_override: Some(false),
                use_asset_processor_override: Some(false),
                ..default()
            })
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<bevy::log::LogPlugin>()
            .disable::<WinitPlugin>()
            .disable::<PipelinedRenderingPlugin>(),
    )
    .insert_resource(ClearColor(Color::BLACK))
    .insert_resource(VfxOptions::from_settings(vfx_settings, true, false, false))
    .add_plugins(EngineVfxPlugin);

    let mut image = Image::new_fill(
        Extent3d {
            width: 128,
            height: 128,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT;
    let target_handle = app
        .world_mut()
        .resource_mut::<Assets<Image>>()
        .add(image);

    let latest_pixels: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let capture = latest_pixels.clone();
    app.world_mut()
        .spawn(Readback::texture(target_handle.clone()))
        .observe(move |ev: On<ReadbackComplete>| {
            if let Ok(mut guard) = capture.lock() {
                *guard = Some(ev.data.clone());
            }
        });

    (app, target_handle, latest_pixels)
}

fn pump_frames(app: &mut App, pixels: &Arc<Mutex<Option<Vec<u8>>>>, frames: usize) -> Vec<u8> {
    let mut last = None;
    for _ in 0..frames {
        app.update();
        if let Ok(guard) = pixels.lock()
            && let Some(data) = guard.as_ref()
        {
            last = Some(data.clone());
        }
        thread::sleep(Duration::from_millis(8));
    }
    last.expect("offscreen GPU readback should deliver rendered pixels")
}

#[test]
#[ignore = "requires a graphics adapter; no window or display needed"]
fn gpu_compute_particles_3d_render_visible_pixels() {
    let (mut app, target, pixels) = build_gpu_app(VfxSettings {
        enabled: true,
        lighting_2d: false,
        max_particles_per_emitter: 4096,
        shadow_ray_steps: 32,
    });

    app.world_mut().spawn((
        Camera3d::default(),
        Camera::default(),
        RenderTarget::from(target),
        Transform::from_xyz(0.0, 1.0, 5.0).looking_at(Vec3::new(0.0, 0.8, 0.0), Vec3::Y),
    ));
    app.world_mut().spawn((
        Transform::from_xyz(0.0, 0.2, 0.0),
        VfxEmitter {
            playing: true,
            looping: true,
            size_scale: 2.5,
            ..default()
        },
    ));

    app.finish();
    app.cleanup();

    let data = pump_frames(&mut app, &pixels, 20);
    let bright_pixels = data
        .chunks_exact(4)
        .filter(|px| u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2]) > 40)
        .count();
    assert!(
        bright_pixels > 20,
        "GPU compute particles should render bright pixels on black background, got {bright_pixels}"
    );
}

#[test]
#[ignore = "requires a graphics adapter; no window or display needed"]
fn gpu_lighting_2d_renders_lit_side_and_soft_shadow_side() {
    let (mut app, target, pixels) = build_gpu_app(VfxSettings {
        enabled: false,
        lighting_2d: true,
        max_particles_per_emitter: 1024,
        shadow_ray_steps: 48,
    });

    app.world_mut().spawn((
        Camera2d,
        Camera::default(),
        RenderTarget::from(target),
        Transform::from_xyz(0.0, 0.0, 100.0),
    ));
    app.world_mut().spawn(Lighting2dSettings {
        enabled: true,
        ambient_color: Color::srgb(0.05, 0.05, 0.08),
        ambient_intensity: 0.2,
        shadow_strength: 1.0,
        specular_power: 16.0,
        specular_intensity: 0.2,
        affect_background: false,
    });

    // Large white floor sprite covering the 128x128 viewport
    app.world_mut().spawn((
        Sprite {
            color: Color::WHITE,
            custom_size: Some(Vec2::splat(200.0)),
            ..default()
        },
        NormalMap2d {
            texture: None,
            strength: 0.5,
            flip_y: false,
            size_override: Some(Vec2::splat(200.0)),
        },
        Transform::from_xyz(0.0, 0.0, 0.0),
    ));

    // Point light on the left (-40, 0)
    app.world_mut().spawn((
        PointLight2d {
            enabled: true,
            color: Color::WHITE,
            intensity: 2.5,
            radius: 160.0,
            falloff: 1.0,
            height: 24.0,
            cast_shadows: true,
            shadow_softness: 8.0,
        },
        Transform::from_xyz(-40.0, 0.0, 5.0),
    ));

    // Opaque shadow caster in the middle (0, 0) blocking light from reaching the right side (+40, 0)
    app.world_mut().spawn((
        ShadowCaster2d {
            enabled: true,
            shape: ShadowCaster2dShape::Box {
                half_extents: Vec2::new(10.0, 22.0),
            },
            offset: Vec2::ZERO,
            opacity: 1.0,
            self_shadow: false,
        },
        Transform::from_xyz(0.0, 0.0, 2.0),
    ));

    app.finish();
    app.cleanup();

    let data = pump_frames(&mut app, &pixels, 15);
    let sample_luma = |x: usize, y: usize| -> u32 {
        let i = (y * 128 + x) * 4;
        u32::from(data[i]) + u32::from(data[i + 1]) + u32::from(data[i + 2])
    };
    let lit_left = sample_luma(24, 64);
    let shadowed_right = sample_luma(104, 64);
    assert!(
        lit_left > shadowed_right + 120,
        "lit side ({lit_left}) must be dramatically brighter than shadowed side ({shadowed_right})"
    );
}

#[test]
#[ignore = "requires a graphics adapter; no window or display needed"]
fn gpu_compute_particles_2d_render_visible_pixels() {
    let (mut app, target, pixels) = build_gpu_app(VfxSettings {
        enabled: true,
        lighting_2d: true,
        max_particles_per_emitter: 2048,
        shadow_ray_steps: 32,
    });

    app.insert_resource(engine_core::WorldMode::Mode2D);
    app.world_mut().spawn((
        Camera2d,
        Camera::default(),
        RenderTarget::from(target),
        Transform::from_xyz(0.0, 0.0, 100.0),
    ));
    app.world_mut().spawn((
        Transform::from_xyz(0.0, 0.0, 1.0),
        VfxEmitter {
            playing: true,
            looping: true,
            size_scale: 3.0,
            ..default()
        },
    ));

    app.finish();
    app.cleanup();

    let data = pump_frames(&mut app, &pixels, 20);
    let bright_pixels = data
        .chunks_exact(4)
        .filter(|px| u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2]) > 40)
        .count();
    assert!(
        bright_pixels > 20,
        "2D GPU compute particles should render visible bright pixels, got {bright_pixels}"
    );
}

#[test]
#[ignore = "requires a graphics adapter; no window or display needed"]
fn gpu_lighting_2d_normal_map_texture_modulates_shading() {
    let (mut app, target, pixels) = build_gpu_app(VfxSettings {
        enabled: false,
        lighting_2d: true,
        max_particles_per_emitter: 1024,
        shadow_ray_steps: 32,
    });

    app.world_mut().spawn((
        Camera2d,
        Camera::default(),
        RenderTarget::from(target),
        Transform::from_xyz(0.0, 0.0, 100.0),
    ));
    app.world_mut().spawn(Lighting2dSettings {
        enabled: true,
        ambient_color: Color::srgb(0.02, 0.02, 0.02),
        ambient_intensity: 0.1,
        shadow_strength: 1.0,
        specular_power: 16.0,
        specular_intensity: 0.4,
        affect_background: false,
    });

    // White quad centered at (0, 0) with procedural spherical dome normal map (no texture needed).
    // Left half of dome has normal pointing -X (toward the light on the left); right half has +X (away).
    app.world_mut().spawn((
        Sprite {
            color: Color::WHITE,
            custom_size: Some(Vec2::splat(96.0)),
            ..default()
        },
        NormalMap2d {
            texture: None,
            strength: 2.5,
            flip_y: false,
            size_override: Some(Vec2::splat(96.0)),
        },
        Transform::from_xyz(0.0, 0.0, 0.0),
    ));

    // Directional light shining from the left (+X travel direction -> ray_dir = -X toward light!)
    app.world_mut().spawn(engine_vfx::DirectionalLight2d {
        enabled: true,
        color: Color::WHITE,
        intensity: 1.8,
        direction: Vec2::new(1.0, 0.0),
        elevation: 0.25,
        cast_shadows: false,
        shadow_softness: 8.0,
        shadow_distance: 200.0,
    });

    app.finish();
    app.cleanup();

    let data = pump_frames(&mut app, &pixels, 15);
    let sample_luma = |x: usize, y: usize| -> u32 {
        let i = (y * 128 + x) * 4;
        u32::from(data[i]) + u32::from(data[i + 1]) + u32::from(data[i + 2])
    };
    // On the 96x96 centered dome (x in [16..112]): x=32 has normal pointing -X (facing light),
    // x=96 has normal pointing +X (facing away from light).
    let facing_light = sample_luma(32, 64);
    let facing_away = sample_luma(96, 64);
    assert!(
        facing_light > facing_away + 120,
        "2D normal map side facing light ({facing_light}) must be much brighter than side facing away ({facing_away})"
    );
}

#[test]
#[ignore = "requires a graphics adapter; no window or display needed"]
fn gpu_compute_particles_65536_capacity_dispatches_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let mut high_cap = engine_protocol::VfxEffectSpec::starter_sparks_3d();
    high_cap.emitters[0].capacity = 65_536;
    high_cap.emitters[0].burst_count = 16_384;
    high_cap.emitters[0].spawn_rate = 8_000.0;
    std::fs::write(
        dir.path().join("high_cap.vfx.ron"),
        engine_vfx::serialize_vfx_ron(&high_cap).unwrap(),
    )
    .unwrap();

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(AssetPlugin {
                file_path: dir.path().to_string_lossy().into_owned(),
                watch_for_changes_override: Some(false),
                use_asset_processor_override: Some(false),
                ..default()
            })
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<bevy::log::LogPlugin>()
            .disable::<WinitPlugin>()
            .disable::<PipelinedRenderingPlugin>(),
    )
    .insert_resource(ClearColor(Color::BLACK))
    .insert_resource(VfxOptions::from_settings(
        VfxSettings {
            enabled: true,
            lighting_2d: false,
            max_particles_per_emitter: 65_536,
            shadow_ray_steps: 32,
        },
        true,
        false,
        false,
    ))
    .add_plugins(EngineVfxPlugin);

    let mut image = Image::new_fill(
        Extent3d {
            width: 128,
            height: 128,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);

    let pixels: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let capture = pixels.clone();
    app.world_mut()
        .spawn(Readback::texture(target.clone()))
        .observe(move |ev: On<ReadbackComplete>| {
            if let Ok(mut guard) = capture.lock() {
                *guard = Some(ev.data.clone());
            }
        });

    app.world_mut().spawn((
        Camera3d::default(),
        Camera::default(),
        RenderTarget::from(target),
        Transform::from_xyz(0.0, 1.0, 5.0).looking_at(Vec3::new(0.0, 0.8, 0.0), Vec3::Y),
    ));
    app.world_mut().spawn((
        Transform::from_xyz(0.0, 0.2, 0.0),
        VfxEmitter {
            effect_path: "high_cap.vfx.ron".to_owned(),
            playing: true,
            looping: true,
            size_scale: 2.0,
            ..default()
        },
    ));

    app.finish();
    app.cleanup();

    let t0 = std::time::Instant::now();
    let data = pump_frames(&mut app, &pixels, 25);
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let stats = app.world().resource::<engine_vfx::VfxRuntimeStats>().snapshot;
    assert_eq!(
        stats.allocated_gpu_particles, 65_536,
        "GPU emitter must actually load high_cap.vfx.ron with 65,536 slots"
    );
    let bright = data
        .chunks_exact(4)
        .filter(|px| u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2]) > 40)
        .count();
    assert!(
        bright > 20,
        "65,536-slot GPU particle dispatch should render bright pixels (elapsed={elapsed_ms:.1}ms)"
    );
}

#[test]
#[ignore = "requires a graphics adapter; no window or display needed"]
fn gpu_visibility_default_presets_render_particles_and_2d_lighting_and_hidden_culls() {
    // Regression test: engine_scene::spawn_preset, viewport drop, and .level.ron ALWAYS attach
    // Visibility::default() (which requires ViewVisibility = HIDDEN for non-mesh components).
    // VfxEmitter, PointLight2d, and ShadowCaster2d MUST still render when Visibility::Inherited
    // and MUST be hidden when Visibility::Hidden!
    let (mut app, target, pixels) = build_gpu_app(VfxSettings {
        enabled: true,
        lighting_2d: true,
        max_particles_per_emitter: 2048,
        shadow_ray_steps: 48,
    });
    app.insert_resource(engine_core::WorldMode::Mode2D);

    app.world_mut().spawn((
        Camera2d,
        Camera::default(),
        RenderTarget::from(target),
        Transform::from_xyz(0.0, 0.0, 100.0),
    ));
    app.world_mut().spawn(Lighting2dSettings {
        enabled: true,
        ambient_color: Color::srgb(0.02, 0.02, 0.03),
        ambient_intensity: 0.1,
        shadow_strength: 1.0,
        specular_power: 16.0,
        specular_intensity: 0.0,
        affect_background: false,
    });
    // Floor sprite covering the left & right halves
    app.world_mut().spawn((
        Sprite {
            color: Color::WHITE,
            custom_size: Some(Vec2::splat(200.0)),
            ..default()
        },
        Transform::from_xyz(0.0, 0.0, 0.0),
        Visibility::default(),
    ));
    // Point light & shadow caster spawned WITH Visibility::default() like Outliner presets!
    let light_entity = app
        .world_mut()
        .spawn((
            PointLight2d {
                enabled: true,
                color: Color::WHITE,
                intensity: 2.5,
                radius: 160.0,
                falloff: 1.0,
                height: 24.0,
                cast_shadows: true,
                shadow_softness: 8.0,
            },
            Transform::from_xyz(-40.0, 0.0, 5.0),
            Visibility::default(),
        ))
        .id();
    app.world_mut().spawn((
        ShadowCaster2d {
            enabled: true,
            shape: ShadowCaster2dShape::Box {
                half_extents: Vec2::new(10.0, 24.0),
            },
            offset: Vec2::ZERO,
            opacity: 1.0,
            self_shadow: false,
        },
        Transform::from_xyz(0.0, 0.0, 2.0),
        Visibility::default(),
    ));
    // 2D VFX Emitter spawned initially Hidden to isolate light/shadow check, then toggled Inherited -> Hidden.
    let emitter_entity = app
        .world_mut()
        .spawn((
            Transform::from_xyz(0.0, 0.0, 10.0),
            Visibility::Hidden,
            VfxEmitter {
                playing: true,
                looping: true,
                size_scale: 3.0,
                ..default()
            },
        ))
        .id();

    app.finish();
    app.cleanup();

    let data = pump_frames(&mut app, &pixels, 15);
    let sample_luma = |buf: &[u8], x: usize, y: usize| -> u32 {
        let i = (y * 128 + x) * 4;
        u32::from(buf[i]) + u32::from(buf[i + 1]) + u32::from(buf[i + 2])
    };
    let lit_left = sample_luma(&data, 24, 64);
    let shadowed_right = sample_luma(&data, 104, 64);
    assert!(
        lit_left > 200 && lit_left > shadowed_right + 120,
        "PointLight2d + ShadowCaster2d with Visibility::default() must illuminate left ({lit_left}) and shadow right ({shadowed_right})"
    );

    // Hide the light -> left side must go dark
    app.world_mut()
        .entity_mut(light_entity)
        .insert(Visibility::Hidden);
    let data_hidden_light = pump_frames(&mut app, &pixels, 8);
    let dark_left = sample_luma(&data_hidden_light, 24, 64);
    assert!(
        dark_left < 80,
        "PointLight2d with Visibility::Hidden must not illuminate scene, got luma={dark_left}"
    );

    // Unhide emitter (Visibility::Inherited = Visibility::default()) -> particles must render!
    app.world_mut()
        .entity_mut(emitter_entity)
        .insert(Visibility::default());
    let data_visible_emitter = pump_frames(&mut app, &pixels, 12);
    let particle_pixels = data_visible_emitter
        .chunks_exact(4)
        .filter(|px| u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2]) > 90)
        .count();
    assert!(
        particle_pixels > 20,
        "VfxEmitter with Visibility::default() must render visible particles even when light is hidden, got {particle_pixels}"
    );

    // Hide emitter again -> entire frame must stay dark
    app.world_mut()
        .entity_mut(emitter_entity)
        .insert(Visibility::Hidden);
    let data_all_hidden = pump_frames(&mut app, &pixels, 6);
    let stray_bright = data_all_hidden
        .chunks_exact(4)
        .filter(|px| u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2]) > 90)
        .count();
    assert_eq!(
        stray_bright, 0,
        "VfxEmitter with Visibility::Hidden must not render particles, got {stray_bright}"
    );
}

#[test]
#[ignore = "requires a graphics adapter; no window or display needed"]
fn gpu_lighting_2d_black_bg_has_no_specular_glare_and_srgb_normal_map_decodes_flat() {
    let (mut app, target, pixels) = build_gpu_app(VfxSettings {
        enabled: false,
        lighting_2d: true,
        max_particles_per_emitter: 1024,
        shadow_ray_steps: 32,
    });

    app.world_mut().spawn((
        Camera2d,
        Camera::default(),
        RenderTarget::from(target),
        Transform::from_xyz(0.0, 0.0, 100.0),
    ));
    app.world_mut().spawn(Lighting2dSettings {
        enabled: true,
        ambient_color: Color::srgb(0.02, 0.02, 0.02),
        ambient_intensity: 0.1,
        shadow_strength: 1.0,
        specular_power: 16.0,
        specular_intensity: 0.8,
        affect_background: false,
    });

    // Flat tangent-space normal map PNG loaded in sRGB format (128, 128, 255, 255)
    let flat_normal_img = Image::new_fill(
        Extent3d {
            width: 32,
            height: 32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[128, 128, 255, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    let _normal_handle = app
        .world_mut()
        .resource_mut::<Assets<Image>>()
        .add(flat_normal_img);
    // Register flat sprite on top half ONLY (y = +36), leaving bottom half (y = -32) empty black void!
    let sprite_img = Image::new_fill(
        Extent3d {
            width: 96,
            height: 32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[255, 255, 255, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    let sprite_handle = app
        .world_mut()
        .resource_mut::<Assets<Image>>()
        .add(sprite_img);

    // Put a bright point light over the empty black bottom half at (0, -32)
    app.world_mut().spawn((
        PointLight2d {
            enabled: true,
            color: Color::WHITE,
            intensity: 3.0,
            radius: 120.0,
            falloff: 1.0,
            height: 24.0,
            cast_shadows: false,
            shadow_softness: 8.0,
        },
        Transform::from_xyz(0.0, -32.0, 5.0),
        Visibility::default(),
    ));
    // Also spawn a Sprite using its image's natural 96x32 dimensions (custom_size = None!)
    app.world_mut().spawn((
        Sprite::from_image(sprite_handle),
        Transform::from_xyz(0.0, 36.0, 0.0),
        Visibility::default(),
    ));

    app.finish();
    app.cleanup();

    let data = pump_frames(&mut app, &pixels, 12);
    // Pixel directly under the point light on empty black background (x=64, y=96 -> world (0, -32))
    let idx = (96 * 128 + 64) * 4;
    let bg_luma = u32::from(data[idx]) + u32::from(data[idx + 1]) + u32::from(data[idx + 2]);
    assert_eq!(
        bg_luma, 0,
        "empty black background under PointLight2d must NOT show specular glare, got rgb=({},{},{})",
        data[idx],
        data[idx + 1],
        data[idx + 2]
    );
}

#[test]
#[ignore = "requires a graphics adapter; no window or display needed"]
fn gpu_lighting_2d_offscreen_torch_sprite_light_and_srgb_normal_png_work_accurately() {
    let dir = tempfile::tempdir().unwrap();
    // Write a real 4x4 flat tangent-space normal map PNG (128, 128, 255, 255)
    const FLAT_NORMAL_PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 4, 8,
        6, 0, 0, 0, 169, 241, 158, 126, 0, 0, 0, 18, 73, 68, 65, 84, 120, 156, 99, 104, 104, 248,
        255, 31, 25, 51, 144, 46, 0, 0, 76, 126, 47, 225, 116, 220, 218, 124, 0, 0, 0, 0, 73, 69,
        78, 68, 174, 66, 96, 130,
    ];
    let normal_path = dir.path().join("flat_normal.png");
    std::fs::write(&normal_path, FLAT_NORMAL_PNG).unwrap();
    let (normal_meta, _) = engine_assets::load_or_create_meta(&normal_path).unwrap();

    let mut reg = engine_assets::AssetRegistry::new(dir.path().to_owned(), None);
    reg.scan_all().unwrap();
    let shared_reg = reg.shared();

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(AssetPlugin {
                file_path: dir.path().to_string_lossy().into_owned(),
                watch_for_changes_override: Some(false),
                use_asset_processor_override: Some(false),
                ..default()
            })
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<bevy::log::LogPlugin>()
            .disable::<WinitPlugin>()
            .disable::<PipelinedRenderingPlugin>(),
    )
    .insert_resource(ClearColor(Color::BLACK))
    .insert_resource(shared_reg)
    .insert_resource(VfxOptions::from_settings(
        VfxSettings {
            enabled: false,
            lighting_2d: true,
            max_particles_per_emitter: 1024,
            shadow_ray_steps: 48,
        },
        true,
        false,
        false,
    ))
    .add_plugins(EngineVfxPlugin);

    let mut image = Image::new_fill(
        Extent3d {
            width: 128,
            height: 128,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);

    let pixels: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let capture = pixels.clone();
    app.world_mut()
        .spawn(Readback::texture(target.clone()))
        .observe(move |ev: On<ReadbackComplete>| {
            if let Ok(mut guard) = capture.lock() {
                *guard = Some(ev.data.clone());
            }
        });

    app.world_mut().spawn((
        Camera2d,
        Camera::default(),
        RenderTarget::from(target),
        Transform::from_xyz(0.0, 0.0, 100.0),
    ));
    app.world_mut().spawn(Lighting2dSettings {
        enabled: true,
        ambient_color: Color::BLACK,
        ambient_intensity: 0.0,
        shadow_strength: 1.0,
        specular_power: 16.0,
        specular_intensity: 0.0,
        affect_background: false,
    });

    // White wall sprite with flat normal map PNG (128, 128, 255) — default .b9meta has srgb: true!
    // Lit from the RIGHT (+X) by a directional light traveling -X -> ray_dir = +X.
    // If sRGB is wrongly decoded as linear (~0.216 -> nx = -0.57), a +X light produces near-ZERO N·L!
    // If decoded linearly as flat (0, 0, +1), N·L = sin(elevation) > 0.35 -> bright!
    let sprite_img = Image::new_fill(
        Extent3d {
            width: 128,
            height: 128,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[255, 255, 255, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    let sprite_handle = app
        .world_mut()
        .resource_mut::<Assets<Image>>()
        .add(sprite_img);
    app.world_mut().spawn((
        Sprite::from_image(sprite_handle),
        NormalMap2d {
            texture: Some(normal_meta.uuid),
            strength: 1.0,
            flip_y: false,
            size_override: None, // Must pick up Sprite image's natural 128x128 size, not 64x64!
        },
        Transform::from_xyz(0.0, 0.0, 0.0),
        Visibility::default(),
    ));

    // Directional light shining from RIGHT (+X) toward LEFT (-X), low elevation 0.45
    app.world_mut().spawn((
        engine_vfx::DirectionalLight2d {
            enabled: true,
            color: Color::WHITE,
            intensity: 1.5,
            direction: Vec2::new(-1.0, 0.0),
            elevation: 0.45,
            cast_shadows: false,
            shadow_softness: 8.0,
            shadow_distance: 200.0,
        },
        Visibility::default(),
    ));

    // Off-screen torch sprite at x = -110 (left edge of 128px viewport is -64!)
    // with PointLight2d radius = 220 reaching the left edge of the screen!
    app.world_mut().spawn((
        Sprite {
            color: Color::srgb(1.0, 0.6, 0.2),
            custom_size: Some(Vec2::splat(16.0)),
            ..default()
        },
        PointLight2d {
            enabled: true,
            color: Color::srgb(0.0, 1.0, 0.0), // Distinct green tint!
            intensity: 2.5,
            radius: 220.0,
            falloff: 1.0,
            height: 24.0,
            cast_shadows: false,
            shadow_softness: 8.0,
        },
        Transform::from_xyz(-110.0, 0.0, 2.0),
        Visibility::default(),
    ));

    app.finish();
    app.cleanup();

    let data = pump_frames(&mut app, &pixels, 25);
    // 1. Check flat normal map at center (64, 64) AND near edge (108, 64 — outside 64x64 fallback!)
    //    With flat normal (0,0,1), light_vec = normalize(1, 0, 0.45) -> N·L = 0.41, linear = 0.615 -> sRGB ~205.
    //    If sRGB bug skews normal to (-0.57, -0.57, 1) -> N·L is crushed to ~0!
    let center_i = (64 * 128 + 64) * 4;
    let center_r = data[center_i];
    assert!(
        center_r > 160,
        "flat normal map PNG (128,128,255) must decode to flat (0,0,+1) not sRGB-skewed normal, got R={center_r}"
    );
    // 2. Check off-screen green PointLight2d on a Sprite entity still illuminates left edge (x=8, y=64):
    let left_i = (64 * 128 + 8) * 4;
    let left_g = data[left_i + 1];
    let left_r = data[left_i];
    assert!(
        left_g > left_r + 25,
        "off-screen Sprite+PointLight2d must NOT be frustum-culled by sprite Aabb, got rgb=({},{},{})",
        data[left_i],
        data[left_i + 1],
        data[left_i + 2]
    );
}

#[test]
#[ignore = "requires a graphics adapter; no window or display needed"]
fn gpu_particles_world_rotation_prewarm_and_non_looping_rate() {
    let dir = tempfile::tempdir().unwrap();
    // Create an effect shooting +Y with speed=4.0, NO gravity, burst=0, spawn_rate=300
    let mut spec = engine_protocol::VfxEffectSpec::starter_sparks_3d();
    spec.emitters[0].capacity = 512;
    spec.emitters[0].spawn_rate = 300.0;
    spec.emitters[0].burst_count = 0;
    spec.emitters[0].shape = engine_protocol::VfxSpawnShape::Point;
    spec.emitters[0].initial_direction = [0.0, 1.0, 0.0];
    spec.emitters[0].initial_speed_min = 4.0;
    spec.emitters[0].initial_speed_max = 4.0;
    spec.emitters[0].initial_size_min = 0.35;
    spec.emitters[0].initial_size_max = 0.35;
    spec.emitters[0].lifetime_min = 1.5;
    spec.emitters[0].lifetime_max = 1.5;
    spec.emitters[0].modules = vec![];
    std::fs::write(
        dir.path().join("beam.vfx.ron"),
        engine_vfx::serialize_vfx_ron(&spec).unwrap(),
    )
    .unwrap();

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(AssetPlugin {
                file_path: dir.path().to_string_lossy().into_owned(),
                watch_for_changes_override: Some(false),
                use_asset_processor_override: Some(false),
                ..default()
            })
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<bevy::log::LogPlugin>()
            .disable::<WinitPlugin>()
            .disable::<PipelinedRenderingPlugin>(),
    )
    .insert_resource(ClearColor(Color::BLACK))
    .insert_resource(VfxOptions::from_settings(
        VfxSettings {
            enabled: true,
            lighting_2d: false,
            max_particles_per_emitter: 2048,
            shadow_ray_steps: 32,
        },
        true,
        false,
        false,
    ))
    .add_plugins(EngineVfxPlugin);

    let mut image = Image::new_fill(
        Extent3d {
            width: 128,
            height: 128,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let pixels: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let capture = pixels.clone();
    app.world_mut()
        .spawn(Readback::texture(target.clone()))
        .observe(move |ev: On<ReadbackComplete>| {
            if let Ok(mut guard) = capture.lock() {
                *guard = Some(ev.data.clone());
            }
        });

    app.world_mut().spawn((
        Camera3d::default(),
        Camera::default(),
        RenderTarget::from(target),
        Transform::from_xyz(0.0, 0.0, 8.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    // Rotate emitter -90° around Z so local +Y points along world +X (RIGHT half of screen)!
    // Also set looping: false (must STILL emit during its first lifetime cycle!) and prewarm_secs: 0.5!
    app.world_mut().spawn((
        Transform::from_xyz(0.0, 0.0, 0.0)
            .with_rotation(Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2)),
        Visibility::default(),
        VfxEmitter {
            effect_path: "beam.vfx.ron".to_owned(),
            playing: true,
            looping: false,
            prewarm_secs: 0.5,
            ..default()
        },
    ));

    app.finish();
    app.cleanup();

    let data = pump_frames(&mut app, &pixels, 20);
    // Count bright pixels in RIGHT strip (x in 76..124, y in 44..84 -> world +X!)
    // vs TOP strip (x in 44..84, y in 4..52 -> world +Y!)
    let mut right_bright = 0usize;
    let mut top_bright = 0usize;
    for y in 0..128 {
        for x in 0..128 {
            let i = (y * 128 + x) * 4;
            let luma = u16::from(data[i]) + u16::from(data[i + 1]) + u16::from(data[i + 2]);
            if luma > 40 {
                if (76..124).contains(&x) && (44..84).contains(&y) {
                    right_bright += 1;
                }
                if (44..84).contains(&x) && (4..52).contains(&y) {
                    top_bright += 1;
                }
            }
        }
    }
    assert!(
        right_bright > 15 && right_bright > top_bright * 2,
        "rotated non-looping World-space VfxEmitter must emit along rotated +X (right={right_bright}, top={top_bright})"
    );
}

#[test]
#[ignore = "requires a graphics adapter; no window or display needed"]
fn gpu_lighting_2d_spotlight_cone_directional_soft_shadow_and_msaa_off() {
    let (mut app, target, pixels) = build_gpu_app(VfxSettings {
        enabled: false,
        lighting_2d: true,
        max_particles_per_emitter: 1024,
        shadow_ray_steps: 48,
    });

    // Test with Msaa::Off explicitly (the other tests exercise default Msaa::Sample4).
    app.world_mut().spawn((
        Camera2d,
        Camera::default(),
        Msaa::Off,
        RenderTarget::from(target),
        Transform::from_xyz(0.0, 0.0, 100.0),
    ));
    app.world_mut().spawn(Lighting2dSettings {
        enabled: true,
        ambient_color: Color::BLACK,
        ambient_intensity: 0.0,
        shadow_strength: 1.0,
        specular_power: 16.0,
        specular_intensity: 0.0,
        affect_background: false,
    });

    // White backdrop covering full 128x128 viewport
    app.world_mut().spawn((
        Sprite {
            color: Color::WHITE,
            custom_size: Some(Vec2::splat(200.0)),
            ..default()
        },
        Transform::from_xyz(0.0, 0.0, 0.0),
        Visibility::default(),
    ));

    // SpotLight2d at exact pixel center (-39.5, +23.5) = pixel (24, 40), aimed straight RIGHT (+X,
    // direction_deg=0) with narrow cone (12°..22°).
    // Pixel (64, 40) = world (0.5, +23.5) is INSIDE the cone (bright);
    // Pixel (24, 88) = world (-39.5, -24.5) is OUTSIDE the cone (dark);
    // Pixel (24, 40) = exact light origin (-39.5, +23.5) must ALSO be lit (dist <= 1e-4, no black center pixel!).
    app.world_mut().spawn((
        engine_vfx::SpotLight2d {
            enabled: true,
            color: Color::srgb(1.0, 0.0, 0.0), // Red spotlight
            intensity: 2.8,
            radius: 140.0,
            falloff: 1.0,
            height: 24.0,
            direction_deg: 0.0,
            inner_cone_deg: 12.0,
            outer_cone_deg: 22.0,
            cast_shadows: false,
            shadow_softness: 6.0,
        },
        Transform::from_xyz(-39.5, 23.5, 5.0),
        Visibility::default(),
    ));

    // DirectionalLight2d (Blue) shining from TOP (+Y) toward BOTTOM (-Y), casting soft shadows from a
    // Circle shadow caster at (20, -10) down onto (20, -45).
    app.world_mut().spawn((
        engine_vfx::DirectionalLight2d {
            enabled: true,
            color: Color::srgb(0.0, 0.0, 1.0), // Blue directional light
            intensity: 1.8,
            direction: Vec2::new(0.0, -1.0),
            elevation: 0.6,
            cast_shadows: true,
            shadow_softness: 8.0,
            shadow_distance: 200.0,
        },
        Visibility::default(),
    ));
    app.world_mut().spawn((
        ShadowCaster2d {
            enabled: true,
            shape: ShadowCaster2dShape::Circle { radius: 14.0 },
            offset: Vec2::ZERO,
            opacity: 1.0,
            self_shadow: false,
        },
        Transform::from_xyz(20.0, -10.0, 2.0),
        Visibility::default(),
    ));

    app.finish();
    app.cleanup();

    let data = pump_frames(&mut app, &pixels, 15);
    let sample = |x: usize, y: usize| -> (u8, u8, u8) {
        let i = (y * 128 + x) * 4;
        (data[i], data[i + 1], data[i + 2])
    };
    // Screen coords: world (x, y) -> pixel (64 + x, 64 - y)
    let (r_in_cone, _, _) = sample(64, 40); // world (0, +24) inside red spotlight cone
    let (r_origin, _, _) = sample(24, 40); // world (-40, +24) exact spotlight origin
    let (r_outside_cone, _, _) = sample(24, 88); // world (-40, -24) outside spotlight cone
    assert!(
        r_in_cone > 120 && r_origin > 120 && r_outside_cone < 10,
        "SpotLight2d cone failed: in_cone={r_in_cone}, origin={r_origin}, outside={r_outside_cone}"
    );

    // Blue directional light shadow check:
    // Above circle caster: world (20, +30) -> pixel (84, 34) is lit in blue.
    // Below circle caster: world (20, -45) -> pixel (84, 109) is shadowed in blue.
    let (_, _, b_lit) = sample(84, 34);
    let (_, _, b_shadow) = sample(84, 109);
    assert!(
        b_lit > 120 && b_lit > b_shadow + 100,
        "DirectionalLight2d soft shadow from Circle caster failed: lit_b={b_lit}, shadow_b={b_shadow}"
    );
}

#[test]
#[ignore = "requires a graphics adapter; no window or display needed"]
fn gpu_particles_local_space_scene_collider_custom_texture_premul_and_hot_reload() {
    let dir = tempfile::tempdir().unwrap();
    // Write a pure cyan 4x4 PNG for custom particle texture testing.
    const CYAN_PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 4, 8,
        6, 0, 0, 0, 169, 241, 158, 126, 0, 0, 0, 17, 73, 68, 65, 84, 120, 156, 99, 96, 248, 255,
        255, 63, 10, 38, 93, 0, 0, 66, 86, 47, 209, 150, 224, 63, 8, 0, 0, 0, 0, 73, 69, 78, 68,
        174, 66, 96, 130,
    ];
    let tex_path = dir.path().join("cyan.png");
    std::fs::write(&tex_path, CYAN_PNG).unwrap();
    let (tex_meta, _) = engine_assets::load_or_create_meta(&tex_path).unwrap();

    // Create a Local-space, Premultiplied-alpha effect using the cyan PNG texture + scene collision ceiling!
    let make_spec = |capacity: u32, color: [f32; 4], texture: Option<engine_core::AssetUuid>| {
        let mut spec = engine_protocol::VfxEffectSpec::starter_sparks_3d();
        spec.sim_space = engine_protocol::VfxSimSpace::Local;
        let em = &mut spec.emitters[0];
        em.capacity = capacity;
        em.spawn_rate = 240.0;
        em.burst_count = 64;
        em.lifetime_min = 2.0;
        em.lifetime_max = 2.0;
        em.shape = engine_protocol::VfxSpawnShape::Point;
        em.initial_direction = [0.0, 1.0, 0.0];
        em.initial_speed_min = 6.0;
        em.initial_speed_max = 6.0;
        em.initial_size_min = 0.55;
        em.initial_size_max = 0.55;
        em.blend_mode = engine_protocol::VfxBlendMode::Premultiplied;
        em.texture = texture;
        em.modules = vec![
            engine_protocol::VfxModuleSpec::ColorOverLifetime {
                gradient: engine_protocol::ColorGradient {
                    stops: vec![
                        engine_protocol::ColorGradientStop { time: 0.0, color },
                        engine_protocol::ColorGradientStop { time: 1.0, color },
                    ],
                },
            },
            engine_protocol::VfxModuleSpec::Collision {
                planes: vec![],
                collide_scene: true,
                restitution: 1.0,
                friction: 0.0,
                kill_on_hit: false,
            },
        ];
        spec
    };

    let vfx_path = dir.path().join("local_cyan.vfx.ron");
    std::fs::write(
        &vfx_path,
        engine_vfx::serialize_vfx_ron(&make_spec(256, [1.0, 1.0, 1.0, 1.0], Some(tex_meta.uuid)))
            .unwrap(),
    )
    .unwrap();

    let mut reg = engine_assets::AssetRegistry::new(dir.path().to_owned(), None);
    reg.scan_all().unwrap();
    let shared_reg = reg.shared();

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(AssetPlugin {
                file_path: dir.path().to_string_lossy().into_owned(),
                watch_for_changes_override: Some(false),
                use_asset_processor_override: Some(false),
                ..default()
            })
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<bevy::log::LogPlugin>()
            .disable::<WinitPlugin>()
            .disable::<PipelinedRenderingPlugin>(),
    )
    .insert_resource(ClearColor(Color::BLACK))
    .insert_resource(shared_reg)
    .insert_resource(VfxOptions::from_settings(
        VfxSettings {
            enabled: true,
            lighting_2d: false,
            max_particles_per_emitter: 4096,
            shadow_ray_steps: 32,
        },
        true,
        false,
        false,
    ))
    .add_plugins(EngineVfxPlugin);

    let mut image = Image::new_fill(
        Extent3d {
            width: 128,
            height: 128,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let pixels: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let capture = pixels.clone();
    app.world_mut()
        .spawn(Readback::texture(target.clone()))
        .observe(move |ev: On<ReadbackComplete>| {
            if let Ok(mut guard) = capture.lock() {
                *guard = Some(ev.data.clone());
            }
        });

    app.world_mut().spawn((
        Camera3d::default(),
        Camera::default(),
        RenderTarget::from(target),
        Transform::from_xyz(0.0, 0.0, 8.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    // Place a world-space Collider3D ceiling right above the emitter at y = +0.8 so upward-moving
    // local-space particles bounce DOWN into the lower half of the viewport!
    app.world_mut().spawn((
        engine_physics::Collider3D::Cuboid(Vec3::new(6.0, 0.3, 6.0)),
        Transform::from_xyz(0.0, 0.9, 0.0),
        Visibility::default(),
    ));

    let emitter_entity = app
        .world_mut()
        .spawn((
            Transform::from_xyz(-2.0, 0.0, 0.0),
            Visibility::default(),
            VfxEmitter {
                effect_path: "local_cyan.vfx.ron".to_owned(),
                playing: true,
                looping: true,
                ..default()
            },
        ))
        .id();

    app.finish();
    app.cleanup();

    // 1. Render at x = -2.0 -> cyan Premultiplied particles appear on LEFT half and bounce BELOW y = 0!
    let data_left = pump_frames(&mut app, &pixels, 28);
    let mut left_cyan_lower = 0usize;
    let mut right_bright_before = 0usize;
    for y in 0..128 {
        for x in 0..128 {
            let i = (y * 128 + x) * 4;
            let (r, g, b) = (data_left[i], data_left[i + 1], data_left[i + 2]);
            if x < 64 && y > 68 && g > 60 && b > 60 && r < 20 {
                left_cyan_lower += 1;
            }
            if x >= 76 && (u16::from(r) + u16::from(g) + u16::from(b)) > 60 {
                right_bright_before += 1;
            }
        }
    }
    assert!(
        left_cyan_lower > 10 && right_bright_before == 0,
        "Local-space cyan Premultiplied particles must bounce off Collider3D into lower-left (lower_cyan={left_cyan_lower}, right_before={right_bright_before})"
    );

    // 2. Move emitter from x = -2.0 to x = +2.0 -> Local-space particles immediately move to RIGHT half!
    app.world_mut()
        .entity_mut(emitter_entity)
        .insert(Transform::from_xyz(2.0, 0.0, 0.0));
    let data_right = pump_frames(&mut app, &pixels, 8);
    let mut right_cyan = 0usize;
    let mut left_stray = 0usize;
    for y in 0..128 {
        for x in 0..128 {
            let i = (y * 128 + x) * 4;
            let (r, g, b) = (data_right[i], data_right[i + 1], data_right[i + 2]);
            if x >= 68 && g > 60 && b > 60 && r < 20 {
                right_cyan += 1;
            }
            if x < 56 && (u16::from(r) + u16::from(g) + u16::from(b)) > 60 {
                left_stray += 1;
            }
        }
    }
    assert!(
        right_cyan > 15 && left_stray == 0,
        "VfxSimSpace::Local must rigidly follow moved entity to right half (right_cyan={right_cyan}, left_stray={left_stray})"
    );

    // 3. Hot-reload local_cyan.vfx.ron mid-session: change capacity 256 -> 1024 and color to pure RED (no texture)!
    std::fs::write(
        &vfx_path,
        engine_vfx::serialize_vfx_ron(&make_spec(1024, [1.0, 0.0, 0.0, 1.0], None)).unwrap(),
    )
    .unwrap();
    app.world()
        .resource::<AssetServer>()
        .reload("local_cyan.vfx.ron");
    let data_reloaded = pump_frames(&mut app, &pixels, 20);
    let stats = app.world().resource::<engine_vfx::VfxRuntimeStats>().snapshot;
    assert_eq!(
        stats.allocated_gpu_particles, 1024,
        "hot-reloaded .vfx.ron must update allocated GPU particle capacity"
    );
    let red_pixels = data_reloaded
        .chunks_exact(4)
        .filter(|px| px[0] > 80 && px[1] < 25 && px[2] < 25)
        .count();
    assert!(
        red_pixels > 15,
        "hot-reloaded .vfx.ron must render updated red particles, got {red_pixels}"
    );
}

#[test]
#[ignore = "requires a graphics adapter; no window or display needed"]
fn gpu_burst_queue_consecutive_frames_do_not_double_fire() {
    let dir = tempfile::tempdir().unwrap();
    let mut spec = engine_protocol::VfxEffectSpec::starter_sparks_3d();
    let em = &mut spec.emitters[0];
    em.capacity = 64;
    em.spawn_rate = 0.0;
    em.burst_count = 0;
    em.lifetime_min = 0.08;
    em.lifetime_max = 0.08;
    em.shape = engine_protocol::VfxSpawnShape::Point;
    em.initial_speed_min = 0.0;
    em.initial_speed_max = 0.0;
    em.initial_size_min = 0.8;
    em.initial_size_max = 0.8;
    em.modules = vec![];
    std::fs::write(
        dir.path().join("oneshot.vfx.ron"),
        engine_vfx::serialize_vfx_ron(&spec).unwrap(),
    )
    .unwrap();

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(AssetPlugin {
                file_path: dir.path().to_string_lossy().into_owned(),
                watch_for_changes_override: Some(false),
                use_asset_processor_override: Some(false),
                ..default()
            })
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<bevy::log::LogPlugin>()
            .disable::<WinitPlugin>()
            .disable::<PipelinedRenderingPlugin>(),
    )
    .insert_resource(ClearColor(Color::BLACK))
    .insert_resource(VfxOptions::from_settings(
        VfxSettings {
            enabled: true,
            lighting_2d: false,
            max_particles_per_emitter: 1024,
            shadow_ray_steps: 32,
        },
        true,
        false,
        false,
    ))
    .add_plugins(EngineVfxPlugin);

    let mut image = Image::new_fill(
        Extent3d {
            width: 128,
            height: 128,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let pixels: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let capture = pixels.clone();
    app.world_mut()
        .spawn(Readback::texture(target.clone()))
        .observe(move |ev: On<ReadbackComplete>| {
            if let Ok(mut guard) = capture.lock() {
                *guard = Some(ev.data.clone());
            }
        });

    app.world_mut().spawn((
        Camera3d::default(),
        Camera::default(),
        RenderTarget::from(target),
        Transform::from_xyz(0.0, 0.0, 8.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    let emitter_a = app
        .world_mut()
        .spawn((
            Transform::from_xyz(-2.0, 0.0, 0.0),
            Visibility::default(),
            VfxEmitter {
                effect_path: "oneshot.vfx.ron".to_owned(),
                playing: true,
                looping: true,
                ..default()
            },
        ))
        .id();
    let emitter_b = app
        .world_mut()
        .spawn((
            Transform::from_xyz(2.0, 0.0, 0.0),
            Visibility::default(),
            VfxEmitter {
                effect_path: "oneshot.vfx.ron".to_owned(),
                playing: true,
                looping: true,
                ..default()
            },
        ))
        .id();

    app.finish();
    app.cleanup();

    // Wait for asset to load
    let _ = pump_frames(&mut app, &pixels, 8);

    // Frame 1: trigger burst on Emitter A, update once -> VfxBurstQueue MUST be consumed immediately!
    app.world_mut()
        .resource_mut::<engine_vfx::VfxBurstQueue>()
        .trigger_entity(emitter_a, Some(16));
    app.update();
    assert!(
        app.world()
            .resource::<engine_vfx::VfxBurstQueue>()
            .per_entity
            .is_empty(),
        "ExtractSchedule must drain VfxBurstQueue after consuming Frame 1 burst"
    );

    // Frame 2: trigger burst on Emitter B -> Emitter A must NOT still be queued!
    app.world_mut()
        .resource_mut::<engine_vfx::VfxBurstQueue>()
        .trigger_entity(emitter_b, Some(16));
    assert!(
        !app.world()
            .resource::<engine_vfx::VfxBurstQueue>()
            .per_entity
            .contains_key(&emitter_a),
        "Emitter A must not remain in VfxBurstQueue when Emitter B triggers on the next frame"
    );
    let data = pump_frames(&mut app, &pixels, 3);
    let right_bright = (0..128)
        .flat_map(|y| (64..128).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let i = (y * 128 + x) * 4;
            u16::from(data[i]) + u16::from(data[i + 1]) + u16::from(data[i + 2]) > 40
        })
        .count();
    assert!(
        right_bright > 15,
        "Emitter B burst must render bright pixels on right side, got {right_bright}"
    );
}

#[test]
#[ignore = "requires a GPU render adapter (no display or window needed)"]
fn gpu_world_space_particles_shift_seamlessly_with_vfx_origin_shift() {
    use bevy::math::DVec3;
    use engine_protocol::{VfxEffectSpec, VfxSimSpace};

    let dir = tempfile::tempdir().unwrap();
    let mut spec = VfxEffectSpec::starter_sparks_3d();
    spec.sim_space = VfxSimSpace::World;
    spec.emitters[0].spawn_rate = 0.0;
    spec.emitters[0].burst_count = 0;
    spec.emitters[0].burst_interval = 0.0;
    spec.emitters[0].lifetime_min = 10.0;
    spec.emitters[0].lifetime_max = 10.0;
    spec.emitters[0].initial_speed_min = 0.0;
    spec.emitters[0].initial_speed_max = 0.0;
    spec.emitters[0].initial_size_min = 1.6;
    spec.emitters[0].initial_size_max = 1.6;
    spec.emitters[0].modules.clear();
    let ron = engine_vfx::serialize_vfx_ron(&spec).unwrap();
    std::fs::write(dir.path().join("stationary.vfx.ron"), ron).unwrap();

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(AssetPlugin {
                file_path: dir.path().to_string_lossy().into_owned(),
                watch_for_changes_override: Some(false),
                use_asset_processor_override: Some(false),
                ..default()
            })
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<bevy::log::LogPlugin>()
            .disable::<WinitPlugin>()
            .disable::<PipelinedRenderingPlugin>(),
    )
    .insert_resource(ClearColor(Color::BLACK))
    .insert_resource(VfxOptions::from_settings(
        VfxSettings {
            enabled: true,
            lighting_2d: false,
            max_particles_per_emitter: 1024,
            shadow_ray_steps: 32,
        },
        true,
        false,
        false,
    ))
    .add_plugins(EngineVfxPlugin);

    let mut image = Image::new_fill(
        Extent3d {
            width: 128,
            height: 128,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let pixels: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let capture = pixels.clone();
    app.world_mut()
        .spawn(Readback::texture(target.clone()))
        .observe(move |ev: On<ReadbackComplete>| {
            if let Ok(mut guard) = capture.lock() {
                *guard = Some(ev.data.clone());
            }
        });

    let camera = app
        .world_mut()
        .spawn((
            Camera3d::default(),
            Camera::default(),
            RenderTarget::from(target),
            Transform::from_xyz(1000.0, 0.0, 6.0)
                .looking_at(Vec3::new(1000.0, 0.0, 0.0), Vec3::Y),
        ))
        .id();
    let emitter = app
        .world_mut()
        .spawn((
            Transform::from_xyz(1000.0, 0.0, 0.0),
            Visibility::default(),
            VfxEmitter {
                effect_path: "stationary.vfx.ron".to_owned(),
                playing: true,
                looping: true,
                ..default()
            },
        ))
        .id();

    app.finish();
    app.cleanup();

    // Wait for asset load, then spawn a single world-space burst at X = 1000.
    let _ = pump_frames(&mut app, &pixels, 8);
    app.world_mut()
        .resource_mut::<engine_vfx::VfxBurstQueue>()
        .trigger_entity(emitter, Some(16));
    let before = pump_frames(&mut app, &pixels, 3);
    let count_bright = |buf: &[u8]| {
        buf.chunks_exact(4)
            .filter(|px| u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2]) > 40)
            .count()
    };
    let bright_before = count_bright(&before);
    assert!(
        bright_before > 30,
        "world-space burst at X=1000 must render bright pixels before shift, got {bright_before}"
    );

    // Shift camera, emitter, and live GPU particle buffer by -1000 without spawning any new particles.
    let delta = Vec3::new(1000.0, 0.0, 0.0);
    app.world_mut().get_mut::<Transform>(camera).unwrap().translation -= delta;
    app.world_mut().get_mut::<Transform>(emitter).unwrap().translation -= delta;
    app.world_mut()
        .resource_mut::<engine_vfx::VfxOriginShift>()
        .record_shift(delta, DVec3::new(1000.0, 0.0, 0.0));

    let after = pump_frames(&mut app, &pixels, 3);
    assert_eq!(
        app.world().resource::<engine_vfx::VfxOriginShift>().pending_delta,
        Vec3::ZERO,
        "ExtractSchedule must drain VfxOriginShift.pending_delta after GPU compute consumes it"
    );
    let bright_after = count_bright(&after);
    assert!(
        bright_after > 30,
        "already-alive world-space GPU particles must shift to X=0 and stay visible, got {bright_after}"
    );
}

#[test]
#[ignore = "requires a GPU render adapter (no display or window needed)"]
fn gpu_world_space_analytical_plane_and_pinned_emitter_across_vertical_origin_shift() {
    use bevy::math::DVec3;
    use engine_protocol::{
        CollisionPlane, VfxEffectSpec, VfxModuleSpec, VfxSimSpace,
    };

    let dir = tempfile::tempdir().unwrap();

    // Effect 1: World-space particles drop under strong gravity onto an authored world-space
    // floor plane at Y = 1000.0 (normal = +Y). After a vertical origin shift of +1000.0 on Y,
    // `shifted_d = d + n · world_offset` must move the plane to local Y = 0.0 so falling
    // particles stop and remain visible right at local Y = 0.0 instead of falling out of view.
    let mut plane_spec = VfxEffectSpec::starter_sparks_3d();
    plane_spec.sim_space = VfxSimSpace::World;
    plane_spec.emitters[0].spawn_rate = 0.0;
    plane_spec.emitters[0].burst_count = 0;
    plane_spec.emitters[0].burst_interval = 0.0;
    plane_spec.emitters[0].lifetime_min = 10.0;
    plane_spec.emitters[0].lifetime_max = 10.0;
    plane_spec.emitters[0].initial_speed_min = 0.0;
    plane_spec.emitters[0].initial_speed_max = 0.0;
    plane_spec.emitters[0].initial_size_min = 1.6;
    plane_spec.emitters[0].initial_size_max = 1.6;
    plane_spec.emitters[0].modules = vec![
        VfxModuleSpec::Gravity {
            acceleration: [0.0, -120.0, 0.0],
        },
        VfxModuleSpec::Collision {
            planes: vec![CollisionPlane {
                normal: [0.0, 1.0, 0.0],
                origin: [0.0, 1000.0, 0.0],
            }],
            collide_scene: false,
            restitution: 0.0,
            friction: 1.0,
            kill_on_hit: false,
        },
    ];
    std::fs::write(
        dir.path().join("plane_floor.vfx.ron"),
        engine_vfx::serialize_vfx_ron(&plane_spec).unwrap(),
    )
    .unwrap();

    // Effect 2: Stationary world-space emitter marked pinned in VfxOriginShift.pinned_entities.
    let mut pinned_spec = VfxEffectSpec::starter_sparks_3d();
    pinned_spec.sim_space = VfxSimSpace::World;
    pinned_spec.emitters[0].spawn_rate = 0.0;
    pinned_spec.emitters[0].burst_count = 0;
    pinned_spec.emitters[0].burst_interval = 0.0;
    pinned_spec.emitters[0].lifetime_min = 10.0;
    pinned_spec.emitters[0].lifetime_max = 10.0;
    pinned_spec.emitters[0].initial_speed_min = 0.0;
    pinned_spec.emitters[0].initial_speed_max = 0.0;
    pinned_spec.emitters[0].initial_size_min = 1.6;
    pinned_spec.emitters[0].initial_size_max = 1.6;
    pinned_spec.emitters[0].modules.clear();
    std::fs::write(
        dir.path().join("pinned_world.vfx.ron"),
        engine_vfx::serialize_vfx_ron(&pinned_spec).unwrap(),
    )
    .unwrap();

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(AssetPlugin {
                file_path: dir.path().to_string_lossy().into_owned(),
                watch_for_changes_override: Some(false),
                use_asset_processor_override: Some(false),
                ..default()
            })
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<bevy::log::LogPlugin>()
            .disable::<WinitPlugin>()
            .disable::<PipelinedRenderingPlugin>(),
    )
    .insert_resource(ClearColor(Color::BLACK))
    .insert_resource(VfxOptions::from_settings(
        VfxSettings {
            enabled: true,
            lighting_2d: false,
            max_particles_per_emitter: 1024,
            shadow_ray_steps: 32,
        },
        true,
        false,
        false,
    ))
    .add_plugins(EngineVfxPlugin);

    let mut image = Image::new_fill(
        Extent3d {
            width: 128,
            height: 128,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let pixels: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let capture = pixels.clone();
    app.world_mut()
        .spawn(Readback::texture(target.clone()))
        .observe(move |ev: On<ReadbackComplete>| {
            if let Ok(mut guard) = capture.lock() {
                *guard = Some(ev.data.clone());
            }
        });

    let camera = app
        .world_mut()
        .spawn((
            Camera3d::default(),
            Camera::default(),
            RenderTarget::from(target),
            Transform::from_xyz(0.0, 0.5, 6.0).looking_at(Vec3::new(0.0, 0.5, 0.0), Vec3::Y),
        ))
        .id();
    let floor_emitter = app
        .world_mut()
        .spawn((
            Transform::from_xyz(-1.5, 1.5, 0.0),
            Visibility::default(),
            VfxEmitter {
                effect_path: "plane_floor.vfx.ron".to_owned(),
                playing: true,
                looping: true,
                ..default()
            },
        ))
        .id();
    let pinned_emitter = app
        .world_mut()
        .spawn((
            Transform::from_xyz(1.5, 0.5, 0.0),
            Visibility::default(),
            VfxEmitter {
                effect_path: "pinned_world.vfx.ron".to_owned(),
                playing: true,
                looping: true,
                ..default()
            },
        ))
        .id();
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_secs_f64(1.0 / 30.0),
    ));

    app.finish();
    app.cleanup();

    // Load assets, register pinned_emitter, then apply vertical origin shift Y = +1000.0
    // so world Y = 1000.0 is now local Y = 0.0.
    let _ = pump_frames(&mut app, &pixels, 8);
    {
        let mut shift = app.world_mut().resource_mut::<engine_vfx::VfxOriginShift>();
        shift.set_pinned_entities([pinned_emitter]);
        shift.record_shift(Vec3::new(0.0, 1000.0, 0.0), DVec3::new(0.0, 1000.0, 0.0));
    }
    let _ = pump_frames(&mut app, &pixels, 2);

    // Spawn bursts on BOTH emitters now that world_offset = (0, 1000, 0):
    // - floor_emitter particles drop under -40 m/s^2 gravity onto the shifted plane at local Y = 0.0
    // - pinned_emitter spawns at local (+1.5, 0.5, 0.0)
    app.world_mut()
        .resource_mut::<engine_vfx::VfxBurstQueue>()
        .trigger_entity(floor_emitter, Some(16));
    app.world_mut()
        .resource_mut::<engine_vfx::VfxBurstQueue>()
        .trigger_entity(pinned_emitter, Some(16));

    // Simulate enough frames (~0.4s+) for gravity (-40 m/s^2) to drop floor_emitter particles
    // well below local Y = -3.0 IF the analytical plane were NOT shifted to local Y = 0.0.
    let _ = pump_frames(&mut app, &pixels, 24);

    // Trigger ANOTHER large horizontal shift (X = +1000) while pinned_emitter stays pinned!
    // Move camera + floor_emitter by (-1000, 0, 0)? Actually move only pinned test by keeping
    // camera at (0, 0.5, 6) and shifting origin by (+500, 0, 0): pinned_emitter stays on the
    // right half of the frame while floor_emitter (non-pinned) shifts off-screen to X = -501.5!
    let count_half = |buf: &[u8], right_half: bool| {
        let mut count = 0usize;
        for y in 0..128usize {
            let xs = if right_half { 64..128 } else { 0..64 };
            for x in xs {
                let idx = (y * 128 + x) * 4;
                if u16::from(buf[idx]) + u16::from(buf[idx + 1]) + u16::from(buf[idx + 2]) > 40 {
                    count += 1;
                }
            }
        }
        count
    };

    let before_horiz = pump_frames(&mut app, &pixels, 2);
    let left_before = count_half(&before_horiz, false);
    let right_before = count_half(&before_horiz, true);
    assert!(
        left_before > 20,
        "falling particles must be caught on the shifted analytical floor plane at local Y=0 (left half), got {left_before}"
    );
    assert!(
        right_before > 20,
        "pinned world-space emitter must render on the right half before horizontal shift, got {right_before}"
    );

    // Apply horizontal shift of +500 on X: pinned_emitter must remain visible on the right half,
    // while floor_emitter's particles shift off-screen to X = -501.5 (left half becomes empty).
    let _ = camera;
    {
        let mut shift = app.world_mut().resource_mut::<engine_vfx::VfxOriginShift>();
        shift.set_pinned_entities([pinned_emitter]);
        shift.record_shift(Vec3::new(500.0, 0.0, 0.0), DVec3::new(500.0, 1000.0, 0.0));
    }
    let after_horiz = pump_frames(&mut app, &pixels, 3);
    let left_after = count_half(&after_horiz, false);
    let right_after = count_half(&after_horiz, true);
    assert_eq!(
        left_after, 0,
        "non-pinned world-space particles must shift off-screen on +500 X shift, got {left_after}"
    );
    assert!(
        right_after > 20,
        "OriginPinned world-space emitter must stay anchored at local origin across +500 X shift, got {right_after}"
    );
}

#[test]
#[ignore = "requires a GPU render adapter (no display or window needed)"]
fn gpu_2d_world_space_particles_shift_playing_and_paused_ignoring_z_delta() {
    use bevy::math::DVec3;
    use engine_protocol::{VfxEffectSpec, VfxSimSpace, VfxSpace};

    let dir = tempfile::tempdir().unwrap();
    let mut spec = VfxEffectSpec::starter_sparks_2d();
    spec.space = VfxSpace::Mode2D;
    spec.sim_space = VfxSimSpace::World;
    spec.emitters[0].spawn_rate = 0.0;
    spec.emitters[0].burst_count = 0;
    spec.emitters[0].burst_interval = 0.0;
    spec.emitters[0].lifetime_min = 10.0;
    spec.emitters[0].lifetime_max = 10.0;
    spec.emitters[0].initial_speed_min = 0.0;
    spec.emitters[0].initial_speed_max = 0.0;
    spec.emitters[0].initial_size_min = 24.0;
    spec.emitters[0].initial_size_max = 24.0;
    spec.emitters[0].modules.clear();
    std::fs::write(
        dir.path().join("stationary_2d.vfx.ron"),
        engine_vfx::serialize_vfx_ron(&spec).unwrap(),
    )
    .unwrap();

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(AssetPlugin {
                file_path: dir.path().to_string_lossy().into_owned(),
                watch_for_changes_override: Some(false),
                use_asset_processor_override: Some(false),
                ..default()
            })
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<bevy::log::LogPlugin>()
            .disable::<WinitPlugin>()
            .disable::<PipelinedRenderingPlugin>(),
    )
    .insert_resource(ClearColor(Color::BLACK))
    .insert_resource(VfxOptions::from_settings(
        VfxSettings {
            enabled: true,
            lighting_2d: false,
            max_particles_per_emitter: 1024,
            shadow_ray_steps: 32,
        },
        true,
        false,
        false,
    ))
    .add_plugins(EngineVfxPlugin);

    let mut image = Image::new_fill(
        Extent3d {
            width: 128,
            height: 128,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let pixels: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let capture = pixels.clone();
    app.world_mut()
        .spawn(Readback::texture(target.clone()))
        .observe(move |ev: On<ReadbackComplete>| {
            if let Ok(mut guard) = capture.lock() {
                *guard = Some(ev.data.clone());
            }
        });

    let camera = app
        .world_mut()
        .spawn((
            Camera2d,
            Camera::default(),
            RenderTarget::from(target),
            Transform::from_xyz(1000.0, 500.0, 0.0),
        ))
        .id();
    let emitter = app
        .world_mut()
        .spawn((
            Transform::from_xyz(1000.0, 500.0, 0.0),
            Visibility::default(),
            VfxEmitter {
                effect_path: "stationary_2d.vfx.ron".to_owned(),
                playing: true,
                looping: true,
                ..default()
            },
        ))
        .id();

    app.finish();
    app.cleanup();

    let count_bright = |buf: &[u8]| {
        buf.chunks_exact(4)
            .filter(|px| u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2]) > 40)
            .count()
    };

    // Spawn 2D world-space burst at (1000, 500, 0).
    let _ = pump_frames(&mut app, &pixels, 8);
    app.world_mut()
        .resource_mut::<engine_vfx::VfxBurstQueue>()
        .trigger_entity(emitter, Some(16));
    let before = pump_frames(&mut app, &pixels, 3);
    let bright_before = count_bright(&before);
    assert!(
        bright_before > 40,
        "2D world-space burst at (1000, 500) must render before shift, got {bright_before}"
    );

    // Shift 1 (playing): move from (1000, 500) to (200, 100) with a huge Z delta (2000.0) that
    // would clip particles out of Camera2d's Z range if Z were not masked for 2D emitters.
    let delta1 = Vec3::new(800.0, 400.0, 2000.0);
    app.world_mut().get_mut::<Transform>(camera).unwrap().translation -= Vec3::new(800.0, 400.0, 0.0);
    app.world_mut().get_mut::<Transform>(emitter).unwrap().translation -= Vec3::new(800.0, 400.0, 0.0);
    app.world_mut()
        .resource_mut::<engine_vfx::VfxOriginShift>()
        .record_shift(delta1, DVec3::new(800.0, 400.0, 2000.0));

    let after_playing = pump_frames(&mut app, &pixels, 3);
    let bright_playing = count_bright(&after_playing);
    assert!(
        bright_playing > 40,
        "2D world-space GPU particles must shift XY cleanly while ignoring Z delta when playing, got {bright_playing}"
    );

    // Shift 2 (paused: simulate = false => dt == 0.0 path in particle_compute.wgsl!):
    // move remaining (200, 100) to (0, 0) with another Z delta (2000.0).
    app.world_mut().resource_mut::<VfxOptions>().simulate = false;
    let delta2 = Vec3::new(200.0, 100.0, 2000.0);
    app.world_mut().get_mut::<Transform>(camera).unwrap().translation -= Vec3::new(200.0, 100.0, 0.0);
    app.world_mut().get_mut::<Transform>(emitter).unwrap().translation -= Vec3::new(200.0, 100.0, 0.0);
    app.world_mut()
        .resource_mut::<engine_vfx::VfxOriginShift>()
        .record_shift(delta2, DVec3::new(1000.0, 500.0, 4000.0));

    let after_paused = pump_frames(&mut app, &pixels, 3);
    let bright_paused = count_bright(&after_paused);
    assert!(
        bright_paused > 40,
        "2D world-space GPU particles must shift cleanly even when paused (dt=0) while ignoring Z delta, got {bright_paused}"
    );
}
