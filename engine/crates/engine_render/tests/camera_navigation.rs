//! Integration tests for smooth RMB+WASD and mouse-free Vim FLY camera navigation.

use core::time::Duration;

use bevy_app::App;
use bevy_asset::{AssetApp, AssetPlugin};
use bevy_ecs::query::With;
use bevy_image::Image;
use bevy_input::{
    keyboard::KeyCode,
    mouse::{MouseButton, MouseMotion, MouseWheel},
    ButtonInput,
};
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use bevy_transform::components::Transform;
use bevy_window::WindowCloseRequested;
use engine_core::{EngineCorePlugin, WorldMode};
use engine_protocol::{InputModifiers, PointerButtonCode, ViewportInputEvent, ViewportMode};
use engine_render::{
    EditorCamera3d, EditorCameraState, EngineRenderPlugin, ViewportConfig, ViewportInputQueue,
};

fn setup_headless_render_app(mode: WorldMode) -> App {
    let mut app = App::new();
    app.insert_resource(mode)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1.0 / 60.0,
        )))
        .add_message::<MouseMotion>()
        .add_message::<MouseWheel>()
        .add_message::<WindowCloseRequested>()
        .add_plugins((
            TimePlugin,
            AssetPlugin {
                use_asset_processor_override: Some(false),
                ..Default::default()
            },
            EngineCorePlugin,
            EngineRenderPlugin,
        ))
        .init_asset::<Image>();
    app
}

fn camera_3d_translation(app: &mut App) -> bevy_math::Vec3 {
    let world = app.world_mut();
    let mut q = world.query_filtered::<&Transform, With<EditorCamera3d>>();
    q.single(world).expect("EditorCamera3d present").translation
}

#[test]
fn offscreen_rmb_wasd_moves_smoothly_across_eventless_app_updates() {
    let mut app = setup_headless_render_app(WorldMode::Mode3D);
    app.update();

    {
        let mut cam = app.world_mut().resource_mut::<EditorCameraState>();
        cam.focus = bevy_math::Vec3::ZERO;
        cam.yaw = 0.0;
        cam.pitch = 0.0;
    }
    app.update();
    let start_eye = camera_3d_translation(&mut app);

    {
        let mut queue = app.world_mut().resource_mut::<ViewportInputQueue>();
        queue.push(ViewportInputEvent::PointerButton {
            button: PointerButtonCode::Right,
            pressed: true,
            x: 320.0,
            y: 240.0,
            modifiers: InputModifiers::default(),
        });
        queue.push(ViewportInputEvent::Key {
            code: "KeyW".to_owned(),
            pressed: true,
            modifiers: InputModifiers::default(),
        });
    }

    // Run 20 frames with NO further input events: camera must move forward smoothly on every frame.
    let mut prev_z = start_eye.z;
    for frame in 0..20 {
        app.update();
        let eye = camera_3d_translation(&mut app);
        assert!(
            eye.z < prev_z,
            "EditorCamera3d must advance smoothly on eventless frame {frame} ({} vs {prev_z})",
            eye.z
        );
        prev_z = eye.z;
    }
    assert!(
        start_eye.z - prev_z > 1.0,
        "camera should travel steadily across 20 frames of holding RMB+W (moved {})",
        start_eye.z - prev_z
    );
}

#[test]
fn offscreen_vim_fly_navigates_without_mouse_across_app_updates() {
    let mut app = setup_headless_render_app(WorldMode::Mode3D);
    app.update();

    {
        let mut cam = app.world_mut().resource_mut::<EditorCameraState>();
        cam.focus = bevy_math::Vec3::ZERO;
        cam.yaw = 0.0;
        cam.pitch = 0.0;
    }
    app.update();
    let start_eye = camera_3d_translation(&mut app);

    {
        let mut queue = app.world_mut().resource_mut::<ViewportInputQueue>();
        queue.push(ViewportInputEvent::Key {
            code: "NavFlyForward".to_owned(),
            pressed: true,
            modifiers: InputModifiers::default(),
        });
        queue.push(ViewportInputEvent::Key {
            code: "NavLookLeft".to_owned(),
            pressed: true,
            modifiers: InputModifiers::default(),
        });
    }

    for _ in 0..20 {
        app.update();
    }

    let end_eye = camera_3d_translation(&mut app);
    let cam = app.world().resource::<EditorCameraState>();
    assert!(!cam.is_right_down());
    assert!(cam.yaw > 0.2, "NavLookLeft must rotate camera yaw smoothly (got {})", cam.yaw);
    assert!(
        end_eye.distance(start_eye) > 1.0,
        "NavFlyForward must move camera eye smoothly (moved {})",
        end_eye.distance(start_eye)
    );
}

#[test]
fn native_window_rmb_wasd_engages_eye_pivot_on_frame_one() {
    let mut app = setup_headless_render_app(WorldMode::Mode3D);
    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.world_mut().resource_mut::<ViewportConfig>().mode = ViewportMode::NativeWindow;
    app.update();

    {
        let mut cam = app.world_mut().resource_mut::<EditorCameraState>();
        cam.focus = bevy_math::Vec3::ZERO;
        cam.yaw = 0.0;
        cam.pitch = 0.0;
        cam.distance = 8.0;
    }
    app.update();

    // Press RMB + W + simultaneous mouse turn on frame 1 in NativeWindow mode.
    {
        let world = app.world_mut();
        world
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Right);
        world
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyW);
        world.write_message(MouseMotion {
            delta: bevy_math::Vec2::new(100.0, 0.0),
        });
    }
    let start_eye = camera_3d_translation(&mut app);
    app.update();
    let after_frame1 = camera_3d_translation(&mut app);
    // Eye-pivot look rotates around start_eye and only moves forward by frame-1 accel (< 0.15m),
    // NOT an 8m orbit arc (~4m lateral swing!).
    let lateral_delta = (after_frame1.x - start_eye.x).abs();
    assert!(
        lateral_delta < 0.25,
        "NativeWindow frame 1 RMB+W+mouse must rotate around eye instead of orbiting (dx={lateral_delta})"
    );
}
