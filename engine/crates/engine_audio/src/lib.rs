//! Kira and Firewheel game audio mixer, DSP node graph, reverb volumes, and raycast occlusion.

pub mod dsp_graph;
mod firewheel_backend;
mod kira_backend;

pub use dsp_graph::{
    compile_audio_graph, deserialize_audio_graph_ron, render_graph_buffer,
    render_graph_buffer_with_clips, render_graph_preview, serialize_audio_graph_ron,
    validate_audio_graph, CompiledAudioGraph, DecodedClip, HeadlessAudioGraphSession,
};
pub use engine_project_settings::AudioBackendKind;
pub use engine_protocol::audio_graph::{
    self, AudioBus, AudioGraphEdge, AudioGraphError, AudioGraphNode, AudioGraphNodeKind,
    AudioGraphParam, AudioGraphSpec, AudioMathOp, AudioPinKind, AudioPinSpec, OscillatorWaveform,
    AUDIO_GRAPH_VERSION,
};
pub use firewheel_backend::FirewheelAudioBackend;
pub use kira_backend::KiraAudioBackend;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
    sync::Arc,
};

use bevy_app::{App, Plugin, PostUpdate, Startup, Update};
use bevy_ecs::{
    prelude::*,
    reflect::{ReflectComponent, ReflectResource},
};
use bevy_math::{ops, Quat, Vec3};
use bevy_reflect::{prelude::ReflectDefault, Reflect};
use bevy_time::Time;
use bevy_transform::{
    components::{GlobalTransform, Transform},
    TransformSystems,
};
use engine_assets::AssetRegistry;
use engine_core::{AssetUuid, EngineSet};
use engine_physics::{CastFilter, PhysicsWorld2D, PhysicsWorld3D};
use engine_protocol::AssetKind;
use serde::{Deserialize, Serialize};

/// Editable mixer controls for one bus.
#[derive(Debug, Clone, Copy, PartialEq, Reflect, Serialize, Deserialize)]
pub struct BusSettings {
    /// Linear volume, from silence (0) to unity (1).
    pub gain: f32,
    /// Low-pass cutoff in Hz; 20000 bypasses the filter.
    pub low_pass_hz: f32,
    /// Reverb level (0–1).
    pub reverb: f32,
}

impl Default for BusSettings {
    fn default() -> Self {
        Self {
            gain: 1.,
            low_pass_hz: 20_000.,
            reverb: 0.,
        }
    }
}

/// Live per-bus settings. Changes are sent to the backend without restarting existing voices.
#[derive(Resource, Default, Reflect, Serialize, Deserialize)]
#[reflect(Resource, Default)]
pub struct AudioMixer {
    /// Master controls.
    pub master: BusSettings,
    /// SFX bus controls.
    pub sfx: BusSettings,
    /// Music bus controls.
    pub music: BusSettings,
    /// UI bus controls.
    pub ui: BusSettings,
    /// Voice bus controls.
    pub voice: BusSettings,
}

impl AudioMixer {
    /// Reads one bus.
    pub fn get(&self, bus: AudioBus) -> BusSettings {
        match bus {
            AudioBus::Master => self.master,
            AudioBus::Sfx => self.sfx,
            AudioBus::Music => self.music,
            AudioBus::Ui => self.ui,
            AudioBus::Voice => self.voice,
        }
    }

    /// Updates one bus, clamping all controls to their supported ranges.
    pub fn set(&mut self, bus: AudioBus, settings: BusSettings) {
        let target = match bus {
            AudioBus::Master => &mut self.master,
            AudioBus::Sfx => &mut self.sfx,
            AudioBus::Music => &mut self.music,
            AudioBus::Ui => &mut self.ui,
            AudioBus::Voice => &mut self.voice,
        };
        *target = settings.sanitized();
    }
}

impl From<engine_core::manifest::settings::BusDefaults> for BusSettings {
    fn from(bus: engine_core::manifest::settings::BusDefaults) -> Self {
        Self {
            gain: bus.gain,
            low_pass_hz: bus.low_pass_hz,
            reverb: bus.reverb,
        }
    }
}

impl From<engine_core::manifest::settings::AudioSettings> for AudioMixer {
    fn from(audio: engine_core::manifest::settings::AudioSettings) -> Self {
        Self {
            master: audio.master.into(),
            sfx: audio.sfx.into(),
            music: audio.music.into(),
            ui: audio.ui.into(),
            voice: audio.voice.into(),
        }
    }
}

impl BusSettings {
    pub(crate) fn sanitized(self) -> Self {
        Self {
            gain: sane(self.gain, 1., 0., 1.),
            low_pass_hz: sane(self.low_pass_hz, 20_000., 20., 20_000.),
            reverb: sane(self.reverb, 0., 0., 1.),
        }
    }
}

pub(crate) fn sane(value: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

/// Coordinate space used for positioning.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect, Serialize, Deserialize)]
pub enum AudioSpace {
    /// Non-positional playback.
    #[default]
    Global,
    /// Use XY; ignore depth and listener pitch/roll.
    Scene2D,
    /// Use world XYZ and full listener rotation.
    Scene3D,
}

/// Audio playback settings authored on a scene entity.
#[derive(Component, Debug, Clone, PartialEq, Reflect)]
#[reflect(Component, Default)]
#[require(Transform)]
pub struct AudioEmitter {
    /// Stable asset reference, resolved at the moment playback starts.
    pub clip: Option<AssetUuid>,
    /// Output bus.
    pub bus: AudioBus,
    /// Spatial mode.
    pub space: AudioSpace,
    /// Start when this entity enters the running game.
    pub autoplay: bool,
    /// Repeat the entire clip.
    pub looping: bool,
    /// Stream audio from disk instead of predecoding.
    pub streaming: bool,
    /// Base gain, from 0 to 1.
    pub gain: f32,
    /// Random +/- variation in linear gain.
    pub gain_variation: f32,
    /// Base playback rate multiplier.
    pub pitch: f32,
    /// Random +/- variation in playback rate multiplier.
    pub pitch_variation: f32,
    /// Distance in scene units inside which gain does not attenuate.
    pub min_distance: f32,
    /// Distance in scene units at which the sound is silent.
    pub max_distance: f32,
}

impl Default for AudioEmitter {
    fn default() -> Self {
        Self {
            clip: None,
            bus: AudioBus::Sfx,
            space: AudioSpace::Global,
            autoplay: false,
            looping: false,
            streaming: false,
            gain: 1.,
            gain_variation: 0.,
            pitch: 1.,
            pitch_variation: 0.,
            min_distance: 1.,
            max_distance: 100.,
        }
    }
}

impl AudioEmitter {
    fn sound(&self, path: PathBuf, position: Vec3) -> PlaySound {
        PlaySound {
            path,
            bus: self.bus,
            spatial: (self.space != AudioSpace::Global).then_some(SpatialSound {
                space: self.space,
                position,
                min_distance: self.min_distance,
                max_distance: self.max_distance,
            }),
            gain: self.gain,
            pitch: self.pitch,
            streaming: self.streaming,
            looping: self.looping,
        }
    }
}

/// Procedural Firewheel DSP audio graph emitter authored on a scene entity.
#[derive(Component, Debug, Clone, PartialEq, Reflect)]
#[reflect(Component, Default)]
#[require(Transform)]
pub struct AudioGraphEmitter {
    /// Project-relative path inside `assets/` to an `.agraph.ron` graph.
    pub graph_path: String,
    /// Enables or disables this graph emitter.
    pub enabled: bool,
    /// Automatically starts playback when gameplay audio is active.
    pub autoplay: bool,
    /// Destination mixer bus.
    pub bus: AudioBus,
    /// Spatial attenuation mode.
    pub space: AudioSpace,
    /// Distance in scene units inside which gain does not attenuate.
    pub min_distance: f32,
    /// Distance in scene units at which the sound is silent.
    pub max_distance: f32,
    /// Live gameplay parameter overrides forwarded to matching `Parameter` nodes.
    pub parameters: BTreeMap<String, f32>,
}

impl Default for AudioGraphEmitter {
    fn default() -> Self {
        Self {
            graph_path: String::new(),
            enabled: true,
            autoplay: true,
            bus: AudioBus::Sfx,
            space: AudioSpace::Global,
            min_distance: 1.0,
            max_distance: 100.0,
            parameters: BTreeMap::new(),
        }
    }
}

/// Oriented spatial zone that blends environmental reverb and low-pass filtering when entered by the active listener.
#[derive(Component, Debug, Clone, Copy, PartialEq, Reflect)]
#[reflect(Component, Default)]
#[require(Transform)]
pub struct ReverbVolume {
    /// Local-space box half extents (`[hx, hy, hz]`).
    pub half_extents: Vec3,
    /// Additive reverb send amount (`0..=1`) blended into active world buses.
    pub reverb_send: f32,
    /// Room size parameter (`0..=1`) forwarded to the backend room reverb.
    pub room_size: f32,
    /// High-frequency damping (`0..=1`) forwarded to the backend room reverb.
    pub damping: f32,
    /// Environmental low-pass cutoff ceiling in Hz (`20..=20000`).
    pub low_pass_hz: f32,
    /// Priority tie-breaker when overlapping volumes contain the listener (higher wins).
    pub priority: i32,
    /// Containment space (`Scene2D` ignores Z, `Scene3D` checks XYZ).
    pub space: AudioSpace,
}

impl Default for ReverbVolume {
    fn default() -> Self {
        Self {
            half_extents: Vec3::splat(5.0),
            reverb_send: 0.45,
            room_size: 0.65,
            damping: 0.4,
            low_pass_hz: 12_000.0,
            priority: 0,
            space: AudioSpace::Scene3D,
        }
    }
}

/// Selects the spatial listener. The highest priority enabled listener wins.
#[derive(Component, Debug, Clone, Copy, Reflect)]
#[reflect(Component, Default)]
#[require(Transform)]
pub struct AudioListener {
    /// Whether this listener is a candidate.
    pub enabled: bool,
    /// Priority; use a larger value to select a camera's listener.
    pub priority: i32,
}

impl Default for AudioListener {
    fn default() -> Self {
        Self {
            enabled: true,
            priority: 0,
        }
    }
}

/// Global settings for physics raycast occlusion between the active listener and spatial emitters.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Reflect)]
#[reflect(Resource, Default)]
pub struct AudioOcclusionSettings {
    /// Enable raycast occlusion checks against `PhysicsWorld2D` / `PhysicsWorld3D`.
    pub enabled: bool,
    /// Target linear gain multiplier when occluded (`0..=1`).
    pub occluded_gain_scale: f32,
    /// Target low-pass filter cutoff in Hz when occluded (`20..=20000`).
    pub occluded_low_pass_hz: f32,
    /// Exponential smoothing speed (`1/s`) for occlusion transitions.
    pub smoothing_rate: f32,
    /// Minimum listener-to-emitter distance before casting a ray.
    pub min_ray_distance: f32,
}

impl Default for AudioOcclusionSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            occluded_gain_scale: 0.3,
            occluded_low_pass_hz: 900.0,
            smoothing_rate: 10.0,
            min_ray_distance: 0.05,
        }
    }
}

/// Blended environmental reverb state produced by active [`ReverbVolume`] zones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReverbEnvironment {
    /// Additive reverb send level (`0..=1`).
    pub reverb_send: f32,
    /// Room size (`0..=1`).
    pub room_size: f32,
    /// High-frequency damping (`0..=1`).
    pub damping: f32,
    /// Low-pass cutoff ceiling in Hz (`20..=20000`).
    pub low_pass_hz: f32,
}

impl Default for ReverbEnvironment {
    fn default() -> Self {
        Self {
            reverb_send: 0.0,
            room_size: 0.5,
            damping: 0.4,
            low_pass_hz: 20_000.0,
        }
    }
}

/// Live inspection resource reflecting the currently blended [`ReverbVolume`] state.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct ActiveReverbState {
    /// Entity of the highest-priority [`ReverbVolume`] currently containing the listener.
    pub active_volume: Option<Entity>,
    /// Priority of `active_volume`, if any.
    pub active_priority: Option<i32>,
    /// Current smoothed reverb environment parameters applied to the active backend.
    pub current: ReverbEnvironment,
    /// Exponential blend speed (`1/s`) when transitioning between reverb zones.
    pub blend_rate: f32,
}

impl Default for ActiveReverbState {
    fn default() -> Self {
        Self {
            active_volume: None,
            active_priority: None,
            current: ReverbEnvironment::default(),
            blend_rate: 8.0,
        }
    }
}

/// Per-entity smoothed occlusion tracking exposed for diagnostics and testing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EntityOcclusion {
    /// `true` when the latest physics raycast hit solid geometry between listener and emitter.
    pub occluded: bool,
    /// Smoothed occlusion factor in `0..=1` (`0` = clear, `1` = fully occluded).
    pub factor: f32,
    /// Effective gain scale applied to the voice (`0..=1`).
    pub gain_scale: f32,
    /// Effective low-pass cutoff in Hz applied to the voice.
    pub low_pass_hz: f32,
}

/// Live occlusion table keyed by emitter [`Entity`].
#[derive(Resource, Debug, Default, Clone)]
pub struct AudioOcclusionState {
    /// Current smoothed occlusion measurements for tracked spatial emitters.
    pub emitters: BTreeMap<Entity, EntityOcclusion>,
}

/// A positional sound description sent to a backend.
#[derive(Debug, Clone, Copy)]
pub struct SpatialSound {
    /// Spatial mode (2D or 3D).
    pub space: AudioSpace,
    /// World position in scene units.
    pub position: Vec3,
    /// Full-volume distance.
    pub min_distance: f32,
    /// Silent distance.
    pub max_distance: f32,
}

/// Playback request addressed to a concrete decoded/streamable audio file.
#[derive(Debug, Clone)]
pub struct PlaySound {
    /// Source on disk.
    pub path: PathBuf,
    /// Route.
    pub bus: AudioBus,
    /// Optional positional emitter data.
    pub spatial: Option<SpatialSound>,
    /// Linear gain.
    pub gain: f32,
    /// Pitch multiplier.
    pub pitch: f32,
    /// Stream instead of predecoding.
    pub streaming: bool,
    /// Repeat.
    pub looping: bool,
}

/// Playback request for instantiating a live DSP [`AudioGraphSpec`] on a capable backend.
#[derive(Debug, Clone)]
pub struct PlayAudioGraph {
    /// Validated DSP audio graph specification.
    pub graph: AudioGraphSpec,
    /// Optional bus override; uses the graph's `Output.bus` when `None`.
    pub bus: Option<AudioBus>,
    /// Optional positional emitter data.
    pub spatial: Option<SpatialSound>,
    /// Initial scalar parameter overrides.
    pub parameters: BTreeMap<String, f32>,
    /// Pre-decoded clips for `ClipPlayer` nodes referenced by the graph.
    pub clips: BTreeMap<AssetUuid, Arc<DecodedClip>>,
}

/// Opaque per-backend voice ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VoiceId(pub u64);

/// An audio backend or source error.
#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    /// No physical or injected backend is active.
    #[error("audio device unavailable")]
    Unavailable,
    /// The asset is missing or not recognized as audio.
    #[error("audio asset {0} not found")]
    MissingAsset(AssetUuid),
    /// Playback capacity is exhausted.
    #[error("audio voice capacity reached")]
    Capacity,
    /// The backend or decoder rejected an operation.
    #[error("{0}")]
    Backend(String),
}

/// Playback and mixing, decoupled from the ECS and from the particular audio library.
pub trait AudioBackend: Send + Sync + 'static {
    /// Starts a voice and returns its ID.
    fn play(&mut self, sound: &PlaySound) -> Result<VoiceId, AudioError>;
    /// Stops a voice if still playing.
    fn stop(&mut self, voice: VoiceId);
    /// Applies updated settings to the bus, including already active voices.
    fn set_bus(&mut self, bus: AudioBus, settings: BusSettings);
    /// Moves the spatial listener in world coordinates.
    fn set_listener(&mut self, position: Vec3, orientation: Quat);
    /// Moves an active emitter.
    fn set_position(&mut self, voice: VoiceId, position: Vec3);
    /// Releases finished voices.
    fn collect_finished(&mut self);

    /// Identifies which backend implementation is active.
    fn kind(&self) -> AudioBackendKind {
        AudioBackendKind::Kira
    }

    /// Updates per-voice occlusion attenuation (`gain_scale` in `0..=1`, `low_pass_hz` in `20..=20000`).
    fn set_voice_occlusion(&mut self, _voice: VoiceId, _gain_scale: f32, _low_pass_hz: f32) {}

    /// Updates environmental room reverb properties driven by [`ReverbVolume`] zones.
    fn set_reverb_environment(&mut self, _env: ReverbEnvironment) {}

    /// Starts a live DSP graph voice (supported natively by [`FirewheelAudioBackend`]).
    fn play_graph(&mut self, _request: &PlayAudioGraph) -> Result<VoiceId, AudioError> {
        Err(AudioError::Backend(
            "active audio backend does not support DSP audio graphs".to_owned(),
        ))
    }

    /// Modulates a live DSP graph parameter on an active graph voice in real time.
    fn set_graph_param(&mut self, _voice: VoiceId, _name: &str, _value: f32) -> bool {
        false
    }
}

/// Runtime backend and preview session.
#[derive(Resource, Default)]
pub struct AudioEngine {
    backend: Option<Box<dyn AudioBackend>>,
    configured_backend: AudioBackendKind,
    device_enabled: bool,
    device_open_attempted: bool,
    preview: Option<(VoiceId, Option<Entity>)>,
    applied_buses: [Option<BusSettings>; AudioBus::ALL.len()],
    applied_reverb: Option<ReverbEnvironment>,
    entity_graph_voices: BTreeMap<Entity, VoiceId>,
}

impl AudioEngine {
    /// Uses an injected backend (for example a headless implementation).
    pub fn with_backend(backend: impl AudioBackend) -> Self {
        let kind = backend.kind();
        Self {
            backend: Some(Box::new(backend)),
            configured_backend: kind,
            ..Default::default()
        }
    }

    /// Whether an audio backend is active.
    pub fn available(&self) -> bool {
        self.backend.is_some()
    }

    /// Returns `true` if a hardware audio device open was attempted and failed.
    #[must_use]
    pub const fn device_open_failed(&self) -> bool {
        self.device_open_attempted && self.backend.is_none()
    }

    /// Lazily initializes the configured OS hardware audio backend when `options.device` is `true`
    /// and no backend is currently active. Returns `true` when an audio backend is available.
    pub fn ensure_device_open(&mut self, options: AudioOptions) -> bool {
        if self.backend.is_none() && self.configured_backend != options.backend {
            self.device_open_attempted = false;
        }
        self.configured_backend = options.backend;
        self.device_enabled = options.device;
        if self.backend.is_some() {
            return true;
        }
        if !options.device || self.device_open_attempted {
            return false;
        }
        self.device_open_attempted = true;
        match options.backend {
            AudioBackendKind::Kira => match KiraAudioBackend::<kira::DefaultBackend>::new() {
                Ok(backend) => {
                    self.backend = Some(Box::new(backend));
                    self.applied_buses = [None; AudioBus::ALL.len()];
                    self.applied_reverb = None;
                }
                Err(err) => tracing::warn!(%err, "failed to open Kira audio output"),
            },
            AudioBackendKind::Firewheel => match FirewheelAudioBackend::new() {
                Ok(backend) => {
                    self.backend = Some(Box::new(backend));
                    self.applied_buses = [None; AudioBus::ALL.len()];
                    self.applied_reverb = None;
                }
                Err(err) => tracing::warn!(%err, "failed to open Firewheel audio output"),
            },
        }
        self.backend.is_some()
    }

    fn try_open_configured_device(&mut self) {
        if !self.available() && self.device_enabled {
            self.ensure_device_open(AudioOptions {
                backend: self.configured_backend,
                device: self.device_enabled,
                gameplay: false,
            });
        }
    }

    /// Returns the active backend kind, or the configured backend kind when headless/unavailable.
    #[must_use]
    pub fn backend_kind(&self) -> AudioBackendKind {
        self.backend
            .as_deref()
            .map_or(self.configured_backend, AudioBackend::kind)
    }

    /// Plays through the active backend.
    pub fn play(&mut self, sound: &PlaySound) -> Result<VoiceId, AudioError> {
        self.backend
            .as_mut()
            .ok_or(AudioError::Unavailable)?
            .play(sound)
    }

    /// Instantiates and plays a DSP audio graph through the active backend.
    pub fn play_graph(&mut self, request: &PlayAudioGraph) -> Result<VoiceId, AudioError> {
        self.try_open_configured_device();
        self.backend
            .as_mut()
            .ok_or(AudioError::Unavailable)?
            .play_graph(request)
    }

    /// Modulates a parameter on a specific active DSP graph voice.
    pub fn set_graph_param(&mut self, voice: VoiceId, name: &str, value: f32) -> bool {
        self.backend
            .as_mut()
            .is_some_and(|backend| backend.set_graph_param(voice, name, value))
    }

    /// Modulates a live DSP graph parameter for the active graph voice owned by `entity`.
    pub fn set_entity_graph_param(&mut self, entity: Entity, name: &str, value: f32) -> bool {
        let Some(&voice) = self.entity_graph_voices.get(&entity) else {
            return false;
        };
        self.set_graph_param(voice, name, value)
    }

    /// Modulates a live DSP graph parameter across all currently active entity graph voices.
    pub fn set_all_graph_params(&mut self, name: &str, value: f32) -> bool {
        let voices: Vec<VoiceId> = self.entity_graph_voices.values().copied().collect();
        let mut any = false;
        for voice in voices {
            if self.set_graph_param(voice, name, value) {
                any = true;
            }
        }
        any
    }

    /// Stops a voice through the active backend.
    pub fn stop(&mut self, voice: VoiceId) {
        if let Some(backend) = &mut self.backend {
            backend.stop(voice);
        }
    }

    /// Streams one non-spatial preview via UI. Only one preview can play at a time.
    pub fn preview(&mut self, path: PathBuf) -> Result<(), AudioError> {
        self.try_open_configured_device();
        self.stop_preview();
        let voice = self.play(&PlaySound {
            path,
            bus: AudioBus::Ui,
            spatial: None,
            gain: 0.8,
            pitch: 1.,
            streaming: true,
            looping: false,
        })?;
        self.preview = Some((voice, None));
        Ok(())
    }

    /// Previews an authored emitter using its bus, spatial settings, and current scene position.
    pub fn preview_emitter(
        &mut self,
        entity: Entity,
        emitter: &AudioEmitter,
        path: PathBuf,
        position: Vec3,
    ) -> Result<(), AudioError> {
        self.try_open_configured_device();
        self.stop_preview();
        let voice = self.play(&emitter.sound(path, position))?;
        self.preview = Some((voice, Some(entity)));
        Ok(())
    }

    /// Stops any current preview.
    pub fn stop_preview(&mut self) {
        if let Some((voice, _)) = self.preview.take() {
            self.stop(voice);
        }
    }
}

/// Resolves an indexed audio clip. Arbitrary paths are never accepted by editor preview.
pub fn resolve_clip(registry: &AssetRegistry, uuid: AssetUuid) -> Result<PathBuf, AudioError> {
    registry
        .get(uuid)
        .filter(|record| record.kind == AssetKind::Audio)
        .and_then(|_| registry.resolve_abs_path(uuid))
        .ok_or(AudioError::MissingAsset(uuid))
}

/// Normalizes an authoring or emitter path to an asset-relative `.agraph.ron` key.
#[must_use]
pub fn normalize_audio_graph_path(raw: &str) -> Option<String> {
    let unified = raw.trim().replace('\\', "/");
    let key = unified.strip_prefix("assets/").unwrap_or(&unified);
    if key.split('/').any(|s| {
        s.is_empty()
            || s.starts_with('.')
            || s.ends_with(['.', ' '])
            || s.contains([':', '*', '?', '"', '<', '>', '|'])
            || s.chars().any(char::is_control)
    }) || !key.to_ascii_lowercase().ends_with(".agraph.ron")
    {
        return None;
    }
    Some(key.to_owned())
}

/// Resolves a graph in loose assets or materializes its indexed package entry.
#[must_use]
pub fn resolve_audio_graph_path(registry: &AssetRegistry, raw_path: &str) -> Option<PathBuf> {
    let key = normalize_audio_graph_path(raw_path)?;
    if registry.shared().is_packed() {
        return registry.resolve_abs_path(registry.get_by_path(&key)?.uuid);
    }
    let root = registry.assets_dir().canonicalize().ok()?;
    let path = root.join(key).canonicalize().ok()?;
    (path.starts_with(root) && path.is_file()).then_some(path)
}

/// Independently control backend selection, hardware initialization, and scene autoplay.
#[derive(Resource, Debug, Clone, Copy)]
pub struct AudioOptions {
    /// Selected audio backend (`Kira` or `Firewheel`).
    pub backend: AudioBackendKind,
    /// Attempt to initialize the system device on startup.
    pub device: bool,
    /// Activate gameplay audio emitters.
    pub gameplay: bool,
}

impl Default for AudioOptions {
    fn default() -> Self {
        Self {
            backend: AudioBackendKind::Kira,
            device: true,
            gameplay: true,
        }
    }
}

/// Installs mixer, DSP graph emitter, reverb volume, and physics raycast occlusion integration.
pub struct EngineAudioPlugin;

impl Plugin for EngineAudioPlugin {
    fn build(&self, app: &mut App) {
        register_components(app);
        app.init_resource::<AudioOptions>()
            .init_resource::<AudioEngine>()
            .init_resource::<AudioMixer>()
            .init_resource::<AudioOcclusionSettings>()
            .init_resource::<AudioOcclusionState>()
            .init_resource::<ActiveReverbState>()
            .init_resource::<ActiveEmitters>()
            .init_resource::<ActiveGraphEmitters>()
            .register_type::<AudioMixer>()
            .register_type::<AudioOcclusionSettings>()
            .add_systems(Startup, open_device)
            .add_systems(Update, update_mixer.in_set(EngineSet::Audio))
            .add_systems(
                PostUpdate,
                (sync_emitters, update_reverb_volumes, update_audio_occlusion)
                    .chain()
                    .after(TransformSystems::Propagate),
            );
    }
}

/// Registers authored components for serialization without opening a device.
pub fn register_components(app: &mut App) {
    app.register_type::<AudioEmitter>()
        .register_type::<AudioGraphEmitter>()
        .register_type::<ReverbVolume>()
        .register_type::<AudioListener>();
}

fn open_device(options: Res<AudioOptions>, mut audio: ResMut<AudioEngine>) {
    audio.configured_backend = options.backend;
    audio.device_enabled = options.device;
    // In Editor Edit mode (`device && !gameplay`), defer opening the OS audio device until
    // PIE Play (`options.gameplay == true`) or an audio preview is explicitly invoked.
    if options.device && options.gameplay && !audio.available() {
        audio.ensure_device_open(*options);
    }
}

fn effective_bus_settings(
    bus: AudioBus,
    base: BusSettings,
    reverb: &ReverbEnvironment,
) -> BusSettings {
    let base = base.sanitized();
    let apply_env = matches!(
        bus,
        AudioBus::Master | AudioBus::Sfx | AudioBus::Music | AudioBus::Voice
    );
    if !apply_env {
        return base;
    }
    let env_send = sane(reverb.reverb_send, 0.0, 0.0, 1.0);
    let env_lp = sane(reverb.low_pass_hz, 20_000.0, 20.0, 20_000.0);
    let reverb_amount = if bus == AudioBus::Master {
        base.reverb
    } else {
        (base.reverb + env_send).clamp(0.0, 1.0)
    };
    let low_pass_hz = if bus == AudioBus::Master {
        base.low_pass_hz
    } else {
        base.low_pass_hz.min(env_lp)
    };
    BusSettings {
        gain: base.gain,
        low_pass_hz,
        reverb: reverb_amount,
    }
    .sanitized()
}

fn apply_mixer_state(mixer: &AudioMixer, reverb: &ActiveReverbState, audio: &mut AudioEngine) {
    let Some(backend) = &mut audio.backend else {
        return;
    };
    if audio.applied_reverb != Some(reverb.current) {
        backend.set_reverb_environment(reverb.current);
        audio.applied_reverb = Some(reverb.current);
    }
    for (bus, applied) in AudioBus::ALL.into_iter().zip(&mut audio.applied_buses) {
        let effective = effective_bus_settings(bus, mixer.get(bus), &reverb.current);
        if *applied != Some(effective) {
            backend.set_bus(bus, effective);
            *applied = Some(effective);
        }
    }
}

fn update_mixer(
    options: Res<AudioOptions>,
    mixer: Res<AudioMixer>,
    reverb: Res<ActiveReverbState>,
    mut audio: ResMut<AudioEngine>,
) {
    let audio = audio.as_mut();
    audio.configured_backend = options.backend;
    audio.device_enabled = options.device;
    if options.device && options.gameplay && !audio.available() {
        audio.ensure_device_open(*options);
    }
    if audio.backend.is_none() {
        return;
    }
    if mixer.is_changed() || reverb.is_changed() || audio.applied_buses[0].is_none() {
        apply_mixer_state(&mixer, &reverb, audio);
    }
    if let Some(backend) = &mut audio.backend {
        backend.collect_finished();
    }
}

#[derive(Resource)]
struct ActiveEmitters {
    voices: BTreeMap<Entity, (AudioEmitter, Option<VoiceId>)>,
    rng: u64,
}

impl Default for ActiveEmitters {
    fn default() -> Self {
        Self {
            voices: BTreeMap::new(),
            rng: 0xa194_1a07_34dc_1e57,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct GraphVoiceConfig {
    graph_path: String,
    bus: AudioBus,
    space: AudioSpace,
    min_distance: f32,
    max_distance: f32,
}

struct ActiveGraphVoice {
    config: GraphVoiceConfig,
    voice: Option<VoiceId>,
    defaults: BTreeMap<String, f32>,
    applied_params: BTreeMap<String, f32>,
}

#[derive(Resource, Default)]
struct ActiveGraphEmitters {
    voices: BTreeMap<Entity, ActiveGraphVoice>,
}

fn variation(state: &mut u64, spread: f32) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    ((*state >> 40) as f32 / 8_388_608. - 1.) * sane(spread, 0., 0., 4.)
}

fn active_listener_pose(
    listeners: &Query<(Entity, &AudioListener, &GlobalTransform)>,
) -> (Option<Entity>, Vec3, Quat) {
    let listener = listeners
        .iter()
        .filter(|(_, l, _)| l.enabled)
        .max_by_key(|(e, l, _)| (l.priority, *e));
    if let Some((entity, _, transform)) = listener {
        (Some(entity), transform.translation(), transform.rotation())
    } else {
        (None, Vec3::ZERO, Quat::IDENTITY)
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_emitters(
    options: Res<AudioOptions>,
    mut audio: ResMut<AudioEngine>,
    registry: Option<Res<AssetRegistry>>,
    mut active: ResMut<ActiveEmitters>,
    mut active_graphs: ResMut<ActiveGraphEmitters>,
    emitters: Query<(Entity, &AudioEmitter, &GlobalTransform)>,
    graph_emitters: Query<(Entity, &AudioGraphEmitter, &GlobalTransform)>,
    listeners: Query<(Entity, &AudioListener, &GlobalTransform)>,
) {
    let audio = audio.as_mut();
    if options.device && options.gameplay && !audio.available() {
        audio.ensure_device_open(*options);
    }
    let Some(backend) = &mut audio.backend else {
        return;
    };
    if options.gameplay || audio.preview.is_some_and(|(_, entity)| entity.is_some()) {
        let (_, pos, rot) = active_listener_pose(&listeners);
        backend.set_listener(pos, rot);
    }
    if let Some((voice, Some(entity))) = audio.preview {
        if let Ok((_, _, transform)) = emitters.get(entity) {
            backend.set_position(voice, transform.translation());
        } else {
            backend.stop(voice);
            audio.preview = None;
        }
    }
    if !options.gameplay {
        for (_, (_, voice)) in std::mem::take(&mut active.voices) {
            if let Some(voice) = voice {
                backend.stop(voice);
            }
        }
        for (entity, entry) in std::mem::take(&mut active_graphs.voices) {
            if let Some(voice) = entry.voice {
                backend.stop(voice);
            }
            audio.entity_graph_voices.remove(&entity);
        }
        return;
    }

    let mut present = BTreeSet::new();
    for (entity, emitter, transform) in &emitters {
        let Some(uuid) = emitter.clip.filter(|_| emitter.autoplay) else {
            continue;
        };
        present.insert(entity);
        let position = transform.translation();
        if let Some((old, voice)) = active.voices.get(&entity)
            && old == emitter
        {
            if let Some(voice) = voice {
                backend.set_position(*voice, position);
            }
            continue;
        }
        if let Some((_, Some(voice))) = active.voices.remove(&entity) {
            backend.stop(voice);
        }
        let Some(path) = registry
            .as_ref()
            .and_then(|registry| resolve_clip(registry, uuid).ok())
        else {
            continue;
        };
        let mut sound = emitter.sound(path, position);
        sound.gain += variation(&mut active.rng, emitter.gain_variation);
        sound.pitch += variation(&mut active.rng, emitter.pitch_variation);
        let voice = match backend.play(&sound) {
            Ok(voice) => Some(voice),
            Err(AudioError::Capacity) => continue,
            Err(err) => {
                tracing::warn!(%err, %entity, "failed to play audio emitter");
                None
            }
        };
        active.voices.insert(entity, (emitter.clone(), voice));
    }
    active.voices.retain(|entity, (_, voice)| {
        if present.contains(entity) {
            return true;
        }
        if let Some(voice) = voice {
            backend.stop(*voice);
        }
        false
    });

    // Sync AudioGraphEmitter entities
    let mut present_graphs = BTreeSet::new();
    for (entity, emitter, transform) in &graph_emitters {
        if !emitter.enabled || !emitter.autoplay || emitter.graph_path.trim().is_empty() {
            continue;
        }
        present_graphs.insert(entity);
        let position = transform.translation();
        let cfg = GraphVoiceConfig {
            graph_path: emitter.graph_path.clone(),
            bus: emitter.bus,
            space: emitter.space,
            min_distance: emitter.min_distance,
            max_distance: emitter.max_distance,
        };

        if let Some(existing) = active_graphs.voices.get_mut(&entity)
            && existing.config == cfg
        {
            if let Some(voice) = existing.voice {
                backend.set_position(voice, position);
                existing.applied_params.retain(|name, _| {
                    if emitter.parameters.contains_key(name) {
                        return true;
                    }
                    if let Some(&value) = existing.defaults.get(name) {
                        backend.set_graph_param(voice, name, value);
                    }
                    false
                });
                for (name, &value) in &emitter.parameters {
                    if existing.applied_params.get(name).copied() != Some(value) {
                        backend.set_graph_param(voice, name, value);
                        existing.applied_params.insert(name.clone(), value);
                    }
                }
            }
            continue;
        }

        if let Some(old) = active_graphs.voices.remove(&entity) {
            if let Some(voice) = old.voice {
                backend.stop(voice);
            }
            audio.entity_graph_voices.remove(&entity);
        }

        let Some(reg) = registry.as_ref() else {
            continue;
        };
        let Some(abs_path) = resolve_audio_graph_path(reg, &emitter.graph_path) else {
            continue;
        };
        let Ok(raw) = fs::read_to_string(&abs_path) else {
            continue;
        };
        let Ok(spec) = deserialize_audio_graph_ron(&raw) else {
            continue;
        };
        let clips = load_graph_clips(&spec, reg);
        let defaults = spec
            .parameters
            .iter()
            .map(|p| (p.name.clone(), p.default_value))
            .collect();
        let request = PlayAudioGraph {
            graph: spec,
            bus: Some(emitter.bus),
            spatial: (emitter.space != AudioSpace::Global).then_some(SpatialSound {
                space: emitter.space,
                position,
                min_distance: emitter.min_distance,
                max_distance: emitter.max_distance,
            }),
            parameters: emitter.parameters.clone(),
            clips,
        };

        let voice = match backend.play_graph(&request) {
            Ok(voice) => Some(voice),
            Err(AudioError::Capacity) => continue,
            Err(err) => {
                tracing::warn!(%err, %entity, "failed to start audio graph emitter");
                None
            }
        };
        if let Some(voice_id) = voice {
            audio.entity_graph_voices.insert(entity, voice_id);
        }
        active_graphs.voices.insert(
            entity,
            ActiveGraphVoice {
                config: cfg,
                voice,
                defaults,
                applied_params: emitter.parameters.clone(),
            },
        );
    }

    active_graphs.voices.retain(|entity, entry| {
        if present_graphs.contains(entity) {
            return true;
        }
        if let Some(voice) = entry.voice {
            backend.stop(voice);
        }
        audio.entity_graph_voices.remove(entity);
        false
    });
}

/// Loads all [`DecodedClip`] assets referenced by `ClipPlayer` nodes inside `spec`.
#[must_use]
pub fn load_graph_clips(
    spec: &AudioGraphSpec,
    registry: &AssetRegistry,
) -> BTreeMap<AssetUuid, Arc<DecodedClip>> {
    let mut clips = BTreeMap::new();
    for node in &spec.nodes {
        if let AudioGraphNodeKind::ClipPlayer {
            clip: Some(uuid), ..
        } = node.kind
            && !clips.contains_key(&uuid)
            && let Ok(path) = resolve_clip(registry, uuid)
            && let Ok(decoded) = DecodedClip::from_file(&path)
        {
            clips.insert(uuid, Arc::new(decoded));
        }
    }
    clips
}

fn point_in_reverb_volume(
    listener_pos: Vec3,
    volume: &ReverbVolume,
    transform: &GlobalTransform,
) -> bool {
    let half = volume.half_extents.abs();
    if !half.is_finite() || !listener_pos.is_finite() {
        return false;
    }
    let (scale, rotation, translation) = transform.to_scale_rotation_translation();
    let local = rotation.inverse() * (listener_pos - translation);
    let sx = if scale.x.abs() > 1e-6 {
        scale.x.abs()
    } else {
        1.0
    };
    let sy = if scale.y.abs() > 1e-6 {
        scale.y.abs()
    } else {
        1.0
    };
    let sz = if scale.z.abs() > 1e-6 {
        scale.z.abs()
    } else {
        1.0
    };
    let hx = half.x * sx;
    let hy = half.y * sy;
    let hz = half.z * sz;
    match volume.space {
        AudioSpace::Scene2D => local.x.abs() <= hx && local.y.abs() <= hy,
        AudioSpace::Scene3D | AudioSpace::Global => {
            local.x.abs() <= hx && local.y.abs() <= hy && local.z.abs() <= hz
        }
    }
}

fn smooth_factor(rate: f32, dt: f32) -> f32 {
    if dt <= 0.0 || !dt.is_finite() || !rate.is_finite() || rate <= 0.0 {
        1.0
    } else {
        (1.0 - ops::exp(-rate * dt)).clamp(0.0, 1.0)
    }
}

fn update_reverb_volumes(
    time: Option<Res<Time>>,
    mixer: Res<AudioMixer>,
    mut audio: ResMut<AudioEngine>,
    mut reverb_state: ResMut<ActiveReverbState>,
    listeners: Query<(Entity, &AudioListener, &GlobalTransform)>,
    volumes: Query<(Entity, &ReverbVolume, &GlobalTransform)>,
) {
    let (_, listener_pos, _) = active_listener_pose(&listeners);
    let best = volumes
        .iter()
        .filter(|(_, vol, tf)| point_in_reverb_volume(listener_pos, vol, tf))
        .max_by_key(|(entity, vol, _)| (vol.priority, *entity));

    let (active_volume, active_priority, target) = if let Some((entity, vol, _)) = best {
        (
            Some(entity),
            Some(vol.priority),
            ReverbEnvironment {
                reverb_send: sane(vol.reverb_send, 0.0, 0.0, 1.0),
                room_size: sane(vol.room_size, 0.65, 0.0, 1.0),
                damping: sane(vol.damping, 0.4, 0.0, 1.0),
                low_pass_hz: sane(vol.low_pass_hz, 20_000.0, 20.0, 20_000.0),
            },
        )
    } else {
        (None, None, ReverbEnvironment::default())
    };

    let dt = time.as_deref().map_or(0.0, Time::delta_secs);
    let alpha = smooth_factor(reverb_state.blend_rate, dt);
    let cur = &mut reverb_state.current;
    cur.reverb_send += (target.reverb_send - cur.reverb_send) * alpha;
    cur.room_size += (target.room_size - cur.room_size) * alpha;
    cur.damping += (target.damping - cur.damping) * alpha;
    cur.low_pass_hz += (target.low_pass_hz - cur.low_pass_hz) * alpha;

    reverb_state.active_volume = active_volume;
    reverb_state.active_priority = active_priority;

    apply_mixer_state(&mixer, &reverb_state, audio.as_mut());
}

#[allow(clippy::too_many_arguments)]
fn update_audio_occlusion(
    time: Option<Res<Time>>,
    settings: Res<AudioOcclusionSettings>,
    mut audio: ResMut<AudioEngine>,
    mut state: ResMut<AudioOcclusionState>,
    active: Res<ActiveEmitters>,
    active_graphs: Res<ActiveGraphEmitters>,
    physics_2d: Option<Res<PhysicsWorld2D>>,
    physics_3d: Option<Res<PhysicsWorld3D>>,
    listeners: Query<(Entity, &AudioListener, &GlobalTransform)>,
    transforms: Query<&GlobalTransform>,
) {
    let (listener_entity, listener_pos, _) = active_listener_pose(&listeners);
    let dt = time.as_deref().map_or(0.0, Time::delta_secs);
    let alpha = smooth_factor(settings.smoothing_rate, dt);
    let occ_gain_target = sane(settings.occluded_gain_scale, 0.3, 0.0, 1.0);
    let occ_lp_target = sane(settings.occluded_low_pass_hz, 900.0, 20.0, 20_000.0);
    let min_dist = sane(settings.min_ray_distance, 0.05, 0.0, 100.0);

    let mut tracked: Vec<(Entity, VoiceId, AudioSpace)> = Vec::new();
    for (&entity, (emitter, voice)) in &active.voices {
        if let Some(voice) = voice
            && emitter.space != AudioSpace::Global
        {
            tracked.push((entity, *voice, emitter.space));
        }
    }
    for (&entity, entry) in &active_graphs.voices {
        if let Some(voice) = entry.voice
            && entry.config.space != AudioSpace::Global
        {
            tracked.push((entity, voice, entry.config.space));
        }
    }

    let mut seen = BTreeSet::new();

    for (entity, voice, space) in tracked {
        seen.insert(entity);
        let Ok(transform) = transforms.get(entity) else {
            continue;
        };
        let emitter_pos = transform.translation();

        let occluded = if !settings.enabled {
            false
        } else {
            ray_is_occluded(
                space,
                listener_entity,
                listener_pos,
                entity,
                emitter_pos,
                min_dist,
                physics_2d.as_deref(),
                physics_3d.as_deref(),
            )
        };

        let target_factor = if occluded { 1.0 } else { 0.0 };
        let prev = state
            .emitters
            .get(&entity)
            .map_or(target_factor, |e| e.factor);
        let factor = (prev + (target_factor - prev) * alpha).clamp(0.0, 1.0);
        let gain_scale = (1.0 + (occ_gain_target - 1.0) * factor).clamp(0.0, 1.0);
        let low_pass_hz = (20_000.0_f32 * ops::powf(occ_lp_target / 20_000.0_f32, factor))
            .clamp(20.0, 20_000.0);

        state.emitters.insert(
            entity,
            EntityOcclusion {
                occluded,
                factor,
                gain_scale,
                low_pass_hz,
            },
        );

        if let Some(backend) = audio.backend.as_deref_mut() {
            backend.set_voice_occlusion(voice, gain_scale, low_pass_hz);
        }
    }

    state.emitters.retain(|entity, _| seen.contains(entity));
}

#[allow(clippy::too_many_arguments)]
fn ray_is_occluded(
    space: AudioSpace,
    listener_entity: Option<Entity>,
    listener_pos: Vec3,
    emitter_entity: Entity,
    emitter_pos: Vec3,
    min_dist: f32,
    physics_2d: Option<&PhysicsWorld2D>,
    physics_3d: Option<&PhysicsWorld3D>,
) -> bool {
    let filter = CastFilter {
        layers: None,
        exclude: listener_entity,
        include_sensors: false,
    };

    match space {
        AudioSpace::Scene3D => {
            let Some(world) = physics_3d else {
                return false;
            };
            let delta = emitter_pos - listener_pos;
            let dist = delta.length();
            if !dist.is_finite() || dist <= min_dist {
                return false;
            }
            let Some(hit) = world.raycast(listener_pos, delta / dist, dist, filter) else {
                return false;
            };
            hit.entity != emitter_entity && hit.distance < dist - 1e-3
        }
        AudioSpace::Scene2D => {
            let Some(world) = physics_2d else {
                return false;
            };
            let origin = listener_pos.truncate();
            let target = emitter_pos.truncate();
            let delta = target - origin;
            let dist = delta.length();
            if !dist.is_finite() || dist <= min_dist {
                return false;
            }
            let Some(hit) = world.raycast(origin, delta / dist, dist, filter) else {
                return false;
            };
            hit.entity != emitter_entity && hit.distance < dist - 1e-3
        }
        AudioSpace::Global => false,
    }
}
