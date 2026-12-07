//! Stage 10.1 isolated VFX subsystem: GPU compute particles (Niagara-style emitters & modules)
//! and 2D dynamic lighting with tangent-space normal maps and SDF soft-penumbra 2D shadows.

pub mod asset;
pub mod components;
pub mod curves;
pub mod gizmos;
pub mod gpu_particles;
pub mod lighting_2d;
pub mod sim_cpu;

use std::collections::{HashMap, HashSet};

use bevy_app::{App, Last, Plugin, PostStartup, PostUpdate, Update};
use bevy_asset::{AssetApp, AssetEvent, AssetServer, Assets, Handle};
use bevy_camera::visibility::{Visibility, VisibilitySystems};
use bevy_ecs::{
    component::Component,
    entity::Entity,
    message::MessageReader,
    reflect::AppTypeRegistry,
    resource::Resource,
    schedule::{common_conditions::resource_exists, IntoScheduleConfigs},
    system::{Commands, Query, Res, ResMut},
    world::World,
};
use bevy_gizmos::config::GizmoConfigStore;
use bevy_image::{Image, ImageLoaderSettings, ImageSampler};
use bevy_math::{DVec3, Vec3};
use bevy_render::RenderApp;
use bevy_time::Time;
use bevy_transform::TransformSystems;
use engine_assets::{load_image_by_uuid, SharedAssetRegistry};
use engine_core::{AssetUuid, WorldMode};
use engine_project_settings::VfxSettings;
use engine_protocol::{TextureFilterMode, VfxEffectSpec, VfxStatsResult};

pub use asset::{
    deserialize_vfx_ron, normalize_vfx_path, serialize_vfx_ron, validate_vfx_effect,
    VfxAssetError, VfxEffectAsset, VfxEffectAssetLoader,
};
pub use components::{
    DirectionalLight2d, Lighting2dSettings, NormalMap2d, PointLight2d, ShadowCaster2d,
    ShadowCaster2dShape, SpotLight2d, VfxEmitter,
};
pub use curves::{
    bake_color_gradient_lut, bake_float_curve_lut, sample_baked_gradient_lut,
    sample_color_gradient_linear, sample_color_gradient_srgb, sample_float_curve,
    sample_packed_curve_lut, CURVE_LUT_SAMPLES, CURVE_LUT_VEC4S,
};
pub use sim_cpu::{
    evaluate_lighting_2d_cpu, eval_curl_turbulence, sd_shadow_caster_2d, simulate_vfx_preview,
    trace_soft_shadow_2d, CompiledEmitterModules, CpuLight2d, CpuParticle, CpuShadowCaster2d,
    CpuVfxEmitterState, ParticleCollider,
};

/// Runtime control flags for [`EngineVfxPlugin`], populated from `project.toml` (`[vfx]`).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct VfxOptions {
    /// Enables GPU particle compute simulation and instanced rendering (`[vfx].enabled`).
    pub enabled: bool,
    /// Enables 2D dynamic lighting, normal-map G-buffer, and soft 2D shadows (`[vfx].lighting_2d`).
    pub lighting_2d: bool,
    /// Per-emitter GPU particle buffer capacity cap (`[vfx].max_particles_per_emitter`).
    pub max_particles_per_emitter: u32,
    /// Raymarch step count for soft 2D shadows (`[vfx].shadow_ray_steps`).
    pub shadow_ray_steps: u32,
    /// Whether gameplay simulation is currently advancing (toggled by PIE Play/Pause/Stop).
    pub simulate: bool,
    /// `true` when running inside the Editor Host (`engine_runtime --mode editor`).
    pub is_editor: bool,
    /// Enables non-serialized editor gizmos for VFX emitters, 2D lights, and shadow casters.
    pub draw_gizmos: bool,
    /// Monotonic counter incremented on PIE transitions to flush GPU particle buffers cleanly.
    pub reset_generation: u64,
}

impl Default for VfxOptions {
    fn default() -> Self {
        Self::from_settings(VfxSettings::default(), true, false, false)
    }
}

impl VfxOptions {
    /// Builds runtime [`VfxOptions`] from persisted [`VfxSettings`] in `project.toml`.
    #[must_use]
    pub const fn from_settings(
        settings: VfxSettings,
        simulate: bool,
        is_editor: bool,
        draw_gizmos: bool,
    ) -> Self {
        Self {
            enabled: settings.enabled,
            lighting_2d: settings.lighting_2d,
            max_particles_per_emitter: settings.max_particles_per_emitter,
            shadow_ray_steps: settings.shadow_ray_steps,
            simulate,
            is_editor,
            draw_gizmos,
            reset_generation: 0,
        }
    }
}

/// One-frame queue of imperative particle bursts (triggered via BRP or Rhai scripting).
#[derive(Resource, Debug, Default)]
pub struct VfxBurstQueue {
    /// Burst requests targeting specific emitter entities (`Some(n)` overrides `burst_count`).
    pub per_entity: HashMap<Entity, Option<u32>>,
    /// Optional global burst applied to all active emitters (`Some(n)` overrides `burst_count`).
    pub global_burst: Option<Option<u32>>,
}

/// Floating-origin displacement forwarded to world-space GPU particle compute passes.
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub struct VfxOriginShift {
    /// Accumulated local-space shift delta to subtract from alive world-space GPU particles
    /// on the next extraction/compute dispatch. Cleared once consumed.
    pub pending_delta: Vec3,
    /// Total accumulated floating-origin world offset used to adjust world-space analytical planes.
    pub world_offset: DVec3,
    /// Entities excluded from floating-origin shifting (e.g. `OriginPinned` subtrees).
    pub pinned_entities: HashSet<Entity>,
}

impl VfxOriginShift {
    /// Records a floating-origin recenter shift `delta` and updated `world_offset`.
    pub fn record_shift(&mut self, delta: Vec3, world_offset: DVec3) {
        if delta.is_finite() && world_offset.is_finite() {
            self.pending_delta += delta;
            self.world_offset = world_offset;
        }
    }

    /// Replaces the set of entities excluded from world-space particle and plane shifts.
    pub fn set_pinned_entities(&mut self, pinned: impl IntoIterator<Item = Entity>) {
        self.pinned_entities.clear();
        self.pinned_entities.extend(pinned);
    }
}

impl VfxBurstQueue {
    /// Queues an immediate burst on `entity` for the next GPU compute dispatch.
    pub fn trigger_entity(&mut self, entity: Entity, count_override: Option<u32>) {
        self.per_entity.insert(entity, count_override);
    }

    /// Queues an immediate burst on all active emitters for the next GPU compute dispatch.
    pub fn trigger_all(&mut self, count_override: Option<u32>) {
        self.global_burst = Some(count_override);
    }
}

/// Live telemetry snapshot updated each frame in the main world for BRP `engine.vfx.stats`.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct VfxRuntimeStats {
    /// Monotonic tick counter used for deterministic GPU PRNG frame seeding.
    pub extract_tick: u32,
    /// Current telemetry payload.
    pub snapshot: VfxStatsResult,
}

/// Internal component holding a resolved `.vfx.ron` asset handle, compiled spec, and emitter textures.
#[derive(Component, Debug, Clone)]
pub(crate) struct ResolvedVfxEffect {
    source_uuid: Option<AssetUuid>,
    source_path: String,
    resolved_path: Option<String>,
    handle: Option<Handle<VfxEffectAsset>>,
    pub(crate) spec: VfxEffectSpec,
    pub(crate) emitter_textures: Vec<Option<Handle<Image>>>,
    pub(crate) spawn_burst_on_init: bool,
    pub(crate) needs_gpu_reset: bool,
    pub(crate) elapsed_since_reset: f32,
}

/// Internal component caching the loaded [`Handle<Image>`] for a [`NormalMap2d`] entity.
#[derive(Component, Debug, Clone)]
pub(crate) struct ResolvedNormalMap2d {
    source_uuid: Option<AssetUuid>,
    resolved_path: Option<String>,
    pub(crate) handle: Option<Handle<Image>>,
}

/// Registers all Stage 10.1 VFX and 2D lighting components into `AppTypeRegistry`.
pub fn register_components(app: &mut App) {
    if !app.world().contains_resource::<AppTypeRegistry>() {
        app.init_resource::<AppTypeRegistry>();
    }
    app.register_type::<VfxEmitter>()
        .register_type::<Lighting2dSettings>()
        .register_type::<PointLight2d>()
        .register_type::<SpotLight2d>()
        .register_type::<DirectionalLight2d>()
        .register_type::<ShadowCaster2dShape>()
        .register_type::<ShadowCaster2d>()
        .register_type::<NormalMap2d>();
}

/// Resets transient GPU particle buffers and burst queues (invoked on PIE enter/stop).
pub fn reset_vfx_runtime_state(world: &mut World) {
    if let Some(mut opts) = world.get_resource_mut::<VfxOptions>() {
        opts.reset_generation = opts.reset_generation.wrapping_add(1);
    }
    if let Some(mut queue) = world.get_resource_mut::<VfxBurstQueue>() {
        queue.per_entity.clear();
        queue.global_burst = None;
    }
    if let Some(mut shift) = world.get_resource_mut::<VfxOriginShift>() {
        *shift = VfxOriginShift::default();
    }
    let mut resolved = world.query::<&mut ResolvedVfxEffect>();
    for mut r in resolved.iter_mut(world) {
        r.needs_gpu_reset = true;
        r.spawn_burst_on_init = true;
        r.elapsed_since_reset = 0.0;
    }
}

/// Isolated Bevy plugin providing GPU compute VFX particles and 2D dynamic lighting + soft shadows.
#[derive(Debug, Default, Clone, Copy)]
pub struct EngineVfxPlugin;

impl Plugin for EngineVfxPlugin {
    fn build(&self, app: &mut App) {
        register_components(app);
        app.init_resource::<VfxOptions>()
            .init_resource::<VfxBurstQueue>()
            .init_resource::<VfxOriginShift>()
            .init_resource::<VfxRuntimeStats>();

        if app.world().contains_resource::<AssetServer>() {
            app.init_asset::<VfxEffectAsset>()
                .init_asset_loader::<VfxEffectAssetLoader>();
        } else {
            // Asset-free headless worlds still run the emitter sync system.
            app.add_message::<AssetEvent<VfxEffectAsset>>();
        }

        app.add_systems(
            PostStartup,
            (
                sync_vfx_emitter_assets,
                sync_normal_map_assets,
                update_vfx_runtime_stats,
            ),
        )
        .add_systems(
            Update,
            (
                sync_vfx_emitter_assets,
                advance_vfx_emitter_clocks,
                sync_normal_map_assets,
                update_vfx_runtime_stats,
            )
                .chain(),
        );

        if app.get_sub_app(RenderApp).is_some() {
            app.add_plugins((
                gpu_particles::GpuVfxParticlesPlugin,
                lighting_2d::Lighting2dRenderPlugin,
            ))
            .add_systems(
                PostUpdate,
                gizmos::draw_vfx_and_lighting_2d_gizmos
                    .after(TransformSystems::Propagate)
                    .after(VisibilitySystems::VisibilityPropagate)
                    .run_if(resource_exists::<GizmoConfigStore>),
            );
        } else {
            app.add_systems(Last, clear_headless_vfx_transient_flags);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_vfx_emitter_assets(
    mut commands: Commands,
    mut emitters: Query<(Entity, &VfxEmitter, Option<&mut ResolvedVfxEffect>)>,
    asset_server: Option<Res<AssetServer>>,
    vfx_assets: Option<Res<Assets<VfxEffectAsset>>>,
    registry: Option<Res<SharedAssetRegistry>>,
    world_mode: Option<Res<WorldMode>>,
    mut asset_events: MessageReader<AssetEvent<VfxEffectAsset>>,
) {
    let mut modified_ids = Vec::new();
    for event in asset_events.read() {
        if let AssetEvent::Added { id } | AssetEvent::Modified { id } = *event {
            modified_ids.push(id);
        }
    }

    let default_spec = || match world_mode.as_deref().copied().unwrap_or_default() {
        WorldMode::Mode2D => VfxEffectSpec::starter_sparks_2d(),
        WorldMode::Mode3D | WorldMode::Hybrid => VfxEffectSpec::starter_sparks_3d(),
    };

    for (entity, emitter, existing) in &mut emitters {
        let resolved_rel_path = emitter
            .effect_uuid
            .and_then(|uuid| registry.as_deref().and_then(|r| r.resolve_path(uuid)))
            .or_else(|| {
                let trimmed = emitter.effect_path.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_owned())
            });

        let needs_rebind = existing.as_ref().is_none_or(|res| {
            res.source_uuid != emitter.effect_uuid
                || res.source_path != emitter.effect_path
                || res.resolved_path != resolved_rel_path
                || (res.handle.is_none() && resolved_rel_path.is_some())
        });

        if needs_rebind {
            let handle = resolved_rel_path
                .as_deref()
                .and_then(|path| asset_server.as_deref().map(|s| s.load::<VfxEffectAsset>(path.to_owned())));
            let spec = handle
                .as_ref()
                .and_then(|h| vfx_assets.as_deref().and_then(|a| a.get(h)))
                .map_or_else(default_spec, |a| a.spec.clone());
            let emitter_textures = resolve_emitter_textures(
                &spec,
                registry.as_deref(),
                asset_server.as_deref(),
            );
            commands.entity(entity).insert(ResolvedVfxEffect {
                source_uuid: emitter.effect_uuid,
                source_path: emitter.effect_path.clone(),
                resolved_path: resolved_rel_path,
                handle,
                spec,
                emitter_textures,
                spawn_burst_on_init: true,
                needs_gpu_reset: true,
                elapsed_since_reset: 0.0,
            });
            continue;
        }

        if let Some(mut resolved) = existing {
            if let Some(handle) = resolved.handle.clone()
                && let Some(assets) = vfx_assets.as_deref()
                && let Some(loaded) = assets.get(&handle)
            {
                let asset_updated =
                    modified_ids.contains(&handle.id()) || resolved.spec != loaded.spec;
                if asset_updated {
                    resolved.spec = loaded.spec.clone();
                    resolved.emitter_textures = resolve_emitter_textures(
                        &resolved.spec,
                        registry.as_deref(),
                        asset_server.as_deref(),
                    );
                    resolved.needs_gpu_reset = true;
                    resolved.spawn_burst_on_init = true;
                    resolved.elapsed_since_reset = 0.0;
                }
            }

            // Retry unresolved emitter textures once SharedAssetRegistry is populated.
            let missing_texture = resolved.spec.emitters.iter().enumerate().any(|(i, em)| {
                em.texture.is_some()
                    && resolved
                        .emitter_textures
                        .get(i)
                        .is_none_or(Option::is_none)
            });
            if missing_texture {
                let updated = resolve_emitter_textures(
                    &resolved.spec,
                    registry.as_deref(),
                    asset_server.as_deref(),
                );
                if updated.iter().any(Option::is_some) {
                    resolved.emitter_textures = updated;
                }
            }
        }
    }
}

fn advance_vfx_emitter_clocks(
    options: Res<VfxOptions>,
    time: Option<Res<Time>>,
    mut emitters: Query<(&VfxEmitter, &mut ResolvedVfxEffect)>,
) {
    if !options.enabled {
        return;
    }
    let dt = time
        .as_deref()
        .map_or(1.0 / 60.0, |t| t.delta_secs().clamp(0.0, 0.05));
    if dt <= 0.0 {
        return;
    }
    for (emitter, mut resolved) in &mut emitters {
        let active_in_mode = if options.is_editor {
            options.simulate || emitter.play_in_editor
        } else {
            options.simulate
        };
        if active_in_mode && emitter.playing {
            resolved.elapsed_since_reset += dt;
        }
    }
}

fn resolve_emitter_textures(
    spec: &VfxEffectSpec,
    registry: Option<&SharedAssetRegistry>,
    asset_server: Option<&AssetServer>,
) -> Vec<Option<Handle<Image>>> {
    spec.emitters
        .iter()
        .map(|em| {
            let uuid = em.texture?;
            let reg = registry?;
            let server = asset_server?;
            load_image_by_uuid(uuid, reg, server)
        })
        .collect()
}

fn sync_normal_map_assets(
    mut commands: Commands,
    normal_maps: Query<(Entity, &NormalMap2d, Option<&ResolvedNormalMap2d>)>,
    asset_server: Option<Res<AssetServer>>,
    registry: Option<Res<SharedAssetRegistry>>,
) {
    for (entity, nmap, resolved) in &normal_maps {
        let resolved_rel_path = nmap
            .texture
            .and_then(|u| registry.as_deref().and_then(|reg| reg.resolve_path(u)));
        let needs_update = resolved.is_none_or(|r| {
            r.source_uuid != nmap.texture
                || r.resolved_path != resolved_rel_path
                || (r.handle.is_none() && resolved_rel_path.is_some())
        });
        if !needs_update {
            continue;
        }
        // Tangent-space normal maps MUST be loaded as linear (is_srgb = false) so hardware
        // texture sampling does not gamma-decode (128, 128, 255) into skewed normals.
        let handle = nmap.texture.and_then(|uuid| {
            let reg = registry.as_deref()?;
            let server = asset_server.as_deref()?;
            let rel_path = reg.resolve_path(uuid)?;
            let settings = reg.image_settings(uuid).unwrap_or_default();
            let sampler = match settings.filter_mode {
                TextureFilterMode::Linear => ImageSampler::linear(),
                TextureFilterMode::Nearest => ImageSampler::nearest(),
            };
            Some(
                server
                    .load_builder()
                    .with_settings::<ImageLoaderSettings>(move |loader_settings| {
                        loader_settings.is_srgb = false;
                        loader_settings.sampler = sampler.clone();
                    })
                    .load(rel_path),
            )
        });
        commands.entity(entity).insert(ResolvedNormalMap2d {
            source_uuid: nmap.texture,
            resolved_path: resolved_rel_path,
            handle,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn update_vfx_runtime_stats(
    options: Res<VfxOptions>,
    mut stats: ResMut<VfxRuntimeStats>,
    emitters: Query<(&VfxEmitter, Option<&ResolvedVfxEffect>, Option<&Visibility>)>,
    point_lights: Query<(&PointLight2d, Option<&Visibility>)>,
    spot_lights: Query<(&SpotLight2d, Option<&Visibility>)>,
    dir_lights: Query<(&DirectionalLight2d, Option<&Visibility>)>,
    casters: Query<(&ShadowCaster2d, Option<&Visibility>)>,
    normal_maps: Query<(&NormalMap2d, Option<&Visibility>)>,
) {
    stats.extract_tick = stats.extract_tick.wrapping_add(1);

    let mut emitter_entity_count = 0u32;
    let mut gpu_emitter_count = 0u32;
    let mut allocated_gpu_particles = 0u32;
    for (em, resolved, vis) in &emitters {
        emitter_entity_count = emitter_entity_count.saturating_add(1);
        if options.enabled
            && em.playing
            && vis != Some(&Visibility::Hidden)
            && let Some(resolved) = resolved
        {
            for sub in &resolved.spec.emitters {
                if sub.enabled {
                    gpu_emitter_count = gpu_emitter_count.saturating_add(1);
                    allocated_gpu_particles = allocated_gpu_particles.saturating_add(
                        sub.capacity.min(options.max_particles_per_emitter),
                    );
                }
            }
        }
    }

    let light_2d_count = point_lights
        .iter()
        .filter(|(l, v)| l.enabled && *v != Some(&Visibility::Hidden))
        .count()
        + spot_lights
            .iter()
            .filter(|(l, v)| l.enabled && *v != Some(&Visibility::Hidden))
            .count()
        + dir_lights
            .iter()
            .filter(|(l, v)| l.enabled && *v != Some(&Visibility::Hidden))
            .count();
    let shadow_caster_2d_count = casters
        .iter()
        .filter(|(c, v)| c.enabled && *v != Some(&Visibility::Hidden))
        .count();
    let normal_map_2d_count = normal_maps
        .iter()
        .filter(|(_, v)| *v != Some(&Visibility::Hidden))
        .count();

    stats.snapshot = VfxStatsResult {
        vfx_enabled: options.enabled,
        lighting_2d_enabled: options.lighting_2d,
        max_particles_per_emitter: options.max_particles_per_emitter,
        shadow_ray_steps: options.shadow_ray_steps,
        emitter_entity_count,
        gpu_emitter_count,
        allocated_gpu_particles,
        light_2d_count: light_2d_count as u32,
        shadow_caster_2d_count: shadow_caster_2d_count as u32,
        normal_map_2d_count: normal_map_2d_count as u32,
    };
}

/// Fallback cleanup for headless apps without `RenderApp` (when `RenderApp` IS present,
/// `ExtractSchedule` consumes and clears transient burst/reset flags deterministically).
fn clear_headless_vfx_transient_flags(
    mut bursts: ResMut<VfxBurstQueue>,
    mut origin_shift: ResMut<VfxOriginShift>,
    mut resolved: Query<&mut ResolvedVfxEffect>,
) {
    bursts.per_entity.clear();
    bursts.global_burst = None;
    origin_shift.pending_delta = Vec3::ZERO;
    for mut r in &mut resolved {
        r.spawn_burst_on_init = false;
        r.needs_gpu_reset = false;
    }
}
