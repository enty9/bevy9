//! Stage 10.3 Terrain heightfields (sculpt/paint brushes, PBR multi-layer splatting, `rapier3d`
//! `Heightfield`) and GPU-instanced Foliage subsystem.

pub mod brush;
pub mod components;
pub mod foliage_asset;
pub mod foliage_mesh;
pub mod materials;
pub mod mesh;
pub mod terrain_asset;

use std::collections::BTreeMap;

use bevy_app::{App, Plugin, PostStartup, PostUpdate, Update};
use bevy_asset::{AssetApp, AssetEvent, AssetServer, Assets, Handle};
use bevy_camera::{
    visibility::Visibility,
    Camera, Camera3d,
};
use bevy_color::Color;
use bevy_ecs::{
    entity::Entity,
    hierarchy::ChildOf,
    message::MessageReader,
    observer::On,
    query::{With, Without},
    reflect::AppTypeRegistry,
    schedule::IntoScheduleConfigs,
    system::{Commands, Query, Res, ResMut},
    world::World,
};
use bevy_image::Image;
use bevy_light::NotShadowCaster;
use bevy_math::{ops, Affine3A, Quat, Vec3, Vec4};
use bevy_mesh::{Mesh, Mesh3d, MeshTag};
use bevy_pbr::{ExtendedMaterial, MeshMaterial3d, StandardMaterial};
use bevy_time::Time;
use bevy_transform::{
    components::{GlobalTransform, Transform},
    TransformSystems,
};
use engine_assets::{load_image_by_uuid, SharedAssetRegistry};
use engine_core::{EntityGuid, EntityGuidMap};
use engine_physics::{BodyKind, RigidBody3D};
use engine_scene::{serialization::SceneCleared, SceneSerializationFilter};

pub use brush::{apply_terrain_brush, BrushFalloff, BrushStrokeResult, TerrainBrushMode, TerrainBrushParams};
pub use components::{
    EditorBrushTarget, Foliage, FoliageCluster, FoliageInstanceEntity, FoliageLiveState, Terrain,
    TerrainBrushTool, TerrainChunk, TerrainColliderChild, TerrainLiveState, TerrainOptions,
    MAX_BRUSH_UNDO_STEPS,
};
pub use foliage_asset::{
    default_foliage_species, deserialize_foliage_ron, load_foliage_from_file, paint_foliage_brush,
    paint_foliage_brush_with_transform, resnap_foliage_to_terrain,
    resnap_foliage_to_terrain_with_transform, save_foliage_to_file, scatter_foliage_on_terrain,
    scatter_foliage_on_terrain_with_transform, serialize_foliage_ron, FoliageAsset,
    FoliageAssetError, FoliageAssetLoader, FoliageBrushMode, FoliageBrushParams,
    FoliageBrushResult, FoliageInstance, FoliageMeshKind, FoliageScatterParams, FoliageSpecies,
    CURRENT_FOLIAGE_VERSION, MAX_FOLIAGE_INSTANCES, MAX_FOLIAGE_SPECIES,
};
pub use foliage_mesh::{
    build_bush_mesh, build_grass_clump_mesh, build_procedural_foliage_mesh, build_rock_mesh,
    build_stylized_tree_mesh,
};
pub use materials::{
    pack_foliage_tag, FoliageMaterialExtension, FoliageMaterialUniform, FoliagePbrMaterial,
    TerrainMaterialExtension, TerrainMaterialUniform, TerrainPbrMaterial,
};
pub use mesh::{
    build_all_chunk_meshes, build_chunk_mesh, build_heightfield_collider, build_splat_image,
    update_splat_image_in_place,
};
pub use terrain_asset::{
    default_terrain_layers, deserialize_terrain_ron, load_terrain_from_file, normalize_splat_u8,
    save_terrain_to_file, serialize_terrain_ron, TerrainAsset, TerrainAssetError,
    TerrainAssetLoader, TerrainLayer, TerrainRayHit, CURRENT_TERRAIN_VERSION, MAX_CHUNK_CELLS,
    MAX_TERRAIN_GRID, MAX_TERRAIN_LAYERS, MIN_CHUNK_CELLS, MIN_TERRAIN_GRID,
};

/// Spatial cluster edge length in local XZ units used to group foliage instances for O(clusters)
/// distance culling.
pub const FOLIAGE_CLUSTER_SIZE: f32 = 16.0;

/// Isolated Bevy plugin providing `.terrain.ron` heightfield terrains and `.foliage.ron`
/// GPU-instanced vegetation.
///
/// Always registers [`Terrain`] and [`Foliage`] in `AppTypeRegistry` and [`SceneSerializationFilter`]
/// so scenes round-trip even when `[terrain] enabled = false`.
#[derive(Debug, Default, Clone, Copy)]
pub struct EngineTerrainPlugin;

impl Plugin for EngineTerrainPlugin {
    fn build(&self, app: &mut App) {
        register_components(app);
        {
            let mut filter = app
                .world_mut()
                .get_resource_or_init::<SceneSerializationFilter>();
            filter.allow::<Terrain>();
            filter.allow::<Foliage>();
        }

        if !app.world().contains_resource::<TerrainOptions>() {
            app.init_resource::<TerrainOptions>();
        }
        app.init_resource::<TerrainBrushTool>();

        app.add_observer(|_: On<SceneCleared>, mut tool: ResMut<TerrainBrushTool>| {
            tool.deactivate();
            tool.target_entity = None;
        });

        let enabled = app.world().resource::<TerrainOptions>().enabled;
        if !enabled {
            return;
        }

        if app.world().contains_resource::<AssetServer>() {
            app.init_asset::<TerrainAsset>()
                .init_asset_loader::<TerrainAssetLoader>()
                .init_asset::<FoliageAsset>()
                .init_asset_loader::<FoliageAssetLoader>();
        } else {
            app.init_resource::<Assets<TerrainAsset>>()
                .init_resource::<Assets<FoliageAsset>>()
                .add_message::<AssetEvent<TerrainAsset>>()
                .add_message::<AssetEvent<FoliageAsset>>();
        }

        materials::install_materials(app);

        app.add_systems(
            PostStartup,
            (
                sync_terrain_assets,
                sync_terrain_hydration,
                sync_foliage_assets,
                sync_foliage_hydration,
            )
                .chain(),
        )
        .add_systems(
            Update,
            (
                sync_terrain_assets,
                sync_terrain_hydration,
                sync_terrain_brush_uniforms,
                sync_foliage_assets,
                sync_foliage_hydration,
                advance_foliage_wind,
            )
                .chain(),
        )
        .add_systems(
            PostUpdate,
            cull_foliage_clusters.after(TransformSystems::Propagate),
        );
    }
}

/// Registers [`Terrain`] and [`Foliage`] into `AppTypeRegistry`.
pub fn register_components(app: &mut App) {
    if !app.world().contains_resource::<AppTypeRegistry>() {
        app.init_resource::<AppTypeRegistry>();
    }
    app.register_type::<Terrain>().register_type::<Foliage>();
}

/// Binds [`Terrain::asset`] UUIDs to `Handle<TerrainAsset>` and tracks asset reload events.
fn sync_terrain_assets(
    mut commands: Commands,
    asset_server: Option<Res<AssetServer>>,
    mut asset_events: MessageReader<AssetEvent<TerrainAsset>>,
    mut query: Query<(Entity, &Terrain, Option<&mut TerrainLiveState>)>,
) {
    let mut loaded_ids = Vec::new();
    let mut modified_ids = Vec::new();
    for ev in asset_events.read() {
        match ev {
            AssetEvent::Added { id } | AssetEvent::LoadedWithDependencies { id } => {
                loaded_ids.push(*id);
            }
            AssetEvent::Modified { id } => {
                modified_ids.push(*id);
            }
            AssetEvent::Removed { .. } | AssetEvent::Unused { .. } => {}
        }
    }

    for (entity, terrain, live_opt) in &mut query {
        let Some(mut live) = live_opt else {
            let handle = terrain.asset.and_then(|uuid| {
                asset_server
                    .as_deref()
                    .map(|server| server.load(format!("uuid://{uuid}.terrain.ron")))
            });
            commands.entity(entity).insert(TerrainLiveState {
                bound_uuid: terrain.asset,
                handle,
                collider_enabled: terrain.generate_collider,
                cast_shadows: terrain.cast_shadows,
                full_rebuild: true,
                material_dirty: true,
                collider_dirty: terrain.generate_collider,
                ..Default::default()
            });
            continue;
        };

        if live.bound_uuid != terrain.asset {
            live.bound_uuid = terrain.asset;
            live.handle = terrain.asset.and_then(|uuid| {
                asset_server
                    .as_deref()
                    .map(|server| server.load(format!("uuid://{uuid}.terrain.ron")))
            });
            live.hydrated_grid = None;
            live.full_rebuild = true;
            live.material_dirty = true;
            live.collider_dirty = true;
            live.unsaved_edits = false;
            live.undo_stack.clear();
            live.redo_stack.clear();
        }

        if live.collider_enabled != terrain.generate_collider {
            live.collider_enabled = terrain.generate_collider;
            live.collider_dirty = true;
        }
        if live.cast_shadows != terrain.cast_shadows {
            live.cast_shadows = terrain.cast_shadows;
            live.full_rebuild = true;
        }

        if let Some(handle) = &live.handle {
            let id = handle.id();
            if modified_ids.contains(&id) {
                live.full_rebuild = true;
                live.material_dirty = true;
                live.collider_dirty = true;
                live.unsaved_edits = false;
            } else if loaded_ids.contains(&id) {
                live.full_rebuild = true;
                live.material_dirty = true;
                live.collider_dirty = true;
            }
        }
    }
}

/// Hydrates chunk meshes, multi-layer PBR splatmap materials, and `rapier3d` `Collider3D::Heightfield`
/// children for all loaded [`Terrain`] entities.
#[expect(
    clippy::too_many_arguments,
    reason = "Coordinates optional render assets (meshes, images, PBR materials) alongside headless collider sync"
)]
fn sync_terrain_hydration(
    mut commands: Commands,
    terrains: Res<Assets<TerrainAsset>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut images: Option<ResMut<Assets<Image>>>,
    mut materials: Option<ResMut<Assets<TerrainPbrMaterial>>>,
    registry: Option<Res<SharedAssetRegistry>>,
    asset_server: Option<Res<AssetServer>>,
    mut query: Query<(Entity, &Terrain, &mut TerrainLiveState)>,
) {
    for (entity, terrain, mut live) in &mut query {
        let Some(handle) = live.handle.clone() else {
            clear_terrain_children(&mut commands, &mut live);
            continue;
        };
        let Some(asset) = terrains.get(&handle) else {
            continue;
        };
        if asset.validate().is_err() {
            continue;
        }

        let desired_grid = [asset.rows, asset.columns, asset.chunk_cells];
        if live.hydrated_grid != Some(desired_grid) {
            live.full_rebuild = true;
            live.material_dirty = true;
            live.collider_dirty = true;
        }

        // 1. Update or build PBR splat material + splatmap texture (GPU mode only).
        if live.material_dirty
            && let (Some(images_res), Some(materials_res)) =
                (images.as_deref_mut(), materials.as_deref_mut())
        {
            let splat_handle = match live.splat_image.clone() {
                Some(existing)
                    if images_res
                        .get_mut(&existing)
                        .is_some_and(|mut img| update_splat_image_in_place(&mut img, asset)) =>
                {
                    existing
                }
                _ => {
                    let h = images_res.add(build_splat_image(asset));
                    live.splat_image = Some(h.clone());
                    h
                }
            };

            let layer_tex = |slot: usize| -> Option<Handle<Image>> {
                let uuid = asset.layers.get(slot)?.albedo_texture?;
                let reg = registry.as_deref()?;
                let server = asset_server.as_deref()?;
                load_image_by_uuid(uuid, reg, server)
            };

            let uniform = TerrainMaterialUniform::from_terrain(asset);
            let ext = TerrainMaterialExtension {
                uniform,
                splat_texture: Some(splat_handle),
                layer0_texture: layer_tex(0),
                layer1_texture: layer_tex(1),
                layer2_texture: layer_tex(2),
                layer3_texture: layer_tex(3),
            };

            if let Some(existing_mat) = live.material.clone()
                && let Some(mut mat) = materials_res.get_mut(&existing_mat)
            {
                // Preserve live brush ring state across splat repaints.
                let prev_brush_flag = mat.extension.uniform.splat_info.w;
                let prev_brush_pos = mat.extension.uniform.brush_local_pos_radius;
                let prev_brush_col = mat.extension.uniform.brush_color;
                mat.extension = ext;
                mat.extension.uniform.splat_info.w = prev_brush_flag;
                mat.extension.uniform.brush_local_pos_radius = prev_brush_pos;
                mat.extension.uniform.brush_color = prev_brush_col;
            } else {
                let mat_handle = materials_res.add(ExtendedMaterial {
                    base: StandardMaterial {
                        base_color: Color::WHITE,
                        perceptual_roughness: 0.88,
                        metallic: 0.0,
                        ..Default::default()
                    },
                    extension: ext,
                });
                live.material = Some(mat_handle);
                live.full_rebuild = true;
            }
            live.material_dirty = false;
        }

        // 2. Full or incremental chunk mesh rebuild (when `Assets<Mesh>` is available).
        if let Some(meshes_res) = meshes.as_deref_mut() {
            let mat_handle = live.material.clone();
            if live.full_rebuild {
                for (_, (chunk_entity, _)) in core::mem::take(&mut live.chunks) {
                    if let Ok(mut ec) = commands.get_entity(chunk_entity) {
                        ec.despawn();
                    }
                }
                for (coord, chunk_mesh) in build_all_chunk_meshes(asset) {
                    let mesh_handle = meshes_res.add(chunk_mesh);
                    let mut ec = commands.spawn((
                        ChildOf(entity),
                        TerrainChunk { coord },
                        Transform::IDENTITY,
                        Visibility::Inherited,
                        Mesh3d(mesh_handle.clone()),
                    ));
                    if let Some(ref mat) = mat_handle {
                        ec.insert(MeshMaterial3d(mat.clone()));
                    }
                    if !terrain.cast_shadows {
                        ec.insert(NotShadowCaster);
                    }
                    live.chunks.insert(coord, (ec.id(), mesh_handle));
                }
                live.dirty_chunks.clear();
                live.hydrated_grid = Some(desired_grid);
                live.full_rebuild = false;
            } else if !live.dirty_chunks.is_empty() {
                let coords = core::mem::take(&mut live.dirty_chunks);
                for coord in coords {
                    let rebuilt = build_chunk_mesh(asset, coord[0], coord[1]);
                    if let Some((_, mesh_handle)) = live.chunks.get(&coord) {
                        let _ = meshes_res.insert(mesh_handle.id(), rebuilt);
                    }
                }
            }
        } else if live.full_rebuild {
            // Headless world without MeshPlugin: record hydrated grid cleanly.
            live.hydrated_grid = Some(desired_grid);
            live.dirty_chunks.clear();
            live.full_rebuild = false;
        }

        // 3. Synchronize static `rapier3d` `Collider3D::Heightfield` child entity.
        if live.collider_dirty {
            if terrain.generate_collider {
                let collider = build_heightfield_collider(asset);
                if let Some(existing_col) = live.collider_entity {
                    if let Ok(mut ec) = commands.get_entity(existing_col) {
                        ec.insert((
                            RigidBody3D {
                                kind: BodyKind::Static,
                                ..Default::default()
                            },
                            collider,
                        ));
                    } else {
                        let child = commands
                            .spawn((
                                ChildOf(entity),
                                TerrainColliderChild,
                                Transform::IDENTITY,
                                RigidBody3D {
                                    kind: BodyKind::Static,
                                    ..Default::default()
                                },
                                collider,
                            ))
                            .id();
                        live.collider_entity = Some(child);
                    }
                } else {
                    let child = commands
                        .spawn((
                            ChildOf(entity),
                            TerrainColliderChild,
                            Transform::IDENTITY,
                            RigidBody3D {
                                kind: BodyKind::Static,
                                ..Default::default()
                            },
                            collider,
                        ))
                        .id();
                    live.collider_entity = Some(child);
                }
            } else if let Some(existing_col) = live.collider_entity.take()
                && let Ok(mut ec) = commands.get_entity(existing_col)
            {
                ec.despawn();
            }
            live.collider_dirty = false;
        }
    }
}

fn clear_terrain_children(commands: &mut Commands, live: &mut TerrainLiveState) {
    for (_, (chunk_entity, _)) in core::mem::take(&mut live.chunks) {
        if let Ok(mut ec) = commands.get_entity(chunk_entity) {
            ec.despawn();
        }
    }
    if let Some(col) = live.collider_entity.take()
        && let Ok(mut ec) = commands.get_entity(col)
    {
        ec.despawn();
    }
    live.hydrated_grid = None;
    live.dirty_chunks.clear();
    live.full_rebuild = false;
    live.material_dirty = false;
    live.collider_dirty = false;
}

/// Projects the active editor brush ring uniform onto the hovered terrain's PBR shader.
fn sync_terrain_brush_uniforms(
    tool: Res<TerrainBrushTool>,
    mut materials: Option<ResMut<Assets<TerrainPbrMaterial>>>,
    query: Query<(Entity, &GlobalTransform, &TerrainLiveState)>,
) {
    let Some(materials_res) = materials.as_deref_mut() else {
        return;
    };

    for (entity, global, live) in &query {
        let Some(ref mat_handle) = live.material else {
            continue;
        };
        let Some(current_mat) = materials_res.get(mat_handle) else {
            continue;
        };
        let show = tool.is_active() && tool.hover_terrain_entity == Some(entity);
        let local_hit = tool.hover_hit_local.or_else(|| {
            tool.hover_hit_world
                .map(|world_pos| global.affine().inverse().transform_point3(world_pos))
        });
        if show && let Some(hit) = local_hit {
            let (radius, color) = match tool.target {
                EditorBrushTarget::Terrain => (
                    tool.terrain_brush.radius,
                    match tool.terrain_brush.mode {
                        TerrainBrushMode::Raise => Vec4::new(0.22, 0.88, 0.45, 0.88),
                        TerrainBrushMode::Lower => Vec4::new(0.95, 0.36, 0.28, 0.88),
                        TerrainBrushMode::Smooth => Vec4::new(0.32, 0.72, 0.98, 0.88),
                        TerrainBrushMode::Flatten => Vec4::new(0.96, 0.78, 0.24, 0.88),
                        TerrainBrushMode::Noise => Vec4::new(0.76, 0.46, 0.98, 0.88),
                        TerrainBrushMode::PaintLayer => Vec4::new(0.98, 0.56, 0.18, 0.90),
                    },
                ),
                EditorBrushTarget::Foliage => (
                    tool.foliage_brush.radius,
                    match tool.foliage_brush.mode {
                        FoliageBrushMode::Paint => Vec4::new(0.24, 0.92, 0.52, 0.88),
                        FoliageBrushMode::Erase => Vec4::new(0.96, 0.30, 0.30, 0.88),
                    },
                ),
                EditorBrushTarget::Off => (0.0, Vec4::ZERO),
            };
            let desired_pos = Vec4::new(hit.x, hit.y, hit.z, radius);
            let cur_u = &current_mat.extension.uniform;
            if (cur_u.splat_info.w != 1.0
                || cur_u.brush_local_pos_radius != desired_pos
                || cur_u.brush_color != color)
                && let Some(mut mat) = materials_res.get_mut(mat_handle)
            {
                mat.extension.uniform.splat_info.w = 1.0;
                mat.extension.uniform.brush_local_pos_radius = desired_pos;
                mat.extension.uniform.brush_color = color;
            }
        } else if current_mat.extension.uniform.splat_info.w != 0.0
            && let Some(mut mat) = materials_res.get_mut(mat_handle)
        {
            mat.extension.uniform.splat_info.w = 0.0;
            mat.extension.uniform.brush_local_pos_radius.w = 0.0;
        }
    }
}

/// Binds [`Foliage::asset`] UUIDs to `Handle<FoliageAsset>` and reacts to asset reload events.
fn sync_foliage_assets(
    mut commands: Commands,
    asset_server: Option<Res<AssetServer>>,
    mut asset_events: MessageReader<AssetEvent<FoliageAsset>>,
    mut query: Query<(Entity, &Foliage, Option<&mut FoliageLiveState>)>,
) {
    let mut loaded_ids = Vec::new();
    let mut modified_ids = Vec::new();
    for ev in asset_events.read() {
        match ev {
            AssetEvent::Added { id } | AssetEvent::LoadedWithDependencies { id } => {
                loaded_ids.push(*id);
            }
            AssetEvent::Modified { id } => {
                modified_ids.push(*id);
            }
            AssetEvent::Removed { .. } | AssetEvent::Unused { .. } => {}
        }
    }

    for (entity, foliage, live_opt) in &mut query {
        let Some(mut live) = live_opt else {
            let handle = foliage.asset.and_then(|uuid| {
                asset_server
                    .as_deref()
                    .map(|server| server.load(format!("uuid://{uuid}.foliage.ron")))
            });
            commands.entity(entity).insert(FoliageLiveState {
                bound_uuid: foliage.asset,
                handle,
                last_density_scale: foliage.density_scale,
                last_wind_scale: foliage.wind_scale,
                needs_rebuild: true,
                ..Default::default()
            });
            continue;
        };

        if live.bound_uuid != foliage.asset {
            live.bound_uuid = foliage.asset;
            live.handle = foliage.asset.and_then(|uuid| {
                asset_server
                    .as_deref()
                    .map(|server| server.load(format!("uuid://{uuid}.foliage.ron")))
            });
            live.needs_rebuild = true;
            live.unsaved_edits = false;
            live.undo_stack.clear();
            live.redo_stack.clear();
        }
        if (live.last_density_scale - foliage.density_scale).abs() > 1e-4
            || (live.last_wind_scale - foliage.wind_scale).abs() > 1e-4
        {
            live.last_density_scale = foliage.density_scale;
            live.last_wind_scale = foliage.wind_scale;
            live.needs_rebuild = true;
        }
        if let Some(handle) = &live.handle {
            let id = handle.id();
            if modified_ids.contains(&id) {
                live.needs_rebuild = true;
                live.unsaved_edits = false;
            } else if loaded_ids.contains(&id) {
                live.needs_rebuild = true;
            }
        }
    }
}

/// Hydrates spatial clusters of GPU-instanced foliage entities sharing one `Mesh` and one
/// `FoliagePbrMaterial` per species so Bevy's GPU preprocessing instances each species into a
/// single draw call.
#[expect(
    clippy::too_many_arguments,
    reason = "Coordinates foliage asset loading, optional GPU mesh/material hydration, and budget caps"
)]
fn sync_foliage_hydration(
    mut commands: Commands,
    options: Res<TerrainOptions>,
    foliages: Res<Assets<FoliageAsset>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<FoliagePbrMaterial>>>,
    registry: Option<Res<SharedAssetRegistry>>,
    asset_server: Option<Res<AssetServer>>,
    mut query: Query<(Entity, &Foliage, &mut FoliageLiveState)>,
) {
    let max_budget = (options.max_foliage_instances as usize).min(MAX_FOLIAGE_INSTANCES);

    for (entity, foliage, mut live) in &mut query {
        let Some(handle) = live.handle.clone() else {
            clear_foliage_children(&mut commands, &mut live);
            continue;
        };
        if !live.needs_rebuild {
            continue;
        }
        let Some(asset) = foliages.get(&handle) else {
            continue;
        };
        if asset.validate().is_err() {
            live.needs_rebuild = false;
            continue;
        }

        clear_foliage_children(&mut commands, &mut live);

        // Prepare one shared Mesh and one shared Material per species.
        let mut species_meshes: Vec<Option<Handle<Mesh>>> = Vec::with_capacity(asset.species.len());
        let mut species_mats: Vec<Option<Handle<FoliagePbrMaterial>>> =
            Vec::with_capacity(asset.species.len());

        for sp in &asset.species {
            let mesh_handle = match &sp.mesh {
                FoliageMeshKind::GltfMesh {
                    asset: gltf_uuid,
                    mesh_label,
                } => {
                    let label = mesh_label
                        .as_deref()
                        .map(|s| s.trim().trim_start_matches('#'))
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Mesh0/Primitive0");
                    asset_server.as_deref().map(|server| {
                        let asset_path = registry
                            .as_deref()
                            .and_then(|reg| reg.resolve_path(*gltf_uuid))
                            .map_or_else(
                                || format!("uuid://{gltf_uuid}.glb#{label}"),
                                |rel| format!("{rel}#{label}"),
                            );
                        server.load::<Mesh>(asset_path)
                    })
                }
                procedural => meshes.as_deref_mut().and_then(|m_res| {
                    build_procedural_foliage_mesh(procedural).map(|m| m_res.add(m))
                }),
            };

            let mat_handle = materials.as_deref_mut().map(|mat_res| {
                let base_color_texture = sp.albedo_texture.and_then(|uuid| {
                    let reg = registry.as_deref()?;
                    let server = asset_server.as_deref()?;
                    load_image_by_uuid(uuid, reg, server)
                });
                mat_res.add(ExtendedMaterial {
                    base: StandardMaterial {
                        base_color: Color::srgba(
                            sp.base_color[0],
                            sp.base_color[1],
                            sp.base_color[2],
                            sp.base_color[3],
                        ),
                        base_color_texture,
                        perceptual_roughness: sp.roughness.clamp(0.04, 1.0),
                        metallic: 0.0,
                        cull_mode: None,
                        ..Default::default()
                    },
                    extension: FoliageMaterialExtension {
                        uniform: FoliageMaterialUniform::from_species(sp, foliage.wind_scale),
                    },
                })
            });

            species_meshes.push(mesh_handle);
            species_mats.push(mat_handle);
        }

        // Group active instances into spatial clusters by `(cell_x, cell_z, species)`.
        let density = if foliage.density_scale.is_finite() {
            foliage.density_scale.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let target_limit = ((asset.instances.len() as f32 * density).round() as usize)
            .min(max_budget)
            .min(asset.instances.len());

        type ClusterBucket<'a> = Vec<(usize, &'a FoliageInstance)>;
        let mut grouped: BTreeMap<(i32, i32, u16), ClusterBucket<'_>> = BTreeMap::new();
        for (idx, inst) in asset.instances.iter().take(target_limit).enumerate() {
            if usize::from(inst.species) >= asset.species.len() {
                continue;
            }
            let cx = (inst.position[0] / FOLIAGE_CLUSTER_SIZE).floor() as i32;
            let cz = (inst.position[2] / FOLIAGE_CLUSTER_SIZE).floor() as i32;
            grouped
                .entry((cx, cz, inst.species))
                .or_default()
                .push((idx, inst));
        }

        let mut total_hydrated = 0usize;
        for ((cx, cz, sp_idx), members) in grouped {
            let sp = &asset.species[usize::from(sp_idx)];
            let mut min_pt = Vec3::splat(f32::INFINITY);
            let mut max_pt = Vec3::splat(f32::NEG_INFINITY);
            for &(_, inst) in &members {
                let p = Vec3::from_array(inst.position);
                min_pt = min_pt.min(p);
                max_pt = max_pt.max(p + Vec3::splat(inst.scale * 2.5));
            }
            let center_local = (min_pt + max_pt) * 0.5;
            let radius = ((max_pt - min_pt).length() * 0.5).max(1.0);

            let cluster_entity = commands
                .spawn((
                    ChildOf(entity),
                    FoliageCluster {
                        species: sp_idx,
                        center_local,
                        radius,
                        cull_distance: sp.cull_distance,
                        instance_count: members.len(),
                    },
                    Transform::IDENTITY,
                    Visibility::Inherited,
                ))
                .id();
            live.clusters.insert((cx, cz, sp_idx), cluster_entity);

            let shared_mesh = species_meshes[usize::from(sp_idx)].clone();
            let shared_mat = species_mats[usize::from(sp_idx)].clone();

            for (idx, inst) in members {
                let pos = Vec3::from_array(inst.position);
                let rot = Quat::from_array(inst.rotation).normalize();
                let wind_phase =
                    (ops::sin(pos.x * 0.173 + pos.z * 0.291 + idx as f32 * 0.013) * 0.5 + 0.5)
                        .clamp(0.0, 1.0);
                let tag = pack_foliage_tag(inst.color_tint, wind_phase);

                let mut ec = commands.spawn((
                    ChildOf(cluster_entity),
                    FoliageInstanceEntity { species: sp_idx },
                    Transform {
                        translation: pos,
                        rotation: rot,
                        scale: Vec3::splat(inst.scale),
                    },
                    Visibility::Inherited,
                    MeshTag::new(tag),
                ));
                if let Some(ref mesh_h) = shared_mesh {
                    ec.insert(Mesh3d(mesh_h.clone()));
                }
                if let Some(ref mat_h) = shared_mat {
                    ec.insert(MeshMaterial3d(mat_h.clone()));
                }
                if !sp.cast_shadows {
                    ec.insert(NotShadowCaster);
                }
                total_hydrated += 1;
            }
        }

        live.species_meshes = species_meshes.into_iter().flatten().collect();
        live.species_materials = species_mats.into_iter().flatten().collect();
        live.hydrated_instances = total_hydrated;
        live.needs_rebuild = false;
    }
}

fn clear_foliage_children(commands: &mut Commands, live: &mut FoliageLiveState) {
    for (_, cluster_entity) in core::mem::take(&mut live.clusters) {
        if let Ok(mut ec) = commands.get_entity(cluster_entity) {
            ec.despawn();
        }
    }
    live.species_meshes.clear();
    live.species_materials.clear();
    live.hydrated_instances = 0;
}

/// Updates GPU wind shader elapsed time across active foliage species materials.
fn advance_foliage_wind(
    time: Option<Res<Time>>,
    mut materials: Option<ResMut<Assets<FoliagePbrMaterial>>>,
    query: Query<&FoliageLiveState>,
) {
    let (Some(time), Some(materials_res)) = (time, materials.as_deref_mut()) else {
        return;
    };
    let elapsed = time.elapsed_secs();
    for live in &query {
        for mat_handle in &live.species_materials {
            if let Some(mut mat) = materials_res.get_mut(mat_handle)
                && mat.extension.uniform.wind_params.x > 0.0
            {
                mat.extension.uniform.wind_params.z = elapsed;
            }
        }
    }
}

/// Performs O(clusters) camera-distance culling by toggling [`Visibility`] on [`FoliageCluster`]
/// parents rather than touching individual foliage instance entities.
fn cull_foliage_clusters(
    cameras: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    foliages: Query<&GlobalTransform, With<Foliage>>,
    mut clusters: Query<(&ChildOf, &FoliageCluster, &mut Visibility), Without<Foliage>>,
) {
    let active_cam_positions: Vec<Vec3> = cameras
        .iter()
        .filter(|(cam, _)| cam.is_active)
        .map(|(_, tfm)| tfm.translation())
        .collect();
    if active_cam_positions.is_empty() {
        return;
    }

    for (parent, cluster, mut vis) in &mut clusters {
        if cluster.cull_distance <= 0.0 {
            if *vis != Visibility::Inherited {
                *vis = Visibility::Inherited;
            }
            continue;
        }
        let Ok(parent_tfm) = foliages.get(parent.parent()) else {
            continue;
        };
        let world_center = parent_tfm.transform_point(cluster.center_local);
        let max_scale = parent_tfm
            .to_scale_rotation_translation()
            .0
            .abs()
            .max_element()
            .max(0.01);
        let world_radius = cluster.radius * max_scale;

        let visible = active_cam_positions.iter().any(|&cam_pos| {
            let dist = (cam_pos.distance(world_center) - world_radius).max(0.0);
            dist <= cluster.cull_distance
        });
        let desired = if visible {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != desired {
            *vis = desired;
        }
    }
}

fn entity_world_affine(world: &World, entity: Entity) -> Affine3A {
    if world.get::<ChildOf>(entity).is_none()
        && let Some(local) = world.get::<Transform>(entity)
    {
        return local.compute_affine();
    }
    if let Some(global) = world.get::<GlobalTransform>(entity) {
        global.affine()
    } else if let Some(local) = world.get::<Transform>(entity) {
        local.compute_affine()
    } else {
        Affine3A::IDENTITY
    }
}

/// Computes the relative affine transform mapping points from `terrain_entity`'s local space
/// into `foliage_entity`'s local space (`foliage_world^-1 * terrain_world`).
#[must_use]
pub fn compute_foliage_from_terrain(
    world: &World,
    foliage_entity: Entity,
    terrain_entity: Entity,
) -> Affine3A {
    let terrain_affine = entity_world_affine(world, terrain_entity);
    let foliage_affine = entity_world_affine(world, foliage_entity);
    if foliage_affine.matrix3.determinant().abs() <= 1e-10 {
        return Affine3A::IDENTITY;
    }
    foliage_affine.inverse() * terrain_affine
}

/// Raycasts a world-space ray against a live [`Terrain`] entity, returning `(local_hit, world_hit)`.
#[must_use]
pub fn raycast_terrain_entity(
    world: &World,
    terrain_entity: Entity,
    world_ray_origin: Vec3,
    world_ray_dir: Vec3,
    max_distance: f32,
) -> Option<(TerrainRayHit, Vec3)> {
    let live = world.get::<TerrainLiveState>(terrain_entity)?;
    let handle = live.handle.as_ref()?;
    let asset = world.get_resource::<Assets<TerrainAsset>>()?.get(handle)?;
    let world_from_local = entity_world_affine(world, terrain_entity);
    if world_from_local.matrix3.determinant().abs() <= 1e-10 {
        return None;
    }

    let inv = world_from_local.inverse();
    let local_origin = inv.transform_point3(world_ray_origin);
    let local_dir_unnorm = inv.transform_vector3(world_ray_dir);
    let dir_scale = local_dir_unnorm.length();
    if !dir_scale.is_finite() || dir_scale <= 1e-6 {
        return None;
    }
    let local_dir = local_dir_unnorm / dir_scale;
    let local_hit = asset.raycast_local(local_origin, local_dir, max_distance * dir_scale)?;
    let world_hit = world_from_local.transform_point3(local_hit.position);
    Some((local_hit, world_hit))
}

/// Resnaps all [`Foliage`] entities linked to `terrain_guid` onto `terrain_asset` and marks
/// them for hydration rebuild. Returns the total number of resnapped instances.
pub fn resnap_linked_foliage_world(
    world: &mut World,
    terrain_guid: EntityGuid,
    terrain_asset: &TerrainAsset,
) -> usize {
    let terrain_entity = world
        .get_resource::<EntityGuidMap>()
        .and_then(|map| map.get_entity(terrain_guid));
    let linked: Vec<(Entity, Handle<FoliageAsset>, Affine3A)> = {
        let mut q = world.query::<(Entity, &Foliage, &FoliageLiveState)>();
        let pairs: Vec<(Entity, Handle<FoliageAsset>)> = q
            .iter(world)
            .filter_map(|(e, f, live)| {
                (f.terrain_entity == Some(terrain_guid))
                    .then(|| live.handle.clone().map(|h| (e, h)))
                    .flatten()
            })
            .collect();
        pairs
            .into_iter()
            .map(|(fe, handle)| {
                let xform = terrain_entity
                    .map(|te| compute_foliage_from_terrain(world, fe, te))
                    .unwrap_or(Affine3A::IDENTITY);
                (fe, handle, xform)
            })
            .collect()
    };

    let mut total = 0usize;
    for (foliage_entity, handle, foliage_from_terrain) in linked {
        let updated = if let Some(mut assets) = world.get_resource_mut::<Assets<FoliageAsset>>()
            && let Some(foliage_asset) = assets.get_mut_untracked(&handle)
        {
            resnap_foliage_to_terrain_with_transform(
                foliage_asset,
                terrain_asset,
                foliage_from_terrain,
            )
        } else {
            0
        };
        if updated > 0
            && let Some(mut live) = world.get_mut::<FoliageLiveState>(foliage_entity)
        {
            live.needs_rebuild = true;
            live.unsaved_edits = true;
            total += updated;
        }
    }
    total
}

/// Synchronizes any pending `collider_dirty` [`TerrainLiveState`] heightfield colliders
/// immediately (for example, before entering Play-In-Editor or stepping headless physics).
pub fn flush_dirty_terrain_colliders(world: &mut World) {
    struct PendingColliderSync {
        terrain_entity: Entity,
        existing_col: Option<Entity>,
        generate: bool,
        handle: Option<Handle<TerrainAsset>>,
    }
    let pending: Vec<PendingColliderSync> = {
        let mut q = world.query::<(Entity, &Terrain, &TerrainLiveState)>();
        q.iter(world)
            .filter(|(_, _, live)| live.collider_dirty)
            .map(|(terrain_entity, t, live)| PendingColliderSync {
                terrain_entity,
                existing_col: live.collider_entity,
                generate: t.generate_collider,
                handle: live.handle.clone(),
            })
            .collect()
    };
    for PendingColliderSync {
        terrain_entity,
        existing_col,
        generate,
        handle: handle_opt,
    } in pending {
        if !generate {
            if let Some(col) = existing_col
                && world.get_entity(col).is_ok()
            {
                world.despawn(col);
            }
            if let Some(mut live) = world.get_mut::<TerrainLiveState>(terrain_entity) {
                live.collider_entity = None;
                live.collider_dirty = false;
            }
            continue;
        }
        let Some(collider) = handle_opt
            .as_ref()
            .and_then(|h| world.get_resource::<Assets<TerrainAsset>>()?.get(h))
            .map(build_heightfield_collider)
        else {
            continue;
        };
        let col_entity = if let Some(col) = existing_col
            && let Ok(mut ec) = world.get_entity_mut(col)
        {
            ec.insert((
                RigidBody3D {
                    kind: BodyKind::Static,
                    ..Default::default()
                },
                collider,
            ));
            col
        } else {
            world
                .spawn((
                    ChildOf(terrain_entity),
                    TerrainColliderChild,
                    Transform::IDENTITY,
                    RigidBody3D {
                        kind: BodyKind::Static,
                        ..Default::default()
                    },
                    collider,
                ))
                .id()
        };
        if let Some(mut live) = world.get_mut::<TerrainLiveState>(terrain_entity) {
            live.collider_entity = Some(col_entity);
            live.collider_dirty = false;
        }
    }
}

/// Resolves the [`Terrain`] entity linked to a [`Foliage`] entity via `Foliage::terrain_entity`
/// (or falls back to the unique [`Terrain`] entity in the world if `terrain_entity` is `None`).
#[must_use]
pub fn resolve_terrain_for_foliage(world: &mut World, foliage_entity: Entity) -> Option<Entity> {
    if let Some(guid) = world
        .get::<Foliage>(foliage_entity)
        .and_then(|f| f.terrain_entity)
        && let Some(entity) = world
            .get_resource::<EntityGuidMap>()
            .and_then(|map| map.get_entity(guid))
        && world.get::<Terrain>(entity).is_some()
    {
        return Some(entity);
    }
    // Fallback: if there is a single Terrain in the scene, use it.
    let mut q = world.query_filtered::<Entity, With<Terrain>>();
    let mut iter = q.iter(world);
    let first = iter.next()?;
    if iter.next().is_none() {
        Some(first)
    } else {
        None
    }
}
