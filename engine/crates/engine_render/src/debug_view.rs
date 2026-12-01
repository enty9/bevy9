//! Non-serialized render diagnostics for the editor's 3D camera.

use bevy_app::{App, Plugin, PostUpdate};
use bevy_camera::Camera;
use bevy_dev_tools::render_debug::{RenderDebugMode, RenderDebugOverlay, RenderDebugOverlayPlugin};
use bevy_ecs::{
    entity::Entity,
    query::With,
    resource::Resource,
    schedule::IntoScheduleConfigs,
    system::{Commands, Query, Res, ResMut},
    world::World,
};
use bevy_pbr::wireframe::{WireframeConfig, WireframePlugin};
use bevy_render::{render_resource::WgpuFeatures, renderer::RenderDevice, RenderApp};
use engine_scene::{
    render_quality::{ApplyRenderQuality, DebugPrepass, RenderQuality},
    SceneCameraActivationPolicy,
};
use serde::{Deserialize, Serialize};

use crate::camera::EditorCamera3d;

/// Rendering diagnostic selected for the 3D editor camera.
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy, Resource, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewportDebugView {
    /// Regular scene output.
    #[default]
    Lit,
    /// Unlit base colors of opaque deferred geometry.
    Unlit,
    /// Draw triangle edges over the lit scene.
    Wireframe,
    /// Display the view's normal buffer.
    Normals,
    /// Display the view's depth buffer.
    Depth,
}

/// Installs Bevy's rendering overlays on graphics hosts.
pub(crate) struct DebugViewPlugin;

impl Plugin for DebugViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ViewportDebugView>();
        if app.get_sub_app(RenderApp).is_some() {
            app.add_plugins((RenderDebugOverlayPlugin, WireframePlugin::default()))
                .add_systems(PostUpdate, apply_debug_view.before(ApplyRenderQuality));
        }
    }
}

/// Whether the host's current GPU supports the wireframe path.
#[must_use]
pub fn wireframe_supported(world: &World) -> bool {
    support(world.get_resource::<RenderDevice>())
}

fn support(device: Option<&RenderDevice>) -> bool {
    device.is_some_and(|device| {
        device
            .features()
            .contains(WgpuFeatures::POLYGON_MODE_LINE | WgpuFeatures::IMMEDIATES)
    })
}

fn apply_debug_view(
    mut commands: Commands,
    view: Res<ViewportDebugView>,
    cameras: Query<(Entity, &Camera, Option<&RenderDebugOverlay>), With<EditorCamera3d>>,
    scene_policy: Option<Res<SceneCameraActivationPolicy>>,
    quality: Option<ResMut<RenderQuality>>,
    mut wireframe: ResMut<WireframeConfig>,
    device: Option<Res<RenderDevice>>,
) {
    // PIE may reuse the editor camera if no playable camera exists in the scene.
    let active = scene_policy.is_none_or(|policy| !policy.allow_scene_cameras)
        && cameras.iter().any(|(_, camera, _)| camera.is_active);
    let view = if active {
        *view
    } else {
        ViewportDebugView::Lit
    };
    let (prepass, overlay) = match view {
        ViewportDebugView::Unlit => (
            DebugPrepass::Albedo,
            Some(RenderDebugMode::DeferredBaseColor),
        ),
        ViewportDebugView::Normals => (DebugPrepass::Normals, Some(RenderDebugMode::Normal)),
        ViewportDebugView::Depth => (DebugPrepass::Depth, Some(RenderDebugMode::Depth)),
        _ => (DebugPrepass::None, None),
    };
    if let Some(mut quality) = quality
        && quality.debug != prepass
    {
        quality.debug = prepass;
    }
    let draw_edges = view == ViewportDebugView::Wireframe && support(device.as_deref());
    if wireframe.global != draw_edges {
        wireframe.global = draw_edges;
    }
    for (entity, camera, applied) in &cameras {
        match overlay.filter(|_| camera.is_active) {
            Some(mode) if applied.is_none_or(|applied| applied.mode != mode) => {
                commands.entity(entity).insert(RenderDebugOverlay {
                    enabled: true,
                    mode,
                    opacity: 1.0,
                });
            }
            None if applied.is_some() => {
                commands.entity(entity).remove::<RenderDebugOverlay>();
            }
            _ => {}
        }
    }
}
