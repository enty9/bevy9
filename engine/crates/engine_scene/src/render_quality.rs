//! Render defaults shared by the editor host and the standalone player.

use bevy_anti_alias::{
    smaa::{Smaa, SmaaPreset},
    taa::TemporalAntiAliasing,
};
use bevy_app::{App, Plugin, PostUpdate};
use bevy_asset::{AssetEventSystems, Assets};
use bevy_camera::{Camera2d, Camera3d, Hdr};
use bevy_core_pipeline::prepass::{
    DeferredPrepass, DepthPrepass, MotionVectorPrepass, NormalPrepass,
};
use bevy_ecs::{
    change_detection::{DetectChanges, Ref},
    entity::Entity,
    query::Without,
    resource::Resource,
    schedule::{IntoScheduleConfigs, SystemSet},
    system::{Commands, Local, Query, Res, ResMut},
};
use bevy_light::{DirectionalLightShadowMap, PointLightShadowMap, VolumetricFog};
use bevy_pbr::{
    DefaultOpaqueRendererMethod, ScreenSpaceAmbientOcclusion,
    ScreenSpaceAmbientOcclusionQualityLevel, ScreenSpaceReflections, StandardMaterial,
};
use bevy_post_process::bloom::Bloom;
use bevy_render::{
    camera::{MipBias, TemporalJitter},
    view::Msaa,
};
pub use engine_core::manifest::settings::RenderProfile;

/// The selected preset and the editor's transient viewport overrides.
#[derive(Resource, Debug, Default)]
pub struct RenderQuality {
    /// Profile loaded from `project.toml`.
    pub project: RenderProfile,
    /// Per-session override. `None` uses the project's profile.
    pub preview: Option<RenderProfile>,
    /// Prepass override for the active editor camera.
    pub debug: DebugPrepass,
}

impl RenderQuality {
    /// The resolved graphics quality for this session.
    pub fn profile(&self) -> RenderProfile {
        self.preview.unwrap_or(self.project)
    }
}

/// Additional buffer required to display a diagnostic view.
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub enum DebugPrepass {
    /// No debug buffers needed.
    #[default]
    None,
    /// Read view depth.
    Depth,
    /// Read the normal prepass.
    Normals,
    /// Read the base color from the deferred G-buffer.
    Albedo,
}

/// Applies the current profile to 2D and 3D cameras before render-world extraction.
pub struct RenderQualityPlugin(pub RenderProfile);

/// Applies camera components and render resources after editor mode selection.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ApplyRenderQuality;

impl Plugin for RenderQualityPlugin {
    fn build(&self, app: &mut App) {
        let (directional, point) = self.0.shadow_map_sizes();
        app.insert_resource(DirectionalLightShadowMap { size: directional })
            .insert_resource(PointLightShadowMap { size: point })
            .insert_resource(RenderQuality {
                project: self.0,
                ..Default::default()
            })
            .add_systems(
                PostUpdate,
                (apply_cameras, apply_renderer)
                    .in_set(ApplyRenderQuality)
                    .before(AssetEventSystems),
            );
    }
}

fn apply_cameras(
    mut commands: Commands,
    quality: Res<RenderQuality>,
    cameras_2d: Query<(Entity, Ref<Camera2d>), Without<Camera3d>>,
    cameras_3d: Query<(Entity, Ref<Camera3d>)>,
    mut previous: Local<Option<(RenderProfile, DebugPrepass)>>,
) {
    let profile = quality.profile();
    let changed = *previous != Some((profile, quality.debug));
    *previous = Some((profile, quality.debug));
    for (entity, camera) in &cameras_2d {
        if changed || camera.is_added() {
            let mut camera = commands.entity(entity);
            camera.insert(Msaa::Off);
            if profile == RenderProfile::Low {
                camera.remove::<Smaa>();
            } else {
                camera.insert(Smaa {
                    preset: if profile == RenderProfile::Medium {
                        SmaaPreset::Medium
                    } else {
                        SmaaPreset::High
                    },
                });
            }
        }
    }
    for (entity, camera) in &cameras_3d {
        if !changed && !camera.is_added() {
            continue;
        }
        let mut camera = commands.entity(entity);
        camera.insert(Msaa::Off).remove::<(
            Hdr,
            Smaa,
            TemporalAntiAliasing,
            TemporalJitter,
            MipBias,
            DepthPrepass,
            NormalPrepass,
            MotionVectorPrepass,
            DeferredPrepass,
            ScreenSpaceAmbientOcclusion,
            ScreenSpaceReflections,
            Bloom,
            VolumetricFog,
        )>();
        // Debug buffers show one frame's data, so don't temporally blend them.
        let debug = quality.debug;
        if debug == DebugPrepass::None {
            match profile {
                RenderProfile::Low => {}
                RenderProfile::Medium => {
                    camera.insert(Smaa {
                        preset: SmaaPreset::Medium,
                    });
                }
                RenderProfile::High | RenderProfile::Ultra => {
                    camera.insert((
                        Hdr,
                        TemporalAntiAliasing::default(),
                        Bloom::NATURAL,
                        ScreenSpaceAmbientOcclusion {
                            quality_level: if profile == RenderProfile::Ultra {
                                ScreenSpaceAmbientOcclusionQualityLevel::High
                            } else {
                                ScreenSpaceAmbientOcclusionQualityLevel::Medium
                            },
                            ..Default::default()
                        },
                    ));
                    if profile == RenderProfile::Ultra {
                        camera.insert((
                            ScreenSpaceReflections::default(),
                            VolumetricFog {
                                jitter: 0.02,
                                ..Default::default()
                            },
                        ));
                    }
                }
            }
        } else {
            camera.insert(DepthPrepass);
            match debug {
                DebugPrepass::Normals => {
                    camera.insert(NormalPrepass);
                }
                DebugPrepass::Albedo => {
                    camera.insert(DeferredPrepass);
                }
                _ => {}
            }
            // Ultra's standard materials stay deferred while visualizing other buffers.
            if profile == RenderProfile::Ultra {
                camera.insert(DeferredPrepass);
            }
        }
    }
}

fn apply_renderer(
    quality: Res<RenderQuality>,
    mut previous: Local<Option<(RenderProfile, bool)>>,
    mut directional: ResMut<DirectionalLightShadowMap>,
    mut point: ResMut<PointLightShadowMap>,
    default_method: Option<ResMut<DefaultOpaqueRendererMethod>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let profile = quality.profile();
    let deferred = profile == RenderProfile::Ultra || quality.debug == DebugPrepass::Albedo;
    if *previous == Some((profile, deferred)) {
        return;
    }
    let was_deferred = previous.is_some_and(|(_, deferred)| deferred);
    *previous = Some((profile, deferred));
    let sizes = profile.shadow_map_sizes();
    if directional.size != sizes.0 {
        directional.size = sizes.0;
    }
    if point.size != sizes.1 {
        point.size = sizes.1;
    }
    if let Some(mut method) = default_method
        && deferred != was_deferred
    {
        *method = if deferred {
            DefaultOpaqueRendererMethod::deferred()
        } else {
            DefaultOpaqueRendererMethod::forward()
        };
        if let Some(mut materials) = materials {
            // `Auto` is resolved at GPU material preparation, not per draw.
            for _ in materials.iter_mut() {}
        }
    }
}
