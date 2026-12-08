//! 2D dynamic lighting, world-space normal-map G-buffer, and SDF soft-penumbra 2D shadow pass.

use std::borrow::Cow;

use bevy_app::{App, Plugin};
use bevy_asset::{AssetId, Assets, Handle};
use bevy_camera::{visibility::InheritedVisibility, Camera2d};
use bevy_color::{ColorToComponents, LinearRgba};
use bevy_core_pipeline::{Core2d, Core2dSystems};
use bevy_ecs::{
    component::Component,
    entity::Entity,
    query::With,
    resource::Resource,
    schedule::{IntoScheduleConfigs, SystemSet},
    system::{Commands, Query, Res, ResMut},
};
use bevy_image::Image;
use bevy_math::{ops, EulerRot, Mat4, UVec4, Vec2, Vec4};
use bevy_render::{
    camera::ExtractedCamera,
    render_asset::RenderAssets,
    render_resource::{
        binding_types::{sampler, storage_buffer_read_only, texture_2d, uniform_buffer},
        BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
        ColorTargetState, ColorWrites, Extent3d, FilterMode, FragmentState, LoadOp,
        MultisampleState, Operations, PipelineCache, PrimitiveState, PrimitiveTopology,
        RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor, Sampler,
        SamplerBindingType, SamplerDescriptor, ShaderStages, ShaderType, SpecializedRenderPipeline,
        SpecializedRenderPipelines, StorageBuffer, StoreOp, TextureDescriptor, TextureDimension,
        TextureFormat, TextureSampleType, TextureUsages, UniformBuffer, VertexState,
    },
    renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery},
    texture::{CachedTexture, FallbackImage, GpuImage, TextureCache},
    view::{ExtractedView, ViewTarget},
    Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
};
use bevy_shader::Shader;
use bevy_sprite::Sprite;
use bevy_transform::components::GlobalTransform;
use uuid::Uuid;

use crate::{
    components::{
        DirectionalLight2d, Lighting2dSettings, NormalMap2d, PointLight2d, ShadowCaster2d,
        ShadowCaster2dShape, SpotLight2d,
    },
    ResolvedNormalMap2d, VfxOptions,
};

const NORMAL_2D_SHADER_UUID: Uuid = Uuid::from_u128(0x9b6e_34a1_57f4_4b90_8f11_1a8b_0100_0003);
const LIGHTING_2D_SHADER_UUID: Uuid = Uuid::from_u128(0x9b6e_34a1_57f4_4b90_8f11_1a8b_0100_0004);
const NORMAL_BUFFER_FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;

const MAX_LIGHTS_2D: usize = 128;
const MAX_CASTERS_2D: usize = 256;

/// Render-schedule system set for the 2D lighting & soft shadow pass in `Core2d`.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Lighting2dPassSet;

/// Installs the 2D normal-map pass and fullscreen 2D dynamic lighting + soft shadow pass into `Core2d`.
pub(crate) struct Lighting2dRenderPlugin;

impl Plugin for Lighting2dRenderPlugin {
    fn build(&self, app: &mut App) {
        if let Some(mut shaders) = app.world_mut().get_resource_mut::<Assets<Shader>>() {
            let _ = shaders.insert(
                NORMAL_2D_SHADER_UUID,
                Shader::from_wgsl(
                    include_str!("shaders/normal_2d.wgsl"),
                    "engine_vfx/normal_2d.wgsl",
                ),
            );
            let _ = shaders.insert(
                LIGHTING_2D_SHADER_UUID,
                Shader::from_wgsl(
                    include_str!("shaders/lighting_2d.wgsl"),
                    "engine_vfx/lighting_2d.wgsl",
                ),
            );
        }

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };

        render_app
            .init_resource::<ExtractedLighting2dFrame>()
            .init_resource::<GpuLighting2dBuffers>()
            .init_resource::<Lighting2dPipelinesState>()
            .init_resource::<SpecializedRenderPipelines<Lighting2dPostPipeline>>()
            .add_systems(ExtractSchedule, extract_lighting_2d)
            .add_systems(
                Render,
                (
                    prepare_lighting_2d_buffers.in_set(RenderSystems::PrepareResources),
                    prepare_lighting_2d_views.in_set(RenderSystems::PrepareBindGroups),
                ),
            )
            .add_systems(
                Core2d,
                render_lighting_2d_pass
                    .in_set(Lighting2dPassSet)
                    .in_set(Core2dSystems::EarlyPostProcess),
            );
    }
}

#[derive(Clone, ShaderType)]
struct GpuLighting2dCameraUniform {
    clip_from_world: Mat4,
    world_from_clip: Mat4,
    viewport_rect: Vec4,
}

#[derive(Clone, ShaderType)]
struct GpuNormalQuad2dUniform {
    pos_size: Vec4,
    rot_params: Vec4,
    flags: UVec4,
}

#[derive(Clone, Default, ShaderType)]
struct GpuLighting2dUniform {
    ambient_and_shadow: Vec4,
    specular_and_bg: Vec4,
    counts: UVec4,
}

#[derive(Clone, Copy, Default, ShaderType)]
struct GpuLight2d {
    pos_radius_falloff: Vec4,
    color_height: Vec4,
    dir_cone: Vec4,
    meta: Vec4,
}

#[derive(Clone, Copy, Default, ShaderType)]
struct GpuShadowCaster2d {
    pos_size: Vec4,
    rot_meta: Vec4,
}

#[derive(Clone)]
struct ExtractedNormalQuad2d {
    uniform: GpuNormalQuad2dUniform,
    texture: Option<AssetId<Image>>,
}

#[derive(Resource, Default)]
struct ExtractedLighting2dFrame {
    active: bool,
    settings: GpuLighting2dUniformDefault,
    lights: Vec<GpuLight2d>,
    casters: Vec<GpuShadowCaster2d>,
    normal_quads: Vec<ExtractedNormalQuad2d>,
}

#[derive(Clone)]
struct GpuLighting2dUniformDefault(GpuLighting2dUniform);

impl Default for GpuLighting2dUniformDefault {
    fn default() -> Self {
        Self(GpuLighting2dUniform {
            ambient_and_shadow: Vec4::new(0.1, 0.1, 0.15, 0.9),
            specular_and_bg: Vec4::new(24.0, 0.35, 0.0, 0.0),
            counts: UVec4::new(0, 0, 48, 0),
        })
    }
}

#[derive(Resource, Default)]
struct GpuLighting2dBuffers {
    settings_uniform: UniformBuffer<GpuLighting2dUniform>,
    lights_storage: StorageBuffer<Vec<GpuLight2d>>,
    casters_storage: StorageBuffer<Vec<GpuShadowCaster2d>>,
    normal_quad_bind_groups: Vec<BindGroup>,
}

struct Lighting2dPipelines {
    camera_layout: BindGroupLayoutDescriptor,
    normal_quad_layout: BindGroupLayoutDescriptor,
    normal_pipeline: bevy_render::render_resource::CachedRenderPipelineId,
    lighting_layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    post_pipeline: Lighting2dPostPipeline,
}

#[derive(Resource, Default)]
struct Lighting2dPipelinesState {
    inner: Option<Lighting2dPipelines>,
}

#[derive(Clone)]
struct Lighting2dPostPipeline {
    shader: Handle<Shader>,
    lighting_layout: BindGroupLayoutDescriptor,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Lighting2dPostKey {
    format: TextureFormat,
}

impl SpecializedRenderPipeline for Lighting2dPostPipeline {
    type Key = Lighting2dPostKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("engine_vfx_lighting_2d_post_pipeline".into()),
            layout: vec![self.lighting_layout.clone()],
            vertex: VertexState {
                shader: self.shader.clone(),
                entry_point: Some(Cow::Borrowed("vs_main")),
                ..Default::default()
            },
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: MultisampleState::default(),
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                entry_point: Some(Cow::Borrowed("fs_main")),
                targets: vec![Some(ColorTargetState {
                    format: key.format,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                ..Default::default()
            }),
            immediate_size: 0,
            zero_initialize_workgroup_memory: false,
        }
    }
}

#[derive(Component)]
struct Lighting2dViewResources {
    normal_buffer: CachedTexture,
    camera_bind_group: BindGroup,
    lighting_bg_a: (bevy_render::render_resource::TextureViewId, BindGroup),
    lighting_bg_b: (bevy_render::render_resource::TextureViewId, BindGroup),
}

fn create_lighting_2d_pipelines(
    render_device: &RenderDevice,
    pipeline_cache: &PipelineCache,
) -> Lighting2dPipelines {
    let camera_layout = BindGroupLayoutDescriptor::new(
        "engine_vfx_lighting_2d_camera_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX_FRAGMENT,
            (uniform_buffer::<GpuLighting2dCameraUniform>(false),),
        ),
    );

    let normal_quad_layout = BindGroupLayoutDescriptor::new(
        "engine_vfx_normal_2d_quad_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX_FRAGMENT,
            (
                uniform_buffer::<GpuNormalQuad2dUniform>(false),
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
            ),
        ),
    );

    let normal_shader: Handle<Shader> = Handle::Uuid(NORMAL_2D_SHADER_UUID, Default::default());
    let normal_pipeline = pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("engine_vfx_normal_2d_pipeline".into()),
        layout: vec![camera_layout.clone(), normal_quad_layout.clone()],
        vertex: VertexState {
            shader: normal_shader.clone(),
            entry_point: Some(Cow::Borrowed("vs_main")),
            ..Default::default()
        },
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleList,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: MultisampleState::default(),
        fragment: Some(FragmentState {
            shader: normal_shader,
            entry_point: Some(Cow::Borrowed("fs_main")),
            targets: vec![Some(ColorTargetState {
                format: NORMAL_BUFFER_FORMAT,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
            ..Default::default()
        }),
        immediate_size: 0,
        zero_initialize_workgroup_memory: false,
    });

    let lighting_layout = BindGroupLayoutDescriptor::new(
        "engine_vfx_lighting_2d_post_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<GpuLighting2dCameraUniform>(false),
                uniform_buffer::<GpuLighting2dUniform>(false),
                storage_buffer_read_only::<Vec<GpuLight2d>>(false),
                storage_buffer_read_only::<Vec<GpuShadowCaster2d>>(false),
            ),
        ),
    );

    let sampler = render_device.create_sampler(&SamplerDescriptor {
        label: Some("engine_vfx_lighting_2d_sampler"),
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..Default::default()
    });

    let lighting_shader = Handle::Uuid(LIGHTING_2D_SHADER_UUID, Default::default());

    Lighting2dPipelines {
        camera_layout,
        normal_quad_layout,
        normal_pipeline,
        lighting_layout: lighting_layout.clone(),
        sampler,
        post_pipeline: Lighting2dPostPipeline {
            shader: lighting_shader,
            lighting_layout,
        },
    }
}

type ExtractPointLight2dQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static PointLight2d,
        &'static GlobalTransform,
        Option<&'static InheritedVisibility>,
    ),
>;

type ExtractSpotLight2dQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static SpotLight2d,
        &'static GlobalTransform,
        Option<&'static InheritedVisibility>,
    ),
>;

type ExtractShadowCaster2dQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static ShadowCaster2d,
        &'static GlobalTransform,
        Option<&'static InheritedVisibility>,
    ),
>;

type ExtractNormalMap2dQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static NormalMap2d,
        &'static GlobalTransform,
        Option<&'static Sprite>,
        Option<&'static ResolvedNormalMap2d>,
        Option<&'static InheritedVisibility>,
    ),
>;

#[allow(clippy::too_many_arguments)]
fn extract_lighting_2d(
    mut frame: ResMut<ExtractedLighting2dFrame>,
    options: Extract<Option<Res<VfxOptions>>>,
    images: Extract<Option<Res<Assets<Image>>>>,
    settings_q: Extract<Query<&Lighting2dSettings>>,
    point_lights: Extract<ExtractPointLight2dQuery>,
    spot_lights: Extract<ExtractSpotLight2dQuery>,
    dir_lights: Extract<Query<(Entity, &DirectionalLight2d, Option<&InheritedVisibility>)>>,
    casters: Extract<ExtractShadowCaster2dQuery>,
    normal_maps: Extract<ExtractNormalMap2dQuery>,
) {
    frame.lights.clear();
    frame.casters.clear();
    frame.normal_quads.clear();

    let Some(opts) = options.as_deref() else {
        frame.active = false;
        return;
    };
    if !opts.lighting_2d {
        frame.active = false;
        return;
    }

    let scene_settings = settings_q.iter().next().cloned().unwrap_or_default();
    if !scene_settings.enabled
        || (point_lights.is_empty() && spot_lights.is_empty() && dir_lights.is_empty())
    {
        frame.active = false;
        return;
    }

    frame.active = true;

    let mut collected_lights: Vec<(u64, GpuLight2d)> = Vec::new();
    for (entity, light, tf, vis) in &point_lights {
        if !light.enabled || vis.is_some_and(|v| !v.get()) {
            continue;
        }
        let pos = tf.translation();
        let linear: LinearRgba = light.color.into();
        let ci = Vec4::from_array(linear.to_f32_array()) * light.intensity.max(0.0);
        collected_lights.push((
            entity.to_bits(),
            GpuLight2d {
                pos_radius_falloff: Vec4::new(
                    pos.x,
                    pos.y,
                    light.radius.max(0.1),
                    light.falloff.max(0.1),
                ),
                color_height: Vec4::new(ci.x, ci.y, ci.z, light.height.max(1.0)),
                dir_cone: Vec4::new(1.0, 0.0, 1.0, 0.0),
                meta: Vec4::new(
                    0.0,
                    if light.cast_shadows { 1.0 } else { 0.0 },
                    light.shadow_softness.max(0.0),
                    0.0,
                ),
            },
        ));
    }

    for (entity, light, tf, vis) in &spot_lights {
        if !light.enabled || vis.is_some_and(|v| !v.get()) {
            continue;
        }
        let (_scale, rot, pos) = tf.to_scale_rotation_translation();
        let (_, _, z_rot) = rot.to_euler(EulerRot::XYZ);
        let angle = z_rot + light.direction_deg.to_radians();
        let dir = Vec2::new(ops::cos(angle), ops::sin(angle));
        let inner = light.inner_cone_deg.clamp(0.5, 179.0).to_radians();
        let outer = light
            .outer_cone_deg
            .clamp(light.inner_cone_deg.clamp(0.5, 179.0) + 0.5, 180.0)
            .to_radians();
        let linear: LinearRgba = light.color.into();
        let ci = Vec4::from_array(linear.to_f32_array()) * light.intensity.max(0.0);
        collected_lights.push((
            entity.to_bits(),
            GpuLight2d {
                pos_radius_falloff: Vec4::new(
                    pos.x,
                    pos.y,
                    light.radius.max(0.1),
                    light.falloff.max(0.1),
                ),
                color_height: Vec4::new(ci.x, ci.y, ci.z, light.height.max(1.0)),
                dir_cone: Vec4::new(dir.x, dir.y, ops::cos(inner), ops::cos(outer)),
                meta: Vec4::new(
                    1.0,
                    if light.cast_shadows { 1.0 } else { 0.0 },
                    light.shadow_softness.max(0.0),
                    0.0,
                ),
            },
        ));
    }

    for (entity, light, vis) in &dir_lights {
        if !light.enabled || vis.is_some_and(|v| !v.get()) {
            continue;
        }
        let dir = light
            .direction
            .try_normalize()
            .unwrap_or(Vec2::new(0.6, -0.8));
        let linear: LinearRgba = light.color.into();
        let ci = Vec4::from_array(linear.to_f32_array()) * light.intensity.max(0.0);
        collected_lights.push((
            entity.to_bits(),
            GpuLight2d {
                pos_radius_falloff: Vec4::new(0.0, 0.0, light.shadow_distance.max(1.0), 1.0),
                color_height: Vec4::new(ci.x, ci.y, ci.z, light.elevation.max(0.05)),
                dir_cone: Vec4::new(dir.x, dir.y, 1.0, 0.0),
                meta: Vec4::new(
                    2.0,
                    if light.cast_shadows { 1.0 } else { 0.0 },
                    light.shadow_softness.max(0.0),
                    0.0,
                ),
            },
        ));
    }

    collected_lights.sort_by_key(|(id, _)| *id);
    frame.lights.extend(
        collected_lights
            .into_iter()
            .take(MAX_LIGHTS_2D)
            .map(|(_, l)| l),
    );
    if frame.lights.is_empty() {
        frame.active = false;
        return;
    }

    let mut collected_casters: Vec<(u64, GpuShadowCaster2d)> = Vec::new();
    for (entity, caster, tf, vis) in &casters {
        if !caster.enabled || vis.is_some_and(|v| !v.get()) {
            continue;
        }
        let (scale, rot, pos) = tf.to_scale_rotation_translation();
        let (_, _, z_rot) = rot.to_euler(EulerRot::XYZ);
        let c = ops::cos(z_rot);
        let s = ops::sin(z_rot);
        let rotate_2d = |v: Vec2| Vec2::new(v.x * c - v.y * s, v.x * s + v.y * c);
        let scale_2d = Vec2::new(scale.x.abs().max(0.001), scale.y.abs().max(0.001));
        let world_center = pos.truncate() + rotate_2d(caster.offset * scale_2d);
        let self_bit = if caster.self_shadow { 4u32 } else { 0u32 };

        let (pos_size, kind) = match caster.shape {
            ShadowCaster2dShape::Circle { radius } => {
                let r = radius.max(0.1) * scale_2d.x.max(scale_2d.y);
                (Vec4::new(world_center.x, world_center.y, r, 0.0), 0u32)
            }
            ShadowCaster2dShape::Box { half_extents } => {
                let he = (half_extents * scale_2d).max(Vec2::splat(0.1));
                (Vec4::new(world_center.x, world_center.y, he.x, he.y), 1u32)
            }
            ShadowCaster2dShape::Segment { start, end } => {
                let ws = world_center + rotate_2d(start * scale_2d);
                let we = world_center + rotate_2d(end * scale_2d);
                (Vec4::new(ws.x, ws.y, we.x, we.y), 2u32)
            }
        };

        collected_casters.push((
            entity.to_bits(),
            GpuShadowCaster2d {
                pos_size,
                rot_meta: Vec4::new(
                    c,
                    s,
                    caster.opacity.clamp(0.0, 1.0),
                    (kind | self_bit) as f32,
                ),
            },
        ));
    }

    collected_casters.sort_by_key(|(id, _)| *id);
    frame.casters.extend(
        collected_casters
            .into_iter()
            .take(MAX_CASTERS_2D)
            .map(|(_, c)| c),
    );

    let image_assets = images.as_deref();
    let mut collected_quads: Vec<(f32, u64, ExtractedNormalQuad2d)> = Vec::new();
    for (entity, nmap, tf, sprite, resolved_tex, vis) in &normal_maps {
        if vis.is_some_and(|v| !v.get()) {
            continue;
        }
        let (scale, rot, pos) = tf.to_scale_rotation_translation();
        let (_, _, z_rot) = rot.to_euler(EulerRot::XYZ);
        let base_size = nmap
            .size_override
            .or_else(|| sprite.and_then(|s| s.custom_size))
            .or_else(|| sprite.and_then(|s| s.rect.map(|r| r.size())))
            .or_else(|| {
                sprite.and_then(|s| {
                    image_assets
                        .and_then(|imgs| imgs.get(&s.image))
                        .map(Image::size_f32)
                })
            })
            .unwrap_or(Vec2::splat(64.0));
        let half_size = Vec2::new(
            (base_size.x * scale.x.abs() * 0.5).max(0.5),
            (base_size.y * scale.y.abs() * 0.5).max(0.5),
        );
        let tex_id = resolved_tex.and_then(|r| r.handle.as_ref().map(Handle::id));
        let (flip_x, flip_y_sprite) = sprite.map_or((false, false), |s| (s.flip_x, s.flip_y));

        collected_quads.push((
            pos.z,
            entity.to_bits(),
            ExtractedNormalQuad2d {
                uniform: GpuNormalQuad2dUniform {
                    pos_size: Vec4::new(pos.x, pos.y, half_size.x, half_size.y),
                    rot_params: Vec4::new(
                        ops::cos(z_rot),
                        ops::sin(z_rot),
                        nmap.strength.clamp(0.0, 4.0),
                        pos.z,
                    ),
                    flags: UVec4::new(
                        u32::from(tex_id.is_some()),
                        u32::from(nmap.flip_y),
                        u32::from(flip_x),
                        u32::from(flip_y_sprite),
                    ),
                },
                texture: tex_id,
            },
        ));
    }

    // Painter's back-to-front order matching Bevy Transparent2d so front normal quads win.
    collected_quads.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    frame
        .normal_quads
        .extend(collected_quads.into_iter().map(|(_, _, q)| q));

    let ambient_lin: LinearRgba = scene_settings.ambient_color.into();
    let ambient_rgb = Vec4::from_array(ambient_lin.to_f32_array())
        * scene_settings.ambient_intensity.max(0.0);

    frame.settings = GpuLighting2dUniformDefault(GpuLighting2dUniform {
        ambient_and_shadow: Vec4::new(
            ambient_rgb.x,
            ambient_rgb.y,
            ambient_rgb.z,
            scene_settings.shadow_strength.clamp(0.0, 1.0),
        ),
        specular_and_bg: Vec4::new(
            scene_settings.specular_power.max(1.0),
            scene_settings.specular_intensity.max(0.0),
            if scene_settings.affect_background {
                1.0
            } else {
                0.0
            },
            0.0,
        ),
        counts: UVec4::new(
            frame.lights.len() as u32,
            frame.casters.len() as u32,
            opts.shadow_ray_steps.clamp(8, 256),
            1,
        ),
    });
}

#[allow(clippy::too_many_arguments)]
fn prepare_lighting_2d_buffers(
    frame: Res<ExtractedLighting2dFrame>,
    mut buffers: ResMut<GpuLighting2dBuffers>,
    mut pipelines_state: ResMut<Lighting2dPipelinesState>,
    pipeline_cache: Res<PipelineCache>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    fallback_image: Res<FallbackImage>,
) {
    buffers.normal_quad_bind_groups.clear();
    if !frame.active || frame.lights.is_empty() {
        return;
    }
    let pipelines = pipelines_state
        .inner
        .get_or_insert_with(|| create_lighting_2d_pipelines(&render_device, &pipeline_cache));

    buffers.settings_uniform.set(frame.settings.0.clone());
    buffers
        .settings_uniform
        .write_buffer(&render_device, &render_queue);

    let lights = if frame.lights.is_empty() {
        vec![GpuLight2d::default()]
    } else {
        frame.lights.clone()
    };
    buffers.lights_storage.set(lights);
    buffers
        .lights_storage
        .write_buffer(&render_device, &render_queue);

    let casters = if frame.casters.is_empty() {
        vec![GpuShadowCaster2d::default()]
    } else {
        frame.casters.clone()
    };
    buffers.casters_storage.set(casters);
    buffers
        .casters_storage
        .write_buffer(&render_device, &render_queue);

    let quad_bgl = pipeline_cache.get_bind_group_layout(&pipelines.normal_quad_layout);
    for quad in &frame.normal_quads {
        let resolved_img = quad.texture.and_then(|id| gpu_images.get(id));
        let mut uniform_data = quad.uniform.clone();
        match resolved_img {
            None => {
                uniform_data.flags.x = 0;
            }
            Some(img) if img.texture_descriptor.format.is_srgb() => {
                uniform_data.flags.x = 2;
            }
            Some(_) => {
                uniform_data.flags.x = 1;
            }
        }
        let mut ub = UniformBuffer::from(uniform_data);
        ub.write_buffer(&render_device, &render_queue);
        if let Some(binding) = ub.binding() {
            let tex_view = resolved_img
                .map_or(&fallback_image.d2.texture_view, |img| &img.texture_view);
            let bg = render_device.create_bind_group(
                "engine_vfx_normal_2d_quad_bg",
                &quad_bgl,
                &BindGroupEntries::sequential((binding, tex_view, &pipelines.sampler)),
            );
            buffers.normal_quad_bind_groups.push(bg);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_lighting_2d_views(
    mut commands: Commands,
    frame: Res<ExtractedLighting2dFrame>,
    buffers: Res<GpuLighting2dBuffers>,
    views: Query<(Entity, &ExtractedCamera, &ExtractedView, &ViewTarget), With<Camera2d>>,
    pipelines_state: Res<Lighting2dPipelinesState>,
    pipeline_cache: Res<PipelineCache>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    mut texture_cache: ResMut<TextureCache>,
) {
    if !frame.active || frame.lights.is_empty() {
        return;
    }
    let Some(pipelines) = pipelines_state.inner.as_ref() else {
        return;
    };
    let (Some(settings_binding), Some(lights_binding), Some(casters_binding)) = (
        buffers.settings_uniform.binding(),
        buffers.lights_storage.binding(),
        buffers.casters_storage.binding(),
    ) else {
        return;
    };

    let camera_bgl = pipeline_cache.get_bind_group_layout(&pipelines.camera_layout);
    let lighting_bgl = pipeline_cache.get_bind_group_layout(&pipelines.lighting_layout);

    for (entity, extracted_camera, extracted_view, view_target) in &views {
        let size = view_target.main_texture().size();
        let normal_buffer = texture_cache.get(
            &render_device,
            TextureDescriptor {
                label: Some("engine_vfx_normal_2d_buffer"),
                size: Extent3d {
                    width: size.width.max(1),
                    height: size.height.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: NORMAL_BUFFER_FORMAT,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
        );

        let view_from_world = Mat4::from(extracted_view.world_from_view.affine().inverse());
        let clip_from_world = extracted_view
            .clip_from_world
            .unwrap_or_else(|| extracted_view.clip_from_view * view_from_world);
        let world_from_clip = clip_from_world.inverse();

        let tex_w = size.width.max(1) as f32;
        let tex_h = size.height.max(1) as f32;
        let viewport_rect = if let Some(vp) = extracted_camera.viewport.as_ref() {
            Vec4::new(
                vp.physical_position.x as f32 / tex_w,
                vp.physical_position.y as f32 / tex_h,
                (vp.physical_size.x as f32 / tex_w).max(1e-5),
                (vp.physical_size.y as f32 / tex_h).max(1e-5),
            )
        } else {
            Vec4::new(0.0, 0.0, 1.0, 1.0)
        };

        let mut camera_uniform = UniformBuffer::from(GpuLighting2dCameraUniform {
            clip_from_world,
            world_from_clip,
            viewport_rect,
        });
        camera_uniform.write_buffer(&render_device, &render_queue);

        let Some(cam_binding) = camera_uniform.binding() else {
            continue;
        };

        let camera_bind_group = render_device.create_bind_group(
            "engine_vfx_lighting_2d_camera_bg",
            &camera_bgl,
            &BindGroupEntries::sequential((cam_binding.clone(),)),
        );

        let build_lighting_bg = |scene_view: &bevy_render::render_resource::TextureView| {
            (
                scene_view.id(),
                render_device.create_bind_group(
                    "engine_vfx_lighting_2d_post_bg",
                    &lighting_bgl,
                    &BindGroupEntries::sequential((
                        scene_view,
                        &normal_buffer.default_view,
                        &pipelines.sampler,
                        cam_binding.clone(),
                        settings_binding.clone(),
                        lights_binding.clone(),
                        casters_binding.clone(),
                    )),
                ),
            )
        };

        let bg_a = build_lighting_bg(view_target.main_texture_view());
        let bg_b = build_lighting_bg(view_target.main_texture_other_view());

        commands.entity(entity).insert(Lighting2dViewResources {
            normal_buffer,
            camera_bind_group,
            lighting_bg_a: bg_a,
            lighting_bg_b: bg_b,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn render_lighting_2d_pass(
    view: ViewQuery<(&ExtractedCamera, &ViewTarget, Option<&Lighting2dViewResources>), With<Camera2d>>,
    frame: Res<ExtractedLighting2dFrame>,
    buffers: Res<GpuLighting2dBuffers>,
    pipelines_state: Res<Lighting2dPipelinesState>,
    mut specialized: ResMut<SpecializedRenderPipelines<Lighting2dPostPipeline>>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    if !frame.active || frame.lights.is_empty() {
        return;
    }
    let Some(pipelines) = pipelines_state.inner.as_ref() else {
        return;
    };
    let post_pipeline = &pipelines.post_pipeline;
    let (camera, view_target, view_res) = view.into_inner();
    let Some(view_res) = view_res else {
        return;
    };

    // 1. Render 2D Normal Map G-Buffer (cleared to flat world normal (0, 0, +1) with alpha = 0).
    {
        let mut normal_pass =
            ctx.command_encoder()
                .begin_render_pass(&RenderPassDescriptor {
                    label: Some("engine_vfx_normal_2d_pass"),
                    color_attachments: &[Some(RenderPassColorAttachment {
                        view: &view_res.normal_buffer.default_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: Operations {
                            load: LoadOp::Clear(LinearRgba::new(0.5, 0.5, 1.0, 0.0).into()),
                            store: StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });

        if !buffers.normal_quad_bind_groups.is_empty()
            && let Some(normal_pipe) = pipeline_cache.get_render_pipeline(pipelines.normal_pipeline)
        {
            if let Some(vp) = camera.viewport.as_ref() {
                normal_pass.set_viewport(
                    vp.physical_position.x as f32,
                    vp.physical_position.y as f32,
                    vp.physical_size.x as f32,
                    vp.physical_size.y as f32,
                    vp.depth.start,
                    vp.depth.end,
                );
            }
            normal_pass.set_pipeline(normal_pipe);
            normal_pass.set_bind_group(0, &view_res.camera_bind_group, &[]);
            for quad_bg in &buffers.normal_quad_bind_groups {
                normal_pass.set_bind_group(1, quad_bg, &[]);
                normal_pass.draw(0..6, 0..1);
            }
        }
    }

    // 2. Fullscreen 2D Dynamic Lighting + Normal Map Shading + Soft 2D Shadow Post-Pass.
    let key = Lighting2dPostKey {
        format: view_target.main_texture_format(),
    };
    let pid = specialized.specialize(&pipeline_cache, post_pipeline, key);
    let Some(lighting_pipe) = pipeline_cache.get_render_pipeline(pid) else {
        return;
    };

    let post_write = view_target.post_process_write();
    let (_, lighting_bg) = if view_res.lighting_bg_a.0 == post_write.source.id() {
        &view_res.lighting_bg_a
    } else {
        &view_res.lighting_bg_b
    };

    let mut lighting_pass = ctx
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some("engine_vfx_lighting_2d_post_pass"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: post_write.destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations::default(),
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

    lighting_pass.set_pipeline(lighting_pipe);
    lighting_pass.set_bind_group(0, lighting_bg, &[]);
    lighting_pass.draw(0..3, 0..1);
}
