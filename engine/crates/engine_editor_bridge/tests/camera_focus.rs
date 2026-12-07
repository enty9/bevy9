//! Integration test for the `engine.camera.focus` BRP endpoint.

use core::time::Duration;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    thread,
    time::Instant,
};

use bevy_app::{App, TaskPoolPlugin};
use bevy_asset::{AssetApp, AssetPlugin};
use bevy_image::Image;
use bevy_input::mouse::{MouseMotion, MouseWheel};
use bevy_math::Vec3;
use bevy_time::TimePlugin;
use bevy_transform::{components::Transform, TransformPlugin};
use bevy_window::WindowCloseRequested;
use engine_core::{EngineCorePlugin, EntityGuid, WorldMode};
use engine_editor_bridge::{EditorBridgeConfig, EditorBridgePlugin, EditorSelection};
use engine_protocol::EntityPresetKind;
use engine_render::{EditorCameraState, EngineRenderPlugin};
use engine_scene::{spawn_preset, EngineScenePlugin};
use serde_json::{json, Value};

fn allocate_free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("ephemeral port should bind");
    listener.local_addr().expect("local addr").port()
}

fn send_brp(app: &mut App, port: u16, method: &str, params: Value) -> Value {
    let method = method.to_owned();
    let handle = thread::spawn(move || {
        let body = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": method,
            "params": params,
        }))
        .unwrap();
        let req = format!(
            "POST / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut stream = loop {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(s) => break s,
                Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                Err(err) => panic!("connect failed: {err}"),
            }
        };
        stream.write_all(req.as_bytes()).unwrap();
        let mut raw = String::new();
        stream.read_to_string(&mut raw).unwrap();
        let (headers, body_raw) = raw.split_once("\r\n\r\n").expect("HTTP response body");
        let json_body = if headers
            .to_ascii_lowercase()
            .contains("transfer-encoding: chunked")
        {
            let mut decoded = String::new();
            let mut rest = body_raw;
            while let Some((size_hex, after)) = rest.split_once("\r\n") {
                let size = usize::from_str_radix(size_hex.trim(), 16).unwrap_or(0);
                if size == 0 {
                    break;
                }
                decoded.push_str(&after[..size]);
                rest = &after[size + 2..];
            }
            decoded
        } else {
            body_raw.to_owned()
        };
        serde_json::from_str::<Value>(&json_body).expect("valid JSON-RPC response")
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    while !handle.is_finished() && Instant::now() < deadline {
        app.update();
        thread::sleep(Duration::from_millis(2));
    }
    handle.join().expect("BRP client thread joined")
}

#[test]
fn camera_focus_brp_frames_entity_selection_and_position() {
    let port = allocate_free_port();
    let mut app = App::new();
    app.insert_resource(WorldMode::Mode3D)
        .insert_resource(EditorBridgeConfig {
            brp_port: port,
            ipc_port: 0,
            enable_http_brp: true,
            enable_ws_ipc: false,
            allow_cors: true,
            ..Default::default()
        })
        .add_message::<MouseMotion>()
        .add_message::<MouseWheel>()
        .add_message::<WindowCloseRequested>()
        .add_plugins((
            TaskPoolPlugin::default(),
            TimePlugin,
            TransformPlugin,
            AssetPlugin {
                use_asset_processor_override: Some(false),
                ..Default::default()
            },
            EngineCorePlugin,
            EngineScenePlugin,
            EngineRenderPlugin,
            EditorBridgePlugin,
        ))
        .init_asset::<Image>();

    let (_, target_guid) = spawn_preset(
        app.world_mut(),
        EntityPresetKind::Empty,
        Some("TargetMarker".to_owned()),
        None,
        Some(Transform::from_xyz(12.0, 4.0, -7.0)),
    );
    app.update();
    app.update();

    // 1. Focus by explicit entity GUID.
    let by_guid = send_brp(
        &mut app,
        port,
        "engine.camera.focus",
        json!({ "guid": target_guid }),
    );
    assert!(by_guid.get("error").is_none(), "{by_guid}");
    assert_eq!(
        app.world().resource::<EditorCameraState>().focus,
        Vec3::new(12.0, 4.0, -7.0)
    );

    // 2. Focus by explicit world position and distance.
    let by_pos = send_brp(
        &mut app,
        port,
        "engine.camera.focus",
        json!({ "position": [1.0, 2.0, 3.0], "distance": 5.0 }),
    );
    assert!(by_pos.get("error").is_none(), "{by_pos}");
    let cam = app.world().resource::<EditorCameraState>();
    assert_eq!(cam.focus, Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(cam.distance, 5.0);

    // 3. Focus by active EditorSelection when no guid/position is passed.
    app.world_mut()
        .resource_mut::<EditorSelection>()
        .set(vec![target_guid]);
    let by_sel = send_brp(&mut app, port, "engine.camera.focus", json!({}));
    assert!(by_sel.get("error").is_none(), "{by_sel}");
    assert_eq!(
        app.world().resource::<EditorCameraState>().focus,
        Vec3::new(12.0, 4.0, -7.0)
    );

    // 4. Unknown GUID returns a clean BRP error.
    let unknown = send_brp(
        &mut app,
        port,
        "engine.camera.focus",
        json!({ "guid": EntityGuid::new() }),
    );
    assert!(unknown.get("error").is_some(), "{unknown}");
}
