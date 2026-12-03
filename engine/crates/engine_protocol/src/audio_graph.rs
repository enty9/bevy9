//! DSP audio graph data model, validation errors, and BRP request/response payloads.
//!
//! These wire types are shared verbatim across `engine_audio`, `engine_editor_bridge`,
//! and the React/TypeScript Audio Graph Editor UI.

use std::collections::BTreeMap;

use bevy_reflect::Reflect;
use engine_core::{AssetUuid, EntityGuid};
use serde::{Deserialize, Serialize};

/// Current schema version for [`AudioGraphSpec`].
pub const AUDIO_GRAPH_VERSION: u32 = 1;

/// BRP method name for loading an `.agraph.ron` DSP graph from `assets/`.
pub const METHOD_AUDIO_GRAPH_LOAD: &str = "engine.audio_graph.load";

/// BRP method name for validating an [`AudioGraphSpec`] without writing to disk.
pub const METHOD_AUDIO_GRAPH_VALIDATE: &str = "engine.audio_graph.validate";

/// BRP method name for validating and atomically saving an `.agraph.ron` DSP graph.
pub const METHOD_AUDIO_GRAPH_SAVE: &str = "engine.audio_graph.save";

/// BRP method name for rendering a headless DSP preview waveform and loudness meters.
pub const METHOD_AUDIO_GRAPH_PREVIEW: &str = "engine.audio_graph.preview";

/// BRP method name for setting a live gameplay DSP parameter on an entity or globally.
pub const METHOD_AUDIO_GRAPH_SET_PARAM: &str = "engine.audio_graph.set_param";

const fn default_audio_graph_version() -> u32 {
    AUDIO_GRAPH_VERSION
}

/// Mixer routing bus for playback voices and DSP graph outputs.
#[derive(
    Debug,
    Default,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Reflect,
    Serialize,
    Deserialize,
)]
#[serde(rename_all = "snake_case")]
#[type_path = "engine_audio"]
pub enum AudioBus {
    /// Overall output; can also be used for direct playback.
    Master,
    /// Sound effects.
    #[default]
    Sfx,
    /// Background music.
    Music,
    /// UI and asset preview.
    Ui,
    /// Dialog and other voice audio.
    Voice,
}

impl AudioBus {
    /// Buses in display order.
    pub const ALL: [Self; 5] = [Self::Master, Self::Sfx, Self::Music, Self::Ui, Self::Voice];
}

/// Waveform shape produced by [`AudioGraphNodeKind::Oscillator`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Reflect, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OscillatorWaveform {
    /// Pure sinusoidal wave.
    #[default]
    Sine,
    /// Rising sawtooth wave.
    Saw,
    /// 50% duty-cycle square wave.
    Square,
    /// Symmetric triangle wave.
    Triangle,
}

/// Arithmetic or shaping operation performed by [`AudioGraphNodeKind::Math`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Reflect, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioMathOp {
    /// `a + b`.
    #[default]
    Add,
    /// `a * b`.
    Mul,
    /// Clamps `a` to `[0, b.max(0)]` (or `[min(0, b), max(0, b)]`).
    Clamp,
    /// Maps normalized `a` in `[0, 1]` onto `[0, b]` (or linear remap `a * b` shifted into valid range).
    Map,
}

/// Pin signal type used for DSP graph connection validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioPinKind {
    /// Stereo audio signal.
    Audio,
    /// Scalar control/modulation signal.
    Control,
}

/// Pin descriptor exposed by an [`AudioGraphNodeKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioPinSpec {
    /// Pin identifier matching [`AudioGraphEdge::from_pin`] / [`AudioGraphEdge::to_pin`].
    pub name: &'static str,
    /// Signal kind (`audio` vs `control`).
    pub kind: AudioPinKind,
}

/// DSP node operation kind and inline parameters inside an [`AudioGraphNode`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AudioGraphNodeKind {
    /// Procedural waveform oscillator (in: `freq`, `gain`; out: `out`).
    Oscillator {
        /// Waveform shape.
        waveform: OscillatorWaveform,
        /// Base frequency in Hz.
        frequency_hz: f32,
        /// Output linear gain.
        gain: f32,
    },
    /// Deterministic pseudo-random white noise generator (in: `gain`; out: `out`).
    Noise {
        /// Output linear gain.
        gain: f32,
        /// Seed for deterministic PRNG output.
        seed: u32,
    },
    /// Decoded audio clip playback source (in: `gain`, `pitch`; out: `out`).
    ClipPlayer {
        /// Referenced project audio clip UUID.
        clip: Option<AssetUuid>,
        /// Base linear gain.
        gain: f32,
        /// Playback rate multiplier.
        pitch: f32,
        /// Whether playback wraps continuously.
        looping: bool,
    },
    /// Live gameplay parameter input (out: `value`).
    Parameter {
        /// Parameter name declared in [`AudioGraphSpec::parameters`].
        name: String,
    },
    /// Deterministic per-instance random control value in `[min, max]` (out: `value`).
    Randomizer {
        /// Minimum generated value.
        min: f32,
        /// Maximum generated value.
        max: f32,
        /// Deterministic PRNG seed.
        seed: u32,
    },
    /// Scalar control math operator (in: `a`, `b`; out: `value`).
    Math {
        /// Operation kind.
        op: AudioMathOp,
        /// Fallback `a` operand when input pin `a` is unconnected.
        a: f32,
        /// Fallback `b` operand when input pin `b` is unconnected.
        b: f32,
    },
    /// Stereo gain stage (in: `in`, `gain`; out: `out`).
    Gain {
        /// Base linear gain multiplier.
        gain: f32,
    },
    /// Two-input stereo audio mixer (in: `in_a`, `in_b`; out: `out`).
    Mixer {
        /// Linear gain applied to `in_a`.
        gain_a: f32,
        /// Linear gain applied to `in_b`.
        gain_b: f32,
    },
    /// Resonant biquad low-pass filter (in: `in`, `cutoff`; out: `out`).
    LowPass {
        /// Cutoff frequency in Hz.
        cutoff_hz: f32,
        /// Filter resonance / Q factor.
        q: f32,
    },
    /// Resonant biquad high-pass filter (in: `in`, `cutoff`; out: `out`).
    HighPass {
        /// Cutoff frequency in Hz.
        cutoff_hz: f32,
        /// Filter resonance / Q factor.
        q: f32,
    },
    /// Stereo feedback delay line (in: `in`, `mix`; out: `out`).
    Delay {
        /// Delay time in milliseconds.
        delay_ms: f32,
        /// Feedback ratio in `[0, 0.95]`.
        feedback: f32,
        /// Wet/dry mix in `[0, 1]`.
        mix: f32,
    },
    /// Algorithmic stereo reverb (in: `in`, `mix`; out: `out`).
    Reverb {
        /// Room size factor in `[0, 1]`.
        room_size: f32,
        /// High-frequency damping in `[0, 1]`.
        damping: f32,
        /// Wet/dry mix in `[0, 1]`.
        mix: f32,
    },
    /// Terminal graph output routed to an [`AudioBus`] (in: `in`).
    Output {
        /// Destination mixer bus.
        bus: AudioBus,
    },
}

impl AudioGraphNodeKind {
    /// Returns the input pin specifications supported by this node kind.
    #[must_use]
    pub const fn input_pins(&self) -> &'static [AudioPinSpec] {
        use AudioPinKind::{Audio, Control};
        match self {
            Self::Oscillator { .. } => &[
                AudioPinSpec {
                    name: "freq",
                    kind: Control,
                },
                AudioPinSpec {
                    name: "gain",
                    kind: Control,
                },
            ],
            Self::Noise { .. } => &[AudioPinSpec {
                name: "gain",
                kind: Control,
            }],
            Self::ClipPlayer { .. } => &[
                AudioPinSpec {
                    name: "gain",
                    kind: Control,
                },
                AudioPinSpec {
                    name: "pitch",
                    kind: Control,
                },
            ],
            Self::Parameter { .. } | Self::Randomizer { .. } => &[],
            Self::Math { .. } => &[
                AudioPinSpec {
                    name: "a",
                    kind: Control,
                },
                AudioPinSpec {
                    name: "b",
                    kind: Control,
                },
            ],
            Self::Gain { .. } => &[
                AudioPinSpec {
                    name: "in",
                    kind: Audio,
                },
                AudioPinSpec {
                    name: "gain",
                    kind: Control,
                },
            ],
            Self::Mixer { .. } => &[
                AudioPinSpec {
                    name: "in_a",
                    kind: Audio,
                },
                AudioPinSpec {
                    name: "in_b",
                    kind: Audio,
                },
            ],
            Self::LowPass { .. } | Self::HighPass { .. } => &[
                AudioPinSpec {
                    name: "in",
                    kind: Audio,
                },
                AudioPinSpec {
                    name: "cutoff",
                    kind: Control,
                },
            ],
            Self::Delay { .. } | Self::Reverb { .. } => &[
                AudioPinSpec {
                    name: "in",
                    kind: Audio,
                },
                AudioPinSpec {
                    name: "mix",
                    kind: Control,
                },
            ],
            Self::Output { .. } => &[AudioPinSpec {
                name: "in",
                kind: Audio,
            }],
        }
    }

    /// Returns the output pin specifications exposed by this node kind.
    #[must_use]
    pub const fn output_pins(&self) -> &'static [AudioPinSpec] {
        use AudioPinKind::{Audio, Control};
        match self {
            Self::Oscillator { .. }
            | Self::Noise { .. }
            | Self::ClipPlayer { .. }
            | Self::Gain { .. }
            | Self::Mixer { .. }
            | Self::LowPass { .. }
            | Self::HighPass { .. }
            | Self::Delay { .. }
            | Self::Reverb { .. } => &[AudioPinSpec {
                name: "out",
                kind: Audio,
            }],
            Self::Parameter { .. } | Self::Randomizer { .. } | Self::Math { .. } => {
                &[AudioPinSpec {
                    name: "value",
                    kind: Control,
                }]
            }
            Self::Output { .. } => &[],
        }
    }
}

/// Top-level gameplay-modulatable scalar parameter declared by an [`AudioGraphSpec`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioGraphParam {
    /// Unique parameter identifier referenced by `Parameter` nodes and `audio.set_graph_param`.
    pub name: String,
    /// Initial value when no live gameplay override is set.
    pub default_value: f32,
    /// Minimum allowed value.
    pub min: f32,
    /// Maximum allowed value.
    pub max: f32,
}

/// Single positioned node inside an [`AudioGraphSpec`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioGraphNode {
    /// Unique node identifier within the graph.
    pub id: String,
    /// Horizontal canvas coordinate in the Audio Graph Editor.
    pub x: f32,
    /// Vertical canvas coordinate in the Audio Graph Editor.
    pub y: f32,
    /// Operation variant and inline parameters.
    pub kind: AudioGraphNodeKind,
}

/// Directed audio or control connection between two node pins in an [`AudioGraphSpec`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioGraphEdge {
    /// Unique edge identifier within the graph.
    pub id: String,
    /// Source node ID.
    pub from_node: String,
    /// Output pin name on `from_node`.
    pub from_pin: String,
    /// Target node ID.
    pub to_node: String,
    /// Input pin name on `to_node`.
    pub to_pin: String,
}

/// Structured validation or compilation error reported for an [`AudioGraphSpec`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioGraphError {
    /// Offending node ID, if the error is localized to a specific node.
    pub node_id: Option<String>,
    /// Human-readable error explanation.
    pub message: String,
}

/// Complete authoring specification for a DSP audio graph persisted in `.agraph.ron`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioGraphSpec {
    /// Schema format version ([`AUDIO_GRAPH_VERSION`]).
    #[serde(default = "default_audio_graph_version")]
    pub version: u32,
    /// Gameplay-modulatable scalar parameters.
    #[serde(default)]
    pub parameters: Vec<AudioGraphParam>,
    /// DSP and control nodes.
    #[serde(default)]
    pub nodes: Vec<AudioGraphNode>,
    /// Directed signal connections.
    #[serde(default)]
    pub edges: Vec<AudioGraphEdge>,
}

impl Default for AudioGraphSpec {
    fn default() -> Self {
        Self::starter()
    }
}

impl AudioGraphSpec {
    /// Constructs a valid starter synth + low-pass + reverb graph with live parameters.
    #[must_use]
    pub fn starter() -> Self {
        Self {
            version: AUDIO_GRAPH_VERSION,
            parameters: vec![
                AudioGraphParam {
                    name: "intensity".to_owned(),
                    default_value: 0.5,
                    min: 0.0,
                    max: 1.0,
                },
                AudioGraphParam {
                    name: "cutoff".to_owned(),
                    default_value: 1400.0,
                    min: 120.0,
                    max: 12_000.0,
                },
            ],
            nodes: vec![
                AudioGraphNode {
                    id: "param_cutoff".to_owned(),
                    x: 40.0,
                    y: 220.0,
                    kind: AudioGraphNodeKind::Parameter {
                        name: "cutoff".to_owned(),
                    },
                },
                AudioGraphNode {
                    id: "osc_1".to_owned(),
                    x: 40.0,
                    y: 40.0,
                    kind: AudioGraphNodeKind::Oscillator {
                        waveform: OscillatorWaveform::Saw,
                        frequency_hz: 220.0,
                        gain: 0.35,
                    },
                },
                AudioGraphNode {
                    id: "lpf_1".to_owned(),
                    x: 320.0,
                    y: 80.0,
                    kind: AudioGraphNodeKind::LowPass {
                        cutoff_hz: 1400.0,
                        q: 0.9,
                    },
                },
                AudioGraphNode {
                    id: "rev_1".to_owned(),
                    x: 580.0,
                    y: 80.0,
                    kind: AudioGraphNodeKind::Reverb {
                        room_size: 0.55,
                        damping: 0.35,
                        mix: 0.25,
                    },
                },
                AudioGraphNode {
                    id: "out_1".to_owned(),
                    x: 840.0,
                    y: 80.0,
                    kind: AudioGraphNodeKind::Output { bus: AudioBus::Sfx },
                },
            ],
            edges: vec![
                AudioGraphEdge {
                    id: "e1".to_owned(),
                    from_node: "osc_1".to_owned(),
                    from_pin: "out".to_owned(),
                    to_node: "lpf_1".to_owned(),
                    to_pin: "in".to_owned(),
                },
                AudioGraphEdge {
                    id: "e2".to_owned(),
                    from_node: "param_cutoff".to_owned(),
                    from_pin: "value".to_owned(),
                    to_node: "lpf_1".to_owned(),
                    to_pin: "cutoff".to_owned(),
                },
                AudioGraphEdge {
                    id: "e3".to_owned(),
                    from_node: "lpf_1".to_owned(),
                    from_pin: "out".to_owned(),
                    to_node: "rev_1".to_owned(),
                    to_pin: "in".to_owned(),
                },
                AudioGraphEdge {
                    id: "e4".to_owned(),
                    from_node: "rev_1".to_owned(),
                    from_pin: "out".to_owned(),
                    to_node: "out_1".to_owned(),
                    to_pin: "in".to_owned(),
                },
            ],
        }
    }
}

/// Request payload for `engine.audio_graph.load`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioGraphLoadParams {
    /// Relative `.agraph.ron` path inside `assets/`.
    pub path: String,
}

/// Response payload for `engine.audio_graph.load`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioGraphLoadResult {
    /// Normalized relative `.agraph.ron` path inside `assets/`.
    pub path: String,
    /// Whether the `.agraph.ron` file existed on disk.
    pub exists: bool,
    /// Loaded graph (or starter template when the file does not yet exist).
    pub graph: AudioGraphSpec,
    /// Validation errors for the loaded graph.
    pub errors: Vec<AudioGraphError>,
}

/// Request payload for `engine.audio_graph.validate`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioGraphValidateParams {
    /// Graph specification to validate.
    pub graph: AudioGraphSpec,
}

/// Response payload for `engine.audio_graph.validate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioGraphValidateResult {
    /// `true` when validation succeeded with zero errors.
    pub ok: bool,
    /// Structured validation errors.
    pub errors: Vec<AudioGraphError>,
}

/// Request payload for `engine.audio_graph.save`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioGraphSaveParams {
    /// Target `.agraph.ron` path inside `assets/`.
    pub path: String,
    /// Graph specification to validate and write atomically.
    pub graph: AudioGraphSpec,
}

/// Response payload for `engine.audio_graph.save`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioGraphSaveResult {
    /// `true` when validation passed and the file was written to disk.
    pub saved: bool,
    /// Normalized relative `.agraph.ron` path inside `assets/`.
    pub path: String,
    /// Structured validation errors (empty when `saved == true`).
    pub errors: Vec<AudioGraphError>,
}

/// Request payload for `engine.audio_graph.preview`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioGraphPreviewParams {
    /// Graph specification to render headlessly on Firewheel.
    pub graph: AudioGraphSpec,
    /// Optional parameter overrides applied during preview rendering.
    #[serde(default)]
    pub parameters: BTreeMap<String, f32>,
    /// Optional preview render duration in seconds (clamped safely on the host).
    #[serde(default)]
    pub duration_secs: Option<f32>,
}

/// Response payload for `engine.audio_graph.preview`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioGraphPreviewResult {
    /// `true` when the graph compiled and rendered cleanly.
    pub ok: bool,
    /// Peak absolute left channel amplitude.
    pub peak_l: f32,
    /// Peak absolute right channel amplitude.
    pub peak_r: f32,
    /// Stereo RMS loudness level.
    pub rms: f32,
    /// Downsampled signed mono preview bars (~128 points in `[-1, 1]`).
    pub waveform: Vec<f32>,
    /// Validation or compilation errors if `ok == false`.
    pub errors: Vec<AudioGraphError>,
}

/// Request payload for `engine.audio_graph.set_param`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioGraphSetParamParams {
    /// Optional target entity GUID; when omitted, updates all active graph emitters.
    #[serde(default)]
    pub guid: Option<EntityGuid>,
    /// Parameter name to modulate.
    pub name: String,
    /// New scalar parameter value.
    pub value: f32,
}

/// Response payload for `engine.audio_graph.set_param`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioGraphSetParamResult {
    /// `true` when at least one playing graph accepted the parameter update.
    pub ok: bool,
}
