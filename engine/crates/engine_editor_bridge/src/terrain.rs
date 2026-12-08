//! BRP endpoints and interactive viewport brush sculpting/painting systems for Stage 10.3
//! Terrain heightfields and GPU-instanced Foliage.

use std::fs;

use bevy_asset::Assets;
use bevy_color::Color;
use bevy_ecs::{
    entity::Entity,
    hierarchy::ChildOf,
    name::Name,
    query::With,
    system::{In, Local, Query, Res},
    world::World,
};
use bevy_gizmos::gizmos::Gizmos;
use bevy_input::{keyboard::KeyCode, ButtonInput};
use bevy_math::{ops, Vec2, Vec3};
use bevy_remote::{
    builtin_methods::{parse, parse_some},
    error_codes, BrpError, BrpResult, RemotePlugin,
};
use bevy_time::Time;
use bevy_transform::components::{GlobalTransform, Transform};
use engine_assets::AssetRegistry;
use engine_core::{AssetUuid, EntityGuid, EntityGuidMap};
use engine_protocol::{AssetRecord, ViewportCameraMode, ViewportInputEvent};
use engine_render::{
    picking::{EditorOverlayGizmoGroup, EditorPointerState, ViewportFrameInput},
    ViewportConfig,
};
use engine_scene::{ActiveScene, SceneEntity};
use engine_terrain::{
    apply_terrain_brush, compute_foliage_from_terrain, default_foliage_species,
    normalize_splat_u8, paint_foliage_brush_with_transform, raycast_terrain_entity,
    resnap_foliage_to_terrain_with_transform, resnap_linked_foliage_world,
    resolve_terrain_for_foliage, scatter_foliage_on_terrain_with_transform, serialize_foliage_ron,
    serialize_terrain_ron, EditorBrushTarget, Foliage, FoliageAsset, FoliageBrushMode,
    FoliageBrushParams, FoliageLiveState, FoliageScatterParams, FoliageSpecies, Terrain,
    TerrainAsset, TerrainBrushMode, TerrainBrushParams, TerrainBrushTool, TerrainLayer,
    TerrainLiveState, TerrainOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    graph_files::{resolve_assets_dir, resolve_inside_assets_dir, write_file_atomic},
    history::{now_epoch_ms, EditorCommand, EditorHistory},
    pie::reject_during_pie,
    selection::{BridgeDirtyFlags, EditorSelection},
};

pub(crate) fn register(plugin: RemotePlugin) -> RemotePlugin {
    plugin
        .with_method_main("engine.terrain.create", handle_terrain_create)
        .with_method_main("engine.terrain.inspect", handle_terrain_inspect)
        .with_method_main("engine.terrain.update_layers", handle_terrain_update_layers)
        .with_method_main("engine.terrain.apply_brush", handle_terrain_apply_brush)
        .with_method_main("engine.terrain.generate", handle_terrain_generate)
        .with_method_main("engine.terrain.undo", handle_terrain_undo)
        .with_method_main("engine.terrain.redo", handle_terrain_redo)
        .with_method_main("engine.terrain.save", handle_terrain_save)
        .with_method_main("engine.terrain.tool_state", handle_terrain_tool_state)
        .with_method_main("engine.foliage.create", handle_foliage_create)
        .with_method_main("engine.foliage.inspect", handle_foliage_inspect)
        .with_method_main("engine.foliage.update_species", handle_foliage_update_species)
        .with_method_main("engine.foliage.scatter", handle_foliage_scatter)
        .with_method_main("engine.foliage.apply_brush", handle_foliage_apply_brush)
        .with_method_main("engine.foliage.resnap", handle_foliage_resnap)
        .with_method_main("engine.foliage.clear", handle_foliage_clear)
        .with_method_main("engine.foliage.undo", handle_foliage_undo)
        .with_method_main("engine.foliage.redo", handle_foliage_redo)
        .with_method_main("engine.foliage.save", handle_foliage_save)
}

fn invalid_params(message: impl Into<String>) -> BrpError {
    BrpError {
        code: error_codes::INVALID_PARAMS,
        message: message.into(),
        data: None,
    }
}

fn serialize_result<T: Serialize>(value: T) -> BrpResult {
    serde_json::to_value(value).map_err(BrpError::internal)
}

fn normalize_asset_rel_path(raw: &str, suffix: &str) -> Result<String, BrpError> {
    let trimmed = raw.trim().replace('\\', "/");
    let stripped = trimmed.trim_start_matches('/');
    if stripped.is_empty()
        || stripped.contains(':')
        || stripped.contains('#')
        || stripped.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(invalid_params(format!(
            "expected a relative {suffix} path inside assets/, got '{raw}'"
        )));
    }
    if stripped.to_ascii_lowercase().ends_with(suffix) {
        Ok(stripped.to_owned())
    } else {
        Ok(format!("{stripped}{suffix}"))
    }
}

fn lookup_entity(world: &World, guid: EntityGuid) -> Result<Entity, BrpError> {
    let entity = world
        .get_resource::<EntityGuidMap>()
        .and_then(|map| map.get_entity(guid))
        .ok_or_else(|| BrpError {
            code: error_codes::ENTITY_NOT_FOUND,
            message: format!("Entity with GUID {guid} not found"),
            data: None,
        })?;
    if world.get_entity(entity).is_err() {
        return Err(BrpError {
            code: error_codes::ENTITY_NOT_FOUND,
            message: format!("Entity with GUID {guid} no longer exists"),
            data: None,
        });
    }
    Ok(entity)
}

fn ensure_terrain_enabled(world: &World) -> Result<(), BrpError> {
    let enabled = world
        .get_resource::<TerrainOptions>()
        .is_some_and(|opts| opts.enabled);
    if !enabled {
        return Err(invalid_params(
            "Terrain & Foliage subsystem is disabled in Project Settings ([terrain] enabled = true)",
        ));
    }
    Ok(())
}

fn write_project_asset_and_rescan(
    world: &mut World,
    rel_path: &str,
    encoded: &str,
) -> Result<AssetRecord, BrpError> {
    let assets_dir = resolve_assets_dir(world)?;
    let abs_path = resolve_inside_assets_dir(&assets_dir, rel_path)?;
    if let Some(parent) = abs_path.parent() {
        fs::create_dir_all(parent).map_err(BrpError::internal)?;
        let canonical_root = assets_dir
            .canonicalize()
            .unwrap_or_else(|_| assets_dir.clone());
        let canonical_parent = parent.canonicalize().map_err(BrpError::internal)?;
        if !canonical_parent.starts_with(&canonical_root) {
            return Err(invalid_params(format!(
                "path '{rel_path}' escapes project assets directory"
            )));
        }
    }
    write_file_atomic(&abs_path, encoded)?;

    let record = {
        let mut registry = world
            .get_resource_mut::<AssetRegistry>()
            .ok_or_else(|| BrpError::resource_not_present("AssetRegistry"))?;
        registry.scan_all().map_err(BrpError::internal)?;
        registry.dirty = true;
        registry
            .get_by_path(rel_path)
            .ok_or_else(|| BrpError::internal(format!("created asset '{rel_path}' not indexed")))?
    };
    crate::brp::queue_missing_asset_thumbnails(world);
    Ok(record)
}

#[derive(Deserialize)]
struct TerrainCreateParams {
    relative_path: String,
    #[serde(default = "default_grid_size")]
    rows: u32,
    #[serde(default = "default_grid_size")]
    columns: u32,
    #[serde(default = "default_terrain_size")]
    size: [f32; 2],
    #[serde(default)]
    rolling_hills_amplitude: Option<f32>,
    #[serde(default)]
    spawn_entity: bool,
    #[serde(default)]
    name: Option<String>,
}

const fn default_grid_size() -> u32 {
    65
}

const fn default_terrain_size() -> [f32; 2] {
    [64.0, 64.0]
}

fn handle_terrain_create(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    reject_during_pie(world, "create terrain")?;
    let params: TerrainCreateParams = parse_some(params)?;
    let rel_path = normalize_asset_rel_path(&params.relative_path, ".terrain.ron")?;
    let asset = match params.rolling_hills_amplitude {
        Some(amp) if amp > 0.0 => {
            TerrainAsset::rolling_hills(params.rows, params.columns, params.size, amp)
        }
        _ => TerrainAsset::flat(params.rows, params.columns, params.size),
    };
    let encoded = serialize_terrain_ron(&asset).map_err(|err| invalid_params(err.to_string()))?;
    let record = write_project_asset_and_rescan(world, &rel_path, &encoded)?;

    let mut spawned_guid = None;
    if params.spawn_entity {
        let guid = EntityGuid::new();
        let display = params.name.unwrap_or_else(|| {
            record
                .name
                .trim_end_matches(".terrain.ron")
                .to_owned()
        });
        let entity = world
            .spawn((
                SceneEntity,
                guid,
                Name::new(display.clone()),
                Transform::IDENTITY,
                bevy_camera::visibility::Visibility::default(),
                Terrain {
                    asset: Some(record.uuid),
                    generate_collider: true,
                    cast_shadows: true,
                },
            ))
            .id();
        if let Ok(snapshot) = engine_scene::snapshot_subtree(world, entity)
            && let Some(mut history) = world.get_resource_mut::<EditorHistory>()
        {
            history.record(
                EditorCommand::CreateEntity {
                    snapshot,
                    label: format!("Create Terrain {display}"),
                },
                None,
                now_epoch_ms(),
            );
        }
        if let Some(mut scene) = world.get_resource_mut::<ActiveScene>() {
            scene.dirty = true;
        }
        if let Some(mut sel) = world.get_resource_mut::<EditorSelection>() {
            sel.set(vec![guid]);
        }
        if let Some(mut dirty) = world.get_resource_mut::<BridgeDirtyFlags>() {
            dirty.hierarchy_dirty = true;
            dirty.selection_dirty = true;
        }
        spawned_guid = Some(guid);
    }

    Ok(json!({
        "record": record,
        "entity_guid": spawned_guid,
    }))
}

#[derive(Deserialize)]
struct EntityTargetParams {
    entity_guid: EntityGuid,
}

#[derive(Serialize)]
struct TerrainInspectResult {
    enabled: bool,
    loaded: bool,
    entity_guid: EntityGuid,
    asset_uuid: Option<AssetUuid>,
    rows: u32,
    columns: u32,
    size: [f32; 2],
    height_scale: f32,
    chunk_cells: u32,
    chunk_count: usize,
    generate_collider: bool,
    has_collider: bool,
    cast_shadows: bool,
    height_min: f32,
    height_max: f32,
    layers: Vec<TerrainLayer>,
    unsaved_edits: bool,
    can_undo: bool,
    can_redo: bool,
}

fn handle_terrain_inspect(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let EntityTargetParams { entity_guid } = parse_some(params)?;
    let entity = lookup_entity(world, entity_guid)?;
    let terrain = world
        .get::<Terrain>(entity)
        .ok_or_else(|| invalid_params("Entity does not have a Terrain component"))?
        .clone();
    let enabled = world
        .get_resource::<TerrainOptions>()
        .is_some_and(|o| o.enabled);

    let live = world.get::<TerrainLiveState>(entity);
    let loaded_asset = live
        .and_then(|l| l.handle.as_ref())
        .and_then(|h| world.get_resource::<Assets<TerrainAsset>>()?.get(h));

    if let Some(asset) = loaded_asset {
        let (height_min, height_max) = asset.height_bounds();
        let [cz, cx] = asset.chunk_grid();
        serialize_result(TerrainInspectResult {
            enabled,
            loaded: true,
            entity_guid,
            asset_uuid: terrain.asset,
            rows: asset.rows,
            columns: asset.columns,
            size: asset.size,
            height_scale: asset.height_scale,
            chunk_cells: asset.chunk_cells,
            chunk_count: (cz * cx) as usize,
            generate_collider: terrain.generate_collider,
            has_collider: live.and_then(|l| l.collider_entity).is_some(),
            cast_shadows: terrain.cast_shadows,
            height_min,
            height_max,
            layers: asset.layers.clone(),
            unsaved_edits: live.is_some_and(|l| l.unsaved_edits),
            can_undo: live.is_some_and(|l| !l.undo_stack.is_empty()),
            can_redo: live.is_some_and(|l| !l.redo_stack.is_empty()),
        })
    } else {
        serialize_result(TerrainInspectResult {
            enabled,
            loaded: false,
            entity_guid,
            asset_uuid: terrain.asset,
            rows: 0,
            columns: 0,
            size: [0.0, 0.0],
            height_scale: 1.0,
            chunk_cells: 32,
            chunk_count: 0,
            generate_collider: terrain.generate_collider,
            has_collider: false,
            cast_shadows: terrain.cast_shadows,
            height_min: 0.0,
            height_max: 0.0,
            layers: Vec::new(),
            unsaved_edits: false,
            can_undo: false,
            can_redo: false,
        })
    }
}

#[derive(Deserialize)]
struct TerrainUpdateLayersParams {
    entity_guid: EntityGuid,
    layers: Vec<TerrainLayer>,
    #[serde(default)]
    source_indices: Option<Vec<Option<usize>>>,
    #[serde(default)]
    height_scale: Option<f32>,
    #[serde(default)]
    size: Option<[f32; 2]>,
}

fn handle_terrain_update_layers(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    reject_during_pie(world, "edit terrain layers")?;
    ensure_terrain_enabled(world)?;
    let params: TerrainUpdateLayersParams = parse_some(params)?;
    let entity = lookup_entity(world, params.entity_guid)?;
    let handle = world
        .get::<TerrainLiveState>(entity)
        .and_then(|l| l.handle.clone())
        .ok_or_else(|| invalid_params("Terrain asset is not loaded"))?;

    let (before, geometry_changed, updated_clone) = {
        let mut assets = world
            .get_resource_mut::<Assets<TerrainAsset>>()
            .ok_or_else(|| BrpError::resource_not_present("Assets<TerrainAsset>"))?;
        let asset = assets
            .get_mut_untracked(&handle)
            .ok_or_else(|| invalid_params("Terrain asset handle not yet loaded"))?;
        let before = asset.clone();
        let mut candidate = asset.clone();
        candidate.ensure_splat_weights();
        let old_layer_count = candidate.layers.len();
        if let Some(ref source_indices) = params.source_indices {
            if source_indices.len() != params.layers.len() {
                return Err(invalid_params(format!(
                    "source_indices length {} must match layers length {}",
                    source_indices.len(),
                    params.layers.len()
                )));
            }
            for w in &mut candidate.splat_weights {
                let old_w = *w;
                let mut next = [0.0_f32; 4];
                for (new_idx, src_opt) in source_indices.iter().take(4).enumerate() {
                    if let Some(old_idx) = *src_opt
                        && old_idx < old_layer_count
                        && old_idx < 4
                    {
                        next[new_idx] = f32::from(old_w[old_idx]);
                    }
                }
                *w = normalize_splat_u8(next);
            }
        }
        candidate.layers = params.layers;
        let mut geom_changed = false;
        if let Some(hs) = params.height_scale {
            if (candidate.height_scale - hs).abs() > 1e-6 {
                geom_changed = true;
            }
            candidate.height_scale = hs;
        }
        if let Some(sz) = params.size {
            if (candidate.size[0] - sz[0]).abs() > 1e-6 || (candidate.size[1] - sz[1]).abs() > 1e-6
            {
                geom_changed = true;
            }
            candidate.size = sz;
        }
        candidate.ensure_splat_weights();
        candidate
            .validate()
            .map_err(|err| invalid_params(err.to_string()))?;
        *asset = candidate.clone();
        (before, geom_changed, candidate)
    };

    if let Some(mut tool) = world.get_resource_mut::<TerrainBrushTool>() {
        let max_layer = updated_clone.layers.len().saturating_sub(1) as u8;
        if tool.terrain_brush.layer_index > max_layer {
            tool.terrain_brush.layer_index = max_layer;
        }
    }

    if let Some(mut live) = world.get_mut::<TerrainLiveState>(entity) {
        live.push_undo(before);
        live.material_dirty = true;
        live.unsaved_edits = true;
        if geometry_changed {
            live.full_rebuild = true;
            live.collider_dirty = true;
        }
    }
    if geometry_changed {
        let _ = resnap_linked_foliage_world(world, params.entity_guid, &updated_clone);
    }
    Ok(json!({ "ok": true, "geometry_changed": geometry_changed }))
}

#[derive(Deserialize)]
struct TerrainApplyBrushParams {
    entity_guid: EntityGuid,
    center_xz: [f32; 2],
    brush: TerrainBrushParams,
    #[serde(default = "default_dt_scale")]
    dt_scale: f32,
    #[serde(default = "default_true")]
    resnap_foliage: bool,
}

const fn default_dt_scale() -> f32 {
    1.0
}

const fn default_true() -> bool {
    true
}

fn handle_terrain_apply_brush(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    reject_during_pie(world, "sculpt terrain")?;
    ensure_terrain_enabled(world)?;
    let params: TerrainApplyBrushParams = parse_some(params)?;
    let entity = lookup_entity(world, params.entity_guid)?;
    let handle = world
        .get::<TerrainLiveState>(entity)
        .and_then(|l| l.handle.clone())
        .ok_or_else(|| invalid_params("Terrain asset is not loaded"))?;

    let (before, result, updated_snapshot) = {
        let mut assets = world
            .get_resource_mut::<Assets<TerrainAsset>>()
            .ok_or_else(|| BrpError::resource_not_present("Assets<TerrainAsset>"))?;
        let asset = assets
            .get_mut_untracked(&handle)
            .ok_or_else(|| invalid_params("Terrain asset handle not yet loaded"))?;
        let before = asset.clone();
        let res = apply_terrain_brush(
            asset,
            Vec2::from_array(params.center_xz),
            &params.brush,
            params.dt_scale,
        )
        .map_err(|err| invalid_params(err.to_string()))?;
        let snap = (res.heights_changed && params.resnap_foliage).then(|| asset.clone());
        (before, res, snap)
    };

    if result.modified_vertices > 0 {
        if let Some(mut live) = world.get_mut::<TerrainLiveState>(entity) {
            live.push_undo(before);
            live.unsaved_edits = true;
            if result.heights_changed {
                for chunk in &result.dirty_chunks {
                    if !live.dirty_chunks.contains(chunk) {
                        live.dirty_chunks.push(*chunk);
                    }
                }
                live.collider_dirty = true;
            }
            if result.splat_changed {
                live.material_dirty = true;
            }
        }
        if let Some(ref terrain_snap) = updated_snapshot {
            let _ = resnap_linked_foliage_world(world, params.entity_guid, terrain_snap);
        }
    }

    Ok(json!({
        "modified_vertices": result.modified_vertices,
        "heights_changed": result.heights_changed,
        "splat_changed": result.splat_changed,
        "dirty_chunks": result.dirty_chunks.len(),
    }))
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum TerrainPresetAction {
    Flat { height: f32 },
    RollingHills { amplitude: f32 },
    AutoPaint,
}

#[derive(Deserialize)]
struct TerrainGenerateParams {
    entity_guid: EntityGuid,
    action: TerrainPresetAction,
    #[serde(default = "default_true")]
    resnap_foliage: bool,
}

fn handle_terrain_generate(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    reject_during_pie(world, "generate terrain")?;
    ensure_terrain_enabled(world)?;
    let params: TerrainGenerateParams = parse_some(params)?;
    let entity = lookup_entity(world, params.entity_guid)?;
    let handle = world
        .get::<TerrainLiveState>(entity)
        .and_then(|l| l.handle.clone())
        .ok_or_else(|| invalid_params("Terrain asset is not loaded"))?;

    let (before, heights_changed, updated_snap) = {
        let mut assets = world
            .get_resource_mut::<Assets<TerrainAsset>>()
            .ok_or_else(|| BrpError::resource_not_present("Assets<TerrainAsset>"))?;
        let asset = assets
            .get_mut_untracked(&handle)
            .ok_or_else(|| invalid_params("Terrain asset handle not yet loaded"))?;
        let before = asset.clone();
        let mut changed_h = false;
        match params.action {
            TerrainPresetAction::Flat { height } => {
                if !height.is_finite() {
                    return Err(invalid_params("flat height must be finite"));
                }
                let raw = height / asset.height_scale;
                asset.heights.fill(raw);
                changed_h = true;
            }
            TerrainPresetAction::RollingHills { amplitude } => {
                if !amplitude.is_finite() || amplitude <= 0.0 {
                    return Err(invalid_params("amplitude must be finite and positive"));
                }
                let generated = TerrainAsset::rolling_hills(
                    asset.rows,
                    asset.columns,
                    asset.size,
                    amplitude,
                );
                let inv_scale = 1.0 / asset.height_scale;
                asset.heights = generated.heights.into_iter().map(|h| h * inv_scale).collect();
                asset.auto_paint_by_height_and_slope();
                changed_h = true;
            }
            TerrainPresetAction::AutoPaint => {
                asset.auto_paint_by_height_and_slope();
            }
        }
        (before, changed_h, asset.clone())
    };

    if let Some(mut live) = world.get_mut::<TerrainLiveState>(entity) {
        live.push_undo(before);
        live.unsaved_edits = true;
        live.material_dirty = true;
        if heights_changed {
            live.full_rebuild = true;
            live.collider_dirty = true;
        }
    }
    if heights_changed && params.resnap_foliage {
        let _ = resnap_linked_foliage_world(world, params.entity_guid, &updated_snap);
    }
    Ok(json!({ "ok": true }))
}

fn handle_terrain_undo(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    reject_during_pie(world, "undo terrain edit")?;
    ensure_terrain_enabled(world)?;
    let EntityTargetParams { entity_guid } = parse_some(params)?;
    let entity = lookup_entity(world, entity_guid)?;
    let (handle, prev_opt) = {
        let mut live = world
            .get_mut::<TerrainLiveState>(entity)
            .ok_or_else(|| invalid_params("Terrain is not hydrated"))?;
        (live.handle.clone(), live.undo_stack.pop())
    };
    let Some(prev) = prev_opt else {
        return Ok(json!({ "applied": false }));
    };
    let handle = handle.ok_or_else(|| invalid_params("Terrain asset is not loaded"))?;
    let (current, restored) = {
        let mut assets = world
            .get_resource_mut::<Assets<TerrainAsset>>()
            .ok_or_else(|| BrpError::resource_not_present("Assets<TerrainAsset>"))?;
        let asset = assets
            .get_mut_untracked(&handle)
            .ok_or_else(|| invalid_params("Terrain asset handle missing"))?;
        let cur = asset.clone();
        *asset = prev.clone();
        (cur, prev)
    };
    if let Some(mut live) = world.get_mut::<TerrainLiveState>(entity) {
        live.redo_stack.push(current);
        live.full_rebuild = true;
        live.material_dirty = true;
        live.collider_dirty = true;
        live.unsaved_edits = true;
    }
    if world
        .get_resource::<TerrainBrushTool>()
        .is_none_or(|t| t.auto_resnap_foliage)
    {
        let _ = resnap_linked_foliage_world(world, entity_guid, &restored);
    }
    Ok(json!({ "applied": true }))
}

fn handle_terrain_redo(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    reject_during_pie(world, "redo terrain edit")?;
    ensure_terrain_enabled(world)?;
    let EntityTargetParams { entity_guid } = parse_some(params)?;
    let entity = lookup_entity(world, entity_guid)?;
    let (handle, next_opt) = {
        let mut live = world
            .get_mut::<TerrainLiveState>(entity)
            .ok_or_else(|| invalid_params("Terrain is not hydrated"))?;
        (live.handle.clone(), live.redo_stack.pop())
    };
    let Some(next) = next_opt else {
        return Ok(json!({ "applied": false }));
    };
    let handle = handle.ok_or_else(|| invalid_params("Terrain asset is not loaded"))?;
    let (current, restored) = {
        let mut assets = world
            .get_resource_mut::<Assets<TerrainAsset>>()
            .ok_or_else(|| BrpError::resource_not_present("Assets<TerrainAsset>"))?;
        let asset = assets
            .get_mut_untracked(&handle)
            .ok_or_else(|| invalid_params("Terrain asset handle missing"))?;
        let cur = asset.clone();
        *asset = next.clone();
        (cur, next)
    };
    if let Some(mut live) = world.get_mut::<TerrainLiveState>(entity) {
        live.undo_stack.push(current);
        live.full_rebuild = true;
        live.material_dirty = true;
        live.collider_dirty = true;
        live.unsaved_edits = true;
    }
    if world
        .get_resource::<TerrainBrushTool>()
        .is_none_or(|t| t.auto_resnap_foliage)
    {
        let _ = resnap_linked_foliage_world(world, entity_guid, &restored);
    }
    Ok(json!({ "applied": true }))
}

fn handle_terrain_save(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    reject_during_pie(world, "save terrain asset")?;
    ensure_terrain_enabled(world)?;
    let EntityTargetParams { entity_guid } = parse_some(params)?;
    let entity = lookup_entity(world, entity_guid)?;
    let uuid = world
        .get::<Terrain>(entity)
        .and_then(|t| t.asset)
        .ok_or_else(|| invalid_params("Terrain entity has no assigned .terrain.ron asset"))?;
    let handle = world
        .get::<TerrainLiveState>(entity)
        .and_then(|l| l.handle.clone())
        .ok_or_else(|| invalid_params("Terrain asset is not loaded"))?;

    let encoded = {
        let assets = world
            .get_resource::<Assets<TerrainAsset>>()
            .ok_or_else(|| BrpError::resource_not_present("Assets<TerrainAsset>"))?;
        let asset = assets
            .get(&handle)
            .ok_or_else(|| invalid_params("Terrain asset handle not yet loaded"))?;
        serialize_terrain_ron(asset).map_err(|err| invalid_params(err.to_string()))?
    };

    let rel_path = world
        .get_resource::<AssetRegistry>()
        .and_then(|reg| reg.get(uuid).map(|r| r.relative_path.clone()))
        .ok_or_else(|| invalid_params(format!("Terrain asset UUID {uuid} not found in registry")))?;
    let record = write_project_asset_and_rescan(world, &rel_path, &encoded)?;

    if let Some(mut live) = world.get_mut::<TerrainLiveState>(entity) {
        live.unsaved_edits = false;
        live.collider_dirty = true;
    }
    Ok(json!({ "saved": true, "record": record }))
}

#[derive(Default, Deserialize)]
struct TerrainToolStateParams {
    #[serde(default)]
    target: Option<EditorBrushTarget>,
    #[serde(default)]
    target_entity: Option<Option<EntityGuid>>,
    #[serde(default)]
    terrain_brush: Option<TerrainBrushParams>,
    #[serde(default)]
    foliage_brush: Option<FoliageBrushParams>,
    #[serde(default)]
    auto_resnap_foliage: Option<bool>,
}

fn handle_terrain_tool_state(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let req: TerrainToolStateParams = match params {
        Some(v) if !v.is_null() => parse(v)?,
        _ => TerrainToolStateParams::default(),
    };
    let mut tool = world.get_resource_or_init::<TerrainBrushTool>();
    if let Some(target) = req.target {
        if matches!(target, EditorBrushTarget::Off) {
            tool.deactivate();
        } else {
            tool.target = target;
        }
    }
    if let Some(target_entity) = req.target_entity {
        tool.target_entity = target_entity;
    }
    if let Some(brush) = req.terrain_brush {
        brush
            .validate(engine_terrain::MAX_TERRAIN_LAYERS)
            .map_err(|err| invalid_params(err.to_string()))?;
        tool.terrain_brush = brush;
    }
    if let Some(f_brush) = req.foliage_brush {
        if !f_brush.radius.is_finite() || f_brush.radius <= 0.0 {
            return Err(invalid_params("foliage brush radius must be finite and positive"));
        }
        tool.foliage_brush = f_brush;
    }
    if let Some(auto_resnap) = req.auto_resnap_foliage {
        tool.auto_resnap_foliage = auto_resnap;
    }
    Ok(json!({
        "target": tool.target,
        "target_entity": tool.target_entity,
        "terrain_brush": tool.terrain_brush,
        "foliage_brush": tool.foliage_brush,
        "auto_resnap_foliage": tool.auto_resnap_foliage,
        "active": tool.is_active(),
    }))
}

#[derive(Deserialize)]
struct FoliageCreateParams {
    relative_path: String,
    #[serde(default)]
    spawn_entity: bool,
    #[serde(default)]
    terrain_entity: Option<EntityGuid>,
    #[serde(default)]
    name: Option<String>,
}

fn handle_foliage_create(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    reject_during_pie(world, "create foliage")?;
    let params: FoliageCreateParams = parse_some(params)?;
    let rel_path = normalize_asset_rel_path(&params.relative_path, ".foliage.ron")?;
    let asset = FoliageAsset {
        schema_version: engine_terrain::CURRENT_FOLIAGE_VERSION,
        species: default_foliage_species(),
        instances: Vec::new(),
    };
    let encoded = serialize_foliage_ron(&asset).map_err(|err| invalid_params(err.to_string()))?;
    let record = write_project_asset_and_rescan(world, &rel_path, &encoded)?;

    let mut spawned_guid = None;
    if params.spawn_entity {
        let guid = EntityGuid::new();
        let display = params
            .name
            .unwrap_or_else(|| record.name.trim_end_matches(".foliage.ron").to_owned());
        let linked_terrain_guid = params.terrain_entity.or_else(|| {
            let mut q = world.query_filtered::<&EntityGuid, With<Terrain>>();
            let mut iter = q.iter(world);
            iter.next().copied().filter(|_| iter.next().is_none())
        });
        let spawn_transform = linked_terrain_guid
            .and_then(|t_guid| world.get_resource::<EntityGuidMap>()?.get_entity(t_guid))
            .and_then(|t_entity| world.get::<Transform>(t_entity).copied())
            .unwrap_or(Transform::IDENTITY);
        let entity = world
            .spawn((
                SceneEntity,
                guid,
                Name::new(display.clone()),
                spawn_transform,
                bevy_camera::visibility::Visibility::default(),
                Foliage {
                    asset: Some(record.uuid),
                    terrain_entity: linked_terrain_guid,
                    density_scale: 1.0,
                    wind_scale: 1.0,
                },
            ))
            .id();
        if let Ok(snapshot) = engine_scene::snapshot_subtree(world, entity)
            && let Some(mut history) = world.get_resource_mut::<EditorHistory>()
        {
            history.record(
                EditorCommand::CreateEntity {
                    snapshot,
                    label: format!("Create Foliage {display}"),
                },
                None,
                now_epoch_ms(),
            );
        }
        if let Some(mut scene) = world.get_resource_mut::<ActiveScene>() {
            scene.dirty = true;
        }
        if let Some(mut sel) = world.get_resource_mut::<EditorSelection>() {
            sel.set(vec![guid]);
        }
        if let Some(mut dirty) = world.get_resource_mut::<BridgeDirtyFlags>() {
            dirty.hierarchy_dirty = true;
            dirty.selection_dirty = true;
        }
        spawned_guid = Some(guid);
    }

    Ok(json!({
        "record": record,
        "entity_guid": spawned_guid,
    }))
}

#[derive(Serialize)]
struct FoliageInspectResult {
    enabled: bool,
    loaded: bool,
    entity_guid: EntityGuid,
    asset_uuid: Option<AssetUuid>,
    terrain_entity: Option<EntityGuid>,
    species: Vec<FoliageSpecies>,
    species_counts: Vec<usize>,
    total_instances: usize,
    hydrated_instances: usize,
    cluster_count: usize,
    max_foliage_instances: u32,
    unsaved_edits: bool,
    can_undo: bool,
    can_redo: bool,
}

fn handle_foliage_inspect(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let EntityTargetParams { entity_guid } = parse_some(params)?;
    let entity = lookup_entity(world, entity_guid)?;
    let foliage = world
        .get::<Foliage>(entity)
        .ok_or_else(|| invalid_params("Entity does not have a Foliage component"))?
        .clone();
    let opts = world
        .get_resource::<TerrainOptions>()
        .copied()
        .unwrap_or_default();

    let live = world.get::<FoliageLiveState>(entity);
    let loaded_asset = live
        .and_then(|l| l.handle.as_ref())
        .and_then(|h| world.get_resource::<Assets<FoliageAsset>>()?.get(h));

    if let Some(asset) = loaded_asset {
        let mut counts = vec![0usize; asset.species.len()];
        for inst in &asset.instances {
            if let Some(slot) = counts.get_mut(usize::from(inst.species)) {
                *slot += 1;
            }
        }
        serialize_result(FoliageInspectResult {
            enabled: opts.enabled,
            loaded: true,
            entity_guid,
            asset_uuid: foliage.asset,
            terrain_entity: foliage.terrain_entity,
            species: asset.species.clone(),
            species_counts: counts,
            total_instances: asset.instances.len(),
            hydrated_instances: live.map_or(0, |l| l.hydrated_instances),
            cluster_count: live.map_or(0, |l| l.clusters.len()),
            max_foliage_instances: opts.max_foliage_instances,
            unsaved_edits: live.is_some_and(|l| l.unsaved_edits),
            can_undo: live.is_some_and(|l| !l.undo_stack.is_empty()),
            can_redo: live.is_some_and(|l| !l.redo_stack.is_empty()),
        })
    } else {
        serialize_result(FoliageInspectResult {
            enabled: opts.enabled,
            loaded: false,
            entity_guid,
            asset_uuid: foliage.asset,
            terrain_entity: foliage.terrain_entity,
            species: Vec::new(),
            species_counts: Vec::new(),
            total_instances: 0,
            hydrated_instances: 0,
            cluster_count: 0,
            max_foliage_instances: opts.max_foliage_instances,
            unsaved_edits: false,
            can_undo: false,
            can_redo: false,
        })
    }
}

#[derive(Deserialize)]
struct FoliageUpdateSpeciesParams {
    entity_guid: EntityGuid,
    species: Vec<FoliageSpecies>,
    #[serde(default)]
    source_indices: Option<Vec<Option<usize>>>,
}

fn handle_foliage_update_species(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    reject_during_pie(world, "edit foliage species")?;
    ensure_terrain_enabled(world)?;
    let params: FoliageUpdateSpeciesParams = parse_some(params)?;
    let entity = lookup_entity(world, params.entity_guid)?;
    let handle = world
        .get::<FoliageLiveState>(entity)
        .and_then(|l| l.handle.clone())
        .ok_or_else(|| invalid_params("Foliage asset is not loaded"))?;

    let (before, species_count) = {
        let mut assets = world
            .get_resource_mut::<Assets<FoliageAsset>>()
            .ok_or_else(|| BrpError::resource_not_present("Assets<FoliageAsset>"))?;
        let asset = assets
            .get_mut_untracked(&handle)
            .ok_or_else(|| invalid_params("Foliage asset handle not yet loaded"))?;
        let before = asset.clone();
        let mut candidate = asset.clone();
        let old_len = candidate.species.len();
        let next_len = params.species.len();
        if let Some(ref source_indices) = params.source_indices {
            if source_indices.len() != next_len {
                return Err(invalid_params(format!(
                    "source_indices length {} must match species length {}",
                    source_indices.len(),
                    next_len
                )));
            }
            let mut old_to_new: Vec<Option<u16>> = vec![None; old_len];
            for (new_idx, src_opt) in source_indices.iter().enumerate() {
                if let Some(old_idx) = *src_opt
                    && old_idx < old_len
                    && old_to_new[old_idx].is_none()
                {
                    old_to_new[old_idx] = Some(new_idx as u16);
                }
            }
            candidate.instances.retain_mut(|inst| {
                let Some(Some(mapped)) = old_to_new.get(usize::from(inst.species)).copied() else {
                    return false;
                };
                inst.species = mapped;
                true
            });
        } else {
            candidate
                .instances
                .retain(|inst| usize::from(inst.species) < next_len);
        }
        candidate.species = params.species;
        candidate
            .validate()
            .map_err(|err| invalid_params(err.to_string()))?;
        *asset = candidate;
        (before, next_len)
    };

    if let Some(mut tool) = world.get_resource_mut::<TerrainBrushTool>() {
        let max_sp = species_count.saturating_sub(1) as u16;
        if tool.foliage_brush.species_index > max_sp {
            tool.foliage_brush.species_index = max_sp;
        }
    }

    if let Some(mut live) = world.get_mut::<FoliageLiveState>(entity) {
        live.push_undo(before);
        live.needs_rebuild = true;
        live.unsaved_edits = true;
    }
    Ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct FoliageScatterRequest {
    entity_guid: EntityGuid,
    species_index: u16,
    target_count: u32,
    #[serde(default = "default_seed")]
    seed: u64,
    #[serde(default)]
    clear_existing_species: bool,
}

const fn default_seed() -> u64 {
    1337
}

fn load_linked_terrain_snapshot(
    world: &mut World,
    foliage_entity: Entity,
) -> Result<(Entity, TerrainAsset), BrpError> {
    let terrain_entity = resolve_terrain_for_foliage(world, foliage_entity).ok_or_else(|| {
        invalid_params(
            "No Terrain linked to this Foliage entity (set Foliage.terrain_entity or add a single Terrain)",
        )
    })?;
    let terrain_handle = world
        .get::<TerrainLiveState>(terrain_entity)
        .and_then(|l| l.handle.clone())
        .ok_or_else(|| invalid_params("Linked Terrain asset is not loaded"))?;
    let terrain_asset = world
        .get_resource::<Assets<TerrainAsset>>()
        .and_then(|a| a.get(&terrain_handle).cloned())
        .ok_or_else(|| invalid_params("Linked Terrain asset is still loading"))?;
    Ok((terrain_entity, terrain_asset))
}

fn handle_foliage_scatter(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    reject_during_pie(world, "scatter foliage")?;
    ensure_terrain_enabled(world)?;
    let params: FoliageScatterRequest = parse_some(params)?;
    let entity = lookup_entity(world, params.entity_guid)?;
    let (terrain_entity, terrain_asset) = load_linked_terrain_snapshot(world, entity)?;
    let foliage_from_terrain = compute_foliage_from_terrain(world, entity, terrain_entity);
    let max_budget = world
        .get_resource::<TerrainOptions>()
        .map_or(32_768, |o| o.max_foliage_instances as usize);
    let handle = world
        .get::<FoliageLiveState>(entity)
        .and_then(|l| l.handle.clone())
        .ok_or_else(|| invalid_params("Foliage asset is not loaded"))?;

    let (before, placed, total) = {
        let mut assets = world
            .get_resource_mut::<Assets<FoliageAsset>>()
            .ok_or_else(|| BrpError::resource_not_present("Assets<FoliageAsset>"))?;
        let asset = assets
            .get_mut_untracked(&handle)
            .ok_or_else(|| invalid_params("Foliage asset handle not yet loaded"))?;
        let before = asset.clone();
        let placed = scatter_foliage_on_terrain_with_transform(
            asset,
            &terrain_asset,
            &FoliageScatterParams {
                species_index: params.species_index,
                target_count: params.target_count,
                seed: params.seed,
                clear_existing_species: params.clear_existing_species,
                max_total_instances: max_budget,
            },
            foliage_from_terrain,
        )
        .map_err(|err| invalid_params(err.to_string()))?;
        (before, placed, asset.instances.len())
    };

    if let Some(mut live) = world.get_mut::<FoliageLiveState>(entity) {
        live.push_undo(before);
        live.needs_rebuild = true;
        live.unsaved_edits = true;
    }

    Ok(json!({ "placed": placed, "total_instances": total }))
}

#[derive(Deserialize)]
struct FoliageApplyBrushRequest {
    entity_guid: EntityGuid,
    center_xz: [f32; 2],
    brush: FoliageBrushParams,
}

fn handle_foliage_apply_brush(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    reject_during_pie(world, "paint foliage")?;
    ensure_terrain_enabled(world)?;
    let mut params: FoliageApplyBrushRequest = parse_some(params)?;
    let entity = lookup_entity(world, params.entity_guid)?;
    let (terrain_entity, terrain_asset) = load_linked_terrain_snapshot(world, entity)?;
    let foliage_from_terrain = compute_foliage_from_terrain(world, entity, terrain_entity);
    let max_budget = world
        .get_resource::<TerrainOptions>()
        .map_or(32_768, |o| o.max_foliage_instances as usize);
    params.brush.max_total_instances = params.brush.max_total_instances.min(max_budget);

    let handle = world
        .get::<FoliageLiveState>(entity)
        .and_then(|l| l.handle.clone())
        .ok_or_else(|| invalid_params("Foliage asset is not loaded"))?;

    let (before, res, total) = {
        let mut assets = world
            .get_resource_mut::<Assets<FoliageAsset>>()
            .ok_or_else(|| BrpError::resource_not_present("Assets<FoliageAsset>"))?;
        let asset = assets
            .get_mut_untracked(&handle)
            .ok_or_else(|| invalid_params("Foliage asset handle not yet loaded"))?;
        let before = asset.clone();
        let res = paint_foliage_brush_with_transform(
            asset,
            &terrain_asset,
            Vec2::from_array(params.center_xz),
            &params.brush,
            foliage_from_terrain,
        )
        .map_err(|err| invalid_params(err.to_string()))?;
        (before, res, asset.instances.len())
    };

    if (res.added > 0 || res.removed > 0)
        && let Some(mut live) = world.get_mut::<FoliageLiveState>(entity)
    {
        live.push_undo(before);
        live.needs_rebuild = true;
        live.unsaved_edits = true;
    }

    Ok(json!({
        "added": res.added,
        "removed": res.removed,
        "total_instances": total,
    }))
}

fn handle_foliage_resnap(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    reject_during_pie(world, "resnap foliage")?;
    ensure_terrain_enabled(world)?;
    let EntityTargetParams { entity_guid } = parse_some(params)?;
    let entity = lookup_entity(world, entity_guid)?;
    let (terrain_entity, terrain_asset) = load_linked_terrain_snapshot(world, entity)?;
    let foliage_from_terrain = compute_foliage_from_terrain(world, entity, terrain_entity);
    let handle = world
        .get::<FoliageLiveState>(entity)
        .and_then(|l| l.handle.clone())
        .ok_or_else(|| invalid_params("Foliage asset is not loaded"))?;

    let (before, updated) = {
        let mut assets = world
            .get_resource_mut::<Assets<FoliageAsset>>()
            .ok_or_else(|| BrpError::resource_not_present("Assets<FoliageAsset>"))?;
        let asset = assets
            .get_mut_untracked(&handle)
            .ok_or_else(|| invalid_params("Foliage asset handle not yet loaded"))?;
        let before = asset.clone();
        let updated =
            resnap_foliage_to_terrain_with_transform(asset, &terrain_asset, foliage_from_terrain);
        (before, updated)
    };

    if updated > 0
        && let Some(mut live) = world.get_mut::<FoliageLiveState>(entity)
    {
        live.push_undo(before);
        live.needs_rebuild = true;
        live.unsaved_edits = true;
    }
    Ok(json!({ "updated": updated }))
}

#[derive(Deserialize)]
struct FoliageClearParams {
    entity_guid: EntityGuid,
    #[serde(default)]
    species_index: Option<u16>,
}

fn handle_foliage_clear(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    reject_during_pie(world, "clear foliage")?;
    ensure_terrain_enabled(world)?;
    let params: FoliageClearParams = parse_some(params)?;
    let entity = lookup_entity(world, params.entity_guid)?;
    let handle = world
        .get::<FoliageLiveState>(entity)
        .and_then(|l| l.handle.clone())
        .ok_or_else(|| invalid_params("Foliage asset is not loaded"))?;

    let (before, removed) = {
        let mut assets = world
            .get_resource_mut::<Assets<FoliageAsset>>()
            .ok_or_else(|| BrpError::resource_not_present("Assets<FoliageAsset>"))?;
        let asset = assets
            .get_mut_untracked(&handle)
            .ok_or_else(|| invalid_params("Foliage asset handle not yet loaded"))?;
        let before = asset.clone();
        let prev_len = asset.instances.len();
        match params.species_index {
            Some(sp) => asset.instances.retain(|inst| inst.species != sp),
            None => asset.instances.clear(),
        }
        (before, prev_len - asset.instances.len())
    };

    if removed > 0
        && let Some(mut live) = world.get_mut::<FoliageLiveState>(entity)
    {
        live.push_undo(before);
        live.needs_rebuild = true;
        live.unsaved_edits = true;
    }
    Ok(json!({ "removed": removed }))
}

fn handle_foliage_undo(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    reject_during_pie(world, "undo foliage edit")?;
    ensure_terrain_enabled(world)?;
    let EntityTargetParams { entity_guid } = parse_some(params)?;
    let entity = lookup_entity(world, entity_guid)?;
    let (handle, prev_opt) = {
        let mut live = world
            .get_mut::<FoliageLiveState>(entity)
            .ok_or_else(|| invalid_params("Foliage is not hydrated"))?;
        (live.handle.clone(), live.undo_stack.pop())
    };
    let Some(prev) = prev_opt else {
        return Ok(json!({ "applied": false }));
    };
    let handle = handle.ok_or_else(|| invalid_params("Foliage asset is not loaded"))?;
    let current = {
        let mut assets = world
            .get_resource_mut::<Assets<FoliageAsset>>()
            .ok_or_else(|| BrpError::resource_not_present("Assets<FoliageAsset>"))?;
        let asset = assets
            .get_mut_untracked(&handle)
            .ok_or_else(|| invalid_params("Foliage asset handle missing"))?;
        let cur = asset.clone();
        *asset = prev;
        cur
    };
    if let Some(mut live) = world.get_mut::<FoliageLiveState>(entity) {
        live.redo_stack.push(current);
        live.needs_rebuild = true;
        live.unsaved_edits = true;
    }
    Ok(json!({ "applied": true }))
}

fn handle_foliage_redo(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    reject_during_pie(world, "redo foliage edit")?;
    ensure_terrain_enabled(world)?;
    let EntityTargetParams { entity_guid } = parse_some(params)?;
    let entity = lookup_entity(world, entity_guid)?;
    let (handle, next_opt) = {
        let mut live = world
            .get_mut::<FoliageLiveState>(entity)
            .ok_or_else(|| invalid_params("Foliage is not hydrated"))?;
        (live.handle.clone(), live.redo_stack.pop())
    };
    let Some(next) = next_opt else {
        return Ok(json!({ "applied": false }));
    };
    let handle = handle.ok_or_else(|| invalid_params("Foliage asset is not loaded"))?;
    let current = {
        let mut assets = world
            .get_resource_mut::<Assets<FoliageAsset>>()
            .ok_or_else(|| BrpError::resource_not_present("Assets<FoliageAsset>"))?;
        let asset = assets
            .get_mut_untracked(&handle)
            .ok_or_else(|| invalid_params("Foliage asset handle missing"))?;
        let cur = asset.clone();
        *asset = next;
        cur
    };
    if let Some(mut live) = world.get_mut::<FoliageLiveState>(entity) {
        live.undo_stack.push(current);
        live.needs_rebuild = true;
        live.unsaved_edits = true;
    }
    Ok(json!({ "applied": true }))
}

fn handle_foliage_save(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    reject_during_pie(world, "save foliage asset")?;
    ensure_terrain_enabled(world)?;
    let EntityTargetParams { entity_guid } = parse_some(params)?;
    let entity = lookup_entity(world, entity_guid)?;
    let uuid = world
        .get::<Foliage>(entity)
        .and_then(|f| f.asset)
        .ok_or_else(|| invalid_params("Foliage entity has no assigned .foliage.ron asset"))?;
    let handle = world
        .get::<FoliageLiveState>(entity)
        .and_then(|l| l.handle.clone())
        .ok_or_else(|| invalid_params("Foliage asset is not loaded"))?;

    let encoded = {
        let assets = world
            .get_resource::<Assets<FoliageAsset>>()
            .ok_or_else(|| BrpError::resource_not_present("Assets<FoliageAsset>"))?;
        let asset = assets
            .get(&handle)
            .ok_or_else(|| invalid_params("Foliage asset handle not yet loaded"))?;
        serialize_foliage_ron(asset).map_err(|err| invalid_params(err.to_string()))?
    };

    let rel_path = world
        .get_resource::<AssetRegistry>()
        .and_then(|reg| reg.get(uuid).map(|r| r.relative_path.clone()))
        .ok_or_else(|| invalid_params(format!("Foliage asset UUID {uuid} not found in registry")))?;
    let record = write_project_asset_and_rescan(world, &rel_path, &encoded)?;

    if let Some(mut live) = world.get_mut::<FoliageLiveState>(entity) {
        live.unsaved_edits = false;
    }
    Ok(json!({ "saved": true, "record": record }))
}

#[derive(Default)]
pub(crate) struct BrushDragMemory {
    last_foliage_hit: Option<Vec2>,
}

/// Interactive 3D viewport Terrain sculpt/paint & Foliage paint/erase brush driver.
pub(crate) fn update_terrain_brush_tool_system(
    world: &mut World,
    mut drag_mem: Local<BrushDragMemory>,
) {
    let is_active = world
        .get_resource::<TerrainBrushTool>()
        .is_some_and(TerrainBrushTool::is_active);
    if !is_active {
        drag_mem.last_foliage_hit = None;
        return;
    }

    let enabled = world
        .get_resource::<TerrainOptions>()
        .is_some_and(|o| o.enabled);
    let is_3d = world
        .get_resource::<ViewportConfig>()
        .is_some_and(|cfg| cfg.camera_mode == ViewportCameraMode::Mode3D);
    if !enabled || !is_3d {
        if let Some(mut tool) = world.get_resource_mut::<TerrainBrushTool>() {
            tool.hover_hit_world = None;
            tool.hover_hit_local = None;
            tool.hover_terrain_entity = None;
        }
        return;
    }

    // Pressing Escape inside either the offscreen viewport or a detached native window exits brush mode cleanly.
    let escape_pressed = world
        .get_resource::<ViewportFrameInput>()
        .is_some_and(|fi| {
            fi.events.iter().any(|ev| {
                matches!(
                    ev,
                    ViewportInputEvent::Key {
                        code,
                        pressed: true,
                        ..
                    } if code == "Escape"
                )
            })
        })
        || world
            .get_resource::<ButtonInput<KeyCode>>()
            .is_some_and(|keys| keys.just_pressed(KeyCode::Escape));
    if escape_pressed {
        if let Some(mut tool) = world.get_resource_mut::<TerrainBrushTool>() {
            tool.deactivate();
        }
        drag_mem.last_foliage_hit = None;
        return;
    }

    let pointer = world
        .get_resource::<EditorPointerState>()
        .cloned()
        .unwrap_or_default();
    let dt = world
        .get_resource::<Time>()
        .map_or(1.0 / 60.0, Time::delta_secs);

    let (target_kind, target_guid, terrain_brush, foliage_brush, auto_resnap, stroke_was_active) = {
        let tool = world.resource::<TerrainBrushTool>();
        (
            tool.target,
            tool.target_entity,
            tool.terrain_brush,
            tool.foliage_brush,
            tool.auto_resnap_foliage,
            tool.stroke_active,
        )
    };

    let target_entity = target_guid
        .and_then(|g| world.get_resource::<EntityGuidMap>()?.get_entity(g))
        .filter(|&e| world.get_entity(e).is_ok());

    let terrain_entity = match target_kind {
        EditorBrushTarget::Terrain => target_entity.filter(|&e| world.get::<Terrain>(e).is_some()),
        EditorBrushTarget::Foliage => {
            target_entity.and_then(|fe| resolve_terrain_for_foliage(world, fe))
        }
        EditorBrushTarget::Off => None,
    };

    let Some(terrain_entity) = terrain_entity else {
        if let Some(mut tool) = world.get_resource_mut::<TerrainBrushTool>() {
            tool.hover_hit_world = None;
            tool.hover_hit_local = None;
            tool.hover_terrain_entity = None;
            tool.stroke_active = false;
        }
        drag_mem.last_foliage_hit = None;
        return;
    };

    let ray_hit = pointer.ray.and_then(|ray| {
        raycast_terrain_entity(world, terrain_entity, ray.origin, *ray.direction, 2000.0)
    });

    {
        let mut tool = world.resource_mut::<TerrainBrushTool>();
        tool.hover_hit_world = ray_hit.map(|(_, world_pos)| world_pos);
        tool.hover_hit_local = ray_hit.map(|(local_hit, _)| local_hit.position);
        tool.hover_terrain_entity = ray_hit.map(|_| terrain_entity);
    }

    let painting_held =
        pointer.left_down && !pointer.right_down && !pointer.middle_down && !pointer.alt_down;

    if !painting_held {
        if stroke_was_active {
            if let Some(mut tool) = world.get_resource_mut::<TerrainBrushTool>() {
                tool.stroke_active = false;
            }
            drag_mem.last_foliage_hit = None;
            // Finalize terrain stroke: refresh Rapier3D Heightfield collider & resnap linked foliage.
            if target_kind == EditorBrushTarget::Terrain {
                let terrain_snap = world
                    .get::<TerrainLiveState>(terrain_entity)
                    .and_then(|l| l.handle.clone())
                    .and_then(|h| world.get_resource::<Assets<TerrainAsset>>()?.get(&h).cloned());
                if let Some(mut live) = world.get_mut::<TerrainLiveState>(terrain_entity) {
                    live.collider_dirty = true;
                }
                if auto_resnap
                    && let (Some(guid), Some(snap)) = (target_guid, terrain_snap)
                {
                    let _ = resnap_linked_foliage_world(world, guid, &snap);
                }
            }
        }
        return;
    }

    let Some((local_hit, _)) = ray_hit else {
        return;
    };
    let center_xz = Vec2::new(local_hit.position.x, local_hit.position.z);

    match target_kind {
        EditorBrushTarget::Terrain => {
            let Some(handle) = world
                .get::<TerrainLiveState>(terrain_entity)
                .and_then(|l| l.handle.clone())
            else {
                return;
            };
            let dt_scale = (dt * 6.0).clamp(0.05, 0.5);
            let before_for_undo = if !stroke_was_active {
                world
                    .get_resource::<Assets<TerrainAsset>>()
                    .and_then(|a| a.get(&handle).cloned())
            } else {
                None
            };
            let res = {
                let Some(mut assets) = world.get_resource_mut::<Assets<TerrainAsset>>() else {
                    return;
                };
                let Some(asset) = assets.get_mut_untracked(&handle) else {
                    return;
                };
                apply_terrain_brush(asset, center_xz, &terrain_brush, dt_scale).ok()
            };
            if let Some(res) = res
                && res.modified_vertices > 0
            {
                if let Some(mut live) = world.get_mut::<TerrainLiveState>(terrain_entity) {
                    if let Some(before) = before_for_undo {
                        live.push_undo(before);
                    }
                    live.unsaved_edits = true;
                    if res.heights_changed {
                        for chunk in &res.dirty_chunks {
                            if !live.dirty_chunks.contains(chunk) {
                                live.dirty_chunks.push(*chunk);
                            }
                        }
                    }
                    if res.splat_changed {
                        live.material_dirty = true;
                    }
                }
                world.resource_mut::<TerrainBrushTool>().stroke_active = true;
            }
        }
        EditorBrushTarget::Foliage => {
            let Some(foliage_entity) = target_entity else {
                return;
            };
            let min_move = (foliage_brush.radius * 0.2).max(0.25);
            if stroke_was_active
                && drag_mem
                    .last_foliage_hit
                    .is_some_and(|prev| prev.distance(center_xz) < min_move)
            {
                return;
            }
            let Some(f_handle) = world
                .get::<FoliageLiveState>(foliage_entity)
                .and_then(|l| l.handle.clone())
            else {
                return;
            };
            let Some(t_handle) = world
                .get::<TerrainLiveState>(terrain_entity)
                .and_then(|l| l.handle.clone())
            else {
                return;
            };
            let Some(terrain_snap) = world
                .get_resource::<Assets<TerrainAsset>>()
                .and_then(|a| a.get(&t_handle).cloned())
            else {
                return;
            };
            let max_budget = world
                .get_resource::<TerrainOptions>()
                .map_or(32_768, |o| o.max_foliage_instances as usize);

            let dab_seed = {
                let mut tool = world.resource_mut::<TerrainBrushTool>();
                tool.stroke_dab_counter = tool.stroke_dab_counter.wrapping_add(1);
                foliage_brush.seed.wrapping_add(tool.stroke_dab_counter * 7919)
            };
            let mut dab_params = foliage_brush;
            dab_params.seed = dab_seed;
            dab_params.max_total_instances = dab_params.max_total_instances.min(max_budget);

            let before_for_undo = if !stroke_was_active {
                world
                    .get_resource::<Assets<FoliageAsset>>()
                    .and_then(|a| a.get(&f_handle).cloned())
            } else {
                None
            };

            let foliage_from_terrain =
                compute_foliage_from_terrain(world, foliage_entity, terrain_entity);

            let res = {
                let Some(mut assets) = world.get_resource_mut::<Assets<FoliageAsset>>() else {
                    return;
                };
                let Some(f_asset) = assets.get_mut_untracked(&f_handle) else {
                    return;
                };
                paint_foliage_brush_with_transform(
                    f_asset,
                    &terrain_snap,
                    center_xz,
                    &dab_params,
                    foliage_from_terrain,
                )
                .ok()
            };

            drag_mem.last_foliage_hit = Some(center_xz);
            if let Some(res) = res
                && (res.added > 0 || res.removed > 0)
            {
                if let Some(mut live) = world.get_mut::<FoliageLiveState>(foliage_entity) {
                    if let Some(before) = before_for_undo {
                        live.push_undo(before);
                    }
                    live.needs_rebuild = true;
                    live.unsaved_edits = true;
                }
                world.resource_mut::<TerrainBrushTool>().stroke_active = true;
            }
        }
        EditorBrushTarget::Off => {}
    }
}

/// Draws a terrain-hugging 3D gizmo ring around the active editor brush hit point.
pub(crate) fn draw_terrain_brush_gizmo_system(
    tool: Option<Res<TerrainBrushTool>>,
    terrains: Option<Res<Assets<TerrainAsset>>>,
    query: Query<(&GlobalTransform, &TerrainLiveState)>,
    mut gizmos: Gizmos<EditorOverlayGizmoGroup>,
) {
    let (Some(tool), Some(terrains)) = (tool, terrains) else {
        return;
    };
    if !tool.is_active() {
        return;
    }
    let (Some(hit_world), Some(terrain_entity)) = (tool.hover_hit_world, tool.hover_terrain_entity)
    else {
        return;
    };
    let Ok((global, live)) = query.get(terrain_entity) else {
        return;
    };
    let Some(asset) = live.handle.as_ref().and_then(|h| terrains.get(h)) else {
        return;
    };
    let (radius, color) = match tool.target {
        EditorBrushTarget::Terrain => (
            tool.terrain_brush.radius,
            match tool.terrain_brush.mode {
                TerrainBrushMode::Raise => Color::srgba(0.25, 0.92, 0.48, 0.92),
                TerrainBrushMode::Lower => Color::srgba(0.98, 0.36, 0.30, 0.92),
                TerrainBrushMode::Smooth => Color::srgba(0.32, 0.78, 1.0, 0.92),
                TerrainBrushMode::Flatten => Color::srgba(0.98, 0.80, 0.26, 0.92),
                TerrainBrushMode::Noise => Color::srgba(0.78, 0.48, 1.0, 0.92),
                TerrainBrushMode::PaintLayer => Color::srgba(1.0, 0.60, 0.20, 0.92),
            },
        ),
        EditorBrushTarget::Foliage => (
            tool.foliage_brush.radius,
            match tool.foliage_brush.mode {
                FoliageBrushMode::Paint => Color::srgba(0.25, 0.94, 0.56, 0.92),
                FoliageBrushMode::Erase => Color::srgba(0.98, 0.30, 0.30, 0.92),
            },
        ),
        EditorBrushTarget::Off => return,
    };

    let inv = global.affine().inverse();
    let local_center = inv.transform_point3(hit_world);
    let segments = 40_u32;
    let mut prev: Option<Vec3> = None;
    let mut first: Option<Vec3> = None;
    for i in 0..segments {
        let angle = (i as f32 / segments as f32) * core::f32::consts::TAU;
        let (sin_a, cos_a) = ops::sin_cos(angle);
        let lx = local_center.x + cos_a * radius;
        let lz = local_center.z + sin_a * radius;
        let ly = asset.sample_height_local(lx, lz).unwrap_or(local_center.y) + 0.06;
        let world_pt = global.transform_point(Vec3::new(lx, ly, lz));
        if let Some(p) = prev {
            gizmos.line(p, world_pt, color);
        } else {
            first = Some(world_pt);
        }
        prev = Some(world_pt);
    }
    if let (Some(p), Some(f)) = (prev, first) {
        gizmos.line(p, f, color);
    }
    // Center normal tick.
    let center_n = asset
        .sample_normal_local(local_center.x, local_center.z)
        .unwrap_or(Vec3::Y);
    let world_n = global
        .affine()
        .transform_vector3(center_n)
        .normalize_or(Vec3::Y);
    gizmos.line(hit_world, hit_world + world_n * (radius * 0.35).clamp(0.4, 3.0), color);
}

/// Ensures any selected [`Terrain`] entity's runtime heightfield child is included in
/// `PhysicsDebugSelection` so selecting a terrain visualizes its `Rapier3D` heightfield wireframe.
pub(crate) fn collect_terrain_collider_children(
    selected_entity: Entity,
    terrain_children: &Query<(Entity, &ChildOf), With<engine_terrain::TerrainColliderChild>>,
    out: &mut Vec<Entity>,
) {
    for (child, parent) in terrain_children {
        if parent.parent() == selected_entity {
            out.push(child);
        }
    }
}
