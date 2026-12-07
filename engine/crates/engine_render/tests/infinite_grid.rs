//! Integration tests for the infinite 2D/3D editor viewport grid.

use bevy_app::App;
use bevy_asset::{AssetApp, AssetPlugin};
use bevy_gizmos::{gizmos::GizmoStorage, GizmoPlugin};
use bevy_image::Image;
use bevy_input::mouse::{MouseMotion, MouseWheel};
use bevy_math::{Vec2, Vec3};
use bevy_time::TimePlugin;
use bevy_window::WindowCloseRequested;
use engine_core::{EngineCorePlugin, WorldMode};
use engine_protocol::ViewportCameraMode;
use engine_render::{
    grid::{compute_grid_2d_lod, compute_grid_3d_lod, grid_line_index_range, radial_grid_fade},
    EditorCameraState, EditorGridGizmoGroup, EngineRenderPlugin, ViewportConfig,
};

#[test]
fn infinite_editor_grid_system_runs_cleanly_in_3d_and_2d_at_far_distances() {
    let mut app = App::new();
    app.insert_resource(WorldMode::Hybrid)
        .add_message::<MouseMotion>()
        .add_message::<MouseWheel>()
        .add_message::<WindowCloseRequested>()
        .add_plugins((
            TimePlugin,
            AssetPlugin {
                use_asset_processor_override: Some(false),
                ..Default::default()
            },
            GizmoPlugin,
            EngineCorePlugin,
            EngineRenderPlugin,
        ))
        .init_asset::<Image>();

    // 3D mode at origin and far from origin.
    app.update();
    assert!(app
        .world()
        .contains_resource::<GizmoStorage<EditorGridGizmoGroup, ()>>());
    {
        let mut cam_state = app.world_mut().resource_mut::<EditorCameraState>();
        cam_state.focus = Vec3::new(15_000.0, 120.0, -8_500.0);
        cam_state.distance = 80.0;
    }
    app.update();

    // 2D mode far from origin and zoomed out/in.
    app.world_mut().resource_mut::<ViewportConfig>().camera_mode = ViewportCameraMode::Mode2D;
    {
        let mut cam_state = app.world_mut().resource_mut::<EditorCameraState>();
        cam_state.center_2d = Vec2::new(-42_000.0, 27_500.0);
        cam_state.zoom_2d = 8.0;
    }
    app.update();

    app.world_mut().resource_mut::<EditorCameraState>().zoom_2d = 0.1;
    app.update();

    // Disabling grid skips cleanly.
    app.world_mut().resource_mut::<ViewportConfig>().show_grid = false;
    app.update();

    // Sanity check LOD helpers across extreme scales.
    let lod3d = compute_grid_3d_lod(120.0);
    assert!(lod3d.tiers[0].step >= 10.0);
    assert!(lod3d.axis_radius >= 240.0);
    let lod2d = compute_grid_2d_lod(8.0);
    assert!(lod2d.tiers[0].step >= 64.0);
    assert!(grid_line_index_range(-50_000.0, -49_000.0, 64.0, 256).is_some());
    assert_eq!(radial_grid_fade(100.0, 100.0), 0.0);
}
