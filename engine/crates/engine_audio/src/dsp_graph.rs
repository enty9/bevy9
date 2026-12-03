//! Firewheel DSP audio graph validation, custom [`AudioNode`]s, compilation, and headless rendering.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    f32::consts::PI,
    num::NonZeroU32,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use audioadapter_buffers::direct::InterleavedSlice;
use bevy_math::ops;
use engine_core::AssetUuid;
use engine_protocol::audio_graph::{
    AudioBus, AudioGraphError, AudioGraphNode, AudioGraphNodeKind, AudioGraphPreviewResult,
    AudioGraphSpec, AudioMathOp, AudioPinKind, OscillatorWaveform, AUDIO_GRAPH_VERSION,
};
use firewheel::{
    backend::BackendProcessInfo,
    channel_config::{ChannelConfig, ChannelCount},
    event::{NodeEventType, ProcEvents},
    node::{
        AudioNode, AudioNodeInfo, AudioNodeProcessor, ConstructProcessorContext, EmptyConfig,
        NodeError, NodeID, ProcBuffers, ProcExtra, ProcInfo, ProcessStatus, StreamStatus,
    },
    processor::FirewheelProcessor,
    ActivateInfo, FirewheelConfig, FirewheelContext,
};
use ron::ser::PrettyConfig;

use crate::AudioError;

const DEFAULT_BLOCK_FRAMES: usize = 512;
const PREVIEW_SAMPLE_RATE: u32 = 48_000;
const PREVIEW_WAVEFORM_BARS: usize = 128;
const PARAM_EVENT_TAG: u32 = 0x5041_524D; // "PARM"
const REVERB_EVENT_TAG: u32 = 0x5245_5642; // "REVB"

/// Pre-decoded stereo PCM audio buffer used by `ClipPlayer` and Firewheel clip voices.
#[derive(Debug, Clone)]
pub struct DecodedClip {
    /// Stereo interleaved frames `[left, right]` in `[-1, 1]`.
    pub frames: Vec<[f32; 2]>,
    /// Source sample rate in Hz.
    pub sample_rate: u32,
}

impl DecodedClip {
    /// Wraps raw stereo PCM frames and sample rate.
    #[must_use]
    pub fn from_frames(frames: Vec<[f32; 2]>, sample_rate: u32) -> Self {
        Self {
            frames,
            sample_rate: sample_rate.max(1),
        }
    }

    /// Decodes a WAV, OGG, MP3, or FLAC file from disk into stereo `f32` PCM frames.
    pub fn from_file(path: &Path) -> Result<Self, AudioError> {
        let data = kira::sound::static_sound::StaticSoundData::from_file(path).map_err(|err| {
            AudioError::Backend(format!("failed to decode '{}': {err}", path.display()))
        })?;
        let frames = data
            .frames
            .iter()
            .map(|frame| [frame.left, frame.right])
            .collect();
        Ok(Self {
            frames,
            sample_rate: data.sample_rate.max(1),
        })
    }
}

/// Serializes an [`AudioGraphSpec`] into pretty human-readable RON suitable for `.agraph.ron`.
pub fn serialize_audio_graph_ron(spec: &AudioGraphSpec) -> Result<String, ron::Error> {
    ron::ser::to_string_pretty(spec, PrettyConfig::default())
}

/// Deserializes an [`AudioGraphSpec`] from `.agraph.ron` text.
pub fn deserialize_audio_graph_ron(raw: &str) -> Result<AudioGraphSpec, ron::error::SpannedError> {
    ron::de::from_str(raw)
}

/// Validates an [`AudioGraphSpec`], returning all structured errors with exact `node_id`s.
#[must_use]
pub fn validate_audio_graph(spec: &AudioGraphSpec) -> Vec<AudioGraphError> {
    let mut errors = Vec::new();

    if spec.version != AUDIO_GRAPH_VERSION {
        errors.push(AudioGraphError {
            node_id: None,
            message: format!(
                "unsupported audio graph version {} (expected {})",
                spec.version, AUDIO_GRAPH_VERSION
            ),
        });
    }

    let mut declared_params: BTreeMap<&str, (f32, f32)> = BTreeMap::new();
    for param in &spec.parameters {
        let trimmed = param.name.trim();
        if trimmed.is_empty() {
            errors.push(AudioGraphError {
                node_id: None,
                message: "parameter name must not be empty".to_owned(),
            });
            continue;
        }
        if !param.min.is_finite() || !param.max.is_finite() || !param.default_value.is_finite() {
            errors.push(AudioGraphError {
                node_id: None,
                message: format!("parameter '{trimmed}' has non-finite range or default value"),
            });
            continue;
        }
        if param.min > param.max {
            errors.push(AudioGraphError {
                node_id: None,
                message: format!(
                    "parameter '{trimmed}' min ({}) exceeds max ({})",
                    param.min, param.max
                ),
            });
        }
        if param.default_value < param.min || param.default_value > param.max {
            errors.push(AudioGraphError {
                node_id: None,
                message: format!(
                    "parameter '{trimmed}' default ({}) is outside [{}..={}]",
                    param.default_value, param.min, param.max
                ),
            });
        }
        if declared_params
            .insert(trimmed, (param.min, param.max))
            .is_some()
        {
            errors.push(AudioGraphError {
                node_id: None,
                message: format!("duplicate parameter name '{trimmed}'"),
            });
        }
    }

    let mut node_map: BTreeMap<&str, &AudioGraphNode> = BTreeMap::new();
    let mut output_nodes: Vec<&str> = Vec::new();

    for node in &spec.nodes {
        if node.id.trim().is_empty() {
            errors.push(AudioGraphError {
                node_id: Some(node.id.clone()),
                message: "node id must not be empty".to_owned(),
            });
            continue;
        }
        if node_map.insert(node.id.as_str(), node).is_some() {
            errors.push(AudioGraphError {
                node_id: Some(node.id.clone()),
                message: format!("duplicate node id '{}'", node.id),
            });
            continue;
        }
        validate_node_fields(node, &declared_params, &mut output_nodes, &mut errors);
    }

    if output_nodes.is_empty() {
        errors.push(AudioGraphError {
            node_id: None,
            message: "audio graph must contain exactly one Output node".to_owned(),
        });
    } else if output_nodes.len() > 1 {
        for extra_id in output_nodes.iter().skip(1) {
            errors.push(AudioGraphError {
                node_id: Some((*extra_id).to_owned()),
                message: "audio graph must contain only one Output node".to_owned(),
            });
        }
    }

    let mut incoming_pins: BTreeSet<(&str, &str)> = BTreeSet::new();
    let mut outgoing: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut incoming: BTreeMap<&str, Vec<&str>> = BTreeMap::new();

    for edge in &spec.edges {
        let Some(from_node) = node_map.get(edge.from_node.as_str()).copied() else {
            errors.push(AudioGraphError {
                node_id: node_map
                    .contains_key(edge.to_node.as_str())
                    .then(|| edge.to_node.clone()),
                message: format!(
                    "edge '{}' references missing source node '{}'",
                    edge.id, edge.from_node
                ),
            });
            continue;
        };
        let Some(to_node) = node_map.get(edge.to_node.as_str()).copied() else {
            errors.push(AudioGraphError {
                node_id: Some(edge.from_node.clone()),
                message: format!(
                    "edge '{}' references missing target node '{}'",
                    edge.id, edge.to_node
                ),
            });
            continue;
        };

        if edge.from_node == edge.to_node {
            errors.push(AudioGraphError {
                node_id: Some(edge.from_node.clone()),
                message: format!("self-loop edge '{}' on node '{}'", edge.id, edge.from_node),
            });
            continue;
        }

        let Some(from_pin) = from_node
            .kind
            .output_pins()
            .iter()
            .find(|p| p.name == edge.from_pin)
        else {
            errors.push(AudioGraphError {
                node_id: Some(edge.from_node.clone()),
                message: format!(
                    "node '{}' has no output pin '{}'",
                    edge.from_node, edge.from_pin
                ),
            });
            continue;
        };

        let Some(to_pin) = to_node
            .kind
            .input_pins()
            .iter()
            .find(|p| p.name == edge.to_pin)
        else {
            errors.push(AudioGraphError {
                node_id: Some(edge.to_node.clone()),
                message: format!("node '{}' has no input pin '{}'", edge.to_node, edge.to_pin),
            });
            continue;
        };

        if from_pin.kind != to_pin.kind {
            errors.push(AudioGraphError {
                node_id: Some(edge.to_node.clone()),
                message: format!(
                    "incompatible pin types on edge '{}': {:?} '{}' -> {:?} '{}'",
                    edge.id, from_pin.kind, from_pin.name, to_pin.kind, to_pin.name
                ),
            });
            continue;
        }

        if !incoming_pins.insert((edge.to_node.as_str(), edge.to_pin.as_str())) {
            errors.push(AudioGraphError {
                node_id: Some(edge.to_node.clone()),
                message: format!(
                    "input pin '{}.{}' already has a connected source",
                    edge.to_node, edge.to_pin
                ),
            });
            continue;
        }

        outgoing
            .entry(edge.from_node.as_str())
            .or_default()
            .push(edge.to_node.as_str());
        incoming
            .entry(edge.to_node.as_str())
            .or_default()
            .push(edge.from_node.as_str());
    }

    // Cycle detection: iteratively peel nodes with in-degree 0 or out-degree 0 so only
    // exact cycle participants remain.
    let mut in_deg: BTreeMap<&str, usize> = node_map.keys().map(|&id| (id, 0)).collect();
    let mut out_deg: BTreeMap<&str, usize> = node_map.keys().map(|&id| (id, 0)).collect();
    for (&u, targets) in &outgoing {
        if let Some(d) = out_deg.get_mut(u) {
            *d += targets.len();
        }
        for &v in targets {
            if let Some(d) = in_deg.get_mut(v) {
                *d += 1;
            }
        }
    }

    let mut alive: BTreeSet<&str> = node_map.keys().copied().collect();
    let mut queue: VecDeque<&str> = alive
        .iter()
        .copied()
        .filter(|id| in_deg[id] == 0 || out_deg[id] == 0)
        .collect();

    while let Some(u) = queue.pop_front() {
        if !alive.remove(u) {
            continue;
        }
        if let Some(targets) = outgoing.get(u) {
            for &v in targets {
                if alive.contains(v) {
                    let d = in_deg.get_mut(v).expect("node in map");
                    *d = d.saturating_sub(1);
                    if *d == 0 {
                        queue.push_back(v);
                    }
                }
            }
        }
        if let Some(sources) = incoming.get(u) {
            for &p in sources {
                if alive.contains(p) {
                    let d = out_deg.get_mut(p).expect("node in map");
                    *d = d.saturating_sub(1);
                    if *d == 0 {
                        queue.push_back(p);
                    }
                }
            }
        }
    }

    for cycle_node in alive {
        errors.push(AudioGraphError {
            node_id: Some(cycle_node.to_owned()),
            message: format!("cycle detected involving node '{cycle_node}'"),
        });
    }

    errors
}

fn validate_node_fields<'a>(
    node: &'a AudioGraphNode,
    declared_params: &BTreeMap<&str, (f32, f32)>,
    output_nodes: &mut Vec<&'a str>,
    errors: &mut Vec<AudioGraphError>,
) {
    let push_err = |errors: &mut Vec<AudioGraphError>, msg: String| {
        errors.push(AudioGraphError {
            node_id: Some(node.id.clone()),
            message: msg,
        });
    };

    match &node.kind {
        AudioGraphNodeKind::Oscillator {
            frequency_hz, gain, ..
        } => {
            if !frequency_hz.is_finite() || *frequency_hz <= 0.0 || *frequency_hz > 24_000.0 {
                push_err(
                    errors,
                    format!("oscillator frequency_hz ({frequency_hz}) must be in (0, 24000]"),
                );
            }
            if !gain.is_finite() || *gain < 0.0 {
                push_err(
                    errors,
                    format!("oscillator gain ({gain}) must be finite >= 0"),
                );
            }
        }
        AudioGraphNodeKind::Noise { gain, .. } => {
            if !gain.is_finite() || *gain < 0.0 {
                push_err(errors, format!("noise gain ({gain}) must be finite >= 0"));
            }
        }
        AudioGraphNodeKind::ClipPlayer { gain, pitch, .. } => {
            if !gain.is_finite() || *gain < 0.0 {
                push_err(
                    errors,
                    format!("clip_player gain ({gain}) must be finite >= 0"),
                );
            }
            if !pitch.is_finite() || *pitch <= 0.0 {
                push_err(
                    errors,
                    format!("clip_player pitch ({pitch}) must be finite > 0"),
                );
            }
        }
        AudioGraphNodeKind::Parameter { name } => {
            let trimmed = name.trim();
            if trimmed.is_empty() || !declared_params.contains_key(trimmed) {
                push_err(
                    errors,
                    format!("parameter node references undeclared parameter '{name}'"),
                );
            }
        }
        AudioGraphNodeKind::Randomizer { min, max, .. } => {
            if !min.is_finite() || !max.is_finite() || min > max {
                push_err(
                    errors,
                    format!("randomizer range [{min}..={max}] must be finite with min <= max"),
                );
            }
        }
        AudioGraphNodeKind::Math { a, b, .. } => {
            if !a.is_finite() || !b.is_finite() {
                push_err(
                    errors,
                    "math node inline operands must be finite".to_owned(),
                );
            }
        }
        AudioGraphNodeKind::Gain { gain } => {
            if !gain.is_finite() || *gain < 0.0 {
                push_err(errors, format!("gain ({gain}) must be finite >= 0"));
            }
        }
        AudioGraphNodeKind::Mixer { gain_a, gain_b } => {
            if !gain_a.is_finite() || *gain_a < 0.0 || !gain_b.is_finite() || *gain_b < 0.0 {
                push_err(errors, "mixer gains must be finite >= 0".to_owned());
            }
        }
        AudioGraphNodeKind::LowPass { cutoff_hz, q }
        | AudioGraphNodeKind::HighPass { cutoff_hz, q } => {
            if !cutoff_hz.is_finite() || !(20.0..=20_000.0).contains(cutoff_hz) {
                push_err(
                    errors,
                    format!("filter cutoff_hz ({cutoff_hz}) must be in [20..=20000]"),
                );
            }
            if !q.is_finite() || *q <= 0.0 || *q > 24.0 {
                push_err(errors, format!("filter q ({q}) must be in (0, 24]"));
            }
        }
        AudioGraphNodeKind::Delay {
            delay_ms,
            feedback,
            mix,
        } => {
            if !delay_ms.is_finite() || *delay_ms <= 0.0 || *delay_ms > 5_000.0 {
                push_err(
                    errors,
                    format!("delay_ms ({delay_ms}) must be in (0, 5000]"),
                );
            }
            if !feedback.is_finite() || !(0.0..=0.98).contains(feedback) {
                push_err(
                    errors,
                    format!("delay feedback ({feedback}) must be in [0..=0.98]"),
                );
            }
            if !mix.is_finite() || !(0.0..=1.0).contains(mix) {
                push_err(errors, format!("delay mix ({mix}) must be in [0..=1]"));
            }
        }
        AudioGraphNodeKind::Reverb {
            room_size,
            damping,
            mix,
        } => {
            if !room_size.is_finite() || !(0.0..=1.0).contains(room_size) {
                push_err(
                    errors,
                    format!("reverb room_size ({room_size}) must be in [0..=1]"),
                );
            }
            if !damping.is_finite() || !(0.0..=1.0).contains(damping) {
                push_err(
                    errors,
                    format!("reverb damping ({damping}) must be in [0..=1]"),
                );
            }
            if !mix.is_finite() || !(0.0..=1.0).contains(mix) {
                push_err(errors, format!("reverb mix ({mix}) must be in [0..=1]"));
            }
        }
        AudioGraphNodeKind::Output { .. } => {
            output_nodes.push(node.id.as_str());
        }
    }
}

/// Handle to a compiled [`AudioGraphSpec`] instantiated inside a [`FirewheelContext`].
#[derive(Debug, Clone)]
pub struct CompiledAudioGraph {
    /// Destination mixer bus specified by the graph's `Output` node.
    pub output_bus: AudioBus,
    /// All Firewheel [`NodeID`]s allocated for this graph instance (for cleanup on stop).
    pub node_ids: Vec<NodeID>,
    /// Mapping from parameter name to Firewheel [`NodeID`]s of `Parameter` nodes.
    pub param_nodes: BTreeMap<String, Vec<NodeID>>,
    /// Parameter `[min, max]` ranges declared by the graph.
    pub param_ranges: BTreeMap<String, (f32, f32)>,
}

impl CompiledAudioGraph {
    /// Queues a real-time parameter update to every matching Firewheel `Parameter` node.
    pub fn set_param(&self, cx: &mut FirewheelContext, name: &str, value: f32) -> bool {
        if !value.is_finite() {
            return false;
        }
        let Some(nodes) = self.param_nodes.get(name) else {
            return false;
        };
        let clamped = self
            .param_ranges
            .get(name)
            .map_or(value, |&(min, max)| value.clamp(min, max));
        for &node_id in nodes {
            cx.queue_event_for(node_id, encode_param_event(clamped));
        }
        !nodes.is_empty()
    }
}

/// Compiles and instantiates `spec` directly into `cx`, routing the `Output` node into `target_node`.
pub fn compile_audio_graph(
    cx: &mut FirewheelContext,
    spec: &AudioGraphSpec,
    target_node: NodeID,
    clips: &BTreeMap<AssetUuid, Arc<DecodedClip>>,
    initial_params: &BTreeMap<String, f32>,
) -> Result<CompiledAudioGraph, Vec<AudioGraphError>> {
    let errors = validate_audio_graph(spec);
    if !errors.is_empty() {
        return Err(errors);
    }

    let mut param_defaults: BTreeMap<String, (f32, f32, f32)> = BTreeMap::new();
    let mut param_ranges: BTreeMap<String, (f32, f32)> = BTreeMap::new();
    for param in &spec.parameters {
        let initial = initial_params
            .get(&param.name)
            .copied()
            .filter(|v| v.is_finite())
            .unwrap_or(param.default_value)
            .clamp(param.min, param.max);
        param_defaults.insert(param.name.clone(), (initial, param.min, param.max));
        param_ranges.insert(param.name.clone(), (param.min, param.max));
    }

    let mut fw_nodes: BTreeMap<String, NodeID> = BTreeMap::new();
    let mut node_kinds: BTreeMap<String, &AudioGraphNodeKind> = BTreeMap::new();
    let mut node_ids: Vec<NodeID> = Vec::new();
    let mut param_nodes: BTreeMap<String, Vec<NodeID>> = BTreeMap::new();
    let mut output_node_id = String::new();
    let mut output_bus = AudioBus::Sfx;

    let add_err = |node_id: &str, err: NodeError| -> Vec<AudioGraphError> {
        vec![AudioGraphError {
            node_id: Some(node_id.to_owned()),
            message: format!("failed to add Firewheel node: {err}"),
        }]
    };

    for node in &spec.nodes {
        node_kinds.insert(node.id.clone(), &node.kind);
        match &node.kind {
            AudioGraphNodeKind::Oscillator {
                waveform,
                frequency_hz,
                gain,
            } => {
                let id = cx
                    .add_node(
                        OscillatorNode {
                            waveform: *waveform,
                            frequency_hz: *frequency_hz,
                            gain: *gain,
                        },
                        None,
                    )
                    .map_err(|e| add_err(&node.id, e))?;
                fw_nodes.insert(node.id.clone(), id);
                node_ids.push(id);
            }
            AudioGraphNodeKind::Noise { gain, seed } => {
                let id = cx
                    .add_node(
                        NoiseNode {
                            gain: *gain,
                            seed: *seed,
                        },
                        None,
                    )
                    .map_err(|e| add_err(&node.id, e))?;
                fw_nodes.insert(node.id.clone(), id);
                node_ids.push(id);
            }
            AudioGraphNodeKind::ClipPlayer {
                clip,
                gain,
                pitch,
                looping,
            } => {
                let decoded = clip.and_then(|uuid| clips.get(&uuid).cloned());
                let id = cx
                    .add_node(
                        ClipPlayerNode {
                            clip: decoded,
                            gain: *gain,
                            pitch: *pitch,
                            looping: *looping,
                            finished: None,
                        },
                        None,
                    )
                    .map_err(|e| add_err(&node.id, e))?;
                fw_nodes.insert(node.id.clone(), id);
                node_ids.push(id);
            }
            AudioGraphNodeKind::Parameter { name } => {
                let (initial, min, max) = param_defaults.get(name.trim()).copied().unwrap_or((
                    0.0,
                    f32::NEG_INFINITY,
                    f32::INFINITY,
                ));
                let id = cx
                    .add_node(ParameterNode { initial, min, max }, None)
                    .map_err(|e| add_err(&node.id, e))?;
                fw_nodes.insert(node.id.clone(), id);
                node_ids.push(id);
                param_nodes
                    .entry(name.trim().to_owned())
                    .or_default()
                    .push(id);
            }
            AudioGraphNodeKind::Randomizer { min, max, seed } => {
                let id = cx
                    .add_node(
                        RandomizerNode {
                            min: *min,
                            max: *max,
                            seed: *seed,
                        },
                        None,
                    )
                    .map_err(|e| add_err(&node.id, e))?;
                fw_nodes.insert(node.id.clone(), id);
                node_ids.push(id);
            }
            AudioGraphNodeKind::Math { op, a, b } => {
                let id = cx
                    .add_node(
                        MathNode {
                            op: *op,
                            a: *a,
                            b: *b,
                        },
                        None,
                    )
                    .map_err(|e| add_err(&node.id, e))?;
                fw_nodes.insert(node.id.clone(), id);
                node_ids.push(id);
            }
            AudioGraphNodeKind::Gain { gain } => {
                let id = cx
                    .add_node(GainNode { gain: *gain }, None)
                    .map_err(|e| add_err(&node.id, e))?;
                fw_nodes.insert(node.id.clone(), id);
                node_ids.push(id);
            }
            AudioGraphNodeKind::Mixer { gain_a, gain_b } => {
                let id = cx
                    .add_node(
                        MixerNode {
                            gain_a: *gain_a,
                            gain_b: *gain_b,
                        },
                        None,
                    )
                    .map_err(|e| add_err(&node.id, e))?;
                fw_nodes.insert(node.id.clone(), id);
                node_ids.push(id);
            }
            AudioGraphNodeKind::LowPass { cutoff_hz, q } => {
                let id = cx
                    .add_node(
                        BiquadFilterNode {
                            mode: BiquadMode::LowPass,
                            cutoff_hz: *cutoff_hz,
                            q: *q,
                        },
                        None,
                    )
                    .map_err(|e| add_err(&node.id, e))?;
                fw_nodes.insert(node.id.clone(), id);
                node_ids.push(id);
            }
            AudioGraphNodeKind::HighPass { cutoff_hz, q } => {
                let id = cx
                    .add_node(
                        BiquadFilterNode {
                            mode: BiquadMode::HighPass,
                            cutoff_hz: *cutoff_hz,
                            q: *q,
                        },
                        None,
                    )
                    .map_err(|e| add_err(&node.id, e))?;
                fw_nodes.insert(node.id.clone(), id);
                node_ids.push(id);
            }
            AudioGraphNodeKind::Delay {
                delay_ms,
                feedback,
                mix,
            } => {
                let id = cx
                    .add_node(
                        DelayNode {
                            delay_ms: *delay_ms,
                            feedback: *feedback,
                            mix: *mix,
                        },
                        None,
                    )
                    .map_err(|e| add_err(&node.id, e))?;
                fw_nodes.insert(node.id.clone(), id);
                node_ids.push(id);
            }
            AudioGraphNodeKind::Reverb {
                room_size,
                damping,
                mix,
            } => {
                let id = cx
                    .add_node(
                        ReverbNode {
                            room_size: *room_size,
                            damping: *damping,
                            mix: *mix,
                        },
                        None,
                    )
                    .map_err(|e| add_err(&node.id, e))?;
                fw_nodes.insert(node.id.clone(), id);
                node_ids.push(id);
            }
            AudioGraphNodeKind::Output { bus } => {
                output_node_id = node.id.clone();
                output_bus = *bus;
            }
        }
    }

    for edge in &spec.edges {
        let Some(&src_id) = fw_nodes.get(&edge.from_node) else {
            continue;
        };
        let to_kind = node_kinds[&edge.to_node];
        if edge.to_node == output_node_id {
            if let Err(err) = cx.connect(src_id, target_node, &[(0, 0), (1, 1)], true) {
                for id in node_ids {
                    let _ = cx.remove_node(id);
                }
                return Err(vec![AudioGraphError {
                    node_id: Some(edge.to_node.clone()),
                    message: format!("failed to connect Firewheel output edge: {err}"),
                }]);
            }
            continue;
        }
        let Some(&dst_id) = fw_nodes.get(&edge.to_node) else {
            continue;
        };
        let Some((dst_ch, pin_kind)) = input_channel_offset(to_kind, &edge.to_pin) else {
            continue;
        };
        let ports: &[(u32, u32)] = match pin_kind {
            AudioPinKind::Audio => &[(0, dst_ch), (1, dst_ch + 1)],
            AudioPinKind::Control => &[(0, dst_ch)],
        };
        if let Err(err) = cx.connect(src_id, dst_id, ports, true) {
            for id in node_ids {
                let _ = cx.remove_node(id);
            }
            return Err(vec![AudioGraphError {
                node_id: Some(edge.to_node.clone()),
                message: format!("failed to connect Firewheel edge '{}': {err}", edge.id),
            }]);
        }
    }

    Ok(CompiledAudioGraph {
        output_bus,
        node_ids,
        param_nodes,
        param_ranges,
    })
}

fn input_channel_offset(kind: &AudioGraphNodeKind, pin: &str) -> Option<(u32, AudioPinKind)> {
    match (kind, pin) {
        (AudioGraphNodeKind::Oscillator { .. }, "freq") => Some((0, AudioPinKind::Control)),
        (AudioGraphNodeKind::Oscillator { .. }, "gain") => Some((1, AudioPinKind::Control)),
        (AudioGraphNodeKind::Noise { .. }, "gain") => Some((0, AudioPinKind::Control)),
        (AudioGraphNodeKind::ClipPlayer { .. }, "gain") => Some((0, AudioPinKind::Control)),
        (AudioGraphNodeKind::ClipPlayer { .. }, "pitch") => Some((1, AudioPinKind::Control)),
        (AudioGraphNodeKind::Math { .. }, "a") => Some((0, AudioPinKind::Control)),
        (AudioGraphNodeKind::Math { .. }, "b") => Some((1, AudioPinKind::Control)),
        (AudioGraphNodeKind::Gain { .. }, "in") => Some((0, AudioPinKind::Audio)),
        (AudioGraphNodeKind::Gain { .. }, "gain") => Some((2, AudioPinKind::Control)),
        (AudioGraphNodeKind::Mixer { .. }, "in_a") => Some((0, AudioPinKind::Audio)),
        (AudioGraphNodeKind::Mixer { .. }, "in_b") => Some((2, AudioPinKind::Audio)),
        (AudioGraphNodeKind::LowPass { .. } | AudioGraphNodeKind::HighPass { .. }, "in") => {
            Some((0, AudioPinKind::Audio))
        }
        (AudioGraphNodeKind::LowPass { .. } | AudioGraphNodeKind::HighPass { .. }, "cutoff") => {
            Some((2, AudioPinKind::Control))
        }
        (AudioGraphNodeKind::Delay { .. } | AudioGraphNodeKind::Reverb { .. }, "in") => {
            Some((0, AudioPinKind::Audio))
        }
        (AudioGraphNodeKind::Delay { .. } | AudioGraphNodeKind::Reverb { .. }, "mix") => {
            Some((2, AudioPinKind::Control))
        }
        (AudioGraphNodeKind::Output { .. }, "in") => Some((0, AudioPinKind::Audio)),
        _ => None,
    }
}

/// Live headless Firewheel session for deterministic buffer rendering and real-time modulation.
pub struct HeadlessAudioGraphSession {
    // Fields drop in declaration order. Dropping the context first would block
    // the editor's preview request waiting for this processor to be returned.
    processor: FirewheelProcessor,
    cx: FirewheelContext,
    compiled: CompiledAudioGraph,
    sample_rate: u32,
    rendered_frames: u64,
}

impl HeadlessAudioGraphSession {
    /// Compiles `spec` onto a headless [`FirewheelContext`] and activates its [`FirewheelProcessor`].
    pub fn new(
        spec: &AudioGraphSpec,
        parameters: &BTreeMap<String, f32>,
        clips: &BTreeMap<AssetUuid, Arc<DecodedClip>>,
        sample_rate: u32,
    ) -> Result<Self, Vec<AudioGraphError>> {
        let sample_rate = sample_rate.max(8_000);
        let mut cx = FirewheelContext::new(FirewheelConfig {
            num_graph_inputs: ChannelCount::ZERO,
            num_graph_outputs: ChannelCount::STEREO,
            ..Default::default()
        });
        let out_id = cx.graph_out_node_id();
        let compiled = compile_audio_graph(&mut cx, spec, out_id, clips, parameters)?;
        let processor = cx
            .activate(ActivateInfo {
                sample_rate: NonZeroU32::new(sample_rate).expect("non-zero sample rate"),
                max_block_frames: NonZeroU32::new(DEFAULT_BLOCK_FRAMES as u32)
                    .expect("non-zero block frames"),
                num_stream_in_channels: 0,
                num_stream_out_channels: 2,
                input_to_output_latency_seconds: 0.0,
            })
            .map_err(|err| {
                vec![AudioGraphError {
                    node_id: None,
                    message: format!("failed to activate headless Firewheel processor: {err}"),
                }]
            })?;
        let _ = cx.update();
        Ok(Self {
            cx,
            processor,
            compiled,
            sample_rate,
            rendered_frames: 0,
        })
    }

    /// Modulates a graph parameter in real time on the active Firewheel graph.
    pub fn set_param(&mut self, name: &str, value: f32) -> bool {
        let updated = self.compiled.set_param(&mut self.cx, name, value);
        if updated {
            let _ = self.cx.update();
        }
        updated
    }

    /// Renders `frames` stereo frames deterministically through Firewheel's processor.
    pub fn render_frames(&mut self, frames: usize) -> Vec<[f32; 2]> {
        let _ = self.cx.update();
        let mut out = Vec::with_capacity(frames);
        let mut remaining = frames;
        let mut interleaved = vec![0.0f32; DEFAULT_BLOCK_FRAMES * 2];

        while remaining > 0 {
            let chunk = remaining.min(DEFAULT_BLOCK_FRAMES);
            let slice = &mut interleaved[..chunk * 2];
            slice.fill(0.0);

            let input_adapter =
                InterleavedSlice::new(&[], 0, chunk).expect("empty 0-channel input slice is valid");
            let mut output_adapter = InterleavedSlice::new_mut(slice, 2, chunk)
                .expect("stereo output slice matches frame count");

            self.processor.process(
                &input_adapter,
                &mut output_adapter,
                BackendProcessInfo {
                    frames: chunk,
                    process_timestamp: None,
                    duration_since_stream_start: Duration::from_secs_f64(
                        self.rendered_frames as f64 / f64::from(self.sample_rate),
                    ),
                    input_stream_status: StreamStatus::empty(),
                    output_stream_status: StreamStatus::empty(),
                    dropped_frames: 0,
                    process_to_playback_delay: None,
                },
            );

            for pair in slice.chunks_exact(2) {
                out.push([pair[0], pair[1]]);
            }
            self.rendered_frames += chunk as u64;
            remaining -= chunk;
        }
        out
    }
}

/// Deterministically renders a stereo buffer for `spec` on Firewheel without requiring audio hardware.
pub fn render_graph_buffer(
    spec: &AudioGraphSpec,
    parameters: &BTreeMap<String, f32>,
    sample_rate: u32,
    frames: usize,
) -> Result<Vec<[f32; 2]>, Vec<AudioGraphError>> {
    render_graph_buffer_with_clips(spec, parameters, &BTreeMap::new(), sample_rate, frames)
}

/// Deterministically renders a stereo buffer for `spec` with optional pre-decoded `ClipPlayer` clips.
pub fn render_graph_buffer_with_clips(
    spec: &AudioGraphSpec,
    parameters: &BTreeMap<String, f32>,
    clips: &BTreeMap<AssetUuid, Arc<DecodedClip>>,
    sample_rate: u32,
    frames: usize,
) -> Result<Vec<[f32; 2]>, Vec<AudioGraphError>> {
    let mut session = HeadlessAudioGraphSession::new(spec, parameters, clips, sample_rate)?;
    Ok(session.render_frames(frames))
}

/// Renders a headless Firewheel DSP preview waveform and loudness meters for BRP `engine.audio_graph.preview`.
#[must_use]
pub fn render_graph_preview(
    spec: &AudioGraphSpec,
    parameters: &BTreeMap<String, f32>,
    clips: &BTreeMap<AssetUuid, Arc<DecodedClip>>,
    duration_secs: Option<f32>,
) -> AudioGraphPreviewResult {
    let duration = duration_secs
        .filter(|d| d.is_finite())
        .unwrap_or(0.5)
        .clamp(0.05, 3.0);
    let frames =
        ((duration * PREVIEW_SAMPLE_RATE as f32).round() as usize).max(PREVIEW_WAVEFORM_BARS);

    match render_graph_buffer_with_clips(spec, parameters, clips, PREVIEW_SAMPLE_RATE, frames) {
        Ok(buffer) => {
            let mut peak_l = 0.0f32;
            let mut peak_r = 0.0f32;
            let mut sum_sq = 0.0f64;

            for &[l, r] in &buffer {
                let lf = if l.is_finite() { l } else { 0.0 };
                let rf = if r.is_finite() { r } else { 0.0 };
                peak_l = peak_l.max(lf.abs());
                peak_r = peak_r.max(rf.abs());
                sum_sq += f64::from(lf) * f64::from(lf) + f64::from(rf) * f64::from(rf);
            }

            let rms = if buffer.is_empty() {
                0.0
            } else {
                (sum_sq / (2.0 * buffer.len() as f64)).sqrt() as f32
            };

            let mut waveform = Vec::with_capacity(PREVIEW_WAVEFORM_BARS);
            for bar in 0..PREVIEW_WAVEFORM_BARS {
                let start = bar * buffer.len() / PREVIEW_WAVEFORM_BARS;
                let end = ((bar + 1) * buffer.len() / PREVIEW_WAVEFORM_BARS).max(start + 1);
                let mut best = 0.0f32;
                for &[l, r] in &buffer[start..end.min(buffer.len())] {
                    let mono = 0.5 * (l + r);
                    if mono.abs() > best.abs() {
                        best = mono;
                    }
                }
                waveform.push(best.clamp(-1.0, 1.0));
            }

            AudioGraphPreviewResult {
                ok: true,
                peak_l,
                peak_r,
                rms,
                waveform,
                errors: Vec::new(),
            }
        }
        Err(errors) => AudioGraphPreviewResult {
            ok: false,
            peak_l: 0.0,
            peak_r: 0.0,
            rms: 0.0,
            waveform: Vec::new(),
            errors,
        },
    }
}

// ============================================================================
// Event encoding helpers (allocation-free CustomBytes events for Firewheel)
// ============================================================================

pub(crate) fn encode_param_event(value: f32) -> NodeEventType {
    let mut bytes = [0u8; 36];
    bytes[0..4].copy_from_slice(&PARAM_EVENT_TAG.to_le_bytes());
    bytes[4..8].copy_from_slice(&value.to_le_bytes());
    NodeEventType::CustomBytes(bytes)
}

fn decode_param_event(event: &NodeEventType) -> Option<f32> {
    let NodeEventType::CustomBytes(bytes) = event else {
        return None;
    };
    let tag = u32::from_le_bytes(bytes[0..4].try_into().ok()?);
    if tag != PARAM_EVENT_TAG {
        return None;
    }
    Some(f32::from_le_bytes(bytes[4..8].try_into().ok()?))
}

pub(crate) fn encode_reverb_event(room_size: f32, damping: f32, mix: f32) -> NodeEventType {
    let mut bytes = [0u8; 36];
    bytes[0..4].copy_from_slice(&REVERB_EVENT_TAG.to_le_bytes());
    bytes[4..8].copy_from_slice(&room_size.to_le_bytes());
    bytes[8..12].copy_from_slice(&damping.to_le_bytes());
    bytes[12..16].copy_from_slice(&mix.to_le_bytes());
    NodeEventType::CustomBytes(bytes)
}

pub(crate) fn decode_reverb_event(event: &NodeEventType) -> Option<(f32, f32, f32)> {
    let NodeEventType::CustomBytes(bytes) = event else {
        return None;
    };
    let tag = u32::from_le_bytes(bytes[0..4].try_into().ok()?);
    if tag != REVERB_EVENT_TAG {
        return None;
    }
    Some((
        f32::from_le_bytes(bytes[4..8].try_into().ok()?),
        f32::from_le_bytes(bytes[8..12].try_into().ok()?),
        f32::from_le_bytes(bytes[12..16].try_into().ok()?),
    ))
}

#[inline]
fn is_in_connected(info: &ProcInfo, ch: usize) -> bool {
    ch < 64 && (info.in_connected_mask.0 & (1u64 << ch)) != 0
}

// ============================================================================
// Firewheel Custom DSP AudioNodes
// ============================================================================

struct OscillatorNode {
    waveform: OscillatorWaveform,
    frequency_hz: f32,
    gain: f32,
}

impl AudioNode for OscillatorNode {
    type Configuration = EmptyConfig;

    fn info(&self, _: &Self::Configuration) -> Result<AudioNodeInfo, NodeError> {
        Ok(AudioNodeInfo::new()
            .debug_name("bevy9_oscillator")
            .channel_config(ChannelConfig::new(2, 2)))
    }

    fn construct_processor(
        &self,
        _: &Self::Configuration,
        _: ConstructProcessorContext,
    ) -> Result<impl AudioNodeProcessor, NodeError> {
        Ok(OscillatorProcessor {
            waveform: self.waveform,
            frequency_hz: self.frequency_hz,
            gain: self.gain,
            phase: 0.0,
        })
    }
}

struct OscillatorProcessor {
    waveform: OscillatorWaveform,
    frequency_hz: f32,
    gain: f32,
    phase: f32,
}

impl AudioNodeProcessor for OscillatorProcessor {
    fn process(
        &mut self,
        info: &ProcInfo,
        buffers: ProcBuffers<'_, '_>,
        _: &mut ProcExtra,
    ) -> ProcessStatus {
        let sr = info.sample_rate.get() as f32;
        let freq_conn = is_in_connected(info, 0) && !buffers.inputs.is_empty();
        let gain_conn = is_in_connected(info, 1) && buffers.inputs.len() > 1;
        let (out_l, rest) = buffers.outputs.split_at_mut(1);
        let out_l = &mut out_l[0];
        let out_r = &mut rest[0];

        for i in 0..info.frames {
            let freq = if freq_conn {
                buffers.inputs[0][i]
            } else {
                self.frequency_hz
            }
            .clamp(1.0, sr * 0.48);
            let gain = if gain_conn {
                buffers.inputs[1][i]
            } else {
                self.gain
            }
            .clamp(0.0, 8.0);

            let raw = match self.waveform {
                OscillatorWaveform::Sine => ops::sin(self.phase * 2.0 * PI),
                OscillatorWaveform::Saw => 2.0 * self.phase - 1.0,
                OscillatorWaveform::Square => {
                    if self.phase < 0.5 {
                        1.0
                    } else {
                        -1.0
                    }
                }
                OscillatorWaveform::Triangle => 1.0 - 4.0 * (self.phase - 0.5).abs(),
            };
            let sample = raw * gain;
            out_l[i] = sample;
            out_r[i] = sample;

            self.phase = (self.phase + freq / sr).fract();
            if self.phase < 0.0 {
                self.phase += 1.0;
            }
        }
        ProcessStatus::OutputsModified
    }
}

struct NoiseNode {
    gain: f32,
    seed: u32,
}

impl AudioNode for NoiseNode {
    type Configuration = EmptyConfig;

    fn info(&self, _: &Self::Configuration) -> Result<AudioNodeInfo, NodeError> {
        Ok(AudioNodeInfo::new()
            .debug_name("bevy9_noise")
            .channel_config(ChannelConfig::new(1, 2)))
    }

    fn construct_processor(
        &self,
        _: &Self::Configuration,
        _: ConstructProcessorContext,
    ) -> Result<impl AudioNodeProcessor, NodeError> {
        let base = u64::from(self.seed) | 0x9E37_79B9_0000_0001;
        Ok(NoiseProcessor {
            gain: self.gain,
            state_l: base,
            state_r: base ^ 0xA5A5_5A5A_1234_5678,
        })
    }
}

struct NoiseProcessor {
    gain: f32,
    state_l: u64,
    state_r: u64,
}

#[inline]
fn next_noise(state: &mut u64) -> f32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    ((x >> 40) as f32 / 8_388_608.0) - 1.0
}

impl AudioNodeProcessor for NoiseProcessor {
    fn process(
        &mut self,
        info: &ProcInfo,
        buffers: ProcBuffers<'_, '_>,
        _: &mut ProcExtra,
    ) -> ProcessStatus {
        let gain_conn = is_in_connected(info, 0) && !buffers.inputs.is_empty();
        let (out_l, rest) = buffers.outputs.split_at_mut(1);
        let out_l = &mut out_l[0];
        let out_r = &mut rest[0];

        for i in 0..info.frames {
            let gain = if gain_conn {
                buffers.inputs[0][i]
            } else {
                self.gain
            }
            .clamp(0.0, 8.0);
            out_l[i] = next_noise(&mut self.state_l) * gain;
            out_r[i] = next_noise(&mut self.state_r) * gain;
        }
        ProcessStatus::OutputsModified
    }
}

pub(crate) struct ClipPlayerNode {
    pub(crate) clip: Option<Arc<DecodedClip>>,
    pub(crate) gain: f32,
    pub(crate) pitch: f32,
    pub(crate) looping: bool,
    pub(crate) finished: Option<Arc<AtomicBool>>,
}

impl AudioNode for ClipPlayerNode {
    type Configuration = EmptyConfig;

    fn info(&self, _: &Self::Configuration) -> Result<AudioNodeInfo, NodeError> {
        Ok(AudioNodeInfo::new()
            .debug_name("bevy9_clip_player")
            .channel_config(ChannelConfig::new(2, 2)))
    }

    fn construct_processor(
        &self,
        _: &Self::Configuration,
        _: ConstructProcessorContext,
    ) -> Result<impl AudioNodeProcessor, NodeError> {
        Ok(ClipPlayerProcessor {
            clip: self.clip.clone(),
            gain: self.gain,
            pitch: self.pitch,
            looping: self.looping,
            position: 0.0,
            finished: self.finished.clone(),
        })
    }
}

struct ClipPlayerProcessor {
    clip: Option<Arc<DecodedClip>>,
    gain: f32,
    pitch: f32,
    looping: bool,
    position: f64,
    finished: Option<Arc<AtomicBool>>,
}

impl AudioNodeProcessor for ClipPlayerProcessor {
    fn process(
        &mut self,
        info: &ProcInfo,
        buffers: ProcBuffers<'_, '_>,
        _: &mut ProcExtra,
    ) -> ProcessStatus {
        let (out_l, rest) = buffers.outputs.split_at_mut(1);
        let out_l = &mut out_l[0];
        let out_r = &mut rest[0];

        let Some(clip) = &self.clip else {
            out_l[..info.frames].fill(0.0);
            out_r[..info.frames].fill(0.0);
            if let Some(flag) = &self.finished {
                flag.store(true, Ordering::Relaxed);
            }
            return ProcessStatus::ClearAllOutputs;
        };

        if clip.frames.is_empty() {
            out_l[..info.frames].fill(0.0);
            out_r[..info.frames].fill(0.0);
            if let Some(flag) = &self.finished {
                flag.store(true, Ordering::Relaxed);
            }
            return ProcessStatus::ClearAllOutputs;
        }

        let gain_conn = is_in_connected(info, 0) && !buffers.inputs.is_empty();
        let pitch_conn = is_in_connected(info, 1) && buffers.inputs.len() > 1;
        let len = clip.frames.len() as f64;
        let rate_ratio = f64::from(clip.sample_rate) / f64::from(info.sample_rate.get());

        for i in 0..info.frames {
            let gain = if gain_conn {
                buffers.inputs[0][i]
            } else {
                self.gain
            }
            .clamp(0.0, 8.0);
            let pitch = f64::from(
                if pitch_conn {
                    buffers.inputs[1][i]
                } else {
                    self.pitch
                }
                .clamp(0.0625, 8.0),
            );

            if self.position >= len {
                if self.looping {
                    self.position %= len;
                } else {
                    out_l[i] = 0.0;
                    out_r[i] = 0.0;
                    if let Some(flag) = &self.finished {
                        flag.store(true, Ordering::Relaxed);
                    }
                    continue;
                }
            }

            let idx0 = (self.position as usize).min(clip.frames.len() - 1);
            let idx1 = if idx0 + 1 < clip.frames.len() {
                idx0 + 1
            } else if self.looping {
                0
            } else {
                idx0
            };
            let frac = (self.position - idx0 as f64) as f32;
            let f0 = clip.frames[idx0];
            let f1 = clip.frames[idx1];
            out_l[i] = (f0[0] + (f1[0] - f0[0]) * frac) * gain;
            out_r[i] = (f0[1] + (f1[1] - f0[1]) * frac) * gain;

            self.position += pitch * rate_ratio;
        }

        ProcessStatus::OutputsModified
    }
}

struct ParameterNode {
    initial: f32,
    min: f32,
    max: f32,
}

impl AudioNode for ParameterNode {
    type Configuration = EmptyConfig;

    fn info(&self, _: &Self::Configuration) -> Result<AudioNodeInfo, NodeError> {
        Ok(AudioNodeInfo::new()
            .debug_name("bevy9_parameter")
            .channel_config(ChannelConfig::new(0, 1)))
    }

    fn construct_processor(
        &self,
        _: &Self::Configuration,
        _: ConstructProcessorContext,
    ) -> Result<impl AudioNodeProcessor, NodeError> {
        Ok(ParameterProcessor {
            value: self.initial.clamp(self.min, self.max),
            min: self.min,
            max: self.max,
        })
    }
}

struct ParameterProcessor {
    value: f32,
    min: f32,
    max: f32,
}

impl AudioNodeProcessor for ParameterProcessor {
    fn events(&mut self, _: &ProcInfo, events: &mut ProcEvents<'_>, _: &mut ProcExtra) {
        for event in events.drain() {
            if let Some(val) = decode_param_event(&event)
                && val.is_finite()
            {
                self.value = val.clamp(self.min, self.max);
            }
        }
    }

    fn process(
        &mut self,
        info: &ProcInfo,
        buffers: ProcBuffers<'_, '_>,
        _: &mut ProcExtra,
    ) -> ProcessStatus {
        buffers.outputs[0][..info.frames].fill(self.value);
        ProcessStatus::OutputsModified
    }
}

struct RandomizerNode {
    min: f32,
    max: f32,
    seed: u32,
}

impl AudioNode for RandomizerNode {
    type Configuration = EmptyConfig;

    fn info(&self, _: &Self::Configuration) -> Result<AudioNodeInfo, NodeError> {
        Ok(AudioNodeInfo::new()
            .debug_name("bevy9_randomizer")
            .channel_config(ChannelConfig::new(0, 1)))
    }

    fn construct_processor(
        &self,
        _: &Self::Configuration,
        _: ConstructProcessorContext,
    ) -> Result<impl AudioNodeProcessor, NodeError> {
        // SplitMix64 hash for deterministic [0, 1] float from seed.
        let mut z = u64::from(self.seed).wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        let unit = ((z >> 40) as f32) / 16_777_215.0;
        let value = self.min + (self.max - self.min) * unit;
        Ok(RandomizerProcessor { value })
    }
}

struct RandomizerProcessor {
    value: f32,
}

impl AudioNodeProcessor for RandomizerProcessor {
    fn process(
        &mut self,
        info: &ProcInfo,
        buffers: ProcBuffers<'_, '_>,
        _: &mut ProcExtra,
    ) -> ProcessStatus {
        buffers.outputs[0][..info.frames].fill(self.value);
        ProcessStatus::OutputsModified
    }
}

struct MathNode {
    op: AudioMathOp,
    a: f32,
    b: f32,
}

impl AudioNode for MathNode {
    type Configuration = EmptyConfig;

    fn info(&self, _: &Self::Configuration) -> Result<AudioNodeInfo, NodeError> {
        Ok(AudioNodeInfo::new()
            .debug_name("bevy9_math")
            .channel_config(ChannelConfig::new(2, 1)))
    }

    fn construct_processor(
        &self,
        _: &Self::Configuration,
        _: ConstructProcessorContext,
    ) -> Result<impl AudioNodeProcessor, NodeError> {
        Ok(MathProcessor {
            op: self.op,
            a: self.a,
            b: self.b,
        })
    }
}

struct MathProcessor {
    op: AudioMathOp,
    a: f32,
    b: f32,
}

impl AudioNodeProcessor for MathProcessor {
    fn process(
        &mut self,
        info: &ProcInfo,
        buffers: ProcBuffers<'_, '_>,
        _: &mut ProcExtra,
    ) -> ProcessStatus {
        let a_conn = is_in_connected(info, 0) && !buffers.inputs.is_empty();
        let b_conn = is_in_connected(info, 1) && buffers.inputs.len() > 1;
        let out = &mut buffers.outputs[0][..info.frames];

        for (i, slot) in out.iter_mut().enumerate() {
            let a = if a_conn { buffers.inputs[0][i] } else { self.a };
            let b = if b_conn { buffers.inputs[1][i] } else { self.b };
            *slot = match self.op {
                AudioMathOp::Add => a + b,
                AudioMathOp::Mul => a * b,
                AudioMathOp::Clamp => a.clamp(b.min(0.0), b.max(0.0)),
                AudioMathOp::Map => a.clamp(0.0, 1.0) * b,
            };
        }
        ProcessStatus::OutputsModified
    }
}

struct GainNode {
    gain: f32,
}

impl AudioNode for GainNode {
    type Configuration = EmptyConfig;

    fn info(&self, _: &Self::Configuration) -> Result<AudioNodeInfo, NodeError> {
        Ok(AudioNodeInfo::new()
            .debug_name("bevy9_gain")
            .channel_config(ChannelConfig::new(3, 2)))
    }

    fn construct_processor(
        &self,
        _: &Self::Configuration,
        _: ConstructProcessorContext,
    ) -> Result<impl AudioNodeProcessor, NodeError> {
        Ok(GainProcessor { gain: self.gain })
    }
}

struct GainProcessor {
    gain: f32,
}

impl AudioNodeProcessor for GainProcessor {
    fn process(
        &mut self,
        info: &ProcInfo,
        buffers: ProcBuffers<'_, '_>,
        _: &mut ProcExtra,
    ) -> ProcessStatus {
        let gain_conn = is_in_connected(info, 2) && buffers.inputs.len() > 2;
        let (out_l, rest) = buffers.outputs.split_at_mut(1);
        let out_l = &mut out_l[0];
        let out_r = &mut rest[0];

        for i in 0..info.frames {
            let g = if gain_conn {
                buffers.inputs[2][i]
            } else {
                self.gain
            }
            .clamp(0.0, 8.0);
            out_l[i] = buffers.inputs[0][i] * g;
            out_r[i] = buffers.inputs[1][i] * g;
        }
        ProcessStatus::OutputsModified
    }
}

struct MixerNode {
    gain_a: f32,
    gain_b: f32,
}

impl AudioNode for MixerNode {
    type Configuration = EmptyConfig;

    fn info(&self, _: &Self::Configuration) -> Result<AudioNodeInfo, NodeError> {
        Ok(AudioNodeInfo::new()
            .debug_name("bevy9_mixer")
            .channel_config(ChannelConfig::new(4, 2)))
    }

    fn construct_processor(
        &self,
        _: &Self::Configuration,
        _: ConstructProcessorContext,
    ) -> Result<impl AudioNodeProcessor, NodeError> {
        Ok(MixerProcessor {
            gain_a: self.gain_a,
            gain_b: self.gain_b,
        })
    }
}

struct MixerProcessor {
    gain_a: f32,
    gain_b: f32,
}

impl AudioNodeProcessor for MixerProcessor {
    fn process(
        &mut self,
        info: &ProcInfo,
        buffers: ProcBuffers<'_, '_>,
        _: &mut ProcExtra,
    ) -> ProcessStatus {
        let (out_l, rest) = buffers.outputs.split_at_mut(1);
        let out_l = &mut out_l[0];
        let out_r = &mut rest[0];
        let a_l = buffers.inputs[0];
        let a_r = buffers.inputs[1];
        let b_l = buffers.inputs[2];
        let b_r = buffers.inputs[3];

        for i in 0..info.frames {
            out_l[i] = a_l[i] * self.gain_a + b_l[i] * self.gain_b;
            out_r[i] = a_r[i] * self.gain_a + b_r[i] * self.gain_b;
        }
        ProcessStatus::OutputsModified
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BiquadMode {
    LowPass,
    HighPass,
}

/// Reusable 2nd-order stereo RBJ biquad filter state (Direct Form II Transposed).
#[derive(Debug, Clone)]
pub(crate) struct StereoBiquad {
    mode: BiquadMode,
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: [f32; 2],
    z2: [f32; 2],
    last_cutoff: f32,
    last_q: f32,
    last_sr: f32,
}

impl StereoBiquad {
    pub(crate) fn new(mode: BiquadMode, cutoff_hz: f32, q: f32, sample_rate: f32) -> Self {
        let mut s = Self {
            mode,
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: [0.0; 2],
            z2: [0.0; 2],
            last_cutoff: -1.0,
            last_q: -1.0,
            last_sr: -1.0,
        };
        s.update(cutoff_hz, q, sample_rate);
        s
    }

    pub(crate) fn update(&mut self, cutoff_hz: f32, q: f32, sample_rate: f32) {
        let sr = sample_rate.max(8_000.0);
        let cutoff = cutoff_hz.clamp(20.0, sr * 0.45);
        let q = q.clamp(0.1, 24.0);
        if (cutoff - self.last_cutoff).abs() < 0.01
            && (q - self.last_q).abs() < 1e-4
            && (sr - self.last_sr).abs() < 0.5
        {
            return;
        }
        self.last_cutoff = cutoff;
        self.last_q = q;
        self.last_sr = sr;

        let omega = 2.0 * PI * cutoff / sr;
        let cos_w = ops::cos(omega);
        let sin_w = ops::sin(omega);
        let alpha = sin_w / (2.0 * q);
        let a0 = 1.0 + alpha;

        let (b0, b1, b2) = match self.mode {
            BiquadMode::LowPass => {
                let c = (1.0 - cos_w) * 0.5;
                (c, 1.0 - cos_w, c)
            }
            BiquadMode::HighPass => {
                let c = (1.0 + cos_w) * 0.5;
                (c, -(1.0 + cos_w), c)
            }
        };
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = (-2.0 * cos_w) / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    #[inline]
    pub(crate) fn process_sample(&mut self, ch: usize, x: f32) -> f32 {
        let y = self.b0 * x + self.z1[ch];
        self.z1[ch] = self.b1 * x - self.a1 * y + self.z2[ch];
        self.z2[ch] = self.b2 * x - self.a2 * y;
        y
    }
}

struct BiquadFilterNode {
    mode: BiquadMode,
    cutoff_hz: f32,
    q: f32,
}

impl AudioNode for BiquadFilterNode {
    type Configuration = EmptyConfig;

    fn info(&self, _: &Self::Configuration) -> Result<AudioNodeInfo, NodeError> {
        Ok(AudioNodeInfo::new()
            .debug_name("bevy9_biquad_filter")
            .channel_config(ChannelConfig::new(3, 2)))
    }

    fn construct_processor(
        &self,
        _: &Self::Configuration,
        cx: ConstructProcessorContext,
    ) -> Result<impl AudioNodeProcessor, NodeError> {
        let sr = cx.stream_info.sample_rate.get() as f32;
        Ok(BiquadFilterProcessor {
            filter: StereoBiquad::new(self.mode, self.cutoff_hz, self.q, sr),
            cutoff_hz: self.cutoff_hz,
            q: self.q,
        })
    }
}

struct BiquadFilterProcessor {
    filter: StereoBiquad,
    cutoff_hz: f32,
    q: f32,
}

impl AudioNodeProcessor for BiquadFilterProcessor {
    fn process(
        &mut self,
        info: &ProcInfo,
        buffers: ProcBuffers<'_, '_>,
        _: &mut ProcExtra,
    ) -> ProcessStatus {
        let sr = info.sample_rate.get() as f32;
        let cutoff_conn = is_in_connected(info, 2) && buffers.inputs.len() > 2;
        let (out_l, rest) = buffers.outputs.split_at_mut(1);
        let out_l = &mut out_l[0];
        let out_r = &mut rest[0];
        let in_l = buffers.inputs[0];
        let in_r = buffers.inputs[1];

        if !cutoff_conn {
            self.filter.update(self.cutoff_hz, self.q, sr);
        }

        for i in 0..info.frames {
            if cutoff_conn {
                self.filter.update(buffers.inputs[2][i], self.q, sr);
            }
            out_l[i] = self.filter.process_sample(0, in_l[i]);
            out_r[i] = self.filter.process_sample(1, in_r[i]);
        }
        ProcessStatus::OutputsModified
    }
}

struct DelayNode {
    delay_ms: f32,
    feedback: f32,
    mix: f32,
}

impl AudioNode for DelayNode {
    type Configuration = EmptyConfig;

    fn info(&self, _: &Self::Configuration) -> Result<AudioNodeInfo, NodeError> {
        Ok(AudioNodeInfo::new()
            .debug_name("bevy9_delay")
            .channel_config(ChannelConfig::new(3, 2)))
    }

    fn construct_processor(
        &self,
        _: &Self::Configuration,
        cx: ConstructProcessorContext,
    ) -> Result<impl AudioNodeProcessor, NodeError> {
        let sr = cx.stream_info.sample_rate.get() as f32;
        let delay_samples =
            ((self.delay_ms * 0.001 * sr).round() as usize).clamp(1, (sr * 5.0) as usize);
        Ok(DelayProcessor {
            buf_l: vec![0.0; delay_samples],
            buf_r: vec![0.0; delay_samples],
            cursor: 0,
            feedback: self.feedback.clamp(0.0, 0.98),
            mix: self.mix.clamp(0.0, 1.0),
        })
    }
}

struct DelayProcessor {
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    cursor: usize,
    feedback: f32,
    mix: f32,
}

impl AudioNodeProcessor for DelayProcessor {
    fn process(
        &mut self,
        info: &ProcInfo,
        buffers: ProcBuffers<'_, '_>,
        _: &mut ProcExtra,
    ) -> ProcessStatus {
        let mix_conn = is_in_connected(info, 2) && buffers.inputs.len() > 2;
        let (out_l, rest) = buffers.outputs.split_at_mut(1);
        let out_l = &mut out_l[0];
        let out_r = &mut rest[0];
        let in_l = buffers.inputs[0];
        let in_r = buffers.inputs[1];
        let len = self.buf_l.len();

        for i in 0..info.frames {
            let mix = if mix_conn {
                buffers.inputs[2][i]
            } else {
                self.mix
            }
            .clamp(0.0, 1.0);
            let dry_l = in_l[i];
            let dry_r = in_r[i];
            let wet_l = self.buf_l[self.cursor];
            let wet_r = self.buf_r[self.cursor];

            self.buf_l[self.cursor] = (dry_l + wet_l * self.feedback).clamp(-4.0, 4.0);
            self.buf_r[self.cursor] = (dry_r + wet_r * self.feedback).clamp(-4.0, 4.0);
            self.cursor = (self.cursor + 1) % len;

            out_l[i] = dry_l * (1.0 - mix) + wet_l * mix;
            out_r[i] = dry_r * (1.0 - mix) + wet_r * mix;
        }
        ProcessStatus::OutputsModified
    }
}

/// Algorithmic Schroeder/Freeverb stereo reverb node reusable by both DSP graphs and mixer buses.
pub(crate) struct ReverbNode {
    pub(crate) room_size: f32,
    pub(crate) damping: f32,
    pub(crate) mix: f32,
}

impl AudioNode for ReverbNode {
    type Configuration = EmptyConfig;

    fn info(&self, _: &Self::Configuration) -> Result<AudioNodeInfo, NodeError> {
        Ok(AudioNodeInfo::new()
            .debug_name("bevy9_reverb")
            .channel_config(ChannelConfig::new(3, 2)))
    }

    fn construct_processor(
        &self,
        _: &Self::Configuration,
        cx: ConstructProcessorContext,
    ) -> Result<impl AudioNodeProcessor, NodeError> {
        let sr = cx.stream_info.sample_rate.get() as f32;
        Ok(ReverbProcessor::new(
            sr,
            self.room_size,
            self.damping,
            self.mix,
        ))
    }
}

struct CombFilter {
    buf: Vec<f32>,
    idx: usize,
    filter_store: f32,
}

impl CombFilter {
    fn new(size: usize) -> Self {
        Self {
            buf: vec![0.0; size.max(1)],
            idx: 0,
            filter_store: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, input: f32, feedback: f32, damp1: f32, damp2: f32) -> f32 {
        let output = self.buf[self.idx];
        self.filter_store = output * damp2 + self.filter_store * damp1;
        self.buf[self.idx] = (input + self.filter_store * feedback).clamp(-4.0, 4.0);
        self.idx = (self.idx + 1) % self.buf.len();
        output
    }
}

struct AllPassFilter {
    buf: Vec<f32>,
    idx: usize,
}

impl AllPassFilter {
    fn new(size: usize) -> Self {
        Self {
            buf: vec![0.0; size.max(1)],
            idx: 0,
        }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let buf_out = self.buf[self.idx];
        let output = -input + buf_out;
        self.buf[self.idx] = (input + buf_out * 0.5).clamp(-4.0, 4.0);
        self.idx = (self.idx + 1) % self.buf.len();
        output
    }
}

struct ReverbChannel {
    combs: [CombFilter; 4],
    allpasses: [AllPassFilter; 2],
}

impl ReverbChannel {
    fn new(sample_rate: f32, stereo_offset: usize) -> Self {
        let scale = sample_rate / 44_100.0;
        let scaled =
            |base: usize| (((base + stereo_offset) as f32) * scale).round().max(1.0) as usize;
        Self {
            combs: [
                CombFilter::new(scaled(1116)),
                CombFilter::new(scaled(1188)),
                CombFilter::new(scaled(1277)),
                CombFilter::new(scaled(1356)),
            ],
            allpasses: [
                AllPassFilter::new(scaled(225)),
                AllPassFilter::new(scaled(556)),
            ],
        }
    }

    #[inline]
    fn process(&mut self, input: f32, feedback: f32, damp1: f32, damp2: f32) -> f32 {
        let mut acc = 0.0;
        for comb in &mut self.combs {
            acc += comb.process(input, feedback, damp1, damp2);
        }
        acc *= 0.25;
        for ap in &mut self.allpasses {
            acc = ap.process(acc);
        }
        acc
    }
}

pub(crate) struct ReverbProcessor {
    left: ReverbChannel,
    right: ReverbChannel,
    room_size: f32,
    damping: f32,
    mix: f32,
}

impl ReverbProcessor {
    pub(crate) fn new(sample_rate: f32, room_size: f32, damping: f32, mix: f32) -> Self {
        Self {
            left: ReverbChannel::new(sample_rate, 0),
            right: ReverbChannel::new(sample_rate, 23),
            room_size: room_size.clamp(0.0, 1.0),
            damping: damping.clamp(0.0, 1.0),
            mix: mix.clamp(0.0, 1.0),
        }
    }

    pub(crate) fn set_params(&mut self, room_size: f32, damping: f32, mix: f32) {
        self.room_size = room_size.clamp(0.0, 1.0);
        self.damping = damping.clamp(0.0, 1.0);
        self.mix = mix.clamp(0.0, 1.0);
    }

    #[inline]
    pub(crate) fn process_stereo_sample(&mut self, dry_l: f32, dry_r: f32, mix: f32) -> (f32, f32) {
        let feedback = 0.28 + self.room_size * 0.68;
        let damp1 = self.damping * 0.4;
        let damp2 = 1.0 - damp1;
        let mix = mix.clamp(0.0, 1.0);
        let mono = (dry_l + dry_r) * 0.5;
        let wet_l = self.left.process(mono, feedback, damp1, damp2);
        let wet_r = self.right.process(mono, feedback, damp1, damp2);
        (
            dry_l * (1.0 - mix) + wet_l * mix,
            dry_r * (1.0 - mix) + wet_r * mix,
        )
    }
}

impl AudioNodeProcessor for ReverbProcessor {
    fn events(&mut self, _: &ProcInfo, events: &mut ProcEvents<'_>, _: &mut ProcExtra) {
        for event in events.drain() {
            if let Some((room_size, damping, mix)) = decode_reverb_event(&event) {
                self.room_size = room_size.clamp(0.0, 1.0);
                self.damping = damping.clamp(0.0, 1.0);
                self.mix = mix.clamp(0.0, 1.0);
            }
        }
    }

    fn process(
        &mut self,
        info: &ProcInfo,
        buffers: ProcBuffers<'_, '_>,
        _: &mut ProcExtra,
    ) -> ProcessStatus {
        let mix_conn = is_in_connected(info, 2) && buffers.inputs.len() > 2;
        let (out_l, rest) = buffers.outputs.split_at_mut(1);
        let out_l = &mut out_l[0];
        let out_r = &mut rest[0];
        let in_l = buffers.inputs[0];
        let in_r = buffers.inputs[1];

        let feedback = 0.28 + self.room_size * 0.68;
        let damp1 = self.damping * 0.4;
        let damp2 = 1.0 - damp1;

        for i in 0..info.frames {
            let mix = if mix_conn {
                buffers.inputs[2][i]
            } else {
                self.mix
            }
            .clamp(0.0, 1.0);
            let dry_l = in_l[i];
            let dry_r = in_r[i];
            let mono = (dry_l + dry_r) * 0.5;
            let wet_l = self.left.process(mono, feedback, damp1, damp2);
            let wet_r = self.right.process(mono, feedback, damp1, damp2);
            out_l[i] = dry_l * (1.0 - mix) + wet_l * mix;
            out_r[i] = dry_r * (1.0 - mix) + wet_r * mix;
        }
        ProcessStatus::OutputsModified
    }
}
