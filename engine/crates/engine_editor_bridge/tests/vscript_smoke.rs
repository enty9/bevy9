//! End-to-end BRP integration test for `engine.vscript.*` (`load`, `compile`, `save`,
//! `diagnostics`), `.vscript.ron` companion asset handling, path traversal validation, and PIE hot-reload.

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
use bevy_asset::{AssetApp, AssetPlugin};
use bevy_ecs::name::Name;
use bevy_image::{Image, TextureAtlasLayout};
use bevy_input::mouse::{MouseMotion, MouseWheel};
use bevy_mesh::Mesh;
use bevy_pbr::StandardMaterial;
use bevy_sprite_render::ColorMaterial;
use bevy_time::{Time, TimePlugin};
use bevy_transform::components::Transform;
use bevy_window::WindowCloseRequested;
use bevy_world_serialization::WorldAsset;
use engine_assets::EngineAssetsPlugin;
use engine_core::{AssetUuid, EngineCorePlugin, EntityGuid, ProjectPaths, WorldMode};
use engine_editor_bridge::{EditorBridgeConfig, EditorBridgePlugin};
use engine_physics::EnginePhysicsPlugin;
use engine_protocol::{
    AssetListResult, PieStateResult, VisualDiagnosticSeverity, VisualEdge, VisualLiteral,
    VisualNode, VisualNodeKind, VisualScriptGraph, VisualVarType, VisualVariable,
    VscriptCompileResult, VscriptDecompileResult, VscriptDiagnosticsResult, VscriptLoadResult,
    VscriptSaveResult, METHOD_ASSET_DELETE, METHOD_ASSET_LIST, METHOD_ASSET_MOVE, METHOD_PIE_PLAY,
    METHOD_PIE_STOP, METHOD_VSCRIPT_COMPILE, METHOD_VSCRIPT_DECOMPILE, METHOD_VSCRIPT_DIAGNOSTICS,
    METHOD_VSCRIPT_LOAD, METHOD_VSCRIPT_SAVE,
};
use engine_render::EngineRenderPlugin;
use engine_scene::{EngineScenePlugin, SceneEntity};
use engine_scripting::{
    EngineScriptingPlugin, ScriptComponent, ScriptExecutionOptions, ScriptHotReloadConfig,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

struct TempProject {
    root: PathBuf,
}

impl TempProject {
    fn new() -> Self {
        let id = AssetUuid::new();
        let root = std::env::temp_dir().join(format!("bevy9_vscript_smoke_{id}"));
        fs::create_dir_all(root.join("assets/scripts")).unwrap();
        fs::create_dir_all(root.join("scenes")).unwrap();
        fs::create_dir_all(root.join("scripts")).unwrap();
        Self { root }
    }

    fn paths(&self) -> ProjectPaths {
        ProjectPaths {
            root_dir: self.root.clone(),
            manifest_path: self.root.join("project.toml"),
            assets_dir: self.root.join("assets"),
            scenes_dir: self.root.join("scenes"),
            scripts_dir: self.root.join("scripts"),
        }
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn allocate_free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("ephemeral port")
        .local_addr()
        .unwrap()
        .port()
}

fn call_brp_raw(app: &mut App, port: u16, method: &str, params: Option<Value>) -> Value {
    let body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    }))
    .unwrap();

    let (tx, rx) = crossbeam_channel::bounded(1);
    let handle = thread::spawn(move || {
        let mut stream = None;
        for _ in 0..80 {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(_) => thread::sleep(Duration::from_millis(10)),
            }
        }
        let mut stream = stream.expect("BRP connection");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let req = format!(
            "POST / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(req.as_bytes()).unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();
        let _ = tx.send(raw);
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    let raw = loop {
        app.update();
        if let Ok(buf) = rx.try_recv() {
            break buf;
        }
        assert!(Instant::now() < deadline, "BRP '{method}' timed out");
        thread::sleep(Duration::from_millis(5));
    };
    handle.join().unwrap();

    let text = String::from_utf8(raw).unwrap();
    let (_hdrs, raw_body) = text.split_once("\r\n\r\n").unwrap();
    serde_json::from_str(raw_body.trim()).unwrap_or_else(|_| {
        let mut decoded = String::new();
        let mut rest = raw_body;
        while let Some((len_hex, after)) = rest.split_once("\r\n") {
            let Ok(sz) = usize::from_str_radix(len_hex.trim(), 16) else {
                break;
            };
            if sz == 0 {
                break;
            }
            decoded.push_str(&after[..sz]);
            rest = &after[sz + 2..];
        }
        serde_json::from_str(&decoded).unwrap()
    })
}

fn call_brp_ok<T: DeserializeOwned>(
    app: &mut App,
    port: u16,
    method: &str,
    params: Option<Value>,
) -> T {
    let parsed = call_brp_raw(app, port, method, params);
    if let Some(err) = parsed.get("error") {
        panic!("BRP '{method}' returned unexpected error: {err}");
    }
    serde_json::from_value(parsed["result"].clone()).unwrap()
}

fn build_editor_app(project: &TempProject, brp_port: u16) -> App {
    let mut app = App::new();
    app.insert_resource(project.paths());
    app.insert_resource(WorldMode::Mode3D);
    app.insert_resource(ScriptExecutionOptions::editor());
    app.insert_resource(ScriptHotReloadConfig::immediate());
    app.insert_resource(EditorBridgeConfig {
        brp_port,
        enable_http_brp: true,
        enable_ws_ipc: false,
        ..Default::default()
    });
    app.add_plugins((
        TaskPoolPlugin::default(),
        TimePlugin,
        EngineCorePlugin,
        EngineAssetsPlugin,
        AssetPlugin::default(),
        EnginePhysicsPlugin,
        EngineRenderPlugin,
        EngineScenePlugin,
        EngineScriptingPlugin,
        EditorBridgePlugin,
    ));
    app.init_asset::<Image>()
        .init_asset::<TextureAtlasLayout>()
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .init_asset::<ColorMaterial>()
        .init_asset::<WorldAsset>();
    app.add_message::<MouseMotion>()
        .add_message::<MouseWheel>()
        .add_message::<WindowCloseRequested>();
    app.finish();
    app.cleanup();
    app
}

fn translate_graph(dx: f32) -> VisualScriptGraph {
    VisualScriptGraph {
        version: 1,
        variables: vec![],
        nodes: vec![
            VisualNode {
                id: "ev_update".into(),
                x: 40.0,
                y: 80.0,
                kind: VisualNodeKind::OnUpdate,
            },
            VisualNode {
                id: "n_move".into(),
                x: 320.0,
                y: 80.0,
                kind: VisualNodeKind::Translate { x: dx, y: 0.0, z: 0.0 },
            },
        ],
        edges: vec![VisualEdge {
            id: "e1".into(),
            from_node: "ev_update".into(),
            from_pin: "exec".into(),
            to_node: "n_move".into(),
            to_pin: "exec".into(),
        }],
    }
}

#[test]
fn vscript_brp_load_compile_save_hot_reload_and_diagnostics_roundtrip() {
    let project = TempProject::new();
    let brp_port = allocate_free_port();
    let mut app = build_editor_app(&project, brp_port);

    // 1. Path traversal & invalid extension rejection.
    let bad_escape = call_brp_raw(
        &mut app,
        brp_port,
        METHOD_VSCRIPT_SAVE,
        Some(json!({
            "script_path": "../outside.rhai",
            "graph": translate_graph(1.0),
        })),
    );
    assert!(bad_escape.get("error").is_some(), "expected path traversal error");

    let bad_ext = call_brp_raw(
        &mut app,
        brp_port,
        METHOD_VSCRIPT_SAVE,
        Some(json!({
            "script_path": "scripts/not_a_script.txt",
            "graph": translate_graph(1.0),
        })),
    );
    assert!(bad_ext.get("error").is_some(), "expected extension validation error");

    // 2. Load a brand-new path before saving.
    let initial_load: VscriptLoadResult = call_brp_ok(
        &mut app,
        brp_port,
        METHOD_VSCRIPT_LOAD,
        Some(json!({ "script_path": "assets/scripts/mover.rhai" })),
    );
    assert!(!initial_load.has_graph);
    assert_eq!(initial_load.script_path, "scripts/mover.rhai");
    assert!(initial_load.asset_uuid.is_none());

    // 3. Compile valid graph via BRP.
    let valid_graph = translate_graph(2.0);
    let compiled: VscriptCompileResult = call_brp_ok(
        &mut app,
        brp_port,
        METHOD_VSCRIPT_COMPILE,
        Some(json!({ "graph": valid_graph })),
    );
    assert!(compiled.ok);
    assert!(compiled.diagnostics.is_empty());
    assert!(compiled.rhai_source.contains("transform.translate(2.0, 0.0, 0.0);"));
    assert!(compiled.line_to_node.values().any(|id| id == "n_move"));

    // 4. Save valid graph -> writes .vscript.ron + .rhai, rescans AssetRegistry, assigns UUID.
    let saved: VscriptSaveResult = call_brp_ok(
        &mut app,
        brp_port,
        METHOD_VSCRIPT_SAVE,
        Some(json!({
            "script_path": "scripts/mover.rhai",
            "graph": valid_graph,
        })),
    );
    assert!(saved.saved);
    let script_uuid = saved.asset_uuid.expect("new script should receive AssetUuid");
    assert_eq!(saved.script_path, "scripts/mover.rhai");
    assert_eq!(saved.graph_path, "scripts/mover.vscript.ron");
    assert!(project.root.join("assets/scripts/mover.rhai").is_file());
    assert!(project.root.join("assets/scripts/mover.vscript.ron").is_file());
    assert!(project.root.join("assets/scripts/mover.rhai.b9meta").is_file());

    // AssetRegistry must index mover.rhai as Script and ignore mover.vscript.ron!
    let listed: AssetListResult = call_brp_ok(&mut app, brp_port, METHOD_ASSET_LIST, None);
    assert_eq!(listed.assets.len(), 1);
    assert_eq!(listed.assets[0].uuid, script_uuid);
    assert_eq!(listed.assets[0].relative_path, "scripts/mover.rhai");

    // 5. Load by UUID returns saved graph + compiled source + line_to_node.
    let loaded: VscriptLoadResult = call_brp_ok(
        &mut app,
        brp_port,
        METHOD_VSCRIPT_LOAD,
        Some(json!({ "asset_uuid": script_uuid })),
    );
    assert!(loaded.has_graph);
    assert_eq!(loaded.asset_uuid, Some(script_uuid));
    assert_eq!(loaded.graph, valid_graph);
    assert!(loaded.line_to_node.values().any(|id| id == "n_move"));

    // 6. Save invalid graph returns saved=false + node diagnostics and preserves disk files!
    let broken_graph = VisualScriptGraph {
        version: 1,
        variables: vec![],
        nodes: vec![
            VisualNode {
                id: "ev1".into(),
                x: 0.0,
                y: 0.0,
                kind: VisualNodeKind::OnStart,
            },
            VisualNode {
                id: "ev2".into(),
                x: 0.0,
                y: 100.0,
                kind: VisualNodeKind::OnStart,
            },
        ],
        edges: vec![],
    };
    let rejected_save: VscriptSaveResult = call_brp_ok(
        &mut app,
        brp_port,
        METHOD_VSCRIPT_SAVE,
        Some(json!({
            "asset_uuid": script_uuid,
            "script_path": "scripts/mover.rhai",
            "graph": broken_graph,
        })),
    );
    assert!(!rejected_save.saved);
    assert!(rejected_save
        .diagnostics
        .iter()
        .any(|d| d.node_id.as_deref() == Some("ev2") && d.severity == VisualDiagnosticSeverity::Error));
    // Working script on disk remains untouched.
    assert!(fs::read_to_string(project.root.join("assets/scripts/mover.rhai"))
        .unwrap()
        .contains("transform.translate(2.0, 0.0, 0.0);"));

    // 7. Attach script to a scene entity, enter PIE, verify execution + live hot-reload + runtime diagnostics!
    let entity = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Name::new("MoverCube"),
            Transform::IDENTITY,
            ScriptComponent::from_uuid(script_uuid),
        ))
        .id();

    let pie_play: PieStateResult = call_brp_ok(&mut app, brp_port, METHOD_PIE_PLAY, None);
    assert!(pie_play.state.is_playing());

    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_secs_f32(0.016));
    app.update();

    let x_after_first = app.world().get::<Transform>(entity).unwrap().translation.x;
    assert!(
        x_after_first >= 2.0 - 1e-4,
        "expected mover to translate by >= 2.0, got {x_after_first}"
    );

    // Save updated graph that triggers a live runtime division-by-zero error in `node_boom`.
    let runtime_err_graph = VisualScriptGraph {
        version: 1,
        variables: vec![VisualVariable {
            name: "x".into(),
            var_type: VisualVarType::Int,
            initial: VisualLiteral::Int(0),
        }],
        nodes: vec![
            VisualNode {
                id: "ev_update".into(),
                x: 0.0,
                y: 0.0,
                kind: VisualNodeKind::OnUpdate,
            },
            VisualNode {
                id: "node_boom".into(),
                x: 200.0,
                y: 0.0,
                kind: VisualNodeKind::BinaryOp {
                    op: "div".into(),
                    a: VisualLiteral::Int(1),
                    b: VisualLiteral::Int(0),
                },
            },
            VisualNode {
                id: "n_set".into(),
                x: 400.0,
                y: 0.0,
                kind: VisualNodeKind::SetVar {
                    name: "x".into(),
                    value: VisualLiteral::Int(0),
                },
            },
        ],
        edges: vec![
            VisualEdge {
                id: "e1".into(),
                from_node: "ev_update".into(),
                from_pin: "exec".into(),
                to_node: "n_set".into(),
                to_pin: "exec".into(),
            },
            VisualEdge {
                id: "e2".into(),
                from_node: "node_boom".into(),
                from_pin: "value".into(),
                to_node: "n_set".into(),
                to_pin: "value".into(),
            },
        ],
    };
    let saved_err: VscriptSaveResult = call_brp_ok(
        &mut app,
        brp_port,
        METHOD_VSCRIPT_SAVE,
        Some(json!({
            "asset_uuid": script_uuid,
            "script_path": "scripts/mover.rhai",
            "graph": runtime_err_graph,
        })),
    );
    assert!(saved_err.saved);

    // Tick PIE once so the hot-reloaded script executes and records the runtime error!
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_secs_f32(0.016));
    app.update();

    let diag_res: VscriptDiagnosticsResult = call_brp_ok(
        &mut app,
        brp_port,
        METHOD_VSCRIPT_DIAGNOSTICS,
        Some(json!({ "asset_uuid": script_uuid })),
    );
    assert!(
        !diag_res.diagnostics.is_empty(),
        "expected runtime diagnostic from hot-reloaded visual script"
    );
    let diag = &diag_res.diagnostics[0];
    assert_eq!(diag.node_id.as_deref(), Some("node_boom"));
    assert_eq!(diag.entity_name.as_deref(), Some("MoverCube"));
    assert_eq!(diag.script_path.as_deref(), Some("scripts/mover.rhai"));
    assert_eq!(diag.severity, VisualDiagnosticSeverity::Error);

    // Fix the visual graph via save -> stale diagnostics cleared & entity resumes moving with new delta!
    let fixed_save: VscriptSaveResult = call_brp_ok(
        &mut app,
        brp_port,
        METHOD_VSCRIPT_SAVE,
        Some(json!({
            "asset_uuid": script_uuid,
            "script_path": "scripts/mover.rhai",
            "graph": translate_graph(5.0),
        })),
    );
    assert!(fixed_save.saved);

    let cleared_diags: VscriptDiagnosticsResult = call_brp_ok(
        &mut app,
        brp_port,
        METHOD_VSCRIPT_DIAGNOSTICS,
        Some(json!({ "script_path": "scripts/mover.rhai" })),
    );
    assert!(
        cleared_diags.diagnostics.is_empty(),
        "expected diagnostics cleared after fix, got {:?}",
        cleared_diags.diagnostics
    );

    let pie_stop: PieStateResult = call_brp_ok(&mut app, brp_port, METHOD_PIE_STOP, None);
    assert!(pie_stop.state.is_editing());

    // 8. Moving and deleting the .rhai asset moves/deletes the companion .vscript.ron!
    let _: Value = call_brp_ok(
        &mut app,
        brp_port,
        METHOD_ASSET_MOVE,
        Some(json!({
            "uuid": script_uuid,
            "new_relative_path": "scripts/mover_renamed.rhai",
        })),
    );
    assert!(!project.root.join("assets/scripts/mover.vscript.ron").exists());
    assert!(project
        .root
        .join("assets/scripts/mover_renamed.vscript.ron")
        .is_file());

    let _: Value = call_brp_ok(
        &mut app,
        brp_port,
        METHOD_ASSET_DELETE,
        Some(json!({ "uuid": script_uuid, "force": true })),
    );
    assert!(!project
        .root
        .join("assets/scripts/mover_renamed.vscript.ron")
        .exists());
}

#[test]
fn vscript_brp_decompile_live_code_to_graph_save_and_error_reporting() {
    let project = TempProject::new();
    let brp_port = allocate_free_port();
    let mut app = build_editor_app(&project, brp_port);

    // 1. Decompile hand-written Rhai code via BRP.
    let hand_written = r#"
let speed = 3.0;

fn on_update(dt) {
    transform.translate(speed, 0.0, 0.0);
}
"#;
    let decompiled: VscriptDecompileResult = call_brp_ok(
        &mut app,
        brp_port,
        METHOD_VSCRIPT_DECOMPILE,
        Some(json!({
            "rhai_source": hand_written,
        })),
    );
    assert!(
        decompiled.ok,
        "expected clean decompile, got diagnostics: {:?}",
        decompiled.diagnostics
    );
    assert_eq!(decompiled.graph.variables.len(), 1);
    assert_eq!(decompiled.graph.variables[0].name, "speed");
    assert!(decompiled
        .graph
        .nodes
        .iter()
        .any(|n| matches!(n.kind, VisualNodeKind::OnUpdate)));
    assert!(decompiled
        .graph
        .nodes
        .iter()
        .any(|n| matches!(n.kind, VisualNodeKind::Translate { .. })));
    assert!(decompiled.line_to_node.contains_key(&4));
    assert!(decompiled.line_to_node.contains_key(&5));

    // 2. Save the decompiled graph via BRP, attach to entity, enter PIE, and verify movement!
    let saved: VscriptSaveResult = call_brp_ok(
        &mut app,
        brp_port,
        METHOD_VSCRIPT_SAVE,
        Some(json!({
            "script_path": "scripts/from_code.rhai",
            "graph": decompiled.graph,
        })),
    );
    assert!(saved.saved);
    let script_uuid = saved.asset_uuid.expect("saved script should get UUID");

    let entity = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Name::new("CodeMover"),
            Transform::IDENTITY,
            ScriptComponent::from_uuid(script_uuid),
        ))
        .id();

    let pie_play: PieStateResult = call_brp_ok(&mut app, brp_port, METHOD_PIE_PLAY, None);
    assert!(pie_play.state.is_playing());
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_secs_f32(0.016));
    app.update();

    let x_after = app.world().get::<Transform>(entity).unwrap().translation.x;
    assert!(
        x_after >= 3.0,
        "expected CodeMover translated by >= 3.0 on X, got {x_after}"
    );
    let _pie_stop: PieStateResult = call_brp_ok(&mut app, brp_port, METHOD_PIE_STOP, None);

    // 3. Preserve existing canvas positions when editing compiled annotated Rhai.
    let mut positioned = translate_graph(1.0);
    positioned.nodes[0].x = 144.0;
    positioned.nodes[0].y = 222.0;
    positioned.nodes[1].x = 512.0;
    positioned.nodes[1].y = 222.0;
    let edited_annotated =
        "fn on_update(dt) { // @node:ev_update\n    transform.translate(7.0, 0.0, 0.0); // @node:n_move\n}\n";
    let preserved: VscriptDecompileResult = call_brp_ok(
        &mut app,
        brp_port,
        METHOD_VSCRIPT_DECOMPILE,
        Some(json!({
            "rhai_source": edited_annotated,
            "existing_graph": positioned,
        })),
    );
    assert!(preserved.ok, "diagnostics: {:?}", preserved.diagnostics);
    let ev = preserved
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "ev_update")
        .unwrap();
    let mv = preserved
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "n_move")
        .unwrap();
    assert_eq!((ev.x, ev.y), (144.0, 222.0));
    assert_eq!((mv.x, mv.y), (512.0, 222.0));
    assert_eq!(
        mv.kind,
        VisualNodeKind::Translate {
            x: 7.0,
            y: 0.0,
            z: 0.0
        }
    );

    // 4. Syntax error returns `ok: false` with line/column diagnostics.
    let bad_syntax: VscriptDecompileResult = call_brp_ok(
        &mut app,
        brp_port,
        METHOD_VSCRIPT_DECOMPILE,
        Some(json!({
            "rhai_source": "fn on_start() {\n    transform.translate(1.0,\n}",
        })),
    );
    assert!(!bad_syntax.ok);
    assert!(bad_syntax
        .diagnostics
        .iter()
        .any(|d| d.severity == VisualDiagnosticSeverity::Error && d.line.is_some()));

    // 5. Unsupported construct returns `ok: false` with line diagnostics.
    let bad_construct: VscriptDecompileResult = call_brp_ok(
        &mut app,
        brp_port,
        METHOD_VSCRIPT_DECOMPILE,
        Some(json!({
            "rhai_source": "fn my_custom_fn(a, b) {\n    events.log(a);\n}",
        })),
    );
    assert!(!bad_construct.ok);
    assert!(bad_construct
        .diagnostics
        .iter()
        .any(|d| d.line == Some(1) && d.message.contains("unsupported function")));
}
