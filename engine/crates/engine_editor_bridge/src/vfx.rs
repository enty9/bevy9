//! BRP endpoints for loading, validating, saving, previewing, inspecting, and triggering GPU VFX effects.

use std::fs;

use bevy_asset::AssetServer;
use bevy_ecs::{system::In, world::World};
use bevy_remote::{builtin_methods::parse_some, error_codes, BrpError, BrpResult, RemotePlugin};
use engine_assets::AssetRegistry;
use engine_core::{EntityGuidMap, WorldMode};
use engine_protocol::{
    VfxBurstParams, VfxBurstResult, VfxEffectSpec, VfxLoadParams, VfxLoadResult, VfxPreviewParams,
    VfxSaveParams, VfxSaveResult, VfxStatsResult, VfxValidateParams, VfxValidateResult,
    METHOD_VFX_BURST, METHOD_VFX_LOAD, METHOD_VFX_PREVIEW, METHOD_VFX_SAVE, METHOD_VFX_STATS,
    METHOD_VFX_VALIDATE,
};
use engine_vfx::{
    deserialize_vfx_ron, normalize_vfx_path, serialize_vfx_ron, simulate_vfx_preview,
    validate_vfx_effect, VfxBurstQueue, VfxEmitter, VfxRuntimeStats,
};
use serde::Serialize;
use serde_json::Value;

use crate::graph_files::{resolve_assets_dir, resolve_inside_assets_dir, write_file_atomic};

pub(crate) fn register(plugin: RemotePlugin) -> RemotePlugin {
    plugin
        .with_method_main(METHOD_VFX_LOAD, handle_vfx_load)
        .with_method_main(METHOD_VFX_VALIDATE, handle_vfx_validate)
        .with_method_main(METHOD_VFX_SAVE, handle_vfx_save)
        .with_method_main(METHOD_VFX_PREVIEW, handle_vfx_preview)
        .with_method_main(METHOD_VFX_STATS, handle_vfx_stats)
        .with_method_main(METHOD_VFX_BURST, handle_vfx_burst)
}

fn serialize_result<T: Serialize>(value: T) -> BrpResult {
    serde_json::to_value(value).map_err(BrpError::internal)
}

fn invalid_params(message: impl Into<String>) -> BrpError {
    BrpError {
        code: error_codes::INVALID_PARAMS,
        message: message.into(),
        data: None,
    }
}

fn normalize_vfx_rel_path(raw: &str) -> Result<String, BrpError> {
    normalize_vfx_path(raw).ok_or_else(|| {
        invalid_params(format!(
            "expected a relative .vfx.ron asset path, got '{raw}'"
        ))
    })
}

fn handle_vfx_load(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let params: VfxLoadParams = parse_some(params)?;
    let assets_dir = resolve_assets_dir(world)?;
    let rel_path = normalize_vfx_rel_path(&params.path)?;
    let abs_path = resolve_inside_assets_dir(&assets_dir, &rel_path)?;

    if abs_path.is_file() {
        let raw = fs::read_to_string(&abs_path).map_err(BrpError::internal)?;
        let effect = deserialize_vfx_ron(&raw)
            .map_err(|err| BrpError::internal(format!("failed to parse {rel_path}: {err}")))?;
        let errors = validate_vfx_effect(&effect);
        serialize_result(VfxLoadResult {
            path: rel_path,
            exists: true,
            effect,
            errors,
        })
    } else {
        let effect = match world.get_resource::<WorldMode>().copied().unwrap_or_default() {
            WorldMode::Mode2D => VfxEffectSpec::starter_sparks_2d(),
            WorldMode::Mode3D | WorldMode::Hybrid => VfxEffectSpec::starter_sparks_3d(),
        };
        let errors = validate_vfx_effect(&effect);
        serialize_result(VfxLoadResult {
            path: rel_path,
            exists: false,
            effect,
            errors,
        })
    }
}

fn handle_vfx_validate(In(params): In<Option<Value>>, _world: &mut World) -> BrpResult {
    let params: VfxValidateParams = parse_some(params)?;
    let errors = validate_vfx_effect(&params.effect);
    serialize_result(VfxValidateResult {
        ok: errors.is_empty(),
        errors,
    })
}

fn handle_vfx_save(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let params: VfxSaveParams = parse_some(params)?;
    let assets_dir = resolve_assets_dir(world)?;
    let rel_path = normalize_vfx_rel_path(&params.path)?;
    let abs_path = resolve_inside_assets_dir(&assets_dir, &rel_path)?;

    let errors = validate_vfx_effect(&params.effect);
    if !errors.is_empty() {
        return serialize_result(VfxSaveResult {
            saved: false,
            path: rel_path,
            errors,
        });
    }

    let encoded = serialize_vfx_ron(&params.effect).map_err(BrpError::internal)?;

    if let Some(parent) = abs_path.parent() {
        fs::create_dir_all(parent).map_err(BrpError::internal)?;
        let canonical_root = assets_dir
            .canonicalize()
            .unwrap_or_else(|_| assets_dir.clone());
        let canonical_parent = parent.canonicalize().map_err(BrpError::internal)?;
        if !canonical_parent.starts_with(&canonical_root) {
            return Err(invalid_params(format!(
                "VFX path '{rel_path}' escapes project assets directory"
            )));
        }
    }

    write_file_atomic(&abs_path, &encoded)?;

    if let Some(asset_server) = world.get_resource::<AssetServer>() {
        asset_server.reload(rel_path.clone());
    }

    if let Some(mut registry) = world.get_resource_mut::<AssetRegistry>() {
        registry.scan_all().map_err(BrpError::internal)?;
        registry.dirty = true;
    }

    serialize_result(VfxSaveResult {
        saved: true,
        path: rel_path,
        errors: Vec::new(),
    })
}

fn handle_vfx_preview(In(params): In<Option<Value>>, _world: &mut World) -> BrpResult {
    let params: VfxPreviewParams = parse_some(params)?;
    let preview = simulate_vfx_preview(
        &params.effect,
        params.duration_secs,
        params.dt_secs,
        params.seed,
        params.max_particles,
    );
    serialize_result(preview)
}

fn handle_vfx_stats(In(_params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let snapshot = world
        .get_resource::<VfxRuntimeStats>()
        .map_or_else(VfxStatsResult::default, |s| s.snapshot);
    serialize_result(snapshot)
}

fn handle_vfx_burst(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let params: VfxBurstParams = match params {
        Some(Value::Null) | None => VfxBurstParams {
            guid: None,
            count: None,
        },
        Some(val) => parse_some(Some(val))?,
    };

    let triggered = if let Some(guid) = params.guid {
        let entity = world
            .get_resource::<EntityGuidMap>()
            .and_then(|map| map.get_entity(guid))
            .ok_or_else(|| invalid_params(format!("unknown entity GUID '{guid}'")))?;
        if world.get::<VfxEmitter>(entity).is_none() {
            return Err(invalid_params(format!(
                "entity '{guid}' does not have a VfxEmitter component"
            )));
        }
        world
            .get_resource_or_init::<VfxBurstQueue>()
            .trigger_entity(entity, params.count);
        1
    } else {
        let count = world.query::<&VfxEmitter>().iter(world).count() as u32;
        if count > 0 {
            world
                .get_resource_or_init::<VfxBurstQueue>()
                .trigger_all(params.count);
        }
        count
    };

    serialize_result(VfxBurstResult { triggered })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn vfx_brp_load_save_validate_preview_and_burst_roundtrip() {
        let root = tempfile::tempdir().unwrap();
        let mut world = World::new();
        world.insert_resource(AssetRegistry::new(root.path().to_owned(), None));
        let path = "vfx/nested/sparks.vfx.ron";

        let loaded_new =
            handle_vfx_load(In(Some(json!({ "path": path }))), &mut world).unwrap();
        assert_eq!(loaded_new["exists"], false);
        let effect = loaded_new["effect"].clone();

        let saved = handle_vfx_save(
            In(Some(json!({ "path": path, "effect": effect }))),
            &mut world,
        )
        .unwrap();
        assert_eq!(saved["saved"], true);
        assert!(world
            .resource::<AssetRegistry>()
            .get_by_path(path)
            .is_some());

        let mut invalid = effect.clone();
        invalid["emitters"][0]["capacity"] = json!(2);
        let rejected = handle_vfx_save(
            In(Some(json!({ "path": path, "effect": invalid }))),
            &mut world,
        )
        .unwrap();
        assert_eq!(rejected["saved"], false);
        assert!(!rejected["errors"].as_array().unwrap().is_empty());

        let loaded = handle_vfx_load(In(Some(json!({ "path": path }))), &mut world).unwrap();
        assert_eq!(loaded["exists"], true);
        assert_eq!(loaded["effect"], effect);

        let preview = handle_vfx_preview(
            In(Some(json!({ "effect": effect, "duration_secs": 0.6 }))),
            &mut world,
        )
        .unwrap();
        assert_eq!(preview["ok"], true);
        assert!(preview["alive_count"].as_u64().unwrap() > 10);

        world.spawn(VfxEmitter::default());
        let burst = handle_vfx_burst(In(None), &mut world).unwrap();
        assert_eq!(burst["triggered"], 1);
    }
}
