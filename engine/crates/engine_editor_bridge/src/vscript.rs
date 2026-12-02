//! BRP endpoints for loading, compiling, saving, and inspecting visual script graphs.

use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use bevy_ecs::{system::In, world::World};
use bevy_remote::{
    builtin_methods::{parse, parse_some},
    error_codes, BrpError, BrpResult, RemotePlugin,
};
use engine_assets::AssetRegistry;
use engine_core::{AssetUuid, ProjectPaths};
use engine_protocol::{
    VisualDiagnostic, VisualScriptGraph, VscriptCompileParams, VscriptCompileResult,
    VscriptDiagnosticsParams, VscriptDiagnosticsResult, VscriptLoadParams, VscriptLoadResult,
    VscriptSaveParams, VscriptSaveResult, METHOD_VSCRIPT_COMPILE, METHOD_VSCRIPT_DIAGNOSTICS,
    METHOD_VSCRIPT_LOAD, METHOD_VSCRIPT_SAVE,
};
use engine_scripting::{
    hot_reload::{force_reload_script, reload_modified_scripts},
    visual_graph::{
        compile_visual_graph, compile_visual_graph_with_backend, deserialize_graph_ron,
        parse_node_map_from_rhai, script_diagnostic_to_visual, serialize_graph_ron,
        CompiledVisualScript,
    },
    ScriptDiagnostics, ScriptRuntime,
};
use serde::Serialize;
use serde_json::Value;

static ATOMIC_TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

pub(crate) fn register(plugin: RemotePlugin) -> RemotePlugin {
    plugin
        .with_method_main(METHOD_VSCRIPT_LOAD, handle_vscript_load)
        .with_method_main(METHOD_VSCRIPT_COMPILE, handle_vscript_compile)
        .with_method_main(METHOD_VSCRIPT_SAVE, handle_vscript_save)
        .with_method_main(METHOD_VSCRIPT_DIAGNOSTICS, handle_vscript_diagnostics)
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

fn resolve_assets_dir(world: &World) -> Result<PathBuf, BrpError> {
    if let Some(registry) = world.get_resource::<AssetRegistry>() {
        return Ok(registry.assets_dir());
    }
    if let Some(paths) = world.get_resource::<ProjectPaths>() {
        return Ok(paths.assets_dir.clone());
    }
    Err(BrpError::resource_not_present("AssetRegistry"))
}

/// Validates and normalizes a project script path strictly inside `assets/`, requiring `.rhai`.
fn normalize_script_rel_path(raw: &str) -> Result<String, BrpError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(invalid_params("script_path must not be empty"));
    }

    let unified = trimmed.replace('\\', "/");
    if unified.starts_with('/') {
        return Err(invalid_params(format!(
            "script_path '{raw}' must be relative to project assets/"
        )));
    }

    let mut segments: Vec<String> = Vec::new();
    for comp in Path::new(&unified).components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                if s.is_empty() {
                    continue;
                }
                segments.push(s.into_owned());
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(invalid_params(format!(
                    "script_path '{raw}' must not escape project assets/"
                )));
            }
        }
    }

    if segments
        .first()
        .is_some_and(|first| first.eq_ignore_ascii_case("assets"))
    {
        segments.remove(0);
    }

    if segments.is_empty() {
        return Err(invalid_params(format!("invalid script_path '{raw}'")));
    }

    let file_name = segments.last().expect("segments checked non-empty");
    let lower = file_name.to_ascii_lowercase();
    if !lower.ends_with(".rhai")
        || file_name.len() <= ".rhai".len()
        || file_name.starts_with('.')
    {
        return Err(invalid_params(format!(
            "script_path '{raw}' must name a .rhai file inside assets/"
        )));
    }

    Ok(segments.join("/"))
}

fn companion_graph_rel_path(script_rel_path: &str) -> String {
    let stem_len = script_rel_path.len().saturating_sub(".rhai".len());
    format!("{}.vscript.ron", &script_rel_path[..stem_len])
}

/// Resolves `rel_path` under `assets_dir` and ensures no existing symlink ancestor escapes `assets_dir`.
fn resolve_inside_assets_dir(assets_dir: &Path, rel_path: &str) -> Result<PathBuf, BrpError> {
    let canonical_root = assets_dir
        .canonicalize()
        .unwrap_or_else(|_| assets_dir.to_path_buf());
    let candidate = assets_dir.join(Path::new(rel_path));

    let mut probe = candidate.as_path();
    while !probe.exists() {
        let Some(parent) = probe.parent() else {
            break;
        };
        probe = parent;
    }
    if probe.exists() {
        let canonical_probe = probe.canonicalize().map_err(BrpError::internal)?;
        if !canonical_probe.starts_with(&canonical_root) {
            return Err(invalid_params(format!(
                "path '{rel_path}' resolves outside project assets directory"
            )));
        }
    }

    Ok(candidate)
}

fn write_file_atomic(target: &Path, content: &str) -> Result<(), BrpError> {
    let parent = target
        .parent()
        .ok_or_else(|| BrpError::internal("target path has no parent directory"))?;
    let file_name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("vscript");
    let seq = ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

    fs::write(&tmp_path, content).map_err(BrpError::internal)?;
    if let Err(err) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(BrpError::internal(err));
    }
    Ok(())
}

fn compile_with_world(
    world: &World,
    graph: &VisualScriptGraph,
    script_path: Option<&str>,
) -> CompiledVisualScript {
    let mut compiled = if let Some(runtime) = world.get_resource::<ScriptRuntime>() {
        compile_visual_graph_with_backend(graph, runtime.backend())
    } else {
        compile_visual_graph(graph)
    };
    if let Some(path) = script_path {
        for diag in &mut compiled.diagnostics {
            if diag.script_path.is_none() {
                diag.script_path = Some(path.to_owned());
            }
        }
    }
    compiled
}

fn collect_runtime_diagnostics(
    world: &World,
    assets_dir: Option<&Path>,
    filter_uuid: Option<AssetUuid>,
    filter_path: Option<&str>,
) -> Vec<VisualDiagnostic> {
    let Some(store) = world.get_resource::<ScriptDiagnostics>() else {
        return Vec::new();
    };
    let uuid_label = filter_uuid.map(|u| format!("uuid://{u}"));

    store
        .entries()
        .into_iter()
        .filter(|entry| {
            let entry_norm = entry.file.replace('\\', "/");
            match (filter_path, uuid_label.as_deref()) {
                (Some(path), Some(u_label)) => entry_norm == path || entry_norm == u_label,
                (Some(path), None) => entry_norm == path,
                (None, Some(u_label)) => entry_norm == u_label,
                (None, None) => true,
            }
        })
        .map(|entry| {
            let mut diag = script_diagnostic_to_visual(&entry);
            if diag.node_id.is_none()
                && let Some(line) = diag.line
                && let Some(root) = assets_dir
                && let Ok(rel) = normalize_script_rel_path(&entry.file)
                && let Ok(abs) = resolve_inside_assets_dir(root, &rel)
                && let Ok(source) = fs::read_to_string(&abs)
            {
                let map = parse_node_map_from_rhai(&source);
                diag.node_id = map.get(&(line as usize)).cloned();
            }
            diag
        })
        .collect()
}

fn resolve_script_identity(
    world: &World,
    asset_uuid: Option<AssetUuid>,
    script_path: Option<&str>,
) -> Result<(Option<AssetUuid>, String), BrpError> {
    if let Some(uuid) = asset_uuid {
        let Some(registry) = world.get_resource::<AssetRegistry>() else {
            return Err(BrpError::resource_not_present("AssetRegistry"));
        };
        let Some(record) = registry.get(uuid) else {
            return Err(invalid_params(format!(
                "script asset UUID '{uuid}' not found in AssetRegistry"
            )));
        };
        let normalized = normalize_script_rel_path(&record.relative_path)?;
        return Ok((Some(uuid), normalized));
    }

    let Some(raw_path) = script_path else {
        return Err(invalid_params(
            "either asset_uuid or script_path must be provided",
        ));
    };
    let normalized = normalize_script_rel_path(raw_path)?;
    let existing_uuid = world
        .get_resource::<AssetRegistry>()
        .and_then(|registry| registry.get_by_path(&normalized))
        .map(|record| record.uuid);
    Ok((existing_uuid, normalized))
}

fn handle_vscript_load(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let params: VscriptLoadParams = parse_some(params)?;
    let assets_dir = resolve_assets_dir(world)?;
    let (asset_uuid, script_path) =
        resolve_script_identity(world, params.asset_uuid, params.script_path.as_deref())?;

    let graph_path = companion_graph_rel_path(&script_path);
    let script_abs = resolve_inside_assets_dir(&assets_dir, &script_path)?;
    let graph_abs = resolve_inside_assets_dir(&assets_dir, &graph_path)?;

    let runtime_diags =
        collect_runtime_diagnostics(world, Some(&assets_dir), asset_uuid, Some(&script_path));

    if graph_abs.is_file() {
        let raw_graph = fs::read_to_string(&graph_abs).map_err(BrpError::internal)?;
        let graph = deserialize_graph_ron(&raw_graph).map_err(BrpError::internal)?;
        let mut compiled = compile_with_world(world, &graph, Some(&script_path));
        compiled.diagnostics.extend(runtime_diags);
        return serialize_result(VscriptLoadResult {
            asset_uuid,
            script_path,
            has_graph: true,
            graph,
            rhai_source: compiled.rhai_source,
            line_to_node: compiled.line_to_node,
            diagnostics: compiled.diagnostics,
        });
    }

    let (rhai_source, line_to_node) = if script_abs.is_file() {
        let source = fs::read_to_string(&script_abs).map_err(BrpError::internal)?;
        let map = parse_node_map_from_rhai(&source);
        (source, map)
    } else {
        (String::new(), BTreeMap::new())
    };

    serialize_result(VscriptLoadResult {
        asset_uuid,
        script_path,
        has_graph: false,
        graph: VisualScriptGraph::default(),
        rhai_source,
        line_to_node,
        diagnostics: runtime_diags,
    })
}

fn handle_vscript_compile(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let params: VscriptCompileParams = parse_some(params)?;
    let compiled = compile_with_world(world, &params.graph, None);
    serialize_result(VscriptCompileResult {
        ok: compiled.ok,
        rhai_source: compiled.rhai_source,
        line_to_node: compiled.line_to_node,
        diagnostics: compiled.diagnostics,
    })
}

fn handle_vscript_save(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let params: VscriptSaveParams = parse_some(params)?;
    let assets_dir = resolve_assets_dir(world)?;

    let script_path = if params.script_path.trim().is_empty() {
        let Some(uuid) = params.asset_uuid else {
            return Err(invalid_params("script_path must not be empty"));
        };
        resolve_script_identity(world, Some(uuid), None)?.1
    } else {
        normalize_script_rel_path(&params.script_path)?
    };
    let graph_path = companion_graph_rel_path(&script_path);
    let script_abs = resolve_inside_assets_dir(&assets_dir, &script_path)?;
    let graph_abs = resolve_inside_assets_dir(&assets_dir, &graph_path)?;

    let compiled = compile_with_world(world, &params.graph, Some(&script_path));
    if !compiled.ok {
        let existing_uuid = world
            .get_resource::<AssetRegistry>()
            .and_then(|registry| registry.get_by_path(&script_path))
            .map(|rec| rec.uuid)
            .or(params.asset_uuid);
        return serialize_result(VscriptSaveResult {
            saved: false,
            asset_uuid: existing_uuid,
            script_path,
            graph_path,
            rhai_source: compiled.rhai_source,
            line_to_node: compiled.line_to_node,
            diagnostics: compiled.diagnostics,
        });
    }

    let graph_ron = serialize_graph_ron(&params.graph).map_err(BrpError::internal)?;

    if let Some(parent) = script_abs.parent() {
        fs::create_dir_all(parent).map_err(BrpError::internal)?;
        let canonical_root = assets_dir
            .canonicalize()
            .unwrap_or_else(|_| assets_dir.clone());
        let canonical_parent = parent.canonicalize().map_err(BrpError::internal)?;
        if !canonical_parent.starts_with(&canonical_root) {
            return Err(invalid_params(format!(
                "script_path '{script_path}' escapes project assets directory"
            )));
        }
    }

    write_file_atomic(&graph_abs, &graph_ron)?;
    write_file_atomic(&script_abs, &compiled.rhai_source)?;

    let asset_uuid = if let Some(mut registry) = world.get_resource_mut::<AssetRegistry>() {
        registry.scan_all().map_err(BrpError::internal)?;
        registry.dirty = true;
        registry
            .get_by_path(&script_path)
            .map(|record| record.uuid)
            .or(params.asset_uuid)
    } else {
        params.asset_uuid
    };

    if let Some(mut diagnostics) = world.get_resource_mut::<ScriptDiagnostics>() {
        diagnostics.clear_for_file(&script_path);
        if let Some(uuid) = asset_uuid {
            diagnostics.clear_for_file(&format!("uuid://{uuid}"));
        }
    }

    if let Some(uuid) = asset_uuid {
        let _ = force_reload_script(world, uuid, &script_abs, &script_path, &compiled.rhai_source);
    } else {
        let _ = reload_modified_scripts(world);
    }

    serialize_result(VscriptSaveResult {
        saved: true,
        asset_uuid,
        script_path,
        graph_path,
        rhai_source: compiled.rhai_source,
        line_to_node: compiled.line_to_node,
        diagnostics: compiled.diagnostics,
    })
}

fn handle_vscript_diagnostics(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let params: VscriptDiagnosticsParams = match params {
        None | Some(Value::Null) => VscriptDiagnosticsParams::default(),
        Some(value) => parse(value)?,
    };

    let assets_dir = resolve_assets_dir(world).ok();
    let (filter_uuid, filter_path) = if params.asset_uuid.is_some() || params.script_path.is_some()
    {
        if let Some(uuid) = params.asset_uuid {
            let path = world
                .get_resource::<AssetRegistry>()
                .and_then(|reg| reg.resolve_path(uuid));
            (Some(uuid), path)
        } else if let Some(raw) = params.script_path.as_deref() {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                (None, None)
            } else {
                let norm = normalize_script_rel_path(trimmed)?;
                let uuid = world
                    .get_resource::<AssetRegistry>()
                    .and_then(|reg| reg.get_by_path(&norm))
                    .map(|rec| rec.uuid);
                (uuid, Some(norm))
            }
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    let diagnostics = collect_runtime_diagnostics(
        world,
        assets_dir.as_deref(),
        filter_uuid,
        filter_path.as_deref(),
    );
    serialize_result(VscriptDiagnosticsResult { diagnostics })
}
