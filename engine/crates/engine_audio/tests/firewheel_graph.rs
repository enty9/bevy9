//! Run the same Firewheel nodes and mixer as gameplay, without an audio device.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use engine_audio::{
    deserialize_audio_graph_ron, render_graph_buffer, render_graph_buffer_with_clips,
    validate_audio_graph, AudioBackend, AudioBackendKind, AudioBus, AudioError, AudioGraphEdge,
    AudioGraphNode, AudioGraphNodeKind, AudioGraphSpec, BusSettings, DecodedClip,
    FirewheelAudioBackend, OscillatorWaveform, PlayAudioGraph, PlaySound, ReverbEnvironment,
    VoiceId, AUDIO_GRAPH_VERSION,
};

fn node(id: &str, kind: AudioGraphNodeKind) -> AudioGraphNode {
    AudioGraphNode {
        id: id.to_owned(),
        x: 0.0,
        y: 0.0,
        kind,
    }
}

fn edge(id: &str, from_node: &str, from_pin: &str, to_node: &str, to_pin: &str) -> AudioGraphEdge {
    AudioGraphEdge {
        id: id.to_owned(),
        from_node: from_node.to_owned(),
        from_pin: from_pin.to_owned(),
        to_node: to_node.to_owned(),
        to_pin: to_pin.to_owned(),
    }
}

fn stereo_peak(frames: &[[f32; 2]]) -> f32 {
    frames
        .iter()
        .map(|&[l, r]| {
            assert!(l.is_finite() && r.is_finite(), "non-finite DSP sample");
            l.abs().max(r.abs())
        })
        .fold(0.0_f32, f32::max)
}

fn stereo_rms(frames: &[[f32; 2]]) -> f32 {
    if frames.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = frames
        .iter()
        .map(|&[l, r]| {
            assert!(l.is_finite() && r.is_finite(), "non-finite DSP sample");
            f64::from(l) * f64::from(l) + f64::from(r) * f64::from(r)
        })
        .sum();
    (sum_sq / (2.0 * frames.len() as f64)).sqrt() as f32
}

struct SharedFirewheel(Arc<Mutex<FirewheelAudioBackend>>);

impl AudioBackend for SharedFirewheel {
    fn play(&mut self, sound: &PlaySound) -> Result<VoiceId, AudioError> {
        self.0.lock().unwrap().play(sound)
    }

    fn stop(&mut self, voice: VoiceId) {
        self.0.lock().unwrap().stop(voice);
    }

    fn set_bus(&mut self, bus: AudioBus, settings: BusSettings) {
        self.0.lock().unwrap().set_bus(bus, settings);
    }

    fn set_listener(&mut self, position: bevy_math::Vec3, orientation: bevy_math::Quat) {
        self.0.lock().unwrap().set_listener(position, orientation);
    }

    fn set_position(&mut self, voice: VoiceId, position: bevy_math::Vec3) {
        self.0.lock().unwrap().set_position(voice, position);
    }

    fn collect_finished(&mut self) {
        self.0.lock().unwrap().collect_finished();
    }

    fn kind(&self) -> AudioBackendKind {
        self.0.lock().unwrap().kind()
    }

    fn set_voice_occlusion(&mut self, voice: VoiceId, gain_scale: f32, low_pass_hz: f32) {
        self.0
            .lock()
            .unwrap()
            .set_voice_occlusion(voice, gain_scale, low_pass_hz);
    }

    fn set_reverb_environment(&mut self, env: ReverbEnvironment) {
        self.0.lock().unwrap().set_reverb_environment(env);
    }

    fn play_graph(&mut self, request: &PlayAudioGraph) -> Result<VoiceId, AudioError> {
        self.0.lock().unwrap().play_graph(request)
    }

    fn set_graph_param(&mut self, voice: VoiceId, name: &str, value: f32) -> bool {
        self.0.lock().unwrap().set_graph_param(voice, name, value)
    }
}

#[test]
fn live_parameter_and_bus_updates_reach_the_rendered_stereo_buffer() {
    let graph = deserialize_audio_graph_ron(include_str!(
        "../../../samples/sandbox_3d/assets/audio/tone.agraph.ron"
    ))
    .unwrap();
    let mut backend = FirewheelAudioBackend::new_headless(48_000).unwrap();
    let voice = backend
        .play_graph(&PlayAudioGraph {
            graph,
            bus: None,
            spatial: None,
            clips: Default::default(),
            parameters: Default::default(),
        })
        .unwrap();
    let peak = |backend: &mut FirewheelAudioBackend| {
        let frames = backend.render_frames(2401); // crosses several processor blocks
        assert_eq!(frames.len(), 2401);
        frames
            .into_iter()
            .map(|[l, r]| {
                assert!(l.is_finite() && (l - r).abs() < 1e-6);
                l.abs()
            })
            .fold(0.0_f32, f32::max)
    };
    assert!((0.145..=0.151).contains(&peak(&mut backend)));
    assert!(backend.set_graph_param(voice, "level", 0.0));
    assert_eq!(peak(&mut backend), 0.0);
    assert!(!backend.set_graph_param(voice, "absent", 1.0));
    assert!(backend.set_graph_param(voice, "level", 1.0)); // clamped to 0.25
    backend.set_bus(
        AudioBus::Sfx,
        BusSettings {
            gain: 0.5,
            ..Default::default()
        },
    );
    assert!((0.12..=0.126).contains(&peak(&mut backend)));
    backend.stop(voice);
    assert_eq!(backend.active_voice_count(), 0);
    assert_eq!(peak(&mut backend), 0.0);
}

#[test]
fn scene_graph_emitter_tracks_listener_zones_walls_and_gameplay_stop() {
    use bevy_app::{App, FixedUpdate, PostUpdate};
    use bevy_time::TimePlugin;
    use bevy_transform::{components::Transform, TransformPlugin};
    use engine_assets::AssetRegistry;
    use engine_audio::{
        ActiveReverbState, AudioEngine, AudioGraphEmitter, AudioListener, AudioOcclusionState,
        AudioOptions, AudioSpace, EngineAudioPlugin, ReverbVolume,
    };
    use engine_core::EngineCorePlugin;
    use engine_physics::{Collider3D, EnginePhysicsPlugin};
    use std::path::Path;

    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/sandbox_3d/assets");
    let mut app = App::new();
    app.insert_resource(AssetRegistry::new(assets, None))
        .insert_resource(AudioEngine::with_backend(
            FirewheelAudioBackend::new_headless(48_000).unwrap(),
        ))
        .insert_resource(AudioOptions {
            device: false,
            ..Default::default()
        })
        .add_plugins((
            TimePlugin,
            TransformPlugin,
            EngineCorePlugin,
            EnginePhysicsPlugin,
            EngineAudioPlugin,
        ));
    let emitter = app
        .world_mut()
        .spawn((
            Transform::from_xyz(10., 0., 0.),
            AudioGraphEmitter {
                graph_path: "audio/tone.agraph.ron".into(),
                space: AudioSpace::Scene3D,
                ..Default::default()
            },
        ))
        .id();
    let listener = app.world_mut().spawn(AudioListener::default()).id();
    let zone = app.world_mut().spawn(ReverbVolume::default()).id();
    app.world_mut()
        .spawn((Transform::from_xyz(5., 0., 0.), Collider3D::Ball(1.0)));
    app.world_mut().run_schedule(FixedUpdate);
    app.world_mut().run_schedule(PostUpdate);
    assert_eq!(
        app.world().resource::<ActiveReverbState>().active_volume,
        Some(zone)
    );
    assert!(app.world().resource::<AudioOcclusionState>().emitters[&emitter].occluded);
    assert!(app
        .world_mut()
        .resource_mut::<AudioEngine>()
        .set_entity_graph_param(emitter, "level", 0.1));

    app.world_mut()
        .get_mut::<Transform>(listener)
        .unwrap()
        .translation
        .x = 8.;
    app.world_mut().run_schedule(PostUpdate);
    assert_eq!(
        app.world().resource::<ActiveReverbState>().active_volume,
        None
    );
    assert!(!app.world().resource::<AudioOcclusionState>().emitters[&emitter].occluded);
    app.world_mut().resource_mut::<AudioOptions>().gameplay = false;
    app.world_mut().run_schedule(PostUpdate);
    assert!(!app
        .world_mut()
        .resource_mut::<AudioEngine>()
        .set_entity_graph_param(emitter, "level", 0.1));
    assert!(app
        .world()
        .resource::<AudioOcclusionState>()
        .emitters
        .is_empty());
}

#[test]
fn low_pass_attenuates_high_frequencies_relative_to_passband() {
    let render_lpf = |frequency_hz: f32, cutoff_hz: f32| -> f32 {
        let spec = AudioGraphSpec {
            version: AUDIO_GRAPH_VERSION,
            parameters: Vec::new(),
            nodes: vec![
                node(
                    "osc",
                    AudioGraphNodeKind::Oscillator {
                        waveform: OscillatorWaveform::Sine,
                        frequency_hz,
                        gain: 0.8,
                    },
                ),
                node(
                    "lpf",
                    AudioGraphNodeKind::LowPass {
                        cutoff_hz,
                        q: 0.707,
                    },
                ),
                node("out", AudioGraphNodeKind::Output { bus: AudioBus::Sfx }),
            ],
            edges: vec![
                edge("e1", "osc", "out", "lpf", "in"),
                edge("e2", "lpf", "out", "out", "in"),
            ],
        };
        let frames = render_graph_buffer(&spec, &BTreeMap::new(), 48_000, 4_800).unwrap();
        stereo_rms(&frames[512..])
    };

    let lf_passed = render_lpf(100.0, 300.0);
    let hf_open = render_lpf(6_000.0, 14_000.0);
    let hf_filtered = render_lpf(6_000.0, 300.0);

    assert!(lf_passed > 0.50, "expected passband signal, got {lf_passed}");
    assert!(hf_open > 0.45, "expected open-cutoff HF signal, got {hf_open}");
    assert!(
        hf_filtered < 0.02 && hf_filtered < lf_passed * 0.05 && hf_filtered < hf_open * 0.05,
        "expected strong HF attenuation: lf={lf_passed}, hf_open={hf_open}, hf_filtered={hf_filtered}"
    );
}

#[test]
fn delay_and_reverb_produce_decaying_impulse_tails_after_input_stops() {
    let clip_id = engine_core::AssetUuid::new();
    let impulse = Arc::new(DecodedClip::from_frames(vec![[1.0, 1.0]; 64], 48_000));
    let clips = BTreeMap::from([(clip_id, impulse)]);

    let delay_spec = AudioGraphSpec {
        version: AUDIO_GRAPH_VERSION,
        parameters: Vec::new(),
        nodes: vec![
            node(
                "src",
                AudioGraphNodeKind::ClipPlayer {
                    clip: Some(clip_id),
                    gain: 1.0,
                    pitch: 1.0,
                    looping: false,
                },
            ),
            node(
                "delay",
                AudioGraphNodeKind::Delay {
                    delay_ms: 20.0, // 960 frames at 48 kHz
                    feedback: 0.5,
                    mix: 0.5,
                },
            ),
            node("out", AudioGraphNodeKind::Output { bus: AudioBus::Sfx }),
        ],
        edges: vec![
            edge("e1", "src", "out", "delay", "in"),
            edge("e2", "delay", "out", "out", "in"),
        ],
    };
    let delay_buf =
        render_graph_buffer_with_clips(&delay_spec, &BTreeMap::new(), &clips, 48_000, 4_000)
            .unwrap();
    let dry_peak = stereo_peak(&delay_buf[0..64]);
    let gap_peak = stereo_peak(&delay_buf[100..900]);
    let echo1_peak = stereo_peak(&delay_buf[960..1_024]);
    let echo2_peak = stereo_peak(&delay_buf[1_920..1_984]);
    assert!((0.49..=0.51).contains(&dry_peak), "dry_peak={dry_peak}");
    assert_eq!(gap_peak, 0.0, "expected silence before first delay tap");
    assert!(
        (0.49..=0.51).contains(&echo1_peak),
        "expected delayed impulse tail after input stops, echo1_peak={echo1_peak}"
    );
    assert!(
        (0.24..=0.26).contains(&echo2_peak) && echo2_peak < echo1_peak,
        "expected decaying feedback echo, echo1={echo1_peak}, echo2={echo2_peak}"
    );

    let reverb_spec = AudioGraphSpec {
        version: AUDIO_GRAPH_VERSION,
        parameters: Vec::new(),
        nodes: vec![
            node(
                "src",
                AudioGraphNodeKind::ClipPlayer {
                    clip: Some(clip_id),
                    gain: 1.0,
                    pitch: 1.0,
                    looping: false,
                },
            ),
            node(
                "reverb",
                AudioGraphNodeKind::Reverb {
                    room_size: 0.85,
                    damping: 0.3,
                    mix: 0.6,
                },
            ),
            node("out", AudioGraphNodeKind::Output { bus: AudioBus::Sfx }),
        ],
        edges: vec![
            edge("e1", "src", "out", "reverb", "in"),
            edge("e2", "reverb", "out", "out", "in"),
        ],
    };
    let reverb_buf =
        render_graph_buffer_with_clips(&reverb_spec, &BTreeMap::new(), &clips, 48_000, 12_000)
            .unwrap();
    let rev_dry = stereo_peak(&reverb_buf[0..64]);
    let early_tail = stereo_peak(&reverb_buf[1_200..6_000]);
    let late_tail = stereo_peak(&reverb_buf[6_000..12_000]);
    let stereo_diff = reverb_buf[1_200..6_000]
        .iter()
        .map(|&[l, r]| (l - r).abs())
        .fold(0.0_f32, f32::max);
    assert!((0.39..=0.41).contains(&rev_dry), "rev_dry={rev_dry}");
    assert!(
        early_tail > 0.05,
        "expected reverb impulse tail after input stops, early_tail={early_tail}"
    );
    assert!(
        late_tail > 0.01 && late_tail < early_tail,
        "expected decaying reverb tail, early={early_tail}, late={late_tail}"
    );
    assert!(
        stereo_diff > 1e-4,
        "expected stereo comb decorrelation in reverb tail, diff={stereo_diff}"
    );
}

#[test]
fn cycle_validation_reports_offending_node_ids_and_blocks_compilation() {
    let cyclic = AudioGraphSpec {
        version: AUDIO_GRAPH_VERSION,
        parameters: Vec::new(),
        nodes: vec![
            node(
                "osc",
                AudioGraphNodeKind::Oscillator {
                    waveform: OscillatorWaveform::Sine,
                    frequency_hz: 440.0,
                    gain: 0.2,
                },
            ),
            node("gain_a", AudioGraphNodeKind::Gain { gain: 0.8 }),
            node("gain_b", AudioGraphNodeKind::Gain { gain: 0.8 }),
            node("out", AudioGraphNodeKind::Output { bus: AudioBus::Sfx }),
        ],
        edges: vec![
            edge("e_ab", "gain_a", "out", "gain_b", "in"),
            edge("e_ba", "gain_b", "out", "gain_a", "in"),
            edge("e_out", "gain_b", "out", "out", "in"),
        ],
    };

    let errors = validate_audio_graph(&cyclic);
    let cycle_node_ids: Vec<&str> = errors
        .iter()
        .filter(|e| e.message.contains("cycle"))
        .filter_map(|e| e.node_id.as_deref())
        .collect();
    assert!(
        cycle_node_ids.contains(&"gain_a") && cycle_node_ids.contains(&"gain_b"),
        "expected cycle errors naming gain_a and gain_b, got {errors:?}"
    );
    assert!(
        !cycle_node_ids.contains(&"out") && !cycle_node_ids.contains(&"osc"),
        "non-cycle nodes should not be reported: {errors:?}"
    );

    let compile_err = render_graph_buffer(&cyclic, &BTreeMap::new(), 48_000, 512).unwrap_err();
    assert!(compile_err
        .iter()
        .any(|e| e.node_id.as_deref() == Some("gain_a")));
    assert!(compile_err
        .iter()
        .any(|e| e.node_id.as_deref() == Some("gain_b")));

    let self_loop = AudioGraphSpec {
        version: AUDIO_GRAPH_VERSION,
        parameters: Vec::new(),
        nodes: vec![
            node("gain_self", AudioGraphNodeKind::Gain { gain: 0.5 }),
            node("out", AudioGraphNodeKind::Output { bus: AudioBus::Sfx }),
        ],
        edges: vec![
            edge("e_self", "gain_self", "out", "gain_self", "in"),
            edge("e_out", "gain_self", "out", "out", "in"),
        ],
    };
    let self_errors = validate_audio_graph(&self_loop);
    assert!(
        self_errors
            .iter()
            .any(|e| e.node_id.as_deref() == Some("gain_self")
                && e.message.contains("self-loop")),
        "expected self-loop error with node_id 'gain_self', got {self_errors:?}"
    );
}

#[test]
fn overlapping_reverb_volumes_resolve_by_priority() {
    use bevy_app::{App, PostUpdate};
    use bevy_math::Vec3;
    use bevy_time::TimePlugin;
    use bevy_transform::{components::Transform, TransformPlugin};
    use engine_audio::{
        ActiveReverbState, AudioEngine, AudioListener, AudioOptions, AudioSpace,
        EngineAudioPlugin, ReverbVolume,
    };
    use engine_core::EngineCorePlugin;

    let shared = Arc::new(Mutex::new(
        FirewheelAudioBackend::new_headless(48_000).unwrap(),
    ));
    let mut app = App::new();
    app.insert_resource(AudioEngine::with_backend(SharedFirewheel(Arc::clone(
        &shared,
    ))))
    .insert_resource(AudioOptions {
        device: false,
        ..Default::default()
    })
    .add_plugins((TimePlugin, TransformPlugin, EngineCorePlugin, EngineAudioPlugin));

    let hf_tone = AudioGraphSpec {
        version: AUDIO_GRAPH_VERSION,
        parameters: Vec::new(),
        nodes: vec![
            node(
                "osc",
                AudioGraphNodeKind::Oscillator {
                    waveform: OscillatorWaveform::Sine,
                    frequency_hz: 6_000.0,
                    gain: 0.6,
                },
            ),
            node("out", AudioGraphNodeKind::Output { bus: AudioBus::Sfx }),
        ],
        edges: vec![edge("e1", "osc", "out", "out", "in")],
    };
    app.world_mut()
        .resource_mut::<AudioEngine>()
        .play_graph(&PlayAudioGraph {
            graph: hf_tone,
            bus: Some(AudioBus::Sfx),
            spatial: None,
            parameters: BTreeMap::new(),
            clips: BTreeMap::new(),
        })
        .unwrap();

    let listener = app
        .world_mut()
        .spawn((Transform::from_xyz(0.0, 0.0, 0.0), AudioListener::default()))
        .id();
    let outer = app
        .world_mut()
        .spawn((
            Transform::from_xyz(0.0, 0.0, 0.0),
            ReverbVolume {
                half_extents: Vec3::splat(10.0),
                reverb_send: 0.1,
                room_size: 0.3,
                damping: 0.7,
                low_pass_hz: 16_000.0,
                priority: 1,
                space: AudioSpace::Scene3D,
            },
        ))
        .id();
    let inner = app
        .world_mut()
        .spawn((
            Transform::from_xyz(0.0, 0.0, 0.0),
            ReverbVolume {
                half_extents: Vec3::splat(3.0),
                reverb_send: 0.85,
                room_size: 0.9,
                damping: 0.2,
                low_pass_hz: 300.0,
                priority: 10,
                space: AudioSpace::Scene3D,
            },
        ))
        .id();

    let render_steady_rms = |backend: &Arc<Mutex<FirewheelAudioBackend>>| {
        let mut guard = backend.lock().unwrap();
        let _ = guard.render_frames(1_024);
        stereo_rms(&guard.render_frames(2_048))
    };

    // Inside both volumes: higher-priority inner volume wins and drives bus DSP low-pass.
    app.world_mut().run_schedule(PostUpdate);
    {
        let state = app.world().resource::<ActiveReverbState>();
        assert_eq!(state.active_volume, Some(inner));
        assert_eq!(state.active_priority, Some(10));
        assert!((state.current.reverb_send - 0.85).abs() < 1e-5);
        assert!((state.current.room_size - 0.9).abs() < 1e-5);
        assert!((state.current.low_pass_hz - 300.0).abs() < 1e-3);
    }
    let rms_inner = render_steady_rms(&shared);

    // Move listener outside inner volume, still inside outer volume: outer takes over.
    app.world_mut()
        .get_mut::<Transform>(listener)
        .unwrap()
        .translation
        .x = 6.0;
    app.world_mut().run_schedule(PostUpdate);
    {
        let state = app.world().resource::<ActiveReverbState>();
        assert_eq!(state.active_volume, Some(outer));
        assert_eq!(state.active_priority, Some(1));
        assert!((state.current.reverb_send - 0.1).abs() < 1e-5);
        assert!((state.current.low_pass_hz - 16_000.0).abs() < 1e-3);
    }
    let rms_outer = render_steady_rms(&shared);
    assert!(
        rms_outer > rms_inner * 5.0,
        "expected inner volume 300Hz low-pass to attenuate 6kHz tone vs outer 16kHz: inner={rms_inner}, outer={rms_outer}"
    );

    // Return listener to overlapping center, raise outer priority above inner: outer now wins.
    app.world_mut()
        .get_mut::<Transform>(listener)
        .unwrap()
        .translation
        .x = 0.0;
    app.world_mut()
        .get_mut::<ReverbVolume>(outer)
        .unwrap()
        .priority = 20;
    app.world_mut().run_schedule(PostUpdate);
    {
        let state = app.world().resource::<ActiveReverbState>();
        assert_eq!(state.active_volume, Some(outer));
        assert_eq!(state.active_priority, Some(20));
    }

    // Move listener outside both volumes: reverb environment resets to dry defaults.
    app.world_mut()
        .get_mut::<Transform>(listener)
        .unwrap()
        .translation
        .x = 25.0;
    app.world_mut().run_schedule(PostUpdate);
    {
        let state = app.world().resource::<ActiveReverbState>();
        assert_eq!(state.active_volume, None);
        assert_eq!(state.active_priority, None);
        assert_eq!(state.current.reverb_send, 0.0);
        assert!((state.current.low_pass_hz - 20_000.0).abs() < 1e-3);
    }
}
