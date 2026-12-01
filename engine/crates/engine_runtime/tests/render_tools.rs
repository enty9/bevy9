//! GPU smoke coverage for the editor's graphics previews and frame profiler.

use std::{thread, time::Duration};

use bevy::{
    asset::AssetPlugin,
    prelude::*,
    render::{pipelined_rendering::PipelinedRenderingPlugin, RenderPlugin},
    window::{ExitCondition, WindowPlugin},
    winit::WinitPlugin,
};
use engine_core::EngineCorePlugin;
use engine_render::{
    debug_view::{wireframe_supported, ViewportDebugView},
    profiler::{log_plugin, ProfilerCapture, ProfilerPlugin},
    EngineRenderPlugin, ViewportConfig, ViewportFrameChannel,
};
use engine_scene::{
    render_quality::{DebugPrepass, RenderProfile, RenderQuality, RenderQualityPlugin},
    EngineScenePlugin, MeshPrimitive3d, SceneCameraActivationPolicy, StandardMaterialDesc,
};

#[test]
#[ignore = "requires a graphics adapter; no window or display needed"]
fn offscreen_render_tools_preview_and_profile_real_frames() {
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
            .set(log_plugin())
            .disable::<WinitPlugin>()
            .disable::<PipelinedRenderingPlugin>(),
    )
    .insert_resource(SceneCameraActivationPolicy {
        allow_scene_cameras: false,
    })
    .insert_resource(ViewportConfig {
        width: 96,
        height: 64,
        show_grid: false,
        target_fps: 0,
        ..default()
    })
    .add_plugins((
        EngineCorePlugin,
        EngineScenePlugin,
        RenderQualityPlugin(RenderProfile::Low),
        EngineRenderPlugin,
        ProfilerPlugin,
    ));

    app.world_mut().spawn((
        MeshPrimitive3d::default(),
        StandardMaterialDesc {
            base_color: Color::srgb(0.9, 0.1, 0.05),
            ..default()
        },
        Transform::from_scale(Vec3::splat(1.7)),
    ));
    app.world_mut().spawn((
        DirectionalLight::default(),
        Transform::from_rotation(Quat::from_euler(EulerRot::XYZ, -0.75, 0.35, 0.0)),
    ));

    app.finish();
    app.cleanup();
    let capture = app.world().resource::<ProfilerCapture>().clone();
    let _ = capture.sample();

    let lit = capture_frame(&mut app);
    let _ = capture.sample();
    app.update();
    let sample = capture.sample();
    assert!(sample.frame.main_cpu_ms.is_some_and(|time| time > 0.0));
    assert!(sample.frame.render_cpu_ms.is_some_and(|time| time > 0.0));
    assert!(sample
        .frame
        .tracked_draw_calls
        .is_some_and(|draws| draws > 0));
    assert!(sample.frame.mesh_gpu_bytes.is_some_and(|bytes| bytes > 0));
    assert!(!sample.systems.is_empty());

    for (view, prepass) in [
        (ViewportDebugView::Normals, DebugPrepass::Normals),
        (ViewportDebugView::Depth, DebugPrepass::Depth),
        (ViewportDebugView::Unlit, DebugPrepass::Albedo),
    ] {
        *app.world_mut().resource_mut::<ViewportDebugView>() = view;
        let frame = capture_frame(&mut app);
        assert_eq!(app.world().resource::<RenderQuality>().debug, prepass);
        assert_ne!(frame, lit, "{view:?} must alter the rendered frame");
    }
    if wireframe_supported(app.world()) {
        *app.world_mut().resource_mut::<ViewportDebugView>() = ViewportDebugView::Wireframe;
        assert_ne!(capture_frame(&mut app), lit);
    }

    *app.world_mut().resource_mut::<ViewportDebugView>() = ViewportDebugView::Unlit;
    app.world_mut()
        .resource_mut::<SceneCameraActivationPolicy>()
        .allow_scene_cameras = true;
    assert_eq!(
        capture_frame(&mut app),
        lit,
        "PIE fallback uses the lit editor camera"
    );
    app.world_mut()
        .resource_mut::<SceneCameraActivationPolicy>()
        .allow_scene_cameras = false;

    *app.world_mut().resource_mut::<ViewportDebugView>() = ViewportDebugView::Lit;
    for quality in [
        RenderProfile::Medium,
        RenderProfile::High,
        RenderProfile::Ultra,
        RenderProfile::Low,
    ] {
        app.world_mut().resource_mut::<RenderQuality>().preview = Some(quality);
        let frame = capture_frame(&mut app);
        assert!(
            frame.chunks_exact(4).any(|p| p[0] > p[1] && p[0] > p[2]),
            "the cube must remain visible on {quality:?}"
        );
        assert_eq!(
            app.world().resource::<RenderQuality>().debug,
            DebugPrepass::None
        );
    }
}

fn capture_frame(app: &mut App) -> Vec<u8> {
    let frames = app.world().resource::<ViewportFrameChannel>().receiver();
    let mut last = None;
    for _ in 0..15 {
        app.update();
        last = frames.try_iter().last().or(last);
        thread::sleep(Duration::from_millis(8));
    }
    last.expect("offscreen viewport should produce frames")
        .pixels
}
