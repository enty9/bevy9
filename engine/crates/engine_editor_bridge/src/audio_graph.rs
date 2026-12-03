//! BRP endpoints for loading, validating, saving, previewing, and modulating DSP audio graphs.

use std::{collections::BTreeMap, fs};

use bevy_ecs::{system::In, world::World};
use bevy_remote::{builtin_methods::parse_some, error_codes, BrpError, BrpResult, RemotePlugin};
use engine_assets::AssetRegistry;
use engine_audio::{
    deserialize_audio_graph_ron, load_graph_clips, normalize_audio_graph_path,
    render_graph_preview, serialize_audio_graph_ron, validate_audio_graph, AudioEngine,
    AudioGraphSpec,
};
use engine_core::EntityGuidMap;
use engine_protocol::{
    AudioGraphLoadParams, AudioGraphLoadResult, AudioGraphPreviewParams, AudioGraphSaveParams,
    AudioGraphSaveResult, AudioGraphSetParamParams, AudioGraphSetParamResult,
    AudioGraphValidateParams, AudioGraphValidateResult, METHOD_AUDIO_GRAPH_LOAD,
    METHOD_AUDIO_GRAPH_PREVIEW, METHOD_AUDIO_GRAPH_SAVE, METHOD_AUDIO_GRAPH_SET_PARAM,
    METHOD_AUDIO_GRAPH_VALIDATE,
};
use serde::Serialize;
use serde_json::Value;

use crate::graph_files::{resolve_assets_dir, resolve_inside_assets_dir, write_file_atomic};

pub(crate) fn register(plugin: RemotePlugin) -> RemotePlugin {
    plugin
        .with_method_main(METHOD_AUDIO_GRAPH_LOAD, handle_audio_graph_load)
        .with_method_main(METHOD_AUDIO_GRAPH_VALIDATE, handle_audio_graph_validate)
        .with_method_main(METHOD_AUDIO_GRAPH_SAVE, handle_audio_graph_save)
        .with_method_main(METHOD_AUDIO_GRAPH_PREVIEW, handle_audio_graph_preview)
        .with_method_main(METHOD_AUDIO_GRAPH_SET_PARAM, handle_audio_graph_set_param)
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

/// Validates and normalizes an audio graph path strictly inside `assets/`, requiring `.agraph.ron`.
fn normalize_audio_graph_rel_path(raw: &str) -> Result<String, BrpError> {
    normalize_audio_graph_path(raw).ok_or_else(|| {
        invalid_params(format!(
            "expected a relative .agraph.ron asset path, got '{raw}'"
        ))
    })
}

fn handle_audio_graph_load(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let params: AudioGraphLoadParams = parse_some(params)?;
    let assets_dir = resolve_assets_dir(world)?;
    let rel_path = normalize_audio_graph_rel_path(&params.path)?;
    let abs_path = resolve_inside_assets_dir(&assets_dir, &rel_path)?;

    if abs_path.is_file() {
        let raw = fs::read_to_string(&abs_path).map_err(BrpError::internal)?;
        match deserialize_audio_graph_ron(&raw) {
            Ok(graph) => {
                let errors = validate_audio_graph(&graph);
                serialize_result(AudioGraphLoadResult {
                    path: rel_path,
                    exists: true,
                    graph,
                    errors,
                })
            }
            Err(err) => Err(BrpError::internal(format!(
                "failed to parse {rel_path}: {err}"
            ))),
        }
    } else {
        let graph = AudioGraphSpec::starter();
        let errors = validate_audio_graph(&graph);
        serialize_result(AudioGraphLoadResult {
            path: rel_path,
            exists: false,
            graph,
            errors,
        })
    }
}

fn handle_audio_graph_validate(In(params): In<Option<Value>>, _world: &mut World) -> BrpResult {
    let params: AudioGraphValidateParams = parse_some(params)?;
    let errors = validate_audio_graph(&params.graph);
    serialize_result(AudioGraphValidateResult {
        ok: errors.is_empty(),
        errors,
    })
}

fn handle_audio_graph_save(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let params: AudioGraphSaveParams = parse_some(params)?;
    let assets_dir = resolve_assets_dir(world)?;
    let rel_path = normalize_audio_graph_rel_path(&params.path)?;
    let abs_path = resolve_inside_assets_dir(&assets_dir, &rel_path)?;

    let errors = validate_audio_graph(&params.graph);
    if !errors.is_empty() {
        return serialize_result(AudioGraphSaveResult {
            saved: false,
            path: rel_path,
            errors,
        });
    }

    let encoded = serialize_audio_graph_ron(&params.graph).map_err(BrpError::internal)?;

    if let Some(parent) = abs_path.parent() {
        fs::create_dir_all(parent).map_err(BrpError::internal)?;
        let canonical_root = assets_dir
            .canonicalize()
            .unwrap_or_else(|_| assets_dir.clone());
        let canonical_parent = parent.canonicalize().map_err(BrpError::internal)?;
        if !canonical_parent.starts_with(&canonical_root) {
            return Err(invalid_params(format!(
                "audio graph path '{rel_path}' escapes project assets directory"
            )));
        }
    }

    write_file_atomic(&abs_path, &encoded)?;

    if let Some(mut registry) = world.get_resource_mut::<AssetRegistry>() {
        registry.scan_all().map_err(BrpError::internal)?;
        registry.dirty = true;
    }

    serialize_result(AudioGraphSaveResult {
        saved: true,
        path: rel_path,
        errors: Vec::new(),
    })
}

fn handle_audio_graph_preview(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let params: AudioGraphPreviewParams = parse_some(params)?;
    let clips = world
        .get_resource::<AssetRegistry>()
        .map_or_else(BTreeMap::new, |reg| load_graph_clips(&params.graph, reg));
    let preview = render_graph_preview(
        &params.graph,
        &params.parameters,
        &clips,
        params.duration_secs,
    );
    serialize_result(preview)
}

fn handle_audio_graph_set_param(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let params: AudioGraphSetParamParams = parse_some(params)?;
    let name = params.name.trim();
    if name.is_empty() {
        return Err(invalid_params("parameter name must not be empty"));
    }
    if !params.value.is_finite() {
        return Err(invalid_params("parameter value must be finite"));
    }

    // Auditioning in PIE is transient; do not write slider values to scene components.
    let updated = if let Some(guid) = params.guid {
        let entity = world
            .get_resource::<EntityGuidMap>()
            .and_then(|map| map.get_entity(guid))
            .ok_or_else(|| invalid_params(format!("unknown entity GUID '{guid}'")))?;

        world.get_resource_mut::<AudioEngine>()
            .is_some_and(|mut audio| audio.set_entity_graph_param(entity, name, params.value))
    } else {
        world.get_resource_mut::<AudioEngine>()
            .is_some_and(|mut audio| audio.set_all_graph_params(name, params.value))
    };
    serialize_result(AudioGraphSetParamResult { ok: updated })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn editor_graph_roundtrips_and_previews_without_a_device() {
        let root = tempfile::tempdir().unwrap();
        let mut world = World::new();
        world.insert_resource(AssetRegistry::new(root.path().to_owned(), None));
        let path = "audio/nested/tone.agraph.ron";
        let load = |world: &mut World| {
            handle_audio_graph_load(In(Some(json!({"path":path}))), world).unwrap()
        };
        let new = load(&mut world);
        assert_eq!(new["exists"], false);
        let graph = new["graph"].clone();
        let save = |world: &mut World, graph: &Value| {
            handle_audio_graph_save(In(Some(json!({"path":path, "graph":graph}))), world).unwrap()
        };
        assert_eq!(save(&mut world, &graph)["saved"], true);
        assert!(world
            .resource::<AssetRegistry>()
            .get_by_path(path)
            .is_some());

        let mut invalid = graph.clone();
        invalid["edges"][0]["to_pin"] = json!("missing_pin");
        let rejected = save(&mut world, &invalid);
        assert_eq!(rejected["saved"], false);
        assert_eq!(
            rejected["errors"][0]["node_id"],
            invalid["edges"][0]["to_node"]
        );
        let loaded = load(&mut world);
        assert_eq!(loaded["exists"], true);
        assert_eq!(loaded["graph"], graph);
        let preview = handle_audio_graph_preview(
            In(Some(json!({"graph":loaded["graph"], "duration_secs":0.05}))),
            &mut world,
        )
        .unwrap();
        assert_eq!(preview["ok"], true, "{preview}");
        assert!(preview["rms"].as_f64().unwrap() > 0.01);
        assert_eq!(preview["waveform"].as_array().unwrap().len(), 128);
    }
}
