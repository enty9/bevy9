//! BRP endpoints for `engine_net` telemetry, live network conditioner tuning, test RPCs, and `.net.ron` authoring.

use std::fs;

use bevy_asset::{AssetServer, Assets};
use bevy_ecs::{system::In, world::World};
use bevy_remote::{
    builtin_methods::{parse, parse_some},
    error_codes, BrpError, BrpResult, RemotePlugin,
};
use engine_assets::AssetRegistry;
use engine_core::{AssetUuid, EntityGuid, EntityGuidMap};
use engine_net::{
    deserialize_net_config_ron, normalize_net_config_path, serialize_net_config_ron, ChannelKind,
    ClientId, ConditionerConfig, NetConfigAsset, NetDebugOptions, NetId, NetOptions, NetRole,
    NetRuntime, NetTelemetrySnapshot, NetValue, OutboundRpc, OutboundRpcQueue, Replicated,
    RpcTarget,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::graph_files::{resolve_assets_dir, resolve_inside_assets_dir, write_file_atomic};

/// BRP method returning live networking telemetry and debug configuration.
pub const METHOD_NET_STATUS: &str = "engine.net.status";
/// BRP method updating live network conditioner, debug gizmos, and PIE loopback settings.
pub const METHOD_NET_CONFIGURE: &str = "engine.net.configure";
/// BRP method sending a test RPC on the active network session.
pub const METHOD_NET_SEND_RPC: &str = "engine.net.send_rpc";
/// BRP method loading a `.net.ron` profile asset by UUID or relative path.
pub const METHOD_NET_ASSET_GET: &str = "engine.net.asset.get";
/// BRP method validating and saving a `.net.ron` profile asset to disk.
pub const METHOD_NET_ASSET_SAVE: &str = "engine.net.asset.save";
/// BRP method creating a new `.net.ron` profile asset with its `.b9meta` sidecar.
pub const METHOD_NET_ASSET_CREATE: &str = "engine.net.asset.create";

pub(crate) fn register(plugin: RemotePlugin) -> RemotePlugin {
    plugin
        .with_method_main(METHOD_NET_STATUS, handle_net_status)
        .with_method_main(METHOD_NET_CONFIGURE, handle_net_configure)
        .with_method_main(METHOD_NET_SEND_RPC, handle_net_send_rpc)
        .with_method_main(METHOD_NET_ASSET_GET, handle_net_asset_get)
        .with_method_main(METHOD_NET_ASSET_SAVE, handle_net_asset_save)
        .with_method_main(METHOD_NET_ASSET_CREATE, handle_net_asset_create)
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

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NetStatusResponse {
    #[serde(flatten)]
    telemetry: NetTelemetrySnapshot,
    draw_gizmos: bool,
    draw_relevancy: bool,
    draw_reconciliation: bool,
    pie_loopback_clients_override: Option<u8>,
    role_override: Option<NetRole>,
}

fn build_status(world: &World) -> NetStatusResponse {
    let options = world.get_resource::<NetOptions>();
    let enabled = options.is_some_and(|o| o.enabled);
    let telemetry = world
        .get_resource::<NetRuntime>()
        .map_or_else(NetTelemetrySnapshot::default, |rt| rt.telemetry(enabled));
    let debug = world
        .get_resource::<NetDebugOptions>()
        .copied()
        .unwrap_or_default();
    NetStatusResponse {
        telemetry,
        draw_gizmos: debug.draw_gizmos,
        draw_relevancy: debug.draw_relevancy,
        draw_reconciliation: debug.draw_reconciliation,
        pie_loopback_clients_override: options.and_then(|o| o.pie_loopback_clients_override),
        role_override: options.and_then(|o| o.role_override),
    }
}

fn handle_net_status(In(_params): In<Option<Value>>, world: &mut World) -> BrpResult {
    serialize_result(build_status(world))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct NetConfigureParams {
    conditioner: Option<ConditionerConfig>,
    draw_gizmos: Option<bool>,
    draw_relevancy: Option<bool>,
    draw_reconciliation: Option<bool>,
    pie_loopback_clients: Option<u8>,
    role_override: Option<Option<NetRole>>,
}

fn handle_net_configure(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let req: NetConfigureParams = match params {
        Some(Value::Null) | None => NetConfigureParams::default(),
        Some(v) => parse(v)?,
    };

    if let Some(cond) = req.conditioner {
        cond.validate()
            .map_err(|err| invalid_params(err.to_string()))?;
        if let Some(mut opts) = world.get_resource_mut::<NetOptions>() {
            opts.conditioner_override = Some(cond);
        }
        if let Some(mut runtime) = world.get_resource_mut::<NetRuntime>() {
            runtime
                .set_conditioner(cond)
                .map_err(|err| invalid_params(err.to_string()))?;
        }
    }

    if let Some(mut debug) = world.get_resource_mut::<NetDebugOptions>() {
        if let Some(v) = req.draw_gizmos {
            debug.draw_gizmos = v;
        }
        if let Some(v) = req.draw_relevancy {
            debug.draw_relevancy = v;
        }
        if let Some(v) = req.draw_reconciliation {
            debug.draw_reconciliation = v;
        }
    }

    if let Some(mut opts) = world.get_resource_mut::<NetOptions>() {
        if let Some(count) = req.pie_loopback_clients {
            if count > 4 {
                return Err(invalid_params(
                    "pie_loopback_clients must be between 0 and 4",
                ));
            }
            opts.pie_loopback_clients_override = Some(count);
        }
        if let Some(role) = req.role_override {
            opts.role_override = role;
        }
    }

    serialize_result(build_status(world))
}

#[derive(Debug, Deserialize)]
struct NetSendRpcParams {
    name: String,
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    entity_guid: Option<EntityGuid>,
    #[serde(default)]
    entity_net_id: Option<Value>,
    #[serde(default)]
    payload: Vec<NetValue>,
    #[serde(default)]
    unreliable: bool,
}

fn parse_entity_net_id(raw: Option<&Value>) -> Result<Option<NetId>, BrpError> {
    let Some(val) = raw else {
        return Ok(None);
    };
    match val {
        Value::Null => Ok(None),
        Value::Number(n) => {
            let id = n
                .as_u64()
                .ok_or_else(|| invalid_params("entity_net_id must be an unsigned 64-bit integer"))?;
            Ok((id != 0).then_some(NetId(id)))
        }
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed == "0" {
                return Ok(None);
            }
            let id = trimmed
                .parse::<u64>()
                .map_err(|_| invalid_params(format!("invalid entity_net_id '{trimmed}'")))?;
            Ok((id != 0).then_some(NetId(id)))
        }
        _ => Err(invalid_params(
            "entity_net_id must be a u64 number or decimal string",
        )),
    }
}

fn parse_target_str(raw: Option<&str>) -> Result<RpcTarget, BrpError> {
    let trimmed = raw.unwrap_or("all").trim();
    if trimmed.eq_ignore_ascii_case("server") {
        return Ok(RpcTarget::Server);
    }
    if trimmed.eq_ignore_ascii_case("all") || trimmed.eq_ignore_ascii_case("all_clients") {
        return Ok(RpcTarget::AllClients);
    }
    if let Some(rest) = trimmed.strip_prefix("client:")
        && let Ok(id) = rest.trim().parse::<u64>()
    {
        return Ok(RpcTarget::Client(ClientId(id)));
    }
    if let Some(rest) = trimmed.strip_prefix("except:")
        && let Ok(id) = rest.trim().parse::<u64>()
    {
        return Ok(RpcTarget::AllExcept(ClientId(id)));
    }
    Err(invalid_params(format!(
        "invalid RPC target '{trimmed}' (expected 'server', 'all', 'client:<id>', or 'except:<id>')"
    )))
}

fn handle_net_send_rpc(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let req: NetSendRpcParams = parse_some(params)?;
    let name = req.name.trim();
    if name.is_empty() || name.len() > 64 {
        return Err(invalid_params("RPC name must be 1..=64 characters"));
    }
    let is_active = world
        .get_resource::<NetRuntime>()
        .is_some_and(NetRuntime::is_active);
    if !is_active {
        return Err(invalid_params(
            "cannot send RPC while network session is inactive (start Play/PIE first)",
        ));
    }

    let target = parse_target_str(req.target.as_deref())?;
    let channel = if req.unreliable {
        ChannelKind::Unreliable
    } else {
        ChannelKind::ReliableOrdered
    };
    // Prefer lossless Rust-side EntityGuid -> Replicated.net_id resolution over JS numbers (> 2^53).
    let entity_net_id = if let Some(guid) = req.entity_guid {
        world
            .get_resource::<EntityGuidMap>()
            .and_then(|map| map.get_entity(guid))
            .and_then(|entity| world.get::<Replicated>(entity))
            .map(|rep| NetId(rep.net_id))
            .filter(|id| id.is_assigned())
            .or_else(|| Some(NetId::from_entity_guid(guid)))
    } else {
        parse_entity_net_id(req.entity_net_id.as_ref())?
    };

    if let Some(mut queue) = world.get_resource_mut::<OutboundRpcQueue>() {
        queue.send(OutboundRpc {
            name: name.to_owned(),
            target,
            entity_net_id,
            channel,
            payload: req.payload,
        });
    } else {
        return Err(BrpError::resource_not_present("OutboundRpcQueue"));
    }

    serialize_result(serde_json::json!({ "queued": true, "name": name }))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct NetAssetGetParams {
    uuid: Option<AssetUuid>,
    path: Option<String>,
}

#[derive(Debug, Serialize)]
struct NetAssetPayload {
    uuid: Option<AssetUuid>,
    path: String,
    config: NetConfigAsset,
}

fn resolve_net_asset_rel_path(
    world: &World,
    uuid: Option<AssetUuid>,
    path: Option<&str>,
) -> Result<(Option<AssetUuid>, String), BrpError> {
    if let Some(id) = uuid {
        let registry = world
            .get_resource::<AssetRegistry>()
            .ok_or_else(|| BrpError::resource_not_present("AssetRegistry"))?;
        let record = registry
            .get(id)
            .ok_or_else(|| invalid_params(format!("net config UUID {id} not found")))?;
        return Ok((Some(id), record.relative_path));
    }
    if let Some(raw) = path {
        let rel = normalize_net_config_path(raw).ok_or_else(|| {
            invalid_params(format!("expected relative .net.ron path, got '{raw}'"))
        })?;
        let found_uuid = world
            .get_resource::<AssetRegistry>()
            .and_then(|reg| reg.get_by_path(&rel))
            .map(|r| r.uuid);
        return Ok((found_uuid, rel));
    }
    Err(invalid_params("either 'uuid' or 'path' must be provided"))
}

fn handle_net_asset_get(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let req: NetAssetGetParams = parse_some(params)?;
    let assets_dir = resolve_assets_dir(world)?;
    let (uuid, rel_path) = resolve_net_asset_rel_path(world, req.uuid, req.path.as_deref())?;
    let abs_path = resolve_inside_assets_dir(&assets_dir, &rel_path)?;

    let config = if abs_path.is_file() {
        let raw = fs::read_to_string(&abs_path).map_err(BrpError::internal)?;
        deserialize_net_config_ron(&raw)
            .map_err(|err| BrpError::internal(format!("failed to parse {rel_path}: {err}")))?
    } else {
        let settings = world
            .get_resource::<NetOptions>()
            .map(|o| o.settings)
            .unwrap_or_default();
        NetConfigAsset::from_project_settings(settings)
    };

    serialize_result(NetAssetPayload {
        uuid,
        path: rel_path,
        config,
    })
}

#[derive(Debug, Deserialize)]
struct NetAssetSaveParams {
    #[serde(default)]
    uuid: Option<AssetUuid>,
    #[serde(default)]
    path: Option<String>,
    config: NetConfigAsset,
}

fn handle_net_asset_save(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let req: NetAssetSaveParams = parse_some(params)?;
    req.config
        .validate()
        .map_err(|err| invalid_params(err.to_string()))?;

    let assets_dir = resolve_assets_dir(world)?;
    let (_, rel_path) = resolve_net_asset_rel_path(world, req.uuid, req.path.as_deref())?;
    let abs_path = resolve_inside_assets_dir(&assets_dir, &rel_path)?;
    let encoded =
        serialize_net_config_ron(&req.config).map_err(|err| invalid_params(err.to_string()))?;

    write_file_atomic(&abs_path, &encoded)?;

    let uuid = if let Some(mut registry) = world.get_resource_mut::<AssetRegistry>() {
        let _ = registry.scan_all();
        registry.get_by_path(&rel_path).map(|r| r.uuid)
    } else {
        req.uuid
    };

    // Update the exact cached in-memory NetConfigAsset handle(s) for this UUID / relative path
    // so profile renames hot-patch cleanly without colliding with identically named configs.
    let mut target_handles = Vec::new();
    if let Some(id) = uuid {
        if let Some(bound) = world
            .get_resource::<NetRuntime>()
            .and_then(|rt| rt.bound_config_handle(id))
        {
            target_handles.push(bound);
        }
        if let Some(server) = world.get_resource::<AssetServer>()
            && let Some(h) = server.get_handle::<NetConfigAsset>(format!("uuid://{id}.net.ron"))
        {
            target_handles.push(h);
        }
    }
    if let Some(server) = world.get_resource::<AssetServer>()
        && let Some(h) = server.get_handle::<NetConfigAsset>(&rel_path)
    {
        target_handles.push(h);
    }
    if let Some(mut assets) = world.get_resource_mut::<Assets<NetConfigAsset>>() {
        for handle in target_handles {
            if let Some(mut asset) = assets.get_mut(&handle) {
                *asset = req.config.clone();
            }
        }
    }

    serialize_result(NetAssetPayload {
        uuid,
        path: rel_path,
        config: req.config,
    })
}

#[derive(Debug, Deserialize)]
struct NetAssetCreateParams {
    path: String,
    #[serde(default)]
    name: Option<String>,
}

fn handle_net_asset_create(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let req: NetAssetCreateParams = parse_some(params)?;
    let assets_dir = resolve_assets_dir(world)?;
    let rel_path = normalize_net_config_path(&req.path).ok_or_else(|| {
        invalid_params(format!("invalid .net.ron asset path '{}'", req.path))
    })?;
    let abs_path = resolve_inside_assets_dir(&assets_dir, &rel_path)?;
    if abs_path.exists() {
        return Err(invalid_params(format!(
            "net config asset '{rel_path}' already exists"
        )));
    }

    let settings = world
        .get_resource::<NetOptions>()
        .map(|o| o.settings)
        .unwrap_or_default();
    let mut config = NetConfigAsset::from_project_settings(settings);
    if let Some(name) = req.name.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) {
        config.name = name;
    } else if let Some(stem) = abs_path
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_suffix(".net.ron"))
        && !stem.is_empty()
    {
        config.name = stem.to_owned();
    }

    let encoded =
        serialize_net_config_ron(&config).map_err(|err| invalid_params(err.to_string()))?;
    write_file_atomic(&abs_path, &encoded)?;

    let uuid = if let Some(mut registry) = world.get_resource_mut::<AssetRegistry>() {
        let _ = registry.scan_all();
        registry.get_by_path(&rel_path).map(|r| r.uuid)
    } else {
        None
    };

    serialize_result(NetAssetPayload {
        uuid,
        path: rel_path,
        config,
    })
}
