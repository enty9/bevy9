//! Shared IPC, BRP, viewport input, and binary frame wire types between editor and runtime.

pub mod assets;
pub mod audio_graph;
pub mod ipc;
pub mod pie;
pub mod rpc;
pub mod vfx;
pub mod viewport;
pub mod vscript;

/// Current wire protocol version shared by `engine_editor_bridge` and the Tauri/React editor.
pub const PROTOCOL_VERSION: u32 = 1;

/// Commonly used protocol types and constants.
pub mod prelude {
    pub use crate::{
        assets::{
            AssetFolderEntry, AssetImportSettings, AssetKind, AssetRecord, AssetRegistrySnapshot,
            AtlasGridSettings, GltfImportSettings, ImageImportSettings, SubAssetInfo,
            TextureFilterMode, TilemapImportSettings,
        },
        audio_graph::{
            AudioBus, AudioGraphEdge, AudioGraphError, AudioGraphLoadParams, AudioGraphLoadResult,
            AudioGraphNode, AudioGraphNodeKind, AudioGraphParam, AudioGraphPreviewParams,
            AudioGraphPreviewResult, AudioGraphSaveParams, AudioGraphSaveResult,
            AudioGraphSetParamParams, AudioGraphSetParamResult, AudioGraphSpec,
            AudioGraphValidateParams, AudioGraphValidateResult, AudioMathOp, AudioPinKind,
            AudioPinSpec, OscillatorWaveform, AUDIO_GRAPH_VERSION, METHOD_AUDIO_GRAPH_LOAD,
            METHOD_AUDIO_GRAPH_PREVIEW, METHOD_AUDIO_GRAPH_SAVE, METHOD_AUDIO_GRAPH_SET_PARAM,
            METHOD_AUDIO_GRAPH_VALIDATE,
        },
        ipc::{
            ClientIpcMessage, EditorLogEntry, FrameMetrics, HistoryStatePayload, LogLevel,
            SceneTreeNode, ServerIpcMessage,
        },
        pie::{PieState, PieStatePayload},
        rpc::{
            AddComponentParams, AssetCreateFolderParams, AssetCreateFolderResult,
            AssetDeleteParams, AssetDeleteResult, AssetImportParams, AssetImportResult,
            AssetListParams, AssetListResult, AssetMoveParams, AssetSpawnInViewportParams,
            AssetSpawnInViewportResult, AssetThumbnailParams, AssetThumbnailResult,
            AssetThumbnailsParams, AssetThumbnailsResult, AssetUpdateSettingsParams,
            ComponentMutationResult, DeleteEntityParams, DeleteEntityResult, EntityPresetKind,
            HistoryStepResult, PieStateResult, PieStepParams, PrefabApplyResult, PrefabFileEntry,
            PrefabInstanceActionParams, PrefabListResult, PrefabRevertParams, PrefabRevertResult,
            PrefabSaveParams, PrefabSaveResult, PrefabSpawnParams, PrefabSpawnResult,
            RemoveComponentParams, ReparentEntityParams, ReparentEntityResult, SceneLoadParams,
            SceneNewParams, SceneOperationResult, SceneSaveParams, SetComponentParams,
            SetViewportModeParams, SetViewportModeResult, SpawnPresetParams, SpawnPresetResult,
            WorldTreeResult, METHOD_ASSET_CREATE_FOLDER, METHOD_ASSET_DELETE, METHOD_ASSET_IMPORT,
            METHOD_ASSET_LIST, METHOD_ASSET_MOVE, METHOD_ASSET_RESCAN,
            METHOD_ASSET_SPAWN_IN_VIEWPORT, METHOD_ASSET_THUMBNAIL, METHOD_ASSET_THUMBNAILS,
            METHOD_ASSET_UPDATE_SETTINGS, METHOD_COMPONENT_ADD, METHOD_COMPONENT_REMOVE,
            METHOD_COMPONENT_SET, METHOD_ENTITY_DELETE, METHOD_ENTITY_REPARENT,
            METHOD_ENTITY_SPAWN_PRESET, METHOD_HEALTH, METHOD_HISTORY_REDO, METHOD_HISTORY_STATE,
            METHOD_HISTORY_UNDO, METHOD_PIE_PAUSE, METHOD_PIE_PLAY, METHOD_PIE_STATE,
            METHOD_PIE_STEP, METHOD_PIE_STOP, METHOD_PREFAB_APPLY, METHOD_PREFAB_LIST,
            METHOD_PREFAB_REVERT, METHOD_PREFAB_SAVE, METHOD_PREFAB_SPAWN, METHOD_REGISTRY_SCHEMA,
            METHOD_SCENE_LOAD, METHOD_SCENE_NEW, METHOD_SCENE_SAVE, METHOD_VIEWPORT_SET_MODE,
            METHOD_WORLD_TREE,
        },
        vfx::{
            CollisionPlane, ColorGradient, ColorGradientStop, FloatCurve, FloatCurveKey,
            VfxBlendMode, VfxBurstParams, VfxBurstResult, VfxEffectSpec, VfxEmitterSpec,
            VfxLoadParams, VfxLoadResult, VfxModuleSpec, VfxPreviewParams, VfxPreviewParticle,
            VfxPreviewResult, VfxSaveParams, VfxSaveResult, VfxSimSpace, VfxSpace, VfxSpawnShape,
            VfxStatsResult, VfxValidateParams, VfxValidateResult, VfxValidationError,
            METHOD_VFX_BURST, METHOD_VFX_LOAD, METHOD_VFX_PREVIEW, METHOD_VFX_SAVE,
            METHOD_VFX_STATS, METHOD_VFX_VALIDATE, VFX_EFFECT_VERSION, VFX_FILE_SUFFIX,
        },
        viewport::{
            decode_viewport_frame, encode_viewport_frame, GizmoMode, GizmoSnapConfig, GizmoSpace,
            InputModifiers, PixelFormat, PointerButtonCode, ProtocolError, ViewportCameraMode,
            ViewportFrameHeader, ViewportInputEvent, ViewportMode, FRAME_HEADER_BYTES, FRAME_MAGIC,
        },
        vscript::{
            VisualDiagnostic, VisualDiagnosticSeverity, VisualEdge, VisualLiteral, VisualNode,
            VisualNodeKind, VisualScriptGraph, VisualVarType, VisualVariable,
            VscriptCompileParams, VscriptCompileResult, VscriptDecompileParams,
            VscriptDecompileResult, VscriptDiagnosticsParams, VscriptDiagnosticsResult,
            VscriptLoadParams, VscriptLoadResult, VscriptSaveParams, VscriptSaveResult,
            METHOD_VSCRIPT_COMPILE, METHOD_VSCRIPT_DECOMPILE, METHOD_VSCRIPT_DIAGNOSTICS,
            METHOD_VSCRIPT_LOAD, METHOD_VSCRIPT_SAVE, VISUAL_SCRIPT_GRAPH_VERSION,
        },
        PROTOCOL_VERSION,
    };
}

pub use prelude::*;

#[cfg(test)]
mod tests {
    use super::*;
    use engine_core::{AssetUuid, EntityGuid, WorldMode};

    #[test]
    fn viewport_frame_roundtrip_and_error_cases() {
        let width = 4;
        let height = 3;
        let pixels: Vec<u8> = (0..(width * height * 4)).map(|i| (i % 251) as u8).collect();
        let header = ViewportFrameHeader {
            protocol_version: PROTOCOL_VERSION,
            frame_id: 42,
            width,
            height,
            format: PixelFormat::Rgba8UnormSrgb,
            payload_len: pixels.len() as u32,
        };

        let encoded = encode_viewport_frame(&header, &pixels).expect("valid frame should encode");
        assert_eq!(encoded.len(), FRAME_HEADER_BYTES + pixels.len());

        let (decoded_header, decoded_pixels) =
            decode_viewport_frame(&encoded).expect("valid frame should decode");
        assert_eq!(decoded_header, header);
        assert_eq!(decoded_pixels, pixels.as_slice());

        // Short buffer
        assert_eq!(
            decode_viewport_frame(&encoded[..10]),
            Err(ProtocolError::BufferTooShort { actual: 10 })
        );

        // Bad magic
        let mut bad_magic = encoded.clone();
        bad_magic[0] = b'X';
        assert_eq!(
            decode_viewport_frame(&bad_magic),
            Err(ProtocolError::InvalidMagic { actual: *b"XV9F" })
        );

        // Unsupported version
        let mut bad_version = encoded.clone();
        bad_version[4..8].copy_from_slice(&99u32.to_le_bytes());
        assert_eq!(
            decode_viewport_frame(&bad_version),
            Err(ProtocolError::UnsupportedVersion { actual: 99 })
        );

        // Unknown pixel format
        let mut bad_format = encoded.clone();
        bad_format[24] = 9;
        assert_eq!(
            decode_viewport_frame(&bad_format),
            Err(ProtocolError::UnknownPixelFormat { raw: 9 })
        );

        // Truncated payload
        let truncated = &encoded[..encoded.len() - 4];
        assert_eq!(
            decode_viewport_frame(truncated),
            Err(ProtocolError::PayloadLengthMismatch {
                expected: pixels.len(),
                actual: pixels.len() - 4,
            })
        );
    }

    #[test]
    fn ipc_and_rpc_messages_roundtrip_json() {
        let guid = EntityGuid::new();
        let client_msgs = [
            ClientIpcMessage::Hello {
                protocol_version: PROTOCOL_VERSION,
                client_name: "editor-ui".to_owned(),
            },
            ClientIpcMessage::ViewportInput {
                event: ViewportInputEvent::PointerButton {
                    button: PointerButtonCode::Right,
                    pressed: true,
                    x: 120.5,
                    y: 240.0,
                    modifiers: InputModifiers {
                        shift: true,
                        ctrl: false,
                        alt: false,
                        meta: false,
                    },
                },
            },
            ClientIpcMessage::SetViewportMode {
                mode: ViewportMode::NativeWindow,
            },
            ClientIpcMessage::SetCameraMode {
                camera_mode: ViewportCameraMode::Mode2D,
            },
            ClientIpcMessage::SelectEntities { guids: vec![guid] },
            ClientIpcMessage::SetGizmoState {
                mode: GizmoMode::Rotate,
                space: GizmoSpace::Local,
                snap: GizmoSnapConfig {
                    enabled: true,
                    translate_step: 1.0,
                    translate_step_2d: 32.0,
                    rotate_step_degrees: 30.0,
                    scale_step: 0.25,
                },
            },
            ClientIpcMessage::Ping { nonce: 777 },
        ];

        for msg in &client_msgs {
            let json = serde_json::to_string(msg).expect("client message should serialize");
            let back: ClientIpcMessage =
                serde_json::from_str(&json).expect("client message should deserialize");
            assert_eq!(&back, msg);
        }

        let tree_node = SceneTreeNode {
            guid,
            entity_bits: 1234,
            name: "Cube".to_owned(),
            parent_guid: None,
            visible: true,
            children: vec![],
            components: vec!["engine_scene::components::MeshPrimitive3d".to_owned()],
            prefab_path: Some("prefabs/cube.prefab.ron".to_owned()),
            is_prefab_member: true,
        };

        let server_msgs = [
            ServerIpcMessage::Welcome {
                protocol_version: PROTOCOL_VERSION,
                project_name: "Sandbox".to_owned(),
                world_mode: WorldMode::Hybrid,
                scene_name: "Main".to_owned(),
                scene_path: Some("scenes/main.level.ron".to_owned()),
                viewport_mode: ViewportMode::Offscreen,
                camera_mode: ViewportCameraMode::Mode3D,
            },
            ServerIpcMessage::HierarchySnapshot {
                roots: vec![tree_node.clone()],
            },
            ServerIpcMessage::SelectionChanged { guids: vec![guid] },
            ServerIpcMessage::ViewportStateChanged {
                viewport_mode: ViewportMode::Offscreen,
                camera_mode: ViewportCameraMode::Mode3D,
                width: 1280,
                height: 720,
            },
            ServerIpcMessage::GizmoStateChanged {
                mode: GizmoMode::Scale,
                space: GizmoSpace::Local,
                snap: GizmoSnapConfig::default(),
            },
            ServerIpcMessage::InspectorRefresh { guids: vec![guid] },
            ServerIpcMessage::HistoryStateChanged {
                state: HistoryStatePayload {
                    can_undo: true,
                    can_redo: false,
                    undo_label: Some("Move Entity".to_owned()),
                    redo_label: None,
                    undo_len: 1,
                    redo_len: 0,
                },
            },
            ServerIpcMessage::PieStateChanged {
                state: PieStatePayload {
                    state: PieState::Playing,
                    fixed_steps: 12,
                    frame_count: 14,
                    elapsed_secs: 0.2,
                    using_scene_camera: true,
                },
            },
            ServerIpcMessage::AssetsChanged { revision: 3 },
            ServerIpcMessage::Log {
                entry: EditorLogEntry {
                    level: LogLevel::Info,
                    target: "engine".to_owned(),
                    message: "ready".to_owned(),
                },
            },
            ServerIpcMessage::Metrics {
                metrics: FrameMetrics {
                    fps: 60.0,
                    frame_time_ms: 16.6,
                    entity_count: 10,
                    scene_entity_count: 4,
                },
            },
            ServerIpcMessage::Pong { nonce: 777 },
            ServerIpcMessage::Error {
                message: "bad request".to_owned(),
            },
        ];

        for msg in &server_msgs {
            let json = serde_json::to_string(msg).expect("server message should serialize");
            let back: ServerIpcMessage =
                serde_json::from_str(&json).expect("server message should deserialize");
            assert_eq!(&back, msg);
        }

        let rpc_req = SpawnPresetParams {
            preset: EntityPresetKind::Cube3d,
            name: Some("Hero".to_owned()),
            parent_guid: Some(guid),
            position: Some([1.0, 2.0, 3.0]),
        };
        let rpc_json = serde_json::to_string(&rpc_req).expect("rpc params should serialize");
        let rpc_back: SpawnPresetParams =
            serde_json::from_str(&rpc_json).expect("rpc params should deserialize");
        assert_eq!(rpc_back, rpc_req);

        let tree_res = WorldTreeResult {
            scene_name: "Main".to_owned(),
            scene_path: None,
            world_mode: WorldMode::Mode3D,
            roots: vec![tree_node],
        };
        let tree_json = serde_json::to_string(&tree_res).expect("tree result should serialize");
        let tree_back: WorldTreeResult =
            serde_json::from_str(&tree_json).expect("tree result should deserialize");
        assert_eq!(tree_back, tree_res);

        let set_comp = SetComponentParams {
            guid,
            type_path: "bevy_ecs::name::Name".to_owned(),
            value: serde_json::json!("Renamed"),
            merge_key: Some("merge-1".to_owned()),
            label: Some("Rename Entity".to_owned()),
        };
        let set_json = serde_json::to_string(&set_comp).expect("set params should serialize");
        let set_back: SetComponentParams =
            serde_json::from_str(&set_json).expect("set params should deserialize");
        assert_eq!(set_back, set_comp);

        let step_res = HistoryStepResult {
            applied: true,
            label: Some("Rename Entity".to_owned()),
            state: HistoryStatePayload {
                can_undo: false,
                can_redo: true,
                undo_label: None,
                redo_label: Some("Rename Entity".to_owned()),
                undo_len: 0,
                redo_len: 1,
            },
        };
        let step_json = serde_json::to_string(&step_res).expect("history result should serialize");
        let step_back: HistoryStepResult =
            serde_json::from_str(&step_json).expect("history result should deserialize");
        assert_eq!(step_back, step_res);

        let prefab_save = PrefabSaveParams {
            root_guid: guid,
            path: "prefabs/hero.prefab.ron".to_owned(),
            name: Some("Hero".to_owned()),
        };
        let prefab_json = serde_json::to_string(&prefab_save).expect("prefab params should serialize");
        let prefab_back: PrefabSaveParams =
            serde_json::from_str(&prefab_json).expect("prefab params should deserialize");
        assert_eq!(prefab_back, prefab_save);

        let asset_id = AssetUuid::new();
        let asset_rec = AssetRecord {
            uuid: asset_id,
            relative_path: "textures/crate.png".to_owned(),
            name: "crate.png".to_owned(),
            kind: AssetKind::Image,
            file_size: 1024,
            modified_ms: 1_700_000_000,
            source_hash: "deadbeef".to_owned(),
            tags: vec!["prop".to_owned()],
            dependencies: vec![],
            dependents: vec![],
            sub_assets: vec![],
            import_settings: AssetImportSettings::Image(ImageImportSettings {
                filter_mode: TextureFilterMode::Nearest,
                srgb: true,
                atlas_grid: Some(AtlasGridSettings {
                    tile_size: [32, 32],
                    columns: 4,
                    rows: 4,
                    padding: [0, 0],
                    offset: [0, 0],
                }),
            }),
            has_thumbnail: false,
        };
        let asset_json = serde_json::to_string(&asset_rec).expect("asset record should serialize");
        let asset_back: AssetRecord =
            serde_json::from_str(&asset_json).expect("asset record should deserialize");
        assert_eq!(asset_back, asset_rec);

        assert_eq!(
            serde_json::to_string(&AssetKind::Script).unwrap(),
            "\"script\""
        );
        assert_eq!(
            serde_json::from_str::<AssetKind>("\"script\"").unwrap(),
            AssetKind::Script
        );
        assert_eq!(
            AssetImportSettings::default_for_kind(AssetKind::Script),
            AssetImportSettings::Generic
        );

        assert_eq!(
            serde_json::to_string(&ViewportCameraMode::Mode3D).unwrap(),
            "\"3d\""
        );
        assert_eq!(
            serde_json::to_string(&ViewportCameraMode::Mode2D).unwrap(),
            "\"2d\""
        );
    }

    #[test]
    fn pie_protocol_types_and_methods_roundtrip() {
        assert_eq!(
            serde_json::to_string(&PieState::Editing).unwrap(),
            "\"editing\""
        );
        assert_eq!(
            serde_json::to_string(&PieState::Playing).unwrap(),
            "\"playing\""
        );
        assert_eq!(
            serde_json::to_string(&PieState::Paused).unwrap(),
            "\"paused\""
        );
        assert!(PieState::Editing.is_editing());
        assert!(!PieState::Editing.is_active());
        assert!(PieState::Playing.is_active() && PieState::Playing.is_playing());
        assert!(PieState::Paused.is_active() && PieState::Paused.is_paused());

        let default_step: PieStepParams = serde_json::from_str("{}").unwrap();
        assert_eq!(default_step, PieStepParams { steps: 1 });
        let custom_step: PieStepParams = serde_json::from_str(r#"{"steps":4}"#).unwrap();
        assert_eq!(custom_step, PieStepParams { steps: 4 });

        let payload = PieStatePayload {
            state: PieState::Paused,
            fixed_steps: 7,
            frame_count: 9,
            elapsed_secs: 0.125,
            using_scene_camera: false,
        };
        let encoded = serde_json::to_string(&payload).unwrap();
        let decoded: PieStateResult = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, payload);

        assert_eq!(METHOD_PIE_PLAY, "engine.pie.play");
        assert_eq!(METHOD_PIE_PAUSE, "engine.pie.pause");
        assert_eq!(METHOD_PIE_STEP, "engine.pie.step");
        assert_eq!(METHOD_PIE_STOP, "engine.pie.stop");
        assert_eq!(METHOD_PIE_STATE, "engine.pie.state");
    }

    #[test]
    fn vscript_protocol_tags_and_payloads_roundtrip() {
        use std::collections::BTreeMap;

        assert_eq!(METHOD_VSCRIPT_LOAD, "engine.vscript.load");
        assert_eq!(METHOD_VSCRIPT_COMPILE, "engine.vscript.compile");
        assert_eq!(METHOD_VSCRIPT_SAVE, "engine.vscript.save");
        assert_eq!(METHOD_VSCRIPT_DIAGNOSTICS, "engine.vscript.diagnostics");

        let tagged_cases: Vec<(&str, VisualNodeKind)> = vec![
            ("on_start", VisualNodeKind::OnStart),
            ("on_update", VisualNodeKind::OnUpdate),
            ("on_fixed_update", VisualNodeKind::OnFixedUpdate),
            ("on_collision", VisualNodeKind::OnCollision),
            ("on_trigger_enter", VisualNodeKind::OnTriggerEnter),
            ("on_trigger_exit", VisualNodeKind::OnTriggerExit),
            ("on_animation_event", VisualNodeKind::OnAnimationEvent),
            ("branch", VisualNodeKind::Branch),
            ("for_range", VisualNodeKind::ForRange { start: 0, end: 5 }),
            ("while", VisualNodeKind::While),
            ("sequence", VisualNodeKind::Sequence),
            ("get_var", VisualNodeKind::GetVar { name: "x".into() }),
            (
                "set_var",
                VisualNodeKind::SetVar {
                    name: "x".into(),
                    value: VisualLiteral::Int(1),
                },
            ),
            (
                "get_prop",
                VisualNodeKind::GetProp {
                    name: "speed".into(),
                    default_value: VisualLiteral::Float(2.5),
                },
            ),
            (
                "literal",
                VisualNodeKind::Literal {
                    value: VisualLiteral::String("hi".into()),
                },
            ),
            (
                "binary_op",
                VisualNodeKind::BinaryOp {
                    op: "add".into(),
                    a: VisualLiteral::Float(1.0),
                    b: VisualLiteral::Float(2.0),
                },
            ),
            ("not", VisualNodeKind::Not { value: true }),
            ("make_vec2", VisualNodeKind::MakeVec2 { x: 1.0, y: 2.0 }),
            (
                "make_vec3",
                VisualNodeKind::MakeVec3 {
                    x: 1.0,
                    y: 2.0,
                    z: 3.0,
                },
            ),
            ("break_vec3", VisualNodeKind::BreakVec3),
            (
                "translate",
                VisualNodeKind::Translate {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
            ),
            (
                "set_position",
                VisualNodeKind::SetPosition {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
            ),
            ("rotate_y", VisualNodeKind::RotateY { radians: 0.5 }),
            (
                "get_field",
                VisualNodeKind::GetField {
                    component: "Transform".into(),
                    field: "translation.y".into(),
                },
            ),
            (
                "set_field",
                VisualNodeKind::SetField {
                    component: "Transform".into(),
                    field: "translation.y".into(),
                    value: VisualLiteral::Float(3.0),
                },
            ),
            (
                "input_pressed",
                VisualNodeKind::InputPressed {
                    action: "jump".into(),
                },
            ),
            (
                "input_just_pressed",
                VisualNodeKind::InputJustPressed {
                    action: "jump".into(),
                },
            ),
            (
                "input_axis_1d",
                VisualNodeKind::InputAxis1D {
                    action: "move_x".into(),
                },
            ),
            (
                "input_axis_2d",
                VisualNodeKind::InputAxis2D {
                    action: "move".into(),
                },
            ),
            (
                "apply_impulse_2d",
                VisualNodeKind::ApplyImpulse2D { x: 1.0, y: 2.0 },
            ),
            (
                "apply_impulse_3d",
                VisualNodeKind::ApplyImpulse3D {
                    x: 1.0,
                    y: 2.0,
                    z: 3.0,
                },
            ),
            (
                "move_character_2d",
                VisualNodeKind::MoveCharacter2D { x: 1.0, y: 0.0 },
            ),
            (
                "move_character_3d",
                VisualNodeKind::MoveCharacter3D {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
            ),
            (
                "raycast_3d",
                VisualNodeKind::Raycast3D {
                    ox: 0.0,
                    oy: 1.0,
                    oz: 0.0,
                    dx: 0.0,
                    dy: -1.0,
                    dz: 0.0,
                    max_distance: 10.0,
                },
            ),
            (
                "play_audio",
                VisualNodeKind::PlayAudio {
                    clip: "audio/hit.wav".into(),
                },
            ),
            ("play_emitter", VisualNodeKind::PlayEmitter),
            (
                "play_sprite_animation",
                VisualNodeKind::PlaySpriteAnimation {
                    state: "run".into(),
                },
            ),
            (
                "play_model_animation",
                VisualNodeKind::PlayModelAnimation {
                    state: "Walk".into(),
                },
            ),
            (
                "emit_event",
                VisualNodeKind::EmitEvent {
                    name: "scored".into(),
                    payload: "10".into(),
                },
            ),
            (
                "spawn_prefab",
                VisualNodeKind::SpawnPrefab {
                    path: "prefabs/coin.prefab.ron".into(),
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
            ),
            ("despawn_self", VisualNodeKind::DespawnSelf),
            (
                "log",
                VisualNodeKind::Log {
                    message: "hello".into(),
                },
            ),
        ];

        for (expected_tag, kind) in tagged_cases {
            let val = serde_json::to_value(&kind).expect("serialize VisualNodeKind");
            assert_eq!(
                val.get("type").and_then(|v| v.as_str()),
                Some(expected_tag),
                "unexpected wire tag for {kind:?}"
            );
            let roundtrip: VisualNodeKind =
                serde_json::from_value(val).expect("deserialize VisualNodeKind");
            assert_eq!(roundtrip, kind);
        }

        let graph = VisualScriptGraph {
            version: VISUAL_SCRIPT_GRAPH_VERSION,
            variables: vec![VisualVariable {
                name: "speed".into(),
                var_type: VisualVarType::Float,
                initial: VisualLiteral::Float(3.5),
            }],
            nodes: vec![VisualNode {
                id: "n_start".into(),
                x: 40.0,
                y: 80.0,
                kind: VisualNodeKind::OnStart,
            }],
            edges: vec![VisualEdge {
                id: "e1".into(),
                from_node: "n_start".into(),
                from_pin: "exec".into(),
                to_node: "n_log".into(),
                to_pin: "exec".into(),
            }],
        };
        let mut line_to_node = BTreeMap::new();
        line_to_node.insert(4, "n_start".to_owned());
        let diag = VisualDiagnostic {
            node_id: Some("n_start".into()),
            line: Some(4),
            column: Some(1),
            severity: VisualDiagnosticSeverity::Error,
            message: "test".into(),
            entity_name: Some("Hero".into()),
            script_path: Some("scripts/demo.rhai".into()),
        };

        let load_res = VscriptLoadResult {
            asset_uuid: Some(AssetUuid::new()),
            script_path: "scripts/demo.rhai".into(),
            has_graph: true,
            graph: graph.clone(),
            rhai_source: "fn on_start() {}".into(),
            line_to_node: line_to_node.clone(),
            diagnostics: vec![diag.clone()],
        };
        let load_back: VscriptLoadResult =
            serde_json::from_str(&serde_json::to_string(&load_res).unwrap()).unwrap();
        assert_eq!(load_back, load_res);

        let compile_res = VscriptCompileResult {
            ok: false,
            rhai_source: String::new(),
            line_to_node: line_to_node.clone(),
            diagnostics: vec![diag.clone()],
        };
        let compile_back: VscriptCompileResult =
            serde_json::from_str(&serde_json::to_string(&compile_res).unwrap()).unwrap();
        assert_eq!(compile_back, compile_res);

        assert_eq!(METHOD_VSCRIPT_DECOMPILE, "engine.vscript.decompile");
        let decompile_params = VscriptDecompileParams {
            rhai_source: "fn on_start() {}".into(),
            existing_graph: Some(graph.clone()),
        };
        let decompile_params_back: VscriptDecompileParams =
            serde_json::from_str(&serde_json::to_string(&decompile_params).unwrap()).unwrap();
        assert_eq!(decompile_params_back, decompile_params);

        let decompile_res = VscriptDecompileResult {
            ok: true,
            graph: graph.clone(),
            line_to_node: line_to_node.clone(),
            diagnostics: vec![diag.clone()],
        };
        let decompile_res_back: VscriptDecompileResult =
            serde_json::from_str(&serde_json::to_string(&decompile_res).unwrap()).unwrap();
        assert_eq!(decompile_res_back, decompile_res);

        let save_res = VscriptSaveResult {
            saved: true,
            asset_uuid: load_res.asset_uuid,
            script_path: "scripts/demo.rhai".into(),
            graph_path: "scripts/demo.vscript.ron".into(),
            rhai_source: "fn on_start() {}".into(),
            line_to_node,
            diagnostics: vec![],
        };
        let save_back: VscriptSaveResult =
            serde_json::from_str(&serde_json::to_string(&save_res).unwrap()).unwrap();
        assert_eq!(save_back, save_res);

        let diag_res = VscriptDiagnosticsResult {
            diagnostics: vec![diag],
        };
        let diag_back: VscriptDiagnosticsResult =
            serde_json::from_str(&serde_json::to_string(&diag_res).unwrap()).unwrap();
        assert_eq!(diag_back, diag_res);
    }

    #[test]
    fn audio_graph_protocol_tags_and_payloads_roundtrip() {
        use std::collections::BTreeMap;

        assert_eq!(METHOD_AUDIO_GRAPH_LOAD, "engine.audio_graph.load");
        assert_eq!(METHOD_AUDIO_GRAPH_VALIDATE, "engine.audio_graph.validate");
        assert_eq!(METHOD_AUDIO_GRAPH_SAVE, "engine.audio_graph.save");
        assert_eq!(METHOD_AUDIO_GRAPH_PREVIEW, "engine.audio_graph.preview");
        assert_eq!(METHOD_AUDIO_GRAPH_SET_PARAM, "engine.audio_graph.set_param");

        let clip_uuid = AssetUuid::new();
        let tagged_cases: Vec<(&str, AudioGraphNodeKind)> = vec![
            (
                "oscillator",
                AudioGraphNodeKind::Oscillator {
                    waveform: OscillatorWaveform::Triangle,
                    frequency_hz: 440.0,
                    gain: 0.5,
                },
            ),
            (
                "noise",
                AudioGraphNodeKind::Noise {
                    gain: 0.2,
                    seed: 42,
                },
            ),
            (
                "clip_player",
                AudioGraphNodeKind::ClipPlayer {
                    clip: Some(clip_uuid),
                    gain: 0.8,
                    pitch: 1.1,
                    looping: true,
                },
            ),
            (
                "parameter",
                AudioGraphNodeKind::Parameter {
                    name: "intensity".into(),
                },
            ),
            (
                "randomizer",
                AudioGraphNodeKind::Randomizer {
                    min: 0.2,
                    max: 0.9,
                    seed: 7,
                },
            ),
            (
                "math",
                AudioGraphNodeKind::Math {
                    op: AudioMathOp::Map,
                    a: 0.5,
                    b: 1000.0,
                },
            ),
            ("gain", AudioGraphNodeKind::Gain { gain: 0.75 }),
            (
                "mixer",
                AudioGraphNodeKind::Mixer {
                    gain_a: 0.6,
                    gain_b: 0.4,
                },
            ),
            (
                "low_pass",
                AudioGraphNodeKind::LowPass {
                    cutoff_hz: 1200.0,
                    q: 0.707,
                },
            ),
            (
                "high_pass",
                AudioGraphNodeKind::HighPass {
                    cutoff_hz: 180.0,
                    q: 0.8,
                },
            ),
            (
                "delay",
                AudioGraphNodeKind::Delay {
                    delay_ms: 150.0,
                    feedback: 0.4,
                    mix: 0.3,
                },
            ),
            (
                "reverb",
                AudioGraphNodeKind::Reverb {
                    room_size: 0.7,
                    damping: 0.4,
                    mix: 0.35,
                },
            ),
            (
                "output",
                AudioGraphNodeKind::Output {
                    bus: AudioBus::Music,
                },
            ),
        ];

        assert_eq!(tagged_cases.len(), 13);
        for (expected_tag, kind) in tagged_cases {
            let val = serde_json::to_value(&kind).expect("serialize AudioGraphNodeKind");
            assert_eq!(
                val.get("type").and_then(|v| v.as_str()),
                Some(expected_tag),
                "unexpected wire tag for {kind:?}"
            );
            let back: AudioGraphNodeKind =
                serde_json::from_value(val).expect("deserialize AudioGraphNodeKind");
            assert_eq!(back, kind);
        }

        let graph = AudioGraphSpec::starter();
        let load_res = AudioGraphLoadResult {
            path: "audio/ambient_synth.agraph.ron".into(),
            exists: true,
            graph: graph.clone(),
            errors: vec![],
        };
        let load_back: AudioGraphLoadResult =
            serde_json::from_str(&serde_json::to_string(&load_res).unwrap()).unwrap();
        assert_eq!(load_back, load_res);

        let val_res = AudioGraphValidateResult {
            ok: false,
            errors: vec![AudioGraphError {
                node_id: Some("osc_1".into()),
                message: "cycle detected".into(),
            }],
        };
        let val_back: AudioGraphValidateResult =
            serde_json::from_str(&serde_json::to_string(&val_res).unwrap()).unwrap();
        assert_eq!(val_back, val_res);

        let save_res = AudioGraphSaveResult {
            saved: true,
            path: "audio/ambient_synth.agraph.ron".into(),
            errors: vec![],
        };
        let save_back: AudioGraphSaveResult =
            serde_json::from_str(&serde_json::to_string(&save_res).unwrap()).unwrap();
        assert_eq!(save_back, save_res);

        let preview_params = AudioGraphPreviewParams {
            graph: graph.clone(),
            parameters: BTreeMap::from([("cutoff".into(), 900.0)]),
            duration_secs: Some(0.5),
        };
        let preview_params_back: AudioGraphPreviewParams =
            serde_json::from_str(&serde_json::to_string(&preview_params).unwrap()).unwrap();
        assert_eq!(preview_params_back, preview_params);

        let preview_res = AudioGraphPreviewResult {
            ok: true,
            peak_l: 0.42,
            peak_r: 0.41,
            rms: 0.18,
            waveform: vec![0.0, 0.25, -0.25, 0.0],
            errors: vec![],
        };
        let preview_back: AudioGraphPreviewResult =
            serde_json::from_str(&serde_json::to_string(&preview_res).unwrap()).unwrap();
        assert_eq!(preview_back, preview_res);

        let set_param = AudioGraphSetParamParams {
            guid: Some(EntityGuid::new()),
            name: "cutoff".into(),
            value: 650.0,
        };
        let set_param_back: AudioGraphSetParamParams =
            serde_json::from_str(&serde_json::to_string(&set_param).unwrap()).unwrap();
        assert_eq!(set_param_back, set_param);
    }

    #[test]
    fn vfx_wire_types_match_typescript_contract() {
        assert_eq!(serde_json::to_string(&VfxSpace::Mode3D).unwrap(), "\"3d\"");
        assert_eq!(serde_json::to_string(&VfxSpace::Mode2D).unwrap(), "\"2d\"");
        assert_eq!(serde_json::to_string(&AssetKind::Vfx).unwrap(), "\"vfx\"");
        assert_eq!(
            serde_json::to_string(&EntityPresetKind::VfxEmitter).unwrap(),
            "\"vfx_emitter\""
        );
        assert_eq!(
            serde_json::to_string(&EntityPresetKind::PointLight2d).unwrap(),
            "\"point_light2d\""
        );
        assert_eq!(
            serde_json::to_string(&EntityPresetKind::SpotLight2d).unwrap(),
            "\"spot_light2d\""
        );
        assert_eq!(
            serde_json::to_string(&EntityPresetKind::DirectionalLight2d).unwrap(),
            "\"directional_light2d\""
        );
        assert_eq!(
            serde_json::to_string(&EntityPresetKind::ShadowCaster2d).unwrap(),
            "\"shadow_caster2d\""
        );
        let circle = VfxSpawnShape::Circle2D {
            radius: 32.0,
            edge_only: true,
        };
        let circle_json = serde_json::to_value(&circle).unwrap();
        assert_eq!(circle_json["kind"], "circle_2d");

        for spec in [
            VfxEffectSpec::starter_sparks_3d(),
            VfxEffectSpec::starter_fire_3d(),
            VfxEffectSpec::starter_sparks_2d(),
        ] {
            let encoded = serde_json::to_string(&spec).unwrap();
            let decoded: VfxEffectSpec = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, spec);
        }
    }
}
