//! Integration tests for Stage 9.2 Visual Scripting (Node Graph -> Rhai):
//! validation, transpilation, AST checks, line-to-node error mapping, and full ECS execution.

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use bevy_app::{App, FixedUpdate, PostUpdate, Update};
use bevy_asset::Assets;
use bevy_ecs::{
    component::Component,
    name::Name,
    observer::On,
    reflect::ReflectComponent,
    resource::Resource,
    system::ResMut,
};
use bevy_input::keyboard::KeyCode;
use bevy_math::{Vec2, Vec3};
use bevy_reflect::{std_traits::ReflectDefault, Reflect};
use bevy_time::{Fixed, Time, TimePlugin};
use bevy_transform::{components::Transform, TransformPlugin};
use engine_audio::{
    AudioBackend, AudioBus, AudioEngine, AudioError, BusSettings, PlaySound, VoiceId,
};
use engine_core::{EngineCorePlugin, EntityGuid};
use engine_input::{
    ActionAxis, AxisChannel, EngineInputPlugin, ForwardedInput, InputAction, InputBinding,
    InputContexts, InputDomain, InputMappingAsset, InputMappingContext, InputSource,
    ProjectInputMapping,
};
use engine_physics::{
    BodyKind, CharacterController3D, CharacterMotion3D, Collider3D, EnginePhysicsPlugin, Gravity,
    PhysicsMaterial, RigidBody3D,
};
use engine_scene::{
    current_model_state, current_sprite_state, BlendState, ClipInput, EngineScenePlugin,
    ModelAnimation, SceneEntity, SpriteAnimation, SpriteClip,
};
use engine_scripting::{
    diagnostics::ScriptDiagnosticStage,
    hot_reload::ScriptHotReloadConfig,
    prelude::*,
};

#[derive(Component, Reflect, Debug, Default, Clone, PartialEq)]
#[reflect(Component, Default)]
struct CounterComp {
    value: i32,
}

#[derive(Resource, Default)]
struct CapturedEvents {
    custom: Vec<ScriptCustomEvent>,
    diagnostics: Vec<ScriptDiagnostic>,
}

struct MockAudioBackend {
    played: Arc<Mutex<Vec<String>>>,
    next_id: u64,
}

impl AudioBackend for MockAudioBackend {
    fn set_bus(&mut self, _bus: AudioBus, _settings: BusSettings) {}

    fn play(&mut self, sound: &PlaySound) -> Result<VoiceId, AudioError> {
        self.next_id += 1;
        self.played
            .lock()
            .unwrap()
            .push(sound.path.to_string_lossy().replace('\\', "/"));
        Ok(VoiceId(self.next_id))
    }

    fn stop(&mut self, _id: VoiceId) {}

    fn set_position(&mut self, _id: VoiceId, _position: Vec3) {}

    fn set_listener(&mut self, _position: Vec3, _rotation: bevy_math::Quat) {}

    fn collect_finished(&mut self) {}
}

fn node(id: &str, kind: VisualNodeKind) -> VisualNode {
    VisualNode {
        id: id.to_owned(),
        x: 0.0,
        y: 0.0,
        kind,
    }
}

fn edge(id: &str, from_node: &str, from_pin: &str, to_node: &str, to_pin: &str) -> VisualEdge {
    VisualEdge {
        id: id.to_owned(),
        from_node: from_node.to_owned(),
        from_pin: from_pin.to_owned(),
        to_node: to_node.to_owned(),
        to_pin: to_pin.to_owned(),
    }
}

fn build_app() -> App {
    let mut app = App::new();
    app.add_plugins((
        TimePlugin,
        TransformPlugin,
        EngineCorePlugin,
        EngineScenePlugin,
        EnginePhysicsPlugin,
        EngineScriptingPlugin,
    ));
    app.register_type::<CounterComp>();
    app.init_resource::<CapturedEvents>();
    app.insert_resource(ScriptHotReloadConfig::disabled());
    app.add_observer(
        |ev: On<ScriptCustomEvent>, mut cap: ResMut<CapturedEvents>| {
            cap.custom.push(ev.event().clone());
        },
    );
    app.add_observer(
        |ev: On<ScriptDiagnosticEvent>, mut cap: ResMut<CapturedEvents>| {
            cap.diagnostics.push(ev.event().0.clone());
        },
    );
    app
}

fn step_update(app: &mut App, dt_secs: f32) {
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_secs_f32(dt_secs));
    app.world_mut().run_schedule(Update);
    app.world_mut().run_schedule(PostUpdate);
}

fn step_fixed(app: &mut App, count: usize) {
    for _ in 0..count {
        app.world_mut()
            .resource_mut::<Time<Fixed>>()
            .advance_by(Duration::from_secs_f64(1.0 / 60.0));
        app.world_mut().run_schedule(FixedUpdate);
        app.world_mut().run_schedule(PostUpdate);
    }
}

#[test]
fn visual_graph_executes_control_flow_variables_math_and_transform_in_ecs() {
    // Graph:
    // - vars: acc (Int = 0), steps (Int = 0)
    // - OnStart -> ForRange(0..4):
    //     body: acc = acc + index   (0 + 1 + 2 + 3 = 6)
    //     completed: While(steps < 3):
    //         body: steps = steps + 1
    //         completed: Branch(acc == 6):
    //             then: SetField(CounterComp, "value", acc) -> EmitEvent("ready", "ok")
    //             next: SetPosition(vec3(1.0, 2.0, 3.0))
    // - OnUpdate -> Translate(x = dt * GetProp("speed", 4.0), y = 0, z = 0) -> RotateY(0.5)
    let graph = VisualScriptGraph {
        version: 1,
        variables: vec![
            VisualVariable {
                name: "acc".into(),
                var_type: VisualVarType::Int,
                initial: VisualLiteral::Int(0),
            },
            VisualVariable {
                name: "steps".into(),
                var_type: VisualVarType::Int,
                initial: VisualLiteral::Int(0),
            },
        ],
        nodes: vec![
            node("ev_start", VisualNodeKind::OnStart),
            node("for_loop", VisualNodeKind::ForRange { start: 0, end: 4 }),
            node("get_acc_1", VisualNodeKind::GetVar { name: "acc".into() }),
            node(
                "add_idx",
                VisualNodeKind::BinaryOp {
                    op: "add".into(),
                    a: VisualLiteral::Int(0),
                    b: VisualLiteral::Int(0),
                },
            ),
            node(
                "set_acc",
                VisualNodeKind::SetVar {
                    name: "acc".into(),
                    value: VisualLiteral::Int(0),
                },
            ),
            node("while_loop", VisualNodeKind::While),
            node(
                "get_steps_cond",
                VisualNodeKind::GetVar {
                    name: "steps".into(),
                },
            ),
            node(
                "cmp_steps",
                VisualNodeKind::BinaryOp {
                    op: "lt".into(),
                    a: VisualLiteral::Int(0),
                    b: VisualLiteral::Int(3),
                },
            ),
            node(
                "get_steps_body",
                VisualNodeKind::GetVar {
                    name: "steps".into(),
                },
            ),
            node(
                "inc_steps",
                VisualNodeKind::BinaryOp {
                    op: "add".into(),
                    a: VisualLiteral::Int(0),
                    b: VisualLiteral::Int(1),
                },
            ),
            node(
                "set_steps",
                VisualNodeKind::SetVar {
                    name: "steps".into(),
                    value: VisualLiteral::Int(0),
                },
            ),
            node("branch_check", VisualNodeKind::Branch),
            node("get_acc_2", VisualNodeKind::GetVar { name: "acc".into() }),
            node(
                "eq_six",
                VisualNodeKind::BinaryOp {
                    op: "eq".into(),
                    a: VisualLiteral::Int(0),
                    b: VisualLiteral::Int(6),
                },
            ),
            node(
                "set_comp",
                VisualNodeKind::SetField {
                    component: "CounterComp".into(),
                    field: "value".into(),
                    value: VisualLiteral::Int(0),
                },
            ),
            node(
                "emit_ready",
                VisualNodeKind::EmitEvent {
                    name: "ready".into(),
                    payload: "ok".into(),
                },
            ),
            node(
                "make_pos",
                VisualNodeKind::MakeVec3 {
                    x: 1.0,
                    y: 2.0,
                    z: 3.0,
                },
            ),
            node(
                "set_pos",
                VisualNodeKind::SetPosition {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
            ),
            node("ev_update", VisualNodeKind::OnUpdate),
            node(
                "prop_speed",
                VisualNodeKind::GetProp {
                    name: "speed".into(),
                    default_value: VisualLiteral::Float(4.0),
                },
            ),
            node(
                "mul_dt",
                VisualNodeKind::BinaryOp {
                    op: "mul".into(),
                    a: VisualLiteral::Float(0.0),
                    b: VisualLiteral::Float(0.0),
                },
            ),
            node(
                "translate_x",
                VisualNodeKind::Translate {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
            ),
            node("rot_y", VisualNodeKind::RotateY { radians: 0.5 }),
        ],
        edges: vec![
            edge("e1", "ev_start", "exec", "for_loop", "exec"),
            edge("e2", "for_loop", "body", "set_acc", "exec"),
            edge("e3", "get_acc_1", "value", "add_idx", "a"),
            edge("e4", "for_loop", "index", "add_idx", "b"),
            edge("e5", "add_idx", "value", "set_acc", "value"),
            edge("e6", "for_loop", "completed", "while_loop", "exec"),
            edge("e7", "get_steps_cond", "value", "cmp_steps", "a"),
            edge("e8", "cmp_steps", "value", "while_loop", "condition"),
            edge("e9", "while_loop", "body", "set_steps", "exec"),
            edge("e10", "get_steps_body", "value", "inc_steps", "a"),
            edge("e11", "inc_steps", "value", "set_steps", "value"),
            edge("e12", "while_loop", "completed", "branch_check", "exec"),
            edge("e13", "get_acc_2", "value", "eq_six", "a"),
            edge("e14", "eq_six", "value", "branch_check", "condition"),
            edge("e15", "branch_check", "then", "set_comp", "exec"),
            edge("e16", "get_acc_2", "value", "set_comp", "value"),
            edge("e17", "set_comp", "exec", "emit_ready", "exec"),
            edge("e18", "branch_check", "next", "set_pos", "exec"),
            edge("e19", "make_pos", "value", "set_pos", "pos"),
            edge("e20", "ev_update", "exec", "translate_x", "exec"),
            edge("e21", "ev_update", "dt", "mul_dt", "a"),
            edge("e22", "prop_speed", "value", "mul_dt", "b"),
            edge("e23", "mul_dt", "value", "translate_x", "x"),
            edge("e24", "translate_x", "exec", "rot_y", "exec"),
        ],
    };

    let compiled = compile_visual_graph(&graph);
    assert!(compiled.ok, "compile errors: {:?}", compiled.diagnostics);

    let mut app = build_app();
    let script_uuid = app
        .world_mut()
        .resource_mut::<ScriptRuntime>()
        .register_inline_script("visual_control_flow.rhai", &compiled.rhai_source)
        .expect("compiled visual script should load into ScriptRuntime");

    let entity = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Name::new("VisualHero"),
            Transform::IDENTITY,
            CounterComp::default(),
            ScriptComponent::from_uuid(script_uuid),
        ))
        .id();

    step_update(&mut app, 0.5);

    assert!(
        app.world().resource::<ScriptDiagnostics>().is_empty(),
        "unexpected runtime diagnostics: {:?}",
        app.world().resource::<ScriptDiagnostics>().entries()
    );
    assert_eq!(app.world().get::<CounterComp>(entity).unwrap().value, 6);
    let tfm = app.world().get::<Transform>(entity).unwrap();
    // Initial set_position (1, 2, 3) + translate_x (0.5 * 4.0 = 2.0) => (3, 2, 3)
    assert!(
        (tfm.translation - Vec3::new(3.0, 2.0, 3.0)).length() < 1e-4,
        "unexpected translation: {:?}",
        tfm.translation
    );
    assert!(tfm.rotation.angle_between(bevy_math::Quat::from_rotation_y(0.5)) < 1e-3);

    let events = &app.world().resource::<CapturedEvents>().custom;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].name, "ready");
    assert_eq!(events[0].payload, serde_json::json!("ok"));
}

#[test]
fn visual_graph_executes_physics_audio_input_and_animation_nodes() {
    let mut app = build_app();
    app.add_plugins((
        bevy_app::TaskPoolPlugin::default(),
        bevy_asset::AssetPlugin::default(),
        EngineInputPlugin,
    ));

    // Register mock audio backend.
    let played = Arc::new(Mutex::new(Vec::<String>::new()));
    let backend = MockAudioBackend {
        played: played.clone(),
        next_id: 0,
    };
    app.insert_resource(AudioEngine::with_backend(backend));
    app.insert_resource(Gravity {
        xy: Vec2::ZERO,
        xyz: Vec3::ZERO,
    });

    // Register input action "boost" mapped to Space.
    let mut mapping_assets = Assets::<InputMappingAsset>::default();
    let handle = mapping_assets.add(InputMappingAsset {
        actions: vec![InputAction {
            id: "boost".into(),
            axis: ActionAxis::Bool,
        }],
        contexts: vec![InputMappingContext {
            id: "gameplay".into(),
            domain: InputDomain::Game,
            priority: 10,
            bindings: vec![InputBinding {
                id: "b_boost".into(),
                action: "boost".into(),
                source: InputSource::Key(KeyCode::Space),
                channel: AxisChannel::X,
                trigger: Default::default(),
                modifiers: vec![],
            }],
        }],
    });
    app.insert_resource(mapping_assets);
    app.insert_resource(ProjectInputMapping(handle));
    app.init_resource::<ForwardedInput>();
    app.insert_resource(InputContexts {
        domain: InputDomain::Game,
        ..Default::default()
    });

    // Ground plane collider at y = -1.0 (half-extent 0.5 => top face at y = -0.5) for Raycast3D hit.
    app.world_mut().spawn((
        SceneEntity,
        EntityGuid::new(),
        Name::new("Floor"),
        Transform::from_translation(Vec3::new(0.0, -1.0, 0.0)),
        RigidBody3D {
            kind: BodyKind::Static,
            ..Default::default()
        },
        Collider3D::Cuboid(Vec3::new(10.0, 0.5, 10.0)),
        PhysicsMaterial::default(),
    ));

    // Visual graph:
    // OnFixedUpdate -> Branch(InputPressed("boost") && Raycast3D(0, 1, 0, 0, -1, 0, 5.0).hit):
    //   then -> Sequence:
    //     then_0: MoveCharacter3D(3, 0, 0)
    //     then_1: PlayAudio("audio/jump.wav") -> PlaySpriteAnimation("run")
    //     then_2: PlayModelAnimation("Sprint") -> EmitEvent("boosted", distance)
    let graph = VisualScriptGraph {
        version: 1,
        variables: vec![],
        nodes: vec![
            node("ev_fixed", VisualNodeKind::OnFixedUpdate),
            node(
                "in_boost",
                VisualNodeKind::InputPressed {
                    action: "boost".into(),
                },
            ),
            node(
                "ray_down",
                VisualNodeKind::Raycast3D {
                    ox: 0.0,
                    oy: 1.0,
                    oz: 0.0,
                    dx: 0.0,
                    dy: -1.0,
                    dz: 0.0,
                    max_distance: 5.0,
                },
            ),
            node(
                "and_cond",
                VisualNodeKind::BinaryOp {
                    op: "and".into(),
                    a: VisualLiteral::Bool(false),
                    b: VisualLiteral::Bool(false),
                },
            ),
            node("branch_boost", VisualNodeKind::Branch),
            node("seq_actions", VisualNodeKind::Sequence),
            node(
                "move_char",
                VisualNodeKind::MoveCharacter3D {
                    x: 3.0,
                    y: 0.0,
                    z: 0.0,
                },
            ),
            node(
                "play_sfx",
                VisualNodeKind::PlayAudio {
                    clip: "audio/jump.wav".into(),
                },
            ),
            node(
                "anim_sprite",
                VisualNodeKind::PlaySpriteAnimation {
                    state: "run".into(),
                },
            ),
            node(
                "anim_model",
                VisualNodeKind::PlayModelAnimation {
                    state: "Sprint".into(),
                },
            ),
            node(
                "emit_boost",
                VisualNodeKind::EmitEvent {
                    name: "boosted".into(),
                    payload: String::new(),
                },
            ),
        ],
        edges: vec![
            edge("e1", "ev_fixed", "exec", "branch_boost", "exec"),
            edge("e2", "in_boost", "value", "and_cond", "a"),
            edge("e3", "ray_down", "hit", "and_cond", "b"),
            edge("e4", "and_cond", "value", "branch_boost", "condition"),
            edge("e5", "branch_boost", "then", "seq_actions", "exec"),
            edge("e6", "seq_actions", "then_0", "move_char", "exec"),
            edge("e7", "seq_actions", "then_1", "play_sfx", "exec"),
            edge("e8", "play_sfx", "exec", "anim_sprite", "exec"),
            edge("e9", "seq_actions", "then_2", "anim_model", "exec"),
            edge("e10", "anim_model", "exec", "emit_boost", "exec"),
            edge("e11", "ray_down", "distance", "emit_boost", "payload"),
        ],
    };

    let compiled = compile_visual_graph(&graph);
    assert!(compiled.ok, "compile errors: {:?}", compiled.diagnostics);

    let script_uuid = app
        .world_mut()
        .resource_mut::<ScriptRuntime>()
        .register_inline_script("visual_gameplay.rhai", &compiled.rhai_source)
        .expect("script compiles");

    let hero = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Name::new("Hero"),
            Transform::from_translation(Vec3::new(0.0, 1.0, 0.0)),
            CharacterController3D::default(),
            CharacterMotion3D::default(),
            SpriteAnimation {
                initial: 0,
                clips: vec![
                    SpriteClip {
                        name: "idle".into(),
                        frames: vec![0],
                        fps: 6.0,
                        next: Some(0),
                    },
                    SpriteClip {
                        name: "run".into(),
                        frames: vec![1, 2, 3],
                        fps: 12.0,
                        next: Some(1),
                    },
                ],
            },
            ModelAnimation {
                initial: 0,
                states: vec![
                    BlendState {
                        name: "Idle".into(),
                        inputs: vec![ClipInput {
                            clip: 0,
                            weight: 1.0,
                        }],
                        next: Some(0),
                        events: vec![],
                    },
                    BlendState {
                        name: "Sprint".into(),
                        inputs: vec![ClipInput {
                            clip: 0,
                            weight: 1.0,
                        }],
                        next: Some(1),
                        events: vec![],
                    },
                ],
            },
            ScriptComponent::from_uuid(script_uuid),
        ))
        .id();

    // Sync physics world with Floor collider first.
    step_fixed(&mut app, 1);

    // Hold Space and run PreUpdate (populates ActionState/FixedActionState) + FixedUpdate.
    app.world_mut()
        .resource_mut::<ForwardedInput>()
        .keys
        .press(KeyCode::Space);
    app.world_mut().run_schedule(bevy_app::PreUpdate);
    step_fixed(&mut app, 1);

    assert!(
        app.world().resource::<ScriptDiagnostics>().is_empty(),
        "unexpected diagnostics: {:?}",
        app.world().resource::<ScriptDiagnostics>().entries()
    );

    // CharacterMotion3D updated.
    let motion = app.world().get::<CharacterMotion3D>(hero).unwrap();
    assert!((motion.velocity.x - 3.0).abs() < 1e-4);

    // Audio played.
    let sounds = played.lock().unwrap();
    assert!(
        sounds.iter().any(|s| Path::new(s).ends_with("audio/jump.wav")),
        "expected jump.wav in {sounds:?}"
    );

    // Sprite & Model animation states switched cleanly!
    assert_eq!(
        current_sprite_state(app.world(), hero).as_deref(),
        Some("run")
    );
    assert_eq!(
        current_model_state(app.world(), hero).as_deref(),
        Some("Sprint")
    );

    // Raycast3D distance emitted in custom event (~1.5 from y=1.0 to floor top at y=-0.5).
    let custom = &app.world().resource::<CapturedEvents>().custom;
    assert_eq!(custom.len(), 1);
    assert_eq!(custom[0].name, "boosted");
    let dist = custom[0].payload.as_f64().expect("numeric raycast distance");
    assert!((dist - 1.5).abs() < 0.05, "expected ~1.5, got {dist}");
}

#[test]
fn runtime_and_compile_errors_map_back_to_exact_visual_node_id() {
    // 1. Runtime division by zero in a BinaryOp node maps directly to `node_div_zero`!
    let div_zero_graph = VisualScriptGraph {
        version: 1,
        variables: vec![VisualVariable {
            name: "result".into(),
            var_type: VisualVarType::Int,
            initial: VisualLiteral::Int(0),
        }],
        nodes: vec![
            node("ev_start", VisualNodeKind::OnStart),
            node(
                "node_div_zero",
                VisualNodeKind::BinaryOp {
                    op: "div".into(),
                    a: VisualLiteral::Int(10),
                    b: VisualLiteral::Int(0),
                },
            ),
            node(
                "node_set",
                VisualNodeKind::SetVar {
                    name: "result".into(),
                    value: VisualLiteral::Int(0),
                },
            ),
        ],
        edges: vec![
            edge("e1", "ev_start", "exec", "node_set", "exec"),
            edge("e2", "node_div_zero", "value", "node_set", "value"),
        ],
    };

    let compiled = compile_visual_graph(&div_zero_graph);
    assert!(compiled.ok, "unexpected compile errors: {:?}", compiled.diagnostics);

    let mut app = build_app();
    let uuid = app
        .world_mut()
        .resource_mut::<ScriptRuntime>()
        .register_inline_script("scripts/div_zero.rhai", &compiled.rhai_source)
        .expect("compiles cleanly");

    let ent = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Name::new("FaultyEntity"),
            Transform::IDENTITY,
            ScriptComponent::from_uuid(uuid),
        ))
        .id();

    step_update(&mut app, 0.016);

    let diags = app.world().resource::<ScriptDiagnostics>().for_entity(ent);
    assert_eq!(diags.len(), 1, "expected 1 runtime diagnostic, got {diags:?}");
    let diag = diags[0];
    assert_eq!(diag.stage, ScriptDiagnosticStage::Runtime);
    assert_eq!(
        diag.node_id.as_deref(),
        Some("node_div_zero"),
        "expected runtime error to map to 'node_div_zero', got {diag:?}\nsource:\n{}",
        compiled.rhai_source
    );
    assert!(diag.line.is_some());

    // 2. Runtime animation error (missing state) maps directly to `node_bad_anim`!
    let bad_anim_graph = VisualScriptGraph {
        version: 1,
        variables: vec![],
        nodes: vec![
            node("ev_start", VisualNodeKind::OnStart),
            node(
                "node_bad_anim",
                VisualNodeKind::PlaySpriteAnimation {
                    state: "nonexistent_clip".into(),
                },
            ),
        ],
        edges: vec![edge("e1", "ev_start", "exec", "node_bad_anim", "exec")],
    };
    let compiled_anim = compile_visual_graph(&bad_anim_graph);
    assert!(compiled_anim.ok);
    let anim_uuid = app
        .world_mut()
        .resource_mut::<ScriptRuntime>()
        .register_inline_script("scripts/bad_anim.rhai", &compiled_anim.rhai_source)
        .expect("compiles cleanly");
    let ent2 = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Name::new("BadAnimEntity"),
            Transform::IDENTITY,
            SpriteAnimation {
                initial: 0,
                clips: vec![SpriteClip {
                    name: "idle".into(),
                    frames: vec![0],
                    fps: 6.0,
                    next: Some(0),
                }],
            },
            ScriptComponent::from_uuid(anim_uuid),
        ))
        .id();

    step_update(&mut app, 0.016);

    let anim_diags = app.world().resource::<ScriptDiagnostics>().for_entity(ent2);
    assert_eq!(anim_diags.len(), 1);
    assert_eq!(anim_diags[0].node_id.as_deref(), Some("node_bad_anim"));

    // 3. Compile-time Rhai syntax error in an annotated script maps directly to `node_syntax`!
    let broken_rhai = "fn on_start() { // @node:ev_start\n    let x = 1 + ; // @node:node_syntax\n}\n";
    let err = app
        .world_mut()
        .resource_mut::<ScriptRuntime>()
        .register_inline_script("scripts/broken.rhai", broken_rhai)
        .expect_err("expected Rhai parse error");
    match err {
        ScriptError::Compile {
            line,
            node_id,
            ..
        } => {
            assert_eq!(line, Some(2));
            assert_eq!(node_id.as_deref(), Some("node_syntax"));
        }
        other => panic!("expected ScriptError::Compile, got {other:?}"),
    }
}

#[test]
fn cross_event_and_out_of_scope_data_wires_fail_validation() {
    // Reading OnUpdate.dt inside OnStart must fail cleanly on the consumer node.
    let cross_event = VisualScriptGraph {
        version: 1,
        variables: vec![],
        nodes: vec![
            node("ev_start", VisualNodeKind::OnStart),
            node("ev_update", VisualNodeKind::OnUpdate),
            node("rot_bad", VisualNodeKind::RotateY { radians: 0.0 }),
        ],
        edges: vec![
            edge("e1", "ev_start", "exec", "rot_bad", "exec"),
            edge("e2", "ev_update", "dt", "rot_bad", "radians"),
        ],
    };
    let compiled = compile_visual_graph(&cross_event);
    assert!(!compiled.ok);
    assert!(compiled
        .diagnostics
        .iter()
        .any(|d| d.node_id.as_deref() == Some("rot_bad") && d.message.contains("outside its event")));

    // Reading ForRange.index inside `completed` (outside `body`) must fail cleanly.
    let out_of_loop = VisualScriptGraph {
        version: 1,
        variables: vec![VisualVariable {
            name: "saved".into(),
            var_type: VisualVarType::Int,
            initial: VisualLiteral::Int(0),
        }],
        nodes: vec![
            node("ev_start", VisualNodeKind::OnStart),
            node("for_1", VisualNodeKind::ForRange { start: 0, end: 3 }),
            node(
                "set_bad",
                VisualNodeKind::SetVar {
                    name: "saved".into(),
                    value: VisualLiteral::Int(0),
                },
            ),
        ],
        edges: vec![
            edge("e1", "ev_start", "exec", "for_1", "exec"),
            edge("e2", "for_1", "completed", "set_bad", "exec"),
            edge("e3", "for_1", "index", "set_bad", "value"),
        ],
    };
    let compiled = compile_visual_graph(&out_of_loop);
    assert!(!compiled.ok);
    assert!(compiled
        .diagnostics
        .iter()
        .any(|d| d.node_id.as_deref() == Some("set_bad") && d.message.contains("outside its 'body'")));
}

#[test]
fn sandbox_3d_visual_demo_sample_compiles_matches_rhai_and_executes() {
    let graph_raw = include_str!("../../../samples/sandbox_3d/assets/scripts/visual_demo.vscript.ron");
    let rhai_disk = include_str!("../../../samples/sandbox_3d/assets/scripts/visual_demo.rhai");

    let graph = deserialize_graph_ron(graph_raw).expect("visual_demo.vscript.ron should parse");
    let compiled = compile_visual_graph(&graph);
    assert!(compiled.ok, "visual_demo compile errors: {:?}", compiled.diagnostics);
    assert_eq!(compiled.rhai_source, rhai_disk);
    assert!(compiled.line_to_node.values().any(|id| id == "rot_spin"));
    assert!(compiled.line_to_node.values().any(|id| id == "emit_pulse"));

    let mut app = build_app();
    let script_uuid = app
        .world_mut()
        .resource_mut::<ScriptRuntime>()
        .register_inline_script("scripts/visual_demo.rhai", rhai_disk)
        .expect("visual_demo.rhai should compile");

    let entity = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Name::new("DemoSpinner"),
            Transform::IDENTITY,
            ScriptComponent::from_uuid(script_uuid),
        ))
        .id();

    // Advance 2 frames of 0.6s each (total elapsed 1.2s >= 1.0s => emits pulse #1).
    step_update(&mut app, 0.6);
    step_update(&mut app, 0.6);

    assert!(
        app.world().resource::<ScriptDiagnostics>().is_empty(),
        "unexpected diagnostics: {:?}",
        app.world().resource::<ScriptDiagnostics>().entries()
    );
    let tfm = app.world().get::<Transform>(entity).unwrap();
    let expected_rot = bevy_math::Quat::from_rotation_y(1.2 * 1.5);
    assert!(
        tfm.rotation.angle_between(expected_rot) < 1e-3,
        "expected rotation ~1.8 rad, got {:?}",
        tfm.rotation
    );

    let custom = &app.world().resource::<CapturedEvents>().custom;
    assert_eq!(custom.len(), 2);
    assert_eq!(custom[0].name, "visual_demo_started");
    assert_eq!(custom[1].name, "visual_demo_pulse");
    assert_eq!(custom[1].payload, serde_json::json!(1));
}

#[test]
fn hand_written_rhai_decompiles_compiles_and_executes_identically_in_ecs() {
    let rhai_code = r#"
let total = 0;
let step_vec = vec3(1.0, 2.0, 0.0);

fn on_start() {
    for i in 1..4 {
        total += i;
    }
    let remaining = 2;
    while total < 8 {
        total += 1;
    }
    if total == 8 && !false {
        entity.set_field("CounterComp", "value", total);
        events.emit("code_ready", total);
    } else {
        events.emit("unexpected", 0);
    }
    transform.set_translation(step_vec.x, step_vec.y, 3.0);
}

fn on_update(dt) {
    let rate = if ("speed" in props) { props["speed"] } else { 4.0 };
    transform.translate(dt * rate, 0.0, 0.0);
    transform.rotate_y(0.25);
}
"#;

    let decompiled = decompile_rhai_to_graph(rhai_code, None);
    assert!(
        decompiled.ok,
        "decompile failed: {:?}",
        decompiled.diagnostics
    );
    assert!(
        validate_visual_graph(&decompiled.graph).is_empty(),
        "reconstructed graph must be valid"
    );
    assert!(
        !decompiled.line_to_node.is_empty(),
        "line_to_node should map source lines to nodes"
    );

    let compiled = compile_visual_graph(&decompiled.graph);
    assert!(
        compiled.ok,
        "compile failed: {:?}\nsource:\n{}",
        compiled.diagnostics, compiled.rhai_source
    );

    let mut app = build_app();
    let script_uuid = app
        .world_mut()
        .resource_mut::<ScriptRuntime>()
        .register_inline_script("handwritten_to_graph.rhai", &compiled.rhai_source)
        .expect("recompiled visual script should load");

    let entity = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Name::new("CodeDriven"),
            Transform::IDENTITY,
            CounterComp::default(),
            ScriptComponent::from_uuid(script_uuid),
        ))
        .id();

    step_update(&mut app, 0.5);

    assert!(
        app.world().resource::<ScriptDiagnostics>().is_empty(),
        "unexpected runtime diagnostics: {:?}",
        app.world().resource::<ScriptDiagnostics>().entries()
    );
    assert_eq!(app.world().get::<CounterComp>(entity).unwrap().value, 8);
    let tfm = app.world().get::<Transform>(entity).unwrap();
    // Initial set_translation(1, 2, 3) + translate(0.5 * 4.0 = 2.0, 0, 0) => (3, 2, 3)
    assert!(
        (tfm.translation - Vec3::new(3.0, 2.0, 3.0)).length() < 1e-4,
        "unexpected translation: {:?}",
        tfm.translation
    );
    assert!(tfm.rotation.angle_between(bevy_math::Quat::from_rotation_y(0.25)) < 1e-3);

    let custom = &app.world().resource::<CapturedEvents>().custom;
    assert_eq!(custom.len(), 1);
    assert_eq!(custom[0].name, "code_ready");
    assert_eq!(custom[0].payload, serde_json::json!(8));
}

#[test]
fn bidirectional_workflow_code_edit_then_graph_edit_executes_both_changes() {
    // 1. Start from visual_demo.rhai (graph -> code), edit the code directly to change
    //    default spin_speed from 1.5 to 2.0 and add a second event in on_start.
    let original_rhai = include_str!("../../../samples/sandbox_3d/assets/scripts/visual_demo.rhai");
    let edited_rhai = original_rhai
        .replace("else { 1.5 }", "else { 2.0 }")
        .replace(
            "events.emit(\"visual_demo_started\", \"ready\"); // @node:emit_start",
            "events.emit(\"visual_demo_started\", \"ready\"); // @node:emit_start\n    events.emit(\"from_code_edit\", \"yes\");",
        );

    let decompiled = decompile_rhai_to_graph(&edited_rhai, None);
    assert!(
        decompiled.ok,
        "decompile after code edit failed: {:?}",
        decompiled.diagnostics
    );

    // 2. Now edit the reconstructed graph directly (add a Translate node on the end of on_update's
    //    branch_pulse -> next chain!) to prove simultaneous graph + code authoring works seamlessly.
    let mut graph = decompiled.graph;
    graph.nodes.push(node(
        "n_graph_move",
        VisualNodeKind::Translate {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        },
    ));
    graph.edges.push(edge(
        "e_graph_move",
        "branch_pulse",
        "next",
        "n_graph_move",
        "exec",
    ));

    let recompiled = compile_visual_graph(&graph);
    assert!(
        recompiled.ok,
        "recompile after graph edit failed: {:?}",
        recompiled.diagnostics
    );

    let mut app = build_app();
    let script_uuid = app
        .world_mut()
        .resource_mut::<ScriptRuntime>()
        .register_inline_script("bidirectional.rhai", &recompiled.rhai_source)
        .expect("bidirectional script should compile");

    let entity = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Name::new("BiDirEntity"),
            Transform::IDENTITY,
            ScriptComponent::from_uuid(script_uuid),
        ))
        .id();

    step_update(&mut app, 0.5);

    assert!(app.world().resource::<ScriptDiagnostics>().is_empty());
    let tfm = app.world().get::<Transform>(entity).unwrap();
    // Code edit: spin_speed = 2.0 -> rotation = 0.5 * 2.0 = 1.0 rad
    assert!(
        tfm.rotation
            .angle_between(bevy_math::Quat::from_rotation_y(1.0))
            < 1e-3,
        "expected rotation 1.0 rad from code edit, got {:?}",
        tfm.rotation
    );
    // Graph edit: Translate(1, 0, 0) on branch_pulse.next -> translation.x == 1.0
    assert!(
        (tfm.translation - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-4,
        "expected translation (1, 0, 0) from graph edit, got {:?}",
        tfm.translation
    );
    let events = &app.world().resource::<CapturedEvents>().custom;
    assert!(
        events
            .iter()
            .any(|e| e.name == "from_code_edit" && e.payload == serde_json::json!("yes")),
        "expected event added via code edit, got {events:?}"
    );
}

#[test]
fn decompiled_neg_vec_shorthand_props_and_nested_loops_execute_identically_in_ecs() {
    let source = r#"
let base_vec = vec3(2.0, 0.0, 0.0);
let acc = 0;

fn on_start() {
    transform.translate(-base_vec);
    transform.translate(-vec3(0.0, 1.0, 0.0));

    if !props.paused {
        transform.translate(props.offset);
        for i in (0..=2) {
            while acc < i {
                acc += 1;
            }
        }
    }

    if props.tag == "boss" {
        events.emit("tier", "boss");
    } else if acc == 2 {
        events.emit("tier", "grunt");
    } else {
        events.emit("tier", "other");
    }
    events.emit("after_chain", acc);
}
"#;

    let decompiled = decompile_rhai_to_graph(source, None);
    assert!(
        decompiled.ok,
        "decompile failed: {:?}",
        decompiled.diagnostics
    );
    let compiled = compile_visual_graph(&decompiled.graph);
    assert!(
        compiled.ok,
        "compile failed: {:?}\nsource:\n{}",
        compiled.diagnostics, compiled.rhai_source
    );

    // Execute with EMPTY props first to prove inferred defaults don't crash at runtime!
    let mut app = build_app();
    let uuid = app
        .world_mut()
        .resource_mut::<ScriptRuntime>()
        .register_inline_script("edge_cases.rhai", &compiled.rhai_source)
        .expect("script should compile");

    let e_default = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Name::new("DefaultPropsEntity"),
            Transform::IDENTITY,
            ScriptComponent::from_uuid(uuid),
        ))
        .id();

    step_update(&mut app, 0.016);

    assert!(
        app.world().resource::<ScriptDiagnostics>().is_empty(),
        "unexpected runtime diagnostics with default props: {:?}",
        app.world().resource::<ScriptDiagnostics>().entries()
    );
    let tfm = app.world().get::<Transform>(e_default).unwrap();
    // -base_vec = (-2, 0, 0), -vec3(0, 1, 0) = (0, -1, 0), props.offset default = (0, 0, 0)
    assert!(
        (tfm.translation - Vec3::new(-2.0, -1.0, 0.0)).length() < 1e-4,
        "expected (-2, -1, 0), got {:?}",
        tfm.translation
    );
    let events = &app.world().resource::<CapturedEvents>().custom;
    assert!(
        events
            .iter()
            .any(|e| e.name == "tier" && e.payload == serde_json::json!("grunt")),
        "expected tier=grunt, got {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| e.name == "after_chain" && e.payload == serde_json::json!(2)),
        "expected after_chain=2, got {events:?}"
    );
}
