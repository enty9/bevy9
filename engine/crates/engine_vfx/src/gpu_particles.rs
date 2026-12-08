//! GPU compute particle simulation and zero-readback instanced billboard rendering in `bevy_render`.

use std::{borrow::Cow, collections::HashMap};

use bevy_app::{App, Plugin};
use bevy_asset::{AssetId, Assets, Handle};
use bevy_camera::{visibility::InheritedVisibility, Camera2d, Camera3d};
use bevy_core_pipeline::{
    core_3d::{main_transparent_pass_3d, CORE_3D_DEPTH_FORMAT},
    schedule::camera_driver,
    Core2d, Core2dSystems, Core3d, Core3dSystems,
};
use bevy_ecs::{
    component::Component,
    entity::Entity,
    query::With,
    resource::Resource,
    schedule::IntoScheduleConfigs,
    system::{Commands, Query, Res, ResMut},
};
use bevy_image::Image;
use bevy_math::{Mat4, Quat, UVec4, Vec3, Vec4};
use bevy_render::{
    camera::ExtractedCamera,
    render_asset::RenderAssets,
    render_resource::{
        binding_types::{
            sampler, storage_buffer, storage_buffer_read_only, texture_2d, uniform_buffer,
        },
        BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
        BlendComponent, BlendFactor, BlendOperation, BlendState, Buffer, BufferDescriptor,
        BufferUsages, CachedComputePipelineId, CachedRenderPipelineId, ColorTargetState,
        ColorWrites, CompareFunction, ComputePassDescriptor, ComputePipelineDescriptor,
        DepthBiasState, DepthStencilState, FragmentState, MultisampleState, PipelineCache,
        PrimitiveState, PrimitiveTopology, RenderPassDescriptor, RenderPipelineDescriptor,
        Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages, ShaderType,
        SpecializedRenderPipeline, SpecializedRenderPipelines, StencilState, StorageBuffer,
        StoreOp, TextureFormat, TextureSampleType, UniformBuffer, VertexState,
    },
    renderer::{RenderContext, RenderDevice, RenderGraph, RenderQueue, ViewQuery},
    texture::{FallbackImage, GpuImage},
    view::{ExtractedView, Msaa, ViewDepthStencilTexture, ViewTarget},
    Extract, ExtractSchedule, MainWorld, Render, RenderApp, RenderSystems,
};
use bevy_shader::Shader;
use bevy_time::Time;
use bevy_transform::components::GlobalTransform;
use engine_physics::{Collider2D, Collider3D};
use engine_protocol::{VfxBlendMode, VfxEffectSpec, VfxSimSpace, VfxSpace, VfxSpawnShape};
use uuid::Uuid;

use crate::{
    components::VfxEmitter,
    curves::{CURVE_LUT_SAMPLES, CURVE_LUT_VEC4S},
    lighting_2d::Lighting2dPassSet,
    sim_cpu::{CompiledEmitterModules, ParticleCollider},
    ResolvedVfxEffect, VfxBurstQueue, VfxOptions, VfxOriginShift, VfxRuntimeStats,
};

const PARTICLE_COMPUTE_SHADER_UUID: Uuid = Uuid::from_u128(0x9b6e_34a1_57f4_4b90_8f11_1a8b_0100_0001);
const PARTICLE_RENDER_SHADER_UUID: Uuid = Uuid::from_u128(0x9b6e_34a1_57f4_4b90_8f11_1a8b_0100_0002);

const PARTICLE_STRIDE_BYTES: u64 = 64; // 4 * vec4<f32>
const COUNTER_BUFFER_BYTES: u64 = 16; // 4 * u32
const WORKGROUP_SIZE: u32 = 64;
const MAX_GPU_COLLIDERS: usize = 256;

const FLAG_LOCAL_SPACE: u32 = 1;
const FLAG_IS_2D: u32 = 2;
const FLAG_KILL_ON_HIT: u32 = 4;
const FLAG_SHAPE_SHELL: u32 = 8;
const FLAG_RESET_ALL: u32 = 16;
const FLAG_COLLISIONS_ENABLED: u32 = 32;

/// Installs GPU compute particle simulation and 2D/3D instanced billboard rendering into `RenderApp`.
pub(crate) struct GpuVfxParticlesPlugin;

impl Plugin for GpuVfxParticlesPlugin {
    fn build(&self, app: &mut App) {
        if let Some(mut shaders) = app.world_mut().get_resource_mut::<Assets<Shader>>() {
            let _ = shaders.insert(
                PARTICLE_COMPUTE_SHADER_UUID,
                Shader::from_wgsl(
                    include_str!("shaders/particle_compute.wgsl"),
                    "engine_vfx/particle_compute.wgsl",
                ),
            );
            let _ = shaders.insert(
                PARTICLE_RENDER_SHADER_UUID,
                Shader::from_wgsl(
                    include_str!("shaders/particle_render.wgsl"),
                    "engine_vfx/particle_render.wgsl",
                ),
            );
        }

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };

        render_app
            .init_resource::<ExtractedVfxFrame>()
            .init_resource::<GpuVfxEmitterStore>()
            .init_resource::<VfxPipelinesState>()
            .init_resource::<SpecializedRenderPipelines<VfxParticleRenderPipeline>>()
            .add_systems(
                ExtractSchedule,
                (
                    extract_vfx_particles,
                    consume_vfx_transient_flags.after(extract_vfx_particles),
                ),
            )
            .add_systems(
                Render,
                (
                    prepare_vfx_buffers.in_set(RenderSystems::PrepareResources),
                    prepare_vfx_view_bind_groups.in_set(RenderSystems::PrepareBindGroups),
                ),
            )
            .add_systems(RenderGraph, dispatch_vfx_compute.before(camera_driver))
            .add_systems(
                Core3d,
                render_vfx_particles_3d
                    .after(main_transparent_pass_3d)
                    .in_set(Core3dSystems::MainPass),
            )
            .add_systems(
                Core2d,
                render_vfx_particles_2d
                    .after(Lighting2dPassSet)
                    .in_set(Core2dSystems::EarlyPostProcess),
            );
    }
}

#[derive(Clone, ShaderType)]
struct GpuEmitterParams {
    emitter_world_from_local: Mat4,
    emitter_pos_dt: Vec4,
    time_and_scales: Vec4,
    counts: UVec4,
    shape_params: Vec4,
    init_life_speed: Vec4,
    init_dir_size: Vec4,
    init_size_rot: Vec4,
    init_ang_drag: Vec4,
    gravity_scroll: Vec4,
    vortex_params: Vec4,
    vortex_pull_coll: Vec4,
    origin_shift: Vec4,
    collider_meta: UVec4,
    size_curve: [Vec4; CURVE_LUT_VEC4S],
    vel_curve: [Vec4; CURVE_LUT_VEC4S],
    color_curve: [Vec4; CURVE_LUT_SAMPLES],
}

impl Default for GpuEmitterParams {
    fn default() -> Self {
        Self {
            emitter_world_from_local: Mat4::IDENTITY,
            emitter_pos_dt: Vec4::ZERO,
            time_and_scales: Vec4::ONE,
            counts: UVec4::ZERO,
            shape_params: Vec4::ZERO,
            init_life_speed: Vec4::ONE,
            init_dir_size: Vec4::new(0.0, 1.0, 0.0, 0.1),
            init_size_rot: Vec4::new(0.1, 0.0, 0.0, 0.0),
            init_ang_drag: Vec4::ZERO,
            gravity_scroll: Vec4::ZERO,
            vortex_params: Vec4::new(0.0, 1.0, 0.0, 0.0),
            vortex_pull_coll: Vec4::ZERO,
            origin_shift: Vec4::ZERO,
            collider_meta: UVec4::ZERO,
            size_curve: [Vec4::ONE; CURVE_LUT_VEC4S],
            vel_curve: [Vec4::ONE; CURVE_LUT_VEC4S],
            color_curve: [Vec4::ONE; CURVE_LUT_SAMPLES],
        }
    }
}

#[derive(Clone, Copy, Default, ShaderType)]
struct GpuParticle {
    pos_age: Vec4,
    vel_life: Vec4,
    color: Vec4,
    size_rot: Vec4,
}

#[derive(Clone, Copy, ShaderType)]
struct GpuCollider {
    a: Vec4,
    b: Vec4,
    rot: Vec4,
}

impl Default for GpuCollider {
    fn default() -> Self {
        Self {
            a: Vec4::ZERO,
            b: Vec4::ZERO,
            rot: Vec4::new(0.0, 0.0, 0.0, 1.0),
        }
    }
}

#[derive(Clone, Default, ShaderType)]
struct GpuVfxViewUniform {
    clip_from_world: Mat4,
    camera_right: Vec4,
    camera_up: Vec4,
}

#[derive(Clone, Default, ShaderType)]
struct GpuVfxRenderUniform {
    world_from_local: Mat4,
    flags: UVec4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct EmitterKey {
    entity_bits: u64,
    emitter_index: u32,
}

#[derive(Clone)]
struct ExtractedEmitterJob {
    key: EmitterKey,
    capacity: u32,
    space: VfxSpace,
    blend_mode: VfxBlendMode,
    texture: Option<AssetId<Image>>,
    params: GpuEmitterParams,
    render_uniform: GpuVfxRenderUniform,
    colliders: Vec<GpuCollider>,
    simulate_active: bool,
    force_reset: bool,
    prewarm_secs: f32,
    prewarm_spawn_rate: f32,
    prewarm_burst_first: bool,
}

#[derive(Resource, Default)]
struct ExtractedVfxFrame {
    enabled: bool,
    reset_generation: u64,
    jobs: Vec<ExtractedEmitterJob>,
}

#[derive(Resource, Default)]
struct GpuVfxEmitterStore {
    entries: HashMap<EmitterKey, GpuEmitterEntry>,
    ordered_keys: Vec<EmitterKey>,
    last_reset_generation: u64,
    frame_counter: u64,
}

struct GpuEmitterEntry {
    capacity: u32,
    space: VfxSpace,
    blend_mode: VfxBlendMode,
    particle_buffer: Buffer,
    counter_buffer: Buffer,
    params_buffer: UniformBuffer<GpuEmitterParams>,
    prewarm_params_buffer: UniformBuffer<GpuEmitterParams>,
    render_buffer: UniformBuffer<GpuVfxRenderUniform>,
    collider_buffer: StorageBuffer<Vec<GpuCollider>>,
    compute_bind_group: Option<BindGroup>,
    prewarm_bind_group: Option<BindGroup>,
    render_bind_group: Option<BindGroup>,
    needs_initial_clear: bool,
    clear_buffer_this_frame: bool,
    prewarm_steps: u32,
    prewarm_burst_first: bool,
    last_seen_frame: u64,
    simulate_active: bool,
}

struct VfxPipelines {
    compute_layout: BindGroupLayoutDescriptor,
    compute_pipeline: CachedComputePipelineId,
    view_layout: BindGroupLayoutDescriptor,
    render_emitter_layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    render_pipeline: VfxParticleRenderPipeline,
}

#[derive(Resource, Default)]
struct VfxPipelinesState {
    inner: Option<VfxPipelines>,
}

#[derive(Clone)]
struct VfxParticleRenderPipeline {
    shader: Handle<Shader>,
    view_layout: BindGroupLayoutDescriptor,
    emitter_layout: BindGroupLayoutDescriptor,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct VfxRenderPipelineKey {
    format: TextureFormat,
    sample_count: u32,
    blend_mode: VfxBlendMode,
    has_depth: bool,
}

impl SpecializedRenderPipeline for VfxParticleRenderPipeline {
    type Key = VfxRenderPipelineKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        let blend = match key.blend_mode {
            VfxBlendMode::Alpha => BlendState::ALPHA_BLENDING,
            VfxBlendMode::Additive => BlendState {
                color: BlendComponent {
                    src_factor: BlendFactor::SrcAlpha,
                    dst_factor: BlendFactor::One,
                    operation: BlendOperation::Add,
                },
                alpha: BlendComponent {
                    src_factor: BlendFactor::One,
                    dst_factor: BlendFactor::One,
                    operation: BlendOperation::Add,
                },
            },
            VfxBlendMode::Premultiplied => BlendState::PREMULTIPLIED_ALPHA_BLENDING,
        };

        let depth_stencil = key.has_depth.then_some(DepthStencilState {
            format: CORE_3D_DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(CompareFunction::GreaterEqual),
            stencil: StencilState::default(),
            bias: DepthBiasState::default(),
        });

        RenderPipelineDescriptor {
            label: Some("engine_vfx_particle_render_pipeline".into()),
            layout: vec![self.view_layout.clone(), self.emitter_layout.clone()],
            vertex: VertexState {
                shader: self.shader.clone(),
                entry_point: Some(Cow::Borrowed("vs_main")),
                ..Default::default()
            },
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil,
            multisample: MultisampleState {
                count: key.sample_count.max(1),
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                entry_point: Some(Cow::Borrowed("fs_main")),
                targets: vec![Some(ColorTargetState {
                    format: key.format,
                    blend: Some(blend),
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
struct VfxViewBindGroup {
    bind_group: BindGroup,
}

fn create_vfx_pipelines(
    render_device: &RenderDevice,
    pipeline_cache: &PipelineCache,
) -> VfxPipelines {
    let compute_layout = BindGroupLayoutDescriptor::new(
        "engine_vfx_compute_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer::<GpuEmitterParams>(false),
                storage_buffer::<Vec<GpuParticle>>(false),
                storage_buffer::<UVec4>(false),
                storage_buffer_read_only::<Vec<GpuCollider>>(false),
            ),
        ),
    );

    let compute_shader = Handle::Uuid(PARTICLE_COMPUTE_SHADER_UUID, Default::default());
    let compute_pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("engine_vfx_particle_compute_pipeline".into()),
        layout: vec![compute_layout.clone()],
        shader: compute_shader,
        entry_point: Some(Cow::Borrowed("main")),
        ..Default::default()
    });

    let view_layout = BindGroupLayoutDescriptor::new(
        "engine_vfx_view_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX,
            (uniform_buffer::<GpuVfxViewUniform>(false),),
        ),
    );

    let render_emitter_layout = BindGroupLayoutDescriptor::new(
        "engine_vfx_render_emitter_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX_FRAGMENT,
            (
                uniform_buffer::<GpuVfxRenderUniform>(false),
                storage_buffer_read_only::<Vec<GpuParticle>>(false),
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
            ),
        ),
    );

    let sampler = render_device.create_sampler(&SamplerDescriptor {
        label: Some("engine_vfx_particle_sampler"),
        mag_filter: bevy_render::render_resource::FilterMode::Linear,
        min_filter: bevy_render::render_resource::FilterMode::Linear,
        ..Default::default()
    });

    let render_shader = Handle::Uuid(PARTICLE_RENDER_SHADER_UUID, Default::default());

    VfxPipelines {
        compute_layout,
        compute_pipeline,
        view_layout: view_layout.clone(),
        render_emitter_layout: render_emitter_layout.clone(),
        sampler,
        render_pipeline: VfxParticleRenderPipeline {
            shader: render_shader,
            view_layout,
            emitter_layout: render_emitter_layout,
        },
    }
}

type ExtractVfxEmitterQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static VfxEmitter,
        &'static GlobalTransform,
        Option<&'static InheritedVisibility>,
        Option<&'static ResolvedVfxEffect>,
    ),
>;

#[derive(Clone, Copy)]
struct WorldSceneCollider {
    kind: u32,
    center: Vec3,
    radius_or_half_extents: Vec3,
    rotation: Quat,
}

impl WorldSceneCollider {
    fn to_gpu(self, local_from_world: Option<(Mat4, Vec3, Quat)>) -> GpuCollider {
        let (center, scale_mul, world_rot) = if let Some((inv_mat, inv_scale, inv_rot)) =
            local_from_world
        {
            (
                inv_mat.transform_point3(self.center),
                inv_scale.abs().max(Vec3::splat(0.001)),
                (inv_rot * self.rotation).normalize(),
            )
        } else {
            (self.center, Vec3::ONE, self.rotation.normalize())
        };
        let inv_q = world_rot.conjugate();
        let rot = Vec4::new(inv_q.x, inv_q.y, inv_q.z, inv_q.w);
        match self.kind {
            1 => GpuCollider {
                a: Vec4::new(
                    center.x,
                    center.y,
                    center.z,
                    (self.radius_or_half_extents.x * scale_mul.max_element()).max(0.01),
                ),
                b: Vec4::new(1.0, 0.0, 0.0, 0.0),
                rot,
            },
            _ => {
                let he = (self.radius_or_half_extents * scale_mul).max(Vec3::splat(0.01));
                GpuCollider {
                    a: Vec4::new(center.x, center.y, center.z, 0.0),
                    b: Vec4::new(2.0, he.x, he.y, he.z),
                    rot,
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn extract_vfx_particles(
    mut frame: ResMut<ExtractedVfxFrame>,
    options: Extract<Option<Res<VfxOptions>>>,
    time: Extract<Option<Res<Time>>>,
    stats: Extract<Option<Res<VfxRuntimeStats>>>,
    bursts: Extract<Option<Res<VfxBurstQueue>>>,
    origin_shift: Extract<Option<Res<VfxOriginShift>>>,
    emitters: Extract<ExtractVfxEmitterQuery>,
    colliders_3d: Extract<Query<(&Collider3D, &GlobalTransform, Option<&InheritedVisibility>)>>,
    colliders_2d: Extract<Query<(&Collider2D, &GlobalTransform, Option<&InheritedVisibility>)>>,
) {
    frame.jobs.clear();

    let Some(opts) = options.as_deref() else {
        frame.enabled = false;
        return;
    };
    frame.enabled = opts.enabled;
    frame.reset_generation = opts.reset_generation;

    if !opts.enabled || emitters.is_empty() {
        return;
    }

    let dt = time
        .as_deref()
        .map_or(1.0 / 60.0, |t| t.delta_secs().clamp(0.0, 0.05));
    let elapsed = time.as_deref().map_or(0.0, Time::elapsed_secs);
    let frame_index = stats.as_deref().map_or(0, |s| s.extract_tick);
    let shift_state = origin_shift.as_deref();
    let shift_pending = shift_state.map_or(Vec3::ZERO, |s| s.pending_delta);
    let shift_world_offset = shift_state.map_or(bevy_math::DVec3::ZERO, |s| s.world_offset);

    // Collect live scene physics colliders once per frame (with entity rotation and scale).
    let mut scene_colliders_3d = Vec::new();
    for (col, tf, vis) in &colliders_3d {
        if vis.is_some_and(|v| !v.get()) {
            continue;
        }
        if scene_colliders_3d.len() >= MAX_GPU_COLLIDERS / 2 {
            break;
        }
        let (scale, rot, pos) = tf.to_scale_rotation_translation();
        let abs_scale = scale.abs().max(Vec3::splat(0.001));
        match col {
            Collider3D::Ball(radius) => {
                scene_colliders_3d.push(WorldSceneCollider {
                    kind: 1,
                    center: pos,
                    radius_or_half_extents: Vec3::splat(
                        (radius * abs_scale.max_element()).max(0.01),
                    ),
                    rotation: Quat::IDENTITY,
                });
            }
            Collider3D::Cuboid(half_extents) => {
                scene_colliders_3d.push(WorldSceneCollider {
                    kind: 2,
                    center: pos,
                    radius_or_half_extents: (*half_extents * abs_scale).max(Vec3::splat(0.01)),
                    rotation: rot,
                });
            }
            Collider3D::Capsule(half_height, radius)
            | Collider3D::Cylinder(half_height, radius) => {
                let he = Vec3::new(
                    (radius * abs_scale.x).max(0.01),
                    ((half_height + radius) * abs_scale.y).max(0.01),
                    (radius * abs_scale.z).max(0.01),
                );
                scene_colliders_3d.push(WorldSceneCollider {
                    kind: 2,
                    center: pos,
                    radius_or_half_extents: he,
                    rotation: rot,
                });
            }
            _ => {}
        }
    }

    let mut scene_colliders_2d = Vec::new();
    for (col, tf, vis) in &colliders_2d {
        if vis.is_some_and(|v| !v.get()) {
            continue;
        }
        if scene_colliders_2d.len() >= MAX_GPU_COLLIDERS / 2 {
            break;
        }
        let (scale, rot, pos) = tf.to_scale_rotation_translation();
        let abs_scale = Vec3::new(scale.x.abs().max(0.001), scale.y.abs().max(0.001), 1.0);
        match col {
            Collider2D::Ball(radius) => {
                scene_colliders_2d.push(WorldSceneCollider {
                    kind: 1,
                    center: Vec3::new(pos.x, pos.y, 0.0),
                    radius_or_half_extents: Vec3::splat(
                        (radius * abs_scale.x.max(abs_scale.y)).max(0.01),
                    ),
                    rotation: Quat::IDENTITY,
                });
            }
            Collider2D::Cuboid(half_extents) => {
                scene_colliders_2d.push(WorldSceneCollider {
                    kind: 2,
                    center: Vec3::new(pos.x, pos.y, 0.0),
                    radius_or_half_extents: Vec3::new(
                        (half_extents.x * abs_scale.x).max(0.01),
                        (half_extents.y * abs_scale.y).max(0.01),
                        1000.0,
                    ),
                    rotation: rot,
                });
            }
            Collider2D::Capsule(half_height, radius) => {
                scene_colliders_2d.push(WorldSceneCollider {
                    kind: 2,
                    center: Vec3::new(pos.x, pos.y, 0.0),
                    radius_or_half_extents: Vec3::new(
                        (radius * abs_scale.x).max(0.01),
                        ((half_height + radius) * abs_scale.y).max(0.01),
                        1000.0,
                    ),
                    rotation: rot,
                });
            }
            _ => {}
        }
    }

    let pending_bursts = bursts.as_deref();

    for (entity, emitter_comp, global_tf, inherited_vis, resolved) in &emitters {
        if inherited_vis.is_some_and(|v| !v.get()) {
            continue;
        }
        let Some(resolved) = resolved else {
            continue;
        };

        // Simulation clock advances whenever gameplay/editor preview is running (so stopping
        // `emitter.playing` stops new spawns while letting live particles finish fading out).
        let active_in_mode = if opts.is_editor {
            opts.simulate || emitter_comp.play_in_editor
        } else {
            opts.simulate
        };
        let emit_active = active_in_mode && emitter_comp.playing;
        let sim_dt = if active_in_mode { dt } else { 0.0 };

        let spec: &VfxEffectSpec = &resolved.spec;
        let world_matrix = global_tf.to_matrix();
        let emitter_pos = global_tf.translation();
        let is_local = spec.sim_space == VfxSimSpace::Local;
        let is_pinned = shift_state.is_some_and(|s| s.pinned_entities.contains(&entity));
        let is_2d = spec.space == VfxSpace::Mode2D;
        let local_from_world = if is_local && world_matrix.determinant().abs() > 1e-8 {
            let inv = world_matrix.inverse();
            let (inv_scale, inv_rot, _) = inv.to_scale_rotation_translation();
            Some((inv, inv_scale, inv_rot))
        } else {
            None
        };
        let burst_override = pending_bursts
            .and_then(|q| q.per_entity.get(&entity).copied())
            .or_else(|| pending_bursts.and_then(|q| q.global_burst));

        for (em_idx, em_spec) in spec.emitters.iter().enumerate() {
            if !em_spec.enabled {
                continue;
            }
            let capacity = em_spec
                .capacity
                .min(opts.max_particles_per_emitter)
                .max(1);
            let compiled = CompiledEmitterModules::compile(em_spec);

            let effective_rate =
                (em_spec.spawn_rate * emitter_comp.rate_scale.max(0.0)).max(0.0);
            let within_one_shot_window =
                emitter_comp.looping || resolved.elapsed_since_reset <= em_spec.lifetime_max.max(0.05);
            let rate_budget = if emit_active && within_one_shot_window && effective_rate > 0.0 {
                // Smooth deterministic fractional dither so low spawn rates still emit smoothly on GPU.
                let expected = effective_rate * sim_dt;
                let base = expected.floor() as u32;
                let frac = expected - base as f32;
                let hash = ((frame_index
                    .wrapping_mul(2_654_435_761)
                    .wrapping_add(emitter_comp.seed)
                    .wrapping_add(em_idx as u32 * 97))
                    >> 8) as f32
                    / 16_777_216.0;
                base + u32::from(hash < frac)
            } else {
                0
            };

            let mut spawn_budget = rate_budget;
            if emit_active {
                if let Some(burst_opt) = burst_override {
                    spawn_budget =
                        spawn_budget.saturating_add(burst_opt.unwrap_or(em_spec.burst_count));
                }
                if resolved.spawn_burst_on_init && em_spec.burst_count > 0 {
                    spawn_budget = spawn_budget.saturating_add(em_spec.burst_count);
                }
                if emitter_comp.looping
                    && em_spec.burst_interval > 0.0
                    && em_spec.burst_count > 0
                    && sim_dt > 0.0
                {
                    let prev_phase =
                        ((elapsed - sim_dt).max(0.0) / em_spec.burst_interval).floor();
                    let cur_phase = (elapsed / em_spec.burst_interval).floor();
                    if cur_phase > prev_phase {
                        spawn_budget = spawn_budget.saturating_add(em_spec.burst_count);
                    }
                }
            }
            spawn_budget = spawn_budget.min(capacity);

            let (shape_params, shape_shell) = pack_spawn_shape(&em_spec.shape);
            let mut flags = 0u32;
            if is_local {
                flags |= FLAG_LOCAL_SPACE;
            }
            if is_2d {
                flags |= FLAG_IS_2D;
            }
            if compiled.kill_on_hit {
                flags |= FLAG_KILL_ON_HIT;
            }
            if shape_shell {
                flags |= FLAG_SHAPE_SHELL;
            }
            if compiled.collision_enabled {
                flags |= FLAG_COLLISIONS_ENABLED;
            }

            let mut colliders = Vec::new();
            if compiled.collision_enabled {
                for &plane in &compiled.planes {
                    if colliders.len() >= MAX_GPU_COLLIDERS {
                        break;
                    }
                    if let ParticleCollider::Plane { normal, d } = plane {
                        let shifted_d = if is_local || is_pinned {
                            d
                        } else {
                            (f64::from(d) + normal.as_dvec3().dot(shift_world_offset)) as f32
                        };
                        colliders.push(GpuCollider {
                            a: Vec4::new(normal.x, normal.y, normal.z, shifted_d),
                            b: Vec4::ZERO,
                            rot: Vec4::new(0.0, 0.0, 0.0, 1.0),
                        });
                    }
                }
                if compiled.collide_scene {
                    let scene_slice = if is_2d {
                        &scene_colliders_2d
                    } else {
                        &scene_colliders_3d
                    };
                    for &c in scene_slice {
                        if colliders.len() >= MAX_GPU_COLLIDERS {
                            break;
                        }
                        colliders.push(c.to_gpu(local_from_world));
                    }
                }
            }
            let num_colliders = colliders.len() as u32;
            if colliders.is_empty() {
                colliders.push(GpuCollider::default());
            }

            let texture_id = resolved
                .emitter_textures
                .get(em_idx)
                .and_then(|h| h.as_ref().map(Handle::id));

            let frame_seed = emitter_comp
                .seed
                .wrapping_mul(747_796_405)
                .wrapping_add(frame_index.wrapping_mul(2_891_336_453))
                .wrapping_add((em_idx as u32).wrapping_mul(1013));

            let params = GpuEmitterParams {
                emitter_world_from_local: world_matrix,
                emitter_pos_dt: Vec4::new(emitter_pos.x, emitter_pos.y, emitter_pos.z, sim_dt),
                time_and_scales: Vec4::new(
                    elapsed,
                    emitter_comp.speed_scale.max(0.0),
                    emitter_comp.size_scale.max(0.01),
                    0.0,
                ),
                counts: UVec4::new(capacity, spawn_budget, frame_seed, flags),
                shape_params,
                init_life_speed: Vec4::new(
                    em_spec.lifetime_min.max(0.01),
                    em_spec.lifetime_max.max(em_spec.lifetime_min.max(0.01)),
                    em_spec.initial_speed_min,
                    em_spec.initial_speed_max,
                ),
                init_dir_size: Vec4::new(
                    em_spec.initial_direction[0],
                    em_spec.initial_direction[1],
                    em_spec.initial_direction[2],
                    em_spec.initial_size_min.max(0.001),
                ),
                init_size_rot: Vec4::new(
                    em_spec.initial_size_max.max(em_spec.initial_size_min.max(0.001)),
                    em_spec.initial_rotation_min_deg.to_radians(),
                    em_spec.initial_rotation_max_deg.to_radians(),
                    em_spec.angular_velocity_min_deg.to_radians(),
                ),
                init_ang_drag: Vec4::new(
                    em_spec.angular_velocity_max_deg.to_radians(),
                    compiled.drag,
                    compiled.turbulence_strength,
                    compiled.turbulence_frequency,
                ),
                gravity_scroll: Vec4::new(
                    compiled.gravity.x,
                    compiled.gravity.y,
                    compiled.gravity.z,
                    compiled.turbulence_scroll,
                ),
                vortex_params: Vec4::new(
                    compiled.vortex_axis.x,
                    compiled.vortex_axis.y,
                    compiled.vortex_axis.z,
                    compiled.vortex_strength,
                ),
                vortex_pull_coll: Vec4::new(
                    compiled.vortex_pull,
                    compiled.restitution,
                    compiled.friction,
                    0.0,
                ),
                origin_shift: if is_local || is_pinned {
                    Vec4::ZERO
                } else if is_2d {
                    Vec4::new(shift_pending.x, shift_pending.y, 0.0, 0.0)
                } else {
                    shift_pending.extend(0.0)
                },
                collider_meta: UVec4::new(num_colliders, 0, 0, 0),
                size_curve: compiled.size_curve,
                vel_curve: compiled.velocity_curve,
                color_curve: compiled.color_curve,
            };

            let render_uniform = GpuVfxRenderUniform {
                world_from_local: world_matrix,
                flags: UVec4::new(
                    u32::from(is_local),
                    u32::from(is_2d),
                    u32::from(texture_id.is_some()),
                    match em_spec.blend_mode {
                        VfxBlendMode::Alpha => 0,
                        VfxBlendMode::Additive => 1,
                        VfxBlendMode::Premultiplied => 2,
                    },
                ),
            };

            frame.jobs.push(ExtractedEmitterJob {
                key: EmitterKey {
                    entity_bits: entity.to_bits(),
                    emitter_index: em_idx as u32,
                },
                capacity,
                space: spec.space,
                blend_mode: em_spec.blend_mode,
                texture: texture_id,
                params,
                render_uniform,
                colliders,
                simulate_active: emit_active,
                force_reset: resolved.needs_gpu_reset,
                prewarm_secs: emitter_comp.prewarm_secs.clamp(0.0, 10.0),
                prewarm_spawn_rate: effective_rate,
                prewarm_burst_first: effective_rate <= 0.0 && em_spec.burst_count > 0,
            });
        }
    }

    frame.jobs.sort_by_key(|j| j.key);
}

/// Deterministically consumes one-shot burst queues and per-emitter init/reset flags right after
/// `extract_vfx_particles` reads them, preventing duplicate firing across consecutive frames.
fn consume_vfx_transient_flags(mut main_world: ResMut<MainWorld>) {
    if let Some(mut bursts) = main_world.get_resource_mut::<VfxBurstQueue>() {
        bursts.per_entity.clear();
        bursts.global_burst = None;
    }
    if let Some(mut shift) = main_world.get_resource_mut::<VfxOriginShift>() {
        shift.pending_delta = Vec3::ZERO;
    }
    let mut query = main_world.query::<&mut ResolvedVfxEffect>();
    for mut resolved in query.iter_mut(&mut main_world) {
        if resolved.spawn_burst_on_init || resolved.needs_gpu_reset {
            resolved.spawn_burst_on_init = false;
            resolved.needs_gpu_reset = false;
        }
    }
}

fn pack_spawn_shape(shape: &VfxSpawnShape) -> (Vec4, bool) {
    match *shape {
        VfxSpawnShape::Point => (Vec4::new(0.0, 0.0, 0.0, 0.0), false),
        VfxSpawnShape::Sphere { radius, shell_only } => {
            (Vec4::new(1.0, radius.max(0.0), 0.0, 0.0), shell_only)
        }
        VfxSpawnShape::Box { half_extents } => (
            Vec4::new(
                2.0,
                half_extents[0].max(0.0),
                half_extents[1].max(0.0),
                half_extents[2].max(0.0),
            ),
            false,
        ),
        VfxSpawnShape::Cone { angle_deg, radius } => (
            Vec4::new(
                3.0,
                radius.max(0.0),
                angle_deg.clamp(0.0, 89.5).to_radians(),
                0.0,
            ),
            false,
        ),
        VfxSpawnShape::Circle2D { radius, edge_only } => {
            (Vec4::new(4.0, radius.max(0.0), 0.0, 0.0), edge_only)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_vfx_buffers(
    frame: Res<ExtractedVfxFrame>,
    mut store: ResMut<GpuVfxEmitterStore>,
    mut pipelines_state: ResMut<VfxPipelinesState>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    pipeline_cache: Res<PipelineCache>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    fallback_image: Res<FallbackImage>,
) {
    store.frame_counter = store.frame_counter.wrapping_add(1);
    let current_frame = store.frame_counter;

    if !frame.enabled || frame.jobs.is_empty() {
        store.entries.clear();
        store.ordered_keys.clear();
        store.last_reset_generation = frame.reset_generation;
        return;
    }

    let pipelines = pipelines_state
        .inner
        .get_or_insert_with(|| create_vfx_pipelines(&render_device, &pipeline_cache));

    let global_reset = frame.reset_generation != store.last_reset_generation;
    store.last_reset_generation = frame.reset_generation;
    store.ordered_keys.clear();

    let compute_bgl = pipeline_cache.get_bind_group_layout(&pipelines.compute_layout);
    let render_bgl = pipeline_cache.get_bind_group_layout(&pipelines.render_emitter_layout);

    for job in &frame.jobs {
        store.ordered_keys.push(job.key);
        let entry = store.entries.entry(job.key).or_insert_with(|| {
            allocate_emitter_entry(&render_device, job.capacity, job.space, job.blend_mode)
        });

        if entry.capacity != job.capacity {
            *entry = allocate_emitter_entry(&render_device, job.capacity, job.space, job.blend_mode);
        }

        entry.space = job.space;
        entry.blend_mode = job.blend_mode;
        entry.last_seen_frame = current_frame;
        entry.simulate_active = job.simulate_active;

        let should_clear = global_reset || job.force_reset || entry.needs_initial_clear;
        entry.clear_buffer_this_frame = should_clear;
        entry.needs_initial_clear = false;

        let mut params = job.params.clone();
        if should_clear {
            params.counts.w &= !FLAG_RESET_ALL;
            params.origin_shift = Vec4::ZERO;
        }
        entry.params_buffer.set(params.clone());
        entry.params_buffer.write_buffer(&render_device, &render_queue);

        // Prepare GPU prewarm sub-steps only on init/reset frames when `prewarm_secs > 0`.
        entry.prewarm_steps = 0;
        entry.prewarm_burst_first = false;
        entry.prewarm_bind_group = None;
        if should_clear && job.simulate_active && job.prewarm_secs > 0.0 {
            let steps = ((job.prewarm_secs / (1.0 / 60.0)).round() as u32).clamp(1, 60);
            let step_dt = (job.prewarm_secs / steps as f32).clamp(1.0 / 240.0, 0.2);
            let mut prewarm_params = params;
            prewarm_params.emitter_pos_dt.w = step_dt;
            prewarm_params.origin_shift = Vec4::ZERO;
            prewarm_params.counts.w &= !FLAG_RESET_ALL;
            prewarm_params.counts.y = if job.prewarm_burst_first {
                0
            } else {
                (job.prewarm_spawn_rate * step_dt)
                    .round()
                    .clamp(0.0, job.capacity as f32) as u32
            };
            entry.prewarm_params_buffer.set(prewarm_params);
            entry
                .prewarm_params_buffer
                .write_buffer(&render_device, &render_queue);
            entry.prewarm_steps = steps;
            entry.prewarm_burst_first = job.prewarm_burst_first;
        }

        let mut render_uniform = job.render_uniform.clone();
        let resolved_gpu_image = job.texture.and_then(|id| gpu_images.get(id));
        if resolved_gpu_image.is_none() {
            render_uniform.flags.z = 0;
        }
        entry.render_buffer.set(render_uniform);
        entry.render_buffer.write_buffer(&render_device, &render_queue);

        entry.collider_buffer.set(job.colliders.clone());
        entry
            .collider_buffer
            .write_buffer(&render_device, &render_queue);

        // Reset atomic spawn/alive/collision counters to zero before each compute pass.
        render_queue.write_buffer(&entry.counter_buffer, 0, &[0u8; COUNTER_BUFFER_BYTES as usize]);

        if let (Some(params_binding), Some(colliders_binding)) = (
            entry.params_buffer.binding(),
            entry.collider_buffer.binding(),
        ) {
            entry.compute_bind_group = Some(render_device.create_bind_group(
                "engine_vfx_compute_bind_group",
                &compute_bgl,
                &BindGroupEntries::sequential((
                    params_binding,
                    entry.particle_buffer.as_entire_binding(),
                    entry.counter_buffer.as_entire_binding(),
                    colliders_binding.clone(),
                )),
            ));
            if entry.prewarm_steps > 0
                && let Some(prewarm_binding) = entry.prewarm_params_buffer.binding()
            {
                entry.prewarm_bind_group = Some(render_device.create_bind_group(
                    "engine_vfx_prewarm_compute_bind_group",
                    &compute_bgl,
                    &BindGroupEntries::sequential((
                        prewarm_binding,
                        entry.particle_buffer.as_entire_binding(),
                        entry.counter_buffer.as_entire_binding(),
                        colliders_binding,
                    )),
                ));
            }
        }

        if let Some(render_binding) = entry.render_buffer.binding() {
            let tex_view = resolved_gpu_image
                .map_or(&fallback_image.d2.texture_view, |img| &img.texture_view);
            entry.render_bind_group = Some(render_device.create_bind_group(
                "engine_vfx_render_emitter_bind_group",
                &render_bgl,
                &BindGroupEntries::sequential((
                    render_binding,
                    entry.particle_buffer.as_entire_binding(),
                    tex_view,
                    &pipelines.sampler,
                )),
            ));
        }
    }

    // Drop GPU buffers for despawned / disabled emitters.
    store
        .entries
        .retain(|_, entry| entry.last_seen_frame == current_frame);
}

fn allocate_emitter_entry(
    render_device: &RenderDevice,
    capacity: u32,
    space: VfxSpace,
    blend_mode: VfxBlendMode,
) -> GpuEmitterEntry {
    let particle_buffer = render_device.create_buffer(&BufferDescriptor {
        label: Some("engine_vfx_particle_storage_buffer"),
        size: u64::from(capacity.max(1)) * PARTICLE_STRIDE_BYTES,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let counter_buffer = render_device.create_buffer(&BufferDescriptor {
        label: Some("engine_vfx_counter_storage_buffer"),
        size: COUNTER_BUFFER_BYTES,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    GpuEmitterEntry {
        capacity,
        space,
        blend_mode,
        particle_buffer,
        counter_buffer,
        params_buffer: UniformBuffer::default(),
        prewarm_params_buffer: UniformBuffer::default(),
        render_buffer: UniformBuffer::default(),
        collider_buffer: StorageBuffer::default(),
        compute_bind_group: None,
        prewarm_bind_group: None,
        render_bind_group: None,
        needs_initial_clear: true,
        clear_buffer_this_frame: true,
        prewarm_steps: 0,
        prewarm_burst_first: false,
        last_seen_frame: 0,
        simulate_active: true,
    }
}

fn prepare_vfx_view_bind_groups(
    mut commands: Commands,
    frame: Res<ExtractedVfxFrame>,
    views: Query<(Entity, &ExtractedView)>,
    pipelines_state: Res<VfxPipelinesState>,
    pipeline_cache: Res<PipelineCache>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
) {
    if !frame.enabled || frame.jobs.is_empty() {
        return;
    }
    let Some(pipelines) = pipelines_state.inner.as_ref() else {
        return;
    };
    let view_bgl = pipeline_cache.get_bind_group_layout(&pipelines.view_layout);

    for (entity, extracted_view) in &views {
        let world_from_view = extracted_view.world_from_view.to_matrix();
        let view_from_world = Mat4::from(extracted_view.world_from_view.affine().inverse());
        let clip_from_world = extracted_view
            .clip_from_world
            .unwrap_or_else(|| extracted_view.clip_from_view * view_from_world);
        let right = world_from_view
            .x_axis
            .truncate()
            .try_normalize()
            .unwrap_or(Vec3::X);
        let up = world_from_view
            .y_axis
            .truncate()
            .try_normalize()
            .unwrap_or(Vec3::Y);

        let mut uniform = UniformBuffer::from(GpuVfxViewUniform {
            clip_from_world,
            camera_right: right.extend(0.0),
            camera_up: up.extend(0.0),
        });
        uniform.write_buffer(&render_device, &render_queue);

        if let Some(binding) = uniform.binding() {
            let bind_group = render_device.create_bind_group(
                "engine_vfx_view_bind_group",
                &view_bgl,
                &BindGroupEntries::sequential((binding,)),
            );
            commands
                .entity(entity)
                .insert(VfxViewBindGroup { bind_group });
        }
    }
}

fn dispatch_vfx_compute(
    mut render_context: RenderContext,
    frame: Res<ExtractedVfxFrame>,
    store: Res<GpuVfxEmitterStore>,
    pipelines_state: Res<VfxPipelinesState>,
    pipeline_cache: Res<PipelineCache>,
) {
    if !frame.enabled || store.ordered_keys.is_empty() {
        return;
    }
    let Some(pipelines) = pipelines_state.inner.as_ref() else {
        return;
    };
    let Some(compute_pipeline) = pipeline_cache.get_compute_pipeline(pipelines.compute_pipeline)
    else {
        return;
    };

    // 1. Hardware-zero particle storage buffers for newly created / reset emitters.
    for key in &store.ordered_keys {
        if let Some(entry) = store.entries.get(key)
            && entry.clear_buffer_this_frame
        {
            render_context
                .command_encoder()
                .clear_buffer(&entry.particle_buffer, 0, None);
        }
    }

    // 2. Run prewarm sub-steps for emitters initialized with `prewarm_secs > 0`.
    let has_prewarm = store.ordered_keys.iter().any(|k| {
        store
            .entries
            .get(k)
            .is_some_and(|e| e.prewarm_steps > 0 && e.prewarm_bind_group.is_some())
    });
    if has_prewarm {
        for key in &store.ordered_keys {
            let Some(entry) = store.entries.get(key) else {
                continue;
            };
            if entry.prewarm_steps == 0 {
                continue;
            }
            let Some(prewarm_bg) = &entry.prewarm_bind_group else {
                continue;
            };
            let workgroups = entry.capacity.div_ceil(WORKGROUP_SIZE).max(1);
            if entry.prewarm_burst_first
                && let Some(main_bg) = &entry.compute_bind_group
            {
                render_context
                    .command_encoder()
                    .clear_buffer(&entry.counter_buffer, 0, None);
                let mut pass =
                    render_context
                        .command_encoder()
                        .begin_compute_pass(&ComputePassDescriptor {
                            label: Some("engine_vfx_prewarm_burst_pass"),
                            timestamp_writes: None,
                        });
                pass.set_pipeline(compute_pipeline);
                pass.set_bind_group(0, main_bg, &[]);
                pass.dispatch_workgroups(workgroups, 1, 1);
            }
            for _ in 0..entry.prewarm_steps {
                render_context
                    .command_encoder()
                    .clear_buffer(&entry.counter_buffer, 0, None);
                let mut pass =
                    render_context
                        .command_encoder()
                        .begin_compute_pass(&ComputePassDescriptor {
                            label: Some("engine_vfx_prewarm_step_pass"),
                            timestamp_writes: None,
                        });
                pass.set_pipeline(compute_pipeline);
                pass.set_bind_group(0, prewarm_bg, &[]);
                pass.dispatch_workgroups(workgroups, 1, 1);
            }
            if !entry.prewarm_burst_first {
                render_context
                    .command_encoder()
                    .clear_buffer(&entry.counter_buffer, 0, None);
            }
        }
    }

    // 3. Normal per-frame compute pass for all active emitters (skipping burst-first emitters
    //    whose main pass already executed before their prewarm rollout).
    let mut pass = render_context
        .command_encoder()
        .begin_compute_pass(&ComputePassDescriptor {
            label: Some("engine_vfx_particle_compute_pass"),
            timestamp_writes: None,
        });
    pass.set_pipeline(compute_pipeline);

    for key in &store.ordered_keys {
        let Some(entry) = store.entries.get(key) else {
            continue;
        };
        if entry.prewarm_steps > 0 && entry.prewarm_burst_first {
            continue;
        }
        if let Some(bind_group) = &entry.compute_bind_group {
            let workgroups = entry.capacity.div_ceil(WORKGROUP_SIZE).max(1);
            pass.set_bind_group(0, bind_group, &[]);
            pass.dispatch_workgroups(workgroups, 1, 1);
        }
    }
}

type RenderVfx3dViewQuery<'w, 's> = ViewQuery<
    'w,
    's,
    (
        &'static ExtractedCamera,
        &'static ViewTarget,
        &'static ViewDepthStencilTexture,
        &'static Msaa,
        Option<&'static VfxViewBindGroup>,
    ),
    With<Camera3d>,
>;

#[allow(clippy::too_many_arguments)]
fn render_vfx_particles_3d(
    view: RenderVfx3dViewQuery,
    frame: Res<ExtractedVfxFrame>,
    store: Res<GpuVfxEmitterStore>,
    pipelines_state: Res<VfxPipelinesState>,
    mut specialized: ResMut<SpecializedRenderPipelines<VfxParticleRenderPipeline>>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    if !frame.enabled {
        return;
    }
    let has_3d = store.ordered_keys.iter().any(|k| {
        store
            .entries
            .get(k)
            .is_some_and(|e| e.space == VfxSpace::Mode3D && e.render_bind_group.is_some())
    });
    if !has_3d {
        return;
    }
    let Some(render_pipeline) = pipelines_state.inner.as_ref().map(|p| &p.render_pipeline) else {
        return;
    };

    let (camera, target, depth, msaa, view_bg) = view.into_inner();
    let Some(view_bg) = view_bg else {
        return;
    };
    let format = target.main_texture_format();
    let sample_count = msaa.samples();

    // Ensure specialized pipelines are queued before opening the render pass.
    let mut emitter_pipelines: Vec<(&GpuEmitterEntry, CachedRenderPipelineId)> = Vec::new();
    for key in &store.ordered_keys {
        let Some(entry) = store.entries.get(key) else {
            continue;
        };
        if entry.space != VfxSpace::Mode3D || entry.render_bind_group.is_none() {
            continue;
        }
        let pkey = VfxRenderPipelineKey {
            format,
            sample_count,
            blend_mode: entry.blend_mode,
            has_depth: true,
        };
        let pid = specialized.specialize(&pipeline_cache, render_pipeline, pkey);
        emitter_pipelines.push((entry, pid));
    }

    let color_attachments = [Some(target.get_color_attachment())];
    let depth_attachment = Some(depth.get_attachment(StoreOp::Store));
    let mut render_pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("engine_vfx_particles_3d_pass"),
        color_attachments: &color_attachments,
        depth_stencil_attachment: depth_attachment,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });

    if let Some(viewport) = camera.viewport.as_ref() {
        render_pass.set_camera_viewport(viewport);
    }

    for (entry, pid) in emitter_pipelines {
        let Some(pipeline) = pipeline_cache.get_render_pipeline(pid) else {
            continue;
        };
        let Some(emitter_bg) = &entry.render_bind_group else {
            continue;
        };
        render_pass.set_render_pipeline(pipeline);
        render_pass.set_bind_group(0, &view_bg.bind_group, &[]);
        render_pass.set_bind_group(1, emitter_bg, &[]);
        render_pass.draw(0..6, 0..entry.capacity);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_vfx_particles_2d(
    view: ViewQuery<(&ExtractedCamera, &ViewTarget, Option<&VfxViewBindGroup>), With<Camera2d>>,
    frame: Res<ExtractedVfxFrame>,
    store: Res<GpuVfxEmitterStore>,
    pipelines_state: Res<VfxPipelinesState>,
    mut specialized: ResMut<SpecializedRenderPipelines<VfxParticleRenderPipeline>>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    if !frame.enabled {
        return;
    }
    let has_2d = store.ordered_keys.iter().any(|k| {
        store
            .entries
            .get(k)
            .is_some_and(|e| e.space == VfxSpace::Mode2D && e.render_bind_group.is_some())
    });
    if !has_2d {
        return;
    }
    let Some(render_pipeline) = pipelines_state.inner.as_ref().map(|p| &p.render_pipeline) else {
        return;
    };

    let (camera, target, view_bg) = view.into_inner();
    let Some(view_bg) = view_bg else {
        return;
    };
    let format = target.main_texture_format();

    let mut emitter_pipelines: Vec<(&GpuEmitterEntry, CachedRenderPipelineId)> = Vec::new();
    for key in &store.ordered_keys {
        let Some(entry) = store.entries.get(key) else {
            continue;
        };
        if entry.space != VfxSpace::Mode2D || entry.render_bind_group.is_none() {
            continue;
        }
        let pkey = VfxRenderPipelineKey {
            format,
            sample_count: 1,
            blend_mode: entry.blend_mode,
            has_depth: false,
        };
        let pid = specialized.specialize(&pipeline_cache, render_pipeline, pkey);
        emitter_pipelines.push((entry, pid));
    }

    let color_attachments = [Some(target.get_unsampled_color_attachment())];
    let mut render_pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("engine_vfx_particles_2d_pass"),
        color_attachments: &color_attachments,
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });

    if let Some(viewport) = camera.viewport.as_ref() {
        render_pass.set_camera_viewport(viewport);
    }

    for (entry, pid) in emitter_pipelines {
        let Some(pipeline) = pipeline_cache.get_render_pipeline(pid) else {
            continue;
        };
        let Some(emitter_bg) = &entry.render_bind_group else {
            continue;
        };
        render_pass.set_render_pipeline(pipeline);
        render_pass.set_bind_group(0, &view_bg.bind_group, &[]);
        render_pass.set_bind_group(1, emitter_bg, &[]);
        render_pass.draw(0..6, 0..entry.capacity);
    }
}
