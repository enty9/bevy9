//! Performance and contract regression tests for `engine_editor_bridge`, `engine_scene`,
//! `engine_render`, and `engine_audio`:
//! - `engine.health` zero-scan readiness endpoint
//! - `engine.registry.schema` caching (2nd call identical & fast)
//! - `engine.asset.thumbnails` batch endpoint (up to 64 UUIDs in 1 HTTP call)
//! - `ClientIpcMessage::SetViewportPaused` toggling `ViewportFrameChannel::is_capture_enabled()`
//! - O(N) `clear_pie_scene_entities` on 500 entities
//! - `HydrationCache` mesh deduplication, `PrefabTemplateCache`, and lazy audio device init

use core::time::Duration;
use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    thread,
    time::Instant,
};

use bevy_app::{App, TaskPoolPlugin};
use bevy_asset::{AssetApp, AssetPlugin, Assets};
use bevy_ecs::hierarchy::ChildOf;
use bevy_image::{Image, TextureAtlasLayout};
use bevy_input::mouse::{MouseMotion, MouseWheel};
use bevy_math::Vec3;
use bevy_mesh::{Mesh, Mesh3d};
use bevy_pbr::StandardMaterial;
use bevy_sprite_render::ColorMaterial;
use bevy_time::TimePlugin;
use bevy_transform::components::Transform;
use bevy_window::WindowCloseRequested;
use engine_assets::{AssetRegistry, DdcConfig, EngineAssetsPlugin, ThumbnailService};
use engine_audio::{AudioEngine, AudioOptions, EngineAudioPlugin};
use engine_core::{AssetUuid, EngineCorePlugin, EntityGuid, ProjectPaths, WorldMode};
use engine_editor_bridge::{
    brp::CachedRegistrySchema, EditorBridgeConfig, EditorBridgePlugin, EditorIpcServer,
};
use engine_protocol::{
    AssetThumbnailsParams, AssetThumbnailsResult, ClientIpcMessage, ServerIpcMessage,
    METHOD_ASSET_THUMBNAILS, METHOD_HEALTH, METHOD_REGISTRY_SCHEMA, PROTOCOL_VERSION,
};
use engine_render::{EngineRenderPlugin, ViewportFrameChannel};
use engine_scene::{
    clear_pie_scene_entities, reset_to_new_scene, save_prefab_to_file, spawn_prefab_from_file,
    sync_prefab_instance_overrides, EngineScenePlugin, HydrationCache, MeshPrimitive3d,
    PrefabTemplateCache, SceneEntity,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use tungstenite::Message;

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!("bevy9_{prefix}_{}", AssetUuid::new()));
        fs::create_dir_all(path.join("assets")).unwrap();
        fs::create_dir_all(path.join("scenes")).unwrap();
        fs::create_dir_all(path.join("scripts")).unwrap();
        Self { path }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn allocate_free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("ephemeral port should bind");
    listener.local_addr().unwrap().port()
}

fn send_http_brp(port: u16, method: &str, params: Option<Value>) -> Value {
    let body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    }))
    .unwrap();

    let mut stream = None;
    for _ in 0..80 {
        if let Ok(connected) = TcpStream::connect(("127.0.0.1", port)) {
            stream = Some(connected);
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let mut stream = stream.expect("BRP HTTP server must connect");
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();

    let request = format!(
        "POST / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).unwrap();

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let text = String::from_utf8(raw).unwrap();
    let (headers, raw_body) = text.split_once("\r\n\r\n").unwrap();
    let json_body = if headers
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        let mut rem = raw_body;
        let mut out = String::new();
        while let Some((sz_line, rest)) = rem.split_once("\r\n") {
            let sz = usize::from_str_radix(sz_line.split(';').next().unwrap_or("").trim(), 16)
                .unwrap();
            if sz == 0 {
                break;
            }
            out.push_str(&rest[..sz]);
            rem = rest[sz..].strip_prefix("\r\n").unwrap_or(&rest[sz..]);
        }
        out
    } else {
        raw_body.to_owned()
    };
    serde_json::from_str(&json_body).unwrap()
}

fn call_brp_value(app: &mut App, port: u16, method: &str, params: Option<Value>) -> Value {
    let method_owned = method.to_owned();
    let handle = thread::spawn(move || send_http_brp(port, &method_owned, params));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !handle.is_finished() {
        assert!(Instant::now() < deadline, "timeout calling BRP '{method}'");
        app.update();
        thread::yield_now();
    }
    let resp = handle.join().unwrap();
    assert!(
        resp.get("error").is_none(),
        "unexpected BRP error calling '{method}': {resp}"
    );
    resp.get("result").cloned().expect("BRP result field")
}

fn call_brp<T: DeserializeOwned>(app: &mut App, port: u16, method: &str, params: Option<Value>) -> T {
    serde_json::from_value(call_brp_value(app, port, method, params)).unwrap()
}

fn make_png(_seed: u8) -> Vec<u8> {
    vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, b'I', b'D', b'A', b'T', 0x78, 0x9C, 0x63, 0xF8,
        0xCF, 0xC0, 0x50, 0x0F, 0x00, 0x04, 0x85, 0x01, 0x80, 0x84, 0xA9, 0x8C, 0x21, 0x00, 0x00,
        0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
    ]
}

fn setup_perf_app(brp_port: u16, root_dir: PathBuf, enable_ws_ipc: bool) -> App {
    let ddc = DdcConfig::for_project_root(&root_dir);
    let _ = ddc.ensure_dirs();
    let mut app = App::new();
    app.insert_resource(WorldMode::Mode3D)
        .insert_resource(ProjectPaths {
            root_dir: root_dir.clone(),
            manifest_path: root_dir.join("project.toml"),
            assets_dir: root_dir.join("assets"),
            scenes_dir: root_dir.join("scenes"),
            scripts_dir: root_dir.join("scripts"),
        })
        .insert_resource(ddc)
        .insert_resource(EditorBridgeConfig {
            brp_port,
            ipc_port: 0,
            enable_http_brp: brp_port != 0,
            enable_ws_ipc,
            allow_cors: false,
            ..Default::default()
        })
        .add_message::<MouseMotion>()
        .add_message::<MouseWheel>()
        .add_message::<WindowCloseRequested>()
        .add_plugins((
            TaskPoolPlugin::default(),
            TimePlugin,
            AssetPlugin {
                file_path: root_dir.join("assets").to_string_lossy().into_owned(),
                use_asset_processor_override: Some(false),
                ..Default::default()
            },
            EngineCorePlugin,
            EngineAssetsPlugin,
            EngineScenePlugin,
            EngineRenderPlugin,
            EditorBridgePlugin,
        ))
        .init_asset::<Image>()
        .init_asset::<TextureAtlasLayout>()
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .init_asset::<ColorMaterial>();

    reset_to_new_scene(app.world_mut(), "PerfOpenTest", WorldMode::Mode3D);
    app.update();
    app.update();
    app
}

#[test]
fn brp_health_cached_schema_and_batch_thumbnails() {
    let tmp = TempDirGuard::new("perf_open_brp");
    for i in 0..12u8 {
        fs::write(tmp.path.join(format!("assets/img_{i:02}.png")), make_png(i)).unwrap();
    }

    let brp_port = allocate_free_port();
    let mut app = setup_perf_app(brp_port, tmp.path.clone(), false);

    // 1. `engine.health` returns instantaneously with `{"ok": true}`.
    let health_t0 = Instant::now();
    let health = call_brp_value(&mut app, brp_port, METHOD_HEALTH, None);
    let health_elapsed = health_t0.elapsed();
    assert_eq!(health, json!({ "ok": true }));

    // 2. `engine.registry.schema`: 1st call populates cache, 2nd call returns identical schema fast.
    let schema_cold_t0 = Instant::now();
    let schema_first = call_brp_value(&mut app, brp_port, METHOD_REGISTRY_SCHEMA, None);
    let schema_cold_elapsed = schema_cold_t0.elapsed();
    assert!(app.world().resource::<CachedRegistrySchema>().0.is_some());

    let schema_warm_t0 = Instant::now();
    let schema_second = call_brp_value(&mut app, brp_port, METHOD_REGISTRY_SCHEMA, None);
    let schema_warm_elapsed = schema_warm_t0.elapsed();
    assert_eq!(schema_first, schema_second);

    let builtin_schema = call_brp_value(&mut app, brp_port, "registry.schema", None);
    assert_eq!(
        schema_first, builtin_schema,
        "engine.registry.schema must match bevy_remote registry.schema identically"
    );

    // 3. `engine.asset.thumbnails`: wait until all 12 thumbnails finish, then fetch all 12 in 1 HTTP call.
    let uuids: Vec<AssetUuid> = (0..12u8)
        .map(|i| {
            app.world()
                .resource::<AssetRegistry>()
                .get_by_path(&format!("img_{i:02}.png"))
                .unwrap()
                .uuid
        })
        .collect();

    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        app.update();
        let all_ready = uuids.iter().all(|&u| {
            app.world()
                .resource::<AssetRegistry>()
                .get(u)
                .is_some_and(|r| r.has_thumbnail)
        });
        if all_ready {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }

    let thumbs_t0 = Instant::now();
    let batch: AssetThumbnailsResult = call_brp(
        &mut app,
        brp_port,
        METHOD_ASSET_THUMBNAILS,
        Some(serde_json::to_value(AssetThumbnailsParams { uuids: uuids.clone() }).unwrap()),
    );
    let thumbs_elapsed = thumbs_t0.elapsed();

    eprintln!(
        "[perf_open] health={:?}, schema_cold={:?}, schema_cached={:?}, batch_12_thumbnails={:?}",
        health_elapsed, schema_cold_elapsed, schema_warm_elapsed, thumbs_elapsed
    );

    assert_eq!(batch.thumbnails.len(), 12);
    for uuid in &uuids {
        let entry = batch.thumbnails.get(uuid).expect("missing uuid in batch");
        assert_eq!(entry.uuid, *uuid);
        assert!(entry.ready);
        assert!(entry
            .data_url
            .as_deref()
            .is_some_and(|u| u.starts_with("data:image/png;base64,")));
    }

    // Verify capping at 64 UUIDs cleanly.
    let many_uuids: Vec<AssetUuid> = (0..80).map(|_| AssetUuid::new()).collect();
    let capped: AssetThumbnailsResult = call_brp(
        &mut app,
        brp_port,
        METHOD_ASSET_THUMBNAILS,
        Some(serde_json::to_value(AssetThumbnailsParams { uuids: many_uuids }).unwrap()),
    );
    assert_eq!(capped.thumbnails.len(), 64);
    assert!(app.world().contains_resource::<ThumbnailService>());
}

#[test]
fn ws_set_viewport_paused_toggles_capture_enabled() {
    let tmp = TempDirGuard::new("perf_open_ws_pause");
    let mut app = setup_perf_app(0, tmp.path.clone(), true);

    // With 0 WS clients connected, capture_enabled is paused automatically.
    assert!(
        !app.world()
            .resource::<ViewportFrameChannel>()
            .is_capture_enabled(),
        "capture_enabled must be false when zero WS clients are connected"
    );

    let ws_addr = app.world().resource::<EditorIpcServer>().bound_addr();
    let (mut ws, _) = tungstenite::connect(format!("ws://{ws_addr}")).expect("WS client must connect");

    // Wait for accept loop to register client slot, then send Hello.
    ws.send(Message::text(
        serde_json::to_string(&ClientIpcMessage::Hello {
            protocol_version: PROTOCOL_VERSION,
            client_name: "perf-test".to_owned(),
        })
        .unwrap(),
    ))
    .unwrap();

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        app.update();
        if app
            .world()
            .resource::<ViewportFrameChannel>()
            .is_capture_enabled()
        {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        app.world()
            .resource::<ViewportFrameChannel>()
            .is_capture_enabled(),
        "capture_enabled must turn true once an active WS client connects"
    );

    // Drain Welcome to confirm handshake worked cleanly.
    let mut saw_welcome = false;
    let welcome_deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < welcome_deadline && !saw_welcome {
        app.update();
        if let Ok(Message::Text(txt)) = ws.read()
            && let Ok(ServerIpcMessage::Welcome { .. }) = serde_json::from_str(txt.as_str())
        {
            saw_welcome = true;
        }
    }
    assert!(saw_welcome, "WS client must receive Welcome message");

    // Pause viewport streaming (e.g. user switched to Script/Audio/VFX tab).
    ws.send(Message::text(
        serde_json::to_string(&ClientIpcMessage::SetViewportPaused { paused: true }).unwrap(),
    ))
    .unwrap();

    let pause_deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < pause_deadline {
        app.update();
        if !app
            .world()
            .resource::<ViewportFrameChannel>()
            .is_capture_enabled()
        {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        !app.world()
            .resource::<ViewportFrameChannel>()
            .is_capture_enabled(),
        "SetViewportPaused(true) must disable ViewportFrameChannel capture"
    );

    // Resume viewport streaming.
    ws.send(Message::text(
        serde_json::to_string(&ClientIpcMessage::SetViewportPaused { paused: false }).unwrap(),
    ))
    .unwrap();

    let resume_deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < resume_deadline {
        app.update();
        if app
            .world()
            .resource::<ViewportFrameChannel>()
            .is_capture_enabled()
        {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        app.world()
            .resource::<ViewportFrameChannel>()
            .is_capture_enabled(),
        "SetViewportPaused(false) must re-enable ViewportFrameChannel capture"
    );

    let _ = ws.close(None);
}

#[test]
fn clear_pie_scene_entities_is_linear_on_500_entities() {
    let mut app = App::new();
    app.add_plugins((EngineCorePlugin, EngineScenePlugin));

    // Spawn 10 non-scene infrastructure entities that must remain intact.
    let infra: Vec<_> = (0..10).map(|_| app.world_mut().spawn_empty().id()).collect();

    // Spawn 500 hierarchical scene entities (100-node deep chain + 400 wide children).
    let mut prev = app
        .world_mut()
        .spawn((SceneEntity, EntityGuid::new(), Transform::default()))
        .id();
    for _ in 1..100 {
        prev = app
            .world_mut()
            .spawn((SceneEntity, EntityGuid::new(), Transform::default(), ChildOf(prev)))
            .id();
    }
    let root = app
        .world_mut()
        .spawn((SceneEntity, EntityGuid::new(), Transform::default()))
        .id();
    for _ in 0..399 {
        app.world_mut()
            .spawn((SceneEntity, EntityGuid::new(), Transform::default(), ChildOf(root)));
    }

    let t0 = Instant::now();
    let despawned = clear_pie_scene_entities(app.world_mut());
    let elapsed = t0.elapsed();
    eprintln!("[perf_open] clear_pie_scene_entities (500 entities): despawned={despawned} in {elapsed:?}");

    assert_eq!(despawned, 500);
    for e in infra {
        assert!(
            app.world().get_entity(e).is_ok(),
            "non-scene infrastructure entity must survive clear_pie_scene_entities"
        );
    }
    assert!(
        elapsed < Duration::from_millis(250),
        "O(N) clear_pie_scene_entities on 500 entities took too long: {elapsed:?}"
    );
}

#[test]
fn hydration_cache_prefab_cache_and_lazy_audio_device() {
    let tmp = TempDirGuard::new("perf_caches");
    let mut app = App::new();
    app.insert_resource(AudioOptions {
        device: true,
        gameplay: false,
        ..Default::default()
    })
    .add_plugins((
        TaskPoolPlugin::default(),
        TimePlugin,
        AssetPlugin {
            file_path: tmp.path.join("assets").to_string_lossy().into_owned(),
            use_asset_processor_override: Some(false),
            ..Default::default()
        },
        EngineCorePlugin,
        EngineScenePlugin,
        EngineAudioPlugin,
    ))
    .init_asset::<Mesh>()
    .init_asset::<StandardMaterial>()
    .init_asset::<ColorMaterial>()
    .init_asset::<Image>()
    .init_asset::<TextureAtlasLayout>();

    // Spawn 50 identical unit cubes -> must share a single cached Mesh handle.
    let cubes: Vec<_> = (0..50)
        .map(|_| {
            app.world_mut()
                .spawn((
                    SceneEntity,
                    EntityGuid::new(),
                    Transform::default(),
                    MeshPrimitive3d::Cube { size: Vec3::ONE },
                ))
                .id()
        })
        .collect();

    app.update();

    // 1. Lazy audio device: Editor Edit mode (`device: true, gameplay: false`) must NOT open hardware audio at startup.
    assert!(
        !app.world().resource::<AudioEngine>().available(),
        "Editor Edit mode must defer opening the OS hardware audio device until PIE Play or preview"
    );

    // 2. HydrationCache deduplicates identical primitive meshes.
    let first_mesh_id = app.world().get::<Mesh3d>(cubes[0]).expect("Mesh3d hydrated").0.id();
    for &entity in &cubes[1..] {
        assert_eq!(
            app.world().get::<Mesh3d>(entity).unwrap().0.id(),
            first_mesh_id,
            "identical primitive cubes must share a cached Mesh handle"
        );
    }
    assert_eq!(app.world().resource::<HydrationCache>().cached_mesh_count(), 1);
    assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 1);

    // 3. PrefabTemplateCache caches parsed prefab templates and invalidates on save.
    let prefab_path = tmp.path.join("assets/cube.prefab.ron");
    save_prefab_to_file(
        app.world_mut(),
        cubes[0],
        &prefab_path,
        "assets/cube.prefab.ron",
        Some("CubePrefab"),
    )
    .unwrap();
    let (inst, _) = spawn_prefab_from_file(
        app.world_mut(),
        &prefab_path,
        "assets/cube.prefab.ron",
        None,
        Some(Vec3::new(2.0, 0.0, 0.0)),
    )
    .unwrap();
    assert_eq!(app.world().resource::<PrefabTemplateCache>().len(), 1);

    let cached_t0 = Instant::now();
    for _ in 0..20 {
        let _ = sync_prefab_instance_overrides(app.world_mut(), inst, &prefab_path).unwrap();
    }
    let cached_sync_elapsed = cached_t0.elapsed();
    eprintln!("[perf_open] 20x cached sync_prefab_instance_overrides: {cached_sync_elapsed:?}");
    assert_eq!(app.world().resource::<PrefabTemplateCache>().len(), 1);

    // Saving again invalidates the cache cleanly.
    save_prefab_to_file(
        app.world_mut(),
        cubes[0],
        &prefab_path,
        "assets/cube.prefab.ron",
        Some("CubePrefab"),
    )
    .unwrap();
    assert!(app.world().resource::<PrefabTemplateCache>().is_empty());
}
