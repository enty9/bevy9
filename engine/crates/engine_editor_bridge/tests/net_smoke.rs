//! Headless Editor Bridge smoke tests for Stage 10.4 `engine_net` BRP, PIE lifecycle, and Rhai API.

use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    time::Duration,
};

use bevy_app::{App, FixedUpdate, TaskPoolPlugin};
use bevy_asset::{AssetApp, AssetPlugin};
use bevy_ecs::name::Name;
use bevy_input::{
    mouse::{MouseMotion, MouseWheel},
    ButtonInput, keyboard::KeyCode,
};
use bevy_time::{Fixed, Time, TimePlugin, TimeUpdateStrategy};
use bevy_transform::components::Transform;
use bevy_window::WindowCloseRequested;
use engine_assets::{AssetRegistry, EngineAssetsPlugin, SharedAssetRegistry};
use engine_audio::{AudioOptions, EngineAudioPlugin};
use engine_core::{EngineCorePlugin, EntityGuid, EntityGuidMap, WorldMode};
use engine_editor_bridge::{EditorBridgeConfig, EditorBridgePlugin, PieController};
use engine_input::EngineInputPlugin;
use engine_net::{
    EngineNetPlugin, IncomingRpcInbox, NetConfigAsset, NetOptions, NetRemoteProxy, NetRuntime,
    NetValue, ReplicatedState,
};
use engine_physics::{EnginePhysicsPlugin, PhysicsOptions};
use engine_project_settings::NetworkSettings;
use engine_render::EngineRenderPlugin;
use engine_scene::{load_level_from_file, EngineScenePlugin};
use engine_scripting::{EngineScriptingPlugin, ScriptExecutionOptions};
use serde_json::{json, Value};
use tempfile::tempdir;

fn pick_free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral port")
        .local_addr()
        .unwrap()
        .port()
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let ty = entry.file_type().unwrap();
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target);
        } else if ty.is_file() {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn brp_call(app: &mut App, port: u16, method: &str, params: Value) -> Value {
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    })
    .to_string();
    let req = format!(
        "POST / HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );

    let handle = std::thread::spawn(move || {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect BRP");
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        stream.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        resp
    });

    for _ in 0..80 {
        app.update();
        if handle.is_finished() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    let raw = handle.join().expect("BRP request thread");
    let (_, json_body) = raw
        .split_once("\r\n\r\n")
        .expect("HTTP response should have body separator");
    serde_json::from_str(json_body).expect("valid JSON-RPC response")
}

fn build_editor_host_with_sandbox_copy() -> (tempfile::TempDir, App, u16) {
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/sandbox_3d");
    let dir = tempdir().unwrap();
    copy_dir_recursive(&sample, dir.path());

    let (manifest, paths) = engine_core::ProjectManifest::load_from_dir(dir.path()).unwrap();
    let shared_reg = SharedAssetRegistry::new(paths.assets_dir.clone(), Some(paths.scenes_dir.clone()));
    let mut registry = AssetRegistry::from_shared(shared_reg.clone());
    registry.scan_all().unwrap();

    let brp_port = pick_free_port();
    let mut app = App::new();
    app.insert_resource(WorldMode::Mode3D)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1.0 / 60.0,
        )))
        .insert_resource(paths.clone())
        .insert_resource(shared_reg.clone())
        .insert_resource(manifest)
        .insert_resource(PhysicsOptions {
            simulate: false,
            debug: false,
        })
        .insert_resource(AudioOptions {
            backend: Default::default(),
            device: false,
            gameplay: false,
        })
        .insert_resource(ScriptExecutionOptions::editor())
        .insert_resource(NetOptions::from_settings(
            NetworkSettings {
                enabled: true,
                ..Default::default()
            },
            false,
            true,
        ))
        .insert_resource(EditorBridgeConfig {
            brp_port,
            enable_http_brp: true,
            enable_ws_ipc: false,
            ..Default::default()
        })
        .insert_resource(ButtonInput::<KeyCode>::default())
        .add_message::<MouseMotion>()
        .add_message::<MouseWheel>()
        .add_message::<WindowCloseRequested>();

    engine_assets::register_uuid_asset_source(&mut app, shared_reg);
    app.insert_resource(registry);

    app.add_plugins((
            TaskPoolPlugin::default(),
            TimePlugin,
            AssetPlugin {
                file_path: paths.assets_dir.to_string_lossy().into_owned(),
                use_asset_processor_override: Some(false),
                watch_for_changes_override: Some(false),
                ..Default::default()
            },
            EngineCorePlugin,
            EngineAssetsPlugin,
            EngineScenePlugin,
            EngineInputPlugin,
            EnginePhysicsPlugin,
            EngineAudioPlugin,
            EngineNetPlugin,
            EngineScriptingPlugin,
            EngineRenderPlugin,
            EditorBridgePlugin,
        ))
        .init_asset::<bevy_image::Image>();

    load_level_from_file(
        app.world_mut(),
        paths.scenes_dir.join("multiplayer_arena.level.ron"),
    )
    .expect("multiplayer_arena.level.ron must load cleanly");

    // Pre-insert the NetConfigAsset or allow AssetServer to load it; update once so BRP listens.
    app.update();
    (dir, app, brp_port)
}

#[test]
fn brp_net_asset_crud_configure_pie_loopback_rpc_and_repeated_play_stop() {
    let (_dir, mut app, port) = build_editor_host_with_sandbox_copy();

    // 1. BRP engine.net.status in Edit mode reports enabled=true, active=false.
    let status = brp_call(&mut app, port, "engine.net.status", Value::Null);
    let res = &status["result"];
    assert_eq!(res["enabled"], json!(true));
    assert_eq!(res["active"], json!(false));
    assert_eq!(res["role"], json!("offline"));

    // 2. BRP engine.net.asset.create / get / save roundtrip.
    let created = brp_call(
        &mut app,
        port,
        "engine.net.asset.create",
        json!({ "path": "net/custom_match", "name": "Custom Match" }),
    );
    assert_eq!(created["result"]["path"], json!("net/custom_match.net.ron"));
    let created_uuid = created["result"]["uuid"]
        .as_str()
        .expect("created .net.ron must have UUID")
        .to_owned();

    let fetched = brp_call(
        &mut app,
        port,
        "engine.net.asset.get",
        json!({ "uuid": created_uuid }),
    );
    assert_eq!(fetched["result"]["config"]["name"], json!("Custom Match"));

    let mut edited_cfg: NetConfigAsset =
        serde_json::from_value(fetched["result"]["config"].clone()).unwrap();
    edited_cfg.name = "Custom Match Renamed".into();
    edited_cfg.max_clients = 24;
    edited_cfg.conditioner.latency_ms = 25.0;
    let saved = brp_call(
        &mut app,
        port,
        "engine.net.asset.save",
        json!({ "uuid": created_uuid, "config": edited_cfg }),
    );
    assert_eq!(saved["result"]["config"]["name"], json!("Custom Match Renamed"));
    assert_eq!(saved["result"]["config"]["max_clients"], json!(24));

    // Also verify renaming an already-loaded NetConfigAsset hot-patches Assets<NetConfigAsset> by handle!
    let arena_uuid = "ed400000-0000-4000-8000-000000000001";
    let arena_handle = app
        .world()
        .resource::<bevy_asset::AssetServer>()
        .load::<NetConfigAsset>(format!("uuid://{arena_uuid}.net.ron"));
    for _ in 0..40 {
        app.update();
        if app
            .world()
            .resource::<bevy_asset::Assets<NetConfigAsset>>()
            .get(&arena_handle)
            .is_some()
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let mut arena_cfg = app
        .world()
        .resource::<bevy_asset::Assets<NetConfigAsset>>()
        .get(&arena_handle)
        .expect("arena.net.ron loaded")
        .clone();
    arena_cfg.name = "Arena Hot Patched".into();
    let _ = brp_call(
        &mut app,
        port,
        "engine.net.asset.save",
        json!({ "uuid": arena_uuid, "config": arena_cfg }),
    );
    assert_eq!(
        app.world()
            .resource::<bevy_asset::Assets<NetConfigAsset>>()
            .get(&arena_handle)
            .unwrap()
            .name,
        "Arena Hot Patched",
        "renaming a loaded .net.ron must immediately hot-patch Assets<NetConfigAsset>"
    );

    // 3. Configure live conditioner & 2 loopback PIE clients via BRP.
    let configured = brp_call(
        &mut app,
        port,
        "engine.net.configure",
        json!({
            "pie_loopback_clients": 2,
            "draw_gizmos": true,
            "conditioner": {
                "enabled": true,
                "latency_ms": 15.0,
                "jitter_ms": 3.0,
                "packet_loss": 0.0,
                "duplicate_chance": 0.0,
                "seed": 42
            }
        }),
    );
    assert_eq!(configured["result"]["pie_loopback_clients_override"], json!(2));

    let beacon_guid = EntityGuid::parse_str("ed400000-0000-4000-8000-000000000104").unwrap();
    let initial_beacon_pos = {
        let e = app
            .world()
            .resource::<EntityGuidMap>()
            .get_entity(beacon_guid)
            .unwrap();
        app.world().get::<Transform>(e).unwrap().translation
    };

    // 4. Enter PIE Play, step simulation, verify loopback peers, Rhai `net.*`, and BRP RPC!
    PieController::play(app.world_mut()).expect("enter PIE");
    for _ in 0..40 {
        app.update();
        app.world_mut().run_schedule(FixedUpdate);
        std::thread::sleep(Duration::from_millis(1));
    }

    let live_status = brp_call(&mut app, port, "engine.net.status", Value::Null);
    let live = &live_status["result"];
    assert_eq!(live["active"], json!(true));
    assert_eq!(live["role"], json!("listen_server"));
    assert_eq!(live["peers"].as_array().unwrap().len(), 2);
    assert_eq!(
        live["conditioner"]["enabled"],
        json!(true),
        "pre-PIE conditioner override must survive entering Play"
    );
    assert_eq!(live["conditioner"]["latency_ms"], json!(15.0));

    // Beacon Rhai script ran on authoritative ListenServer and updated transform + ReplicatedState!
    let beacon_entity = app
        .world()
        .resource::<EntityGuidMap>()
        .get_entity(beacon_guid)
        .unwrap();
    let live_beacon_pos = app.world().get::<Transform>(beacon_entity).unwrap().translation;
    assert!(
        (live_beacon_pos.x - initial_beacon_pos.x).abs() > 0.05,
        "net_beacon.rhai should move Server Beacon during PIE"
    );
    assert_eq!(
        app.world()
            .get::<ReplicatedState>(beacon_entity)
            .unwrap()
            .get("status"),
        Some(&NetValue::String("online".into()))
    );

    // Send a test RPC via BRP targeting Server Beacon by lossless EntityGuid and verify both
    // simulated PIE clients echo "pong" AND net_beacon.rhai's `on_rpc` ran!
    let rpc_resp = brp_call(
        &mut app,
        port,
        "engine.net.send_rpc",
        json!({
            "name": "ping",
            "target": "all",
            "entity_guid": beacon_guid.to_string(),
            "payload": [{ "kind": "int", "value": 55 }]
        }),
    );
    assert_eq!(rpc_resp["result"]["queued"], json!(true));
    for _ in 0..20 {
        app.update();
        app.world_mut().run_schedule(FixedUpdate);
    }
    assert_eq!(
        app.world()
            .get::<ReplicatedState>(beacon_entity)
            .unwrap()
            .get("last_ping_sender"),
        Some(&NetValue::Int(-1)),
        "entity_guid-targeted BRP RPC must resolve full 64-bit NetId and invoke net_beacon.rhai on_rpc"
    );
    let pongs: Vec<_> = app
        .world_mut()
        .resource_mut::<IncomingRpcInbox>()
        .drain_all()
        .into_iter()
        .filter(|r| r.name == "pong")
        .collect();
    assert!(
        pongs.len() >= 2,
        "simulated PIE loopback clients must echo pong (got {})",
        pongs.len()
    );

    // 5. Pause freezes network ticks; Step advances exact ticks.
    PieController::pause(app.world_mut()).expect("pause PIE");
    let tick_paused = app.world().resource::<NetRuntime>().tick().0;
    app.update();
    app.world_mut().run_schedule(FixedUpdate);
    assert_eq!(
        app.world().resource::<NetRuntime>().tick().0,
        tick_paused,
        "network ticks must freeze while PIE is paused"
    );

    // Step 3 fixed ticks -> tick advances by 3.
    let _ = app.world_mut().resource_mut::<Time<Fixed>>();
    PieController::step(app.world_mut(), 3).expect("step PIE");
    assert_eq!(
        app.world().resource::<NetRuntime>().tick().0,
        tick_paused + 3,
        "PIE Step(3) must advance network tick by exactly 3"
    );

    // 6. Stop restores exact pre-PIE state & cleans up NetRuntime; repeat 5 cycles with zero leaks!
    PieController::stop(app.world_mut()).expect("stop PIE");
    assert!(!app.world().resource::<NetRuntime>().is_active());
    let restored_entity = app
        .world()
        .resource::<EntityGuidMap>()
        .get_entity(beacon_guid)
        .unwrap();
    assert_eq!(
        app.world().get::<Transform>(restored_entity).unwrap().translation,
        initial_beacon_pos
    );
    assert_eq!(
        app.world()
            .get::<ReplicatedState>(restored_entity)
            .unwrap()
            .get("status"),
        Some(&NetValue::String("standby".into()))
    );

    let baseline_named = app.world_mut().query::<&Name>().iter(app.world()).count();
    for _ in 0..5 {
        PieController::play(app.world_mut()).expect("play cycle");
        for _ in 0..10 {
            app.update();
            app.world_mut().run_schedule(FixedUpdate);
        }
        PieController::stop(app.world_mut()).expect("stop cycle");
        assert!(!app.world().resource::<NetRuntime>().is_active());
        assert_eq!(
            app.world_mut()
                .query::<&NetRemoteProxy>()
                .iter(app.world())
                .count(),
            0
        );
        assert_eq!(
            app.world_mut().query::<&Name>().iter(app.world()).count(),
            baseline_named
        );
    }
}
