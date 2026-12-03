//! Firewheel mixer and DSP graph backend behind the [`AudioBackend`] contract.

use std::{
    collections::BTreeMap,
    f32::consts::{FRAC_PI_4, SQRT_2},
    num::NonZeroU32,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use audioadapter_buffers::direct::InterleavedSlice;
use bevy_math::{ops, EulerRot, Quat, Vec3};
use crossbeam_channel::{bounded, unbounded, Sender};
use engine_project_settings::AudioBackendKind;
use firewheel::{
    backend::BackendProcessInfo,
    channel_config::{ChannelConfig, ChannelCount},
    cpal::{CpalConfig, CpalStream},
    event::{NodeEventType, ProcEvents},
    node::{
        AudioNode, AudioNodeInfo, AudioNodeProcessor, ConstructProcessorContext, EmptyConfig,
        NodeError, NodeID, ProcBuffers, ProcExtra, ProcInfo, ProcessStatus, StreamStatus,
    },
    processor::FirewheelProcessor,
    ActivateInfo, FirewheelConfig, FirewheelContext,
};

use crate::{
    dsp_graph::{
        compile_audio_graph, encode_reverb_event, BiquadMode, ClipPlayerNode, CompiledAudioGraph,
        DecodedClip, ReverbNode, ReverbProcessor, StereoBiquad,
    },
    sane, AudioBackend, AudioBus, AudioError, AudioSpace, BusSettings, PlayAudioGraph, PlaySound,
    ReverbEnvironment, SpatialSound, VoiceId,
};

const VOICE_LIMIT: usize = 64;
const HEADLESS_BLOCK_FRAMES: usize = 512;
const BUS_EVENT_TAG: u32 = 0x4255_5353; // "BUSS"
const VOICE_EVENT_TAG: u32 = 0x564F_4943; // "VOIC"

/// Mixer and DSP graph backend powered by `firewheel`.
pub struct FirewheelAudioBackend {
    tx: Sender<BackendCommand>,
    join: Mutex<Option<JoinHandle<()>>>,
    has_device: bool,
    sample_rate: u32,
}

impl FirewheelAudioBackend {
    /// Starts Firewheel with live CPAL hardware audio output.
    pub fn new() -> Result<Self, AudioError> {
        Self::spawn(InitMode::Device)
    }

    /// Starts Firewheel in deterministic headless mode without opening a physical audio device.
    pub fn new_headless(sample_rate: u32) -> Result<Self, AudioError> {
        Self::spawn(InitMode::Headless(sample_rate.max(8_000)))
    }

    /// Returns `true` when backed by a live CPAL output device rather than the headless processor.
    #[must_use]
    pub fn has_device(&self) -> bool {
        self.has_device
    }

    /// Returns the active Firewheel stream sample rate in Hz.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Renders `frames` stereo samples when running in headless mode.
    ///
    /// Returns an empty buffer when running on a live CPAL hardware thread.
    pub fn render_frames(&mut self, frames: usize) -> Vec<[f32; 2]> {
        let (reply_tx, reply_rx) = bounded(1);
        if self
            .tx
            .send(BackendCommand::RenderFrames {
                frames,
                reply: reply_tx,
            })
            .is_err()
        {
            return Vec::new();
        }
        reply_rx.recv().unwrap_or_default()
    }

    /// Returns the number of currently tracked voices (useful in tests and diagnostics).
    #[must_use]
    pub fn active_voice_count(&self) -> usize {
        let (reply_tx, reply_rx) = bounded(1);
        if self
            .tx
            .send(BackendCommand::ActiveVoiceCount { reply: reply_tx })
            .is_err()
        {
            return 0;
        }
        reply_rx.recv().unwrap_or(0)
    }

    fn spawn(mode: InitMode) -> Result<Self, AudioError> {
        let (cmd_tx, cmd_rx) = unbounded();
        let (init_tx, init_rx) = bounded::<Result<(bool, u32), AudioError>>(1);

        let handle = thread::Builder::new()
            .name("bevy9-firewheel".to_owned())
            .spawn(move || match ActorState::new(mode) {
                Ok(mut actor) => {
                    let info = (actor.has_device(), actor.sample_rate());
                    let _ = init_tx.send(Ok(info));
                    while let Ok(cmd) = cmd_rx.recv() {
                        if actor.handle(cmd) {
                            break;
                        }
                    }
                }
                Err(err) => {
                    let _ = init_tx.send(Err(err));
                }
            })
            .map_err(|err| {
                AudioError::Backend(format!("failed to spawn Firewheel thread: {err}"))
            })?;

        match init_rx.recv() {
            Ok(Ok((has_device, sample_rate))) => Ok(Self {
                tx: cmd_tx,
                join: Mutex::new(Some(handle)),
                has_device,
                sample_rate,
            }),
            Ok(Err(err)) => {
                let _ = handle.join();
                Err(err)
            }
            Err(_) => {
                let _ = handle.join();
                Err(AudioError::Backend(
                    "Firewheel audio thread terminated during startup".to_owned(),
                ))
            }
        }
    }
}

impl Drop for FirewheelAudioBackend {
    fn drop(&mut self) {
        let _ = self.tx.send(BackendCommand::Shutdown);
        if let Ok(mut guard) = self.join.lock()
            && let Some(handle) = guard.take()
        {
            let _ = handle.join();
        }
    }
}

impl AudioBackend for FirewheelAudioBackend {
    fn kind(&self) -> AudioBackendKind {
        AudioBackendKind::Firewheel
    }

    fn play(&mut self, sound: &PlaySound) -> Result<VoiceId, AudioError> {
        let (reply_tx, reply_rx) = bounded(1);
        self.tx
            .send(BackendCommand::Play {
                sound: sound.clone(),
                reply: reply_tx,
            })
            .map_err(|_| AudioError::Unavailable)?;
        reply_rx.recv().map_err(|_| AudioError::Unavailable)?
    }

    fn stop(&mut self, voice: VoiceId) {
        let _ = self.tx.send(BackendCommand::Stop(voice));
    }

    fn set_bus(&mut self, bus: AudioBus, settings: BusSettings) {
        let _ = self.tx.send(BackendCommand::SetBus(bus, settings));
    }

    fn set_listener(&mut self, position: Vec3, orientation: Quat) {
        let _ = self.tx.send(BackendCommand::SetListener {
            position,
            orientation,
        });
    }

    fn set_position(&mut self, voice: VoiceId, position: Vec3) {
        let _ = self
            .tx
            .send(BackendCommand::SetPosition { voice, position });
    }

    fn collect_finished(&mut self) {
        let _ = self.tx.send(BackendCommand::CollectFinished);
    }

    fn set_voice_occlusion(&mut self, voice: VoiceId, gain_scale: f32, low_pass_hz: f32) {
        let _ = self.tx.send(BackendCommand::SetVoiceOcclusion {
            voice,
            gain_scale,
            low_pass_hz,
        });
    }

    fn set_reverb_environment(&mut self, env: ReverbEnvironment) {
        let _ = self.tx.send(BackendCommand::SetReverbEnvironment(env));
    }

    fn play_graph(&mut self, request: &PlayAudioGraph) -> Result<VoiceId, AudioError> {
        let (reply_tx, reply_rx) = bounded(1);
        self.tx
            .send(BackendCommand::PlayGraph {
                request: request.clone(),
                reply: reply_tx,
            })
            .map_err(|_| AudioError::Unavailable)?;
        reply_rx.recv().map_err(|_| AudioError::Unavailable)?
    }

    fn set_graph_param(&mut self, voice: VoiceId, name: &str, value: f32) -> bool {
        let (reply_tx, reply_rx) = bounded(1);
        if self
            .tx
            .send(BackendCommand::SetGraphParam {
                voice,
                name: name.to_owned(),
                value,
                reply: reply_tx,
            })
            .is_err()
        {
            return false;
        }
        reply_rx.recv().unwrap_or(false)
    }
}

enum InitMode {
    Device,
    Headless(u32),
}

enum BackendCommand {
    Play {
        sound: PlaySound,
        reply: Sender<Result<VoiceId, AudioError>>,
    },
    PlayGraph {
        request: PlayAudioGraph,
        reply: Sender<Result<VoiceId, AudioError>>,
    },
    Stop(VoiceId),
    SetBus(AudioBus, BusSettings),
    SetListener {
        position: Vec3,
        orientation: Quat,
    },
    SetPosition {
        voice: VoiceId,
        position: Vec3,
    },
    SetVoiceOcclusion {
        voice: VoiceId,
        gain_scale: f32,
        low_pass_hz: f32,
    },
    SetReverbEnvironment(ReverbEnvironment),
    SetGraphParam {
        voice: VoiceId,
        name: String,
        value: f32,
        reply: Sender<bool>,
    },
    CollectFinished,
    RenderFrames {
        frames: usize,
        reply: Sender<Vec<[f32; 2]>>,
    },
    ActiveVoiceCount {
        reply: Sender<usize>,
    },
    Shutdown,
}

enum FirewheelDriver {
    Cpal(Box<CpalStream>),
    Headless {
        processor: Box<FirewheelProcessor>,
        sample_rate: u32,
        rendered_frames: u64,
    },
}

struct ActiveVoice {
    node_ids: Vec<NodeID>,
    stage_node: NodeID,
    spatial: Option<SpatialSound>,
    occlusion_gain: f32,
    occlusion_low_pass_hz: f32,
    finished: Option<Arc<AtomicBool>>,
    compiled: Option<CompiledAudioGraph>,
}

struct ActorState {
    // Drop the stream/processor first: the context waits for it during teardown.
    driver: FirewheelDriver,
    cx: FirewheelContext,
    master_bus: NodeID,
    sub_buses: BTreeMap<AudioBus, NodeID>,
    room_reverb: NodeID,
    listener_pos: Vec3,
    listener_rot: Quat,
    voices: BTreeMap<VoiceId, ActiveVoice>,
    next_id: u64,
}

impl ActorState {
    fn new(mode: InitMode) -> Result<Self, AudioError> {
        let mut cx = FirewheelContext::new(FirewheelConfig {
            num_graph_inputs: ChannelCount::ZERO,
            num_graph_outputs: ChannelCount::STEREO,
            ..Default::default()
        });

        let graph_out = cx.graph_out_node_id();
        let master_bus = cx.add_node(MasterBusNode, None).map_err(fw_error)?;
        cx.connect(master_bus, graph_out, &[(0, 0), (1, 1)], false)
            .map_err(fw_error)?;

        let room_reverb = cx
            .add_node(
                ReverbNode {
                    room_size: 0.65,
                    damping: 0.4,
                    mix: 1.0,
                },
                None,
            )
            .map_err(fw_error)?;
        cx.connect(room_reverb, master_bus, &[(0, 0), (1, 1)], false)
            .map_err(fw_error)?;

        let mut sub_buses = BTreeMap::new();
        for bus in AudioBus::ALL
            .into_iter()
            .filter(|&bus| bus != AudioBus::Master)
        {
            let strip = cx.add_node(BusStripNode, None).map_err(fw_error)?;
            cx.connect(strip, master_bus, &[(0, 0), (1, 1)], false)
                .map_err(fw_error)?;
            cx.connect(strip, room_reverb, &[(2, 0), (3, 1)], false)
                .map_err(fw_error)?;
            sub_buses.insert(bus, strip);
        }

        let driver = match mode {
            InitMode::Device => {
                let stream = CpalStream::new(&mut cx, CpalConfig::default()).map_err(fw_error)?;
                FirewheelDriver::Cpal(Box::new(stream))
            }
            InitMode::Headless(sample_rate) => {
                let processor = cx
                    .activate(ActivateInfo {
                        sample_rate: NonZeroU32::new(sample_rate).expect("non-zero sample rate"),
                        max_block_frames: NonZeroU32::new(HEADLESS_BLOCK_FRAMES as u32)
                            .expect("non-zero block frames"),
                        num_stream_in_channels: 0,
                        num_stream_out_channels: 2,
                        input_to_output_latency_seconds: 0.0,
                    })
                    .map_err(fw_error)?;
                FirewheelDriver::Headless {
                    processor: Box::new(processor),
                    sample_rate,
                    rendered_frames: 0,
                }
            }
        };

        let _ = cx.update();

        Ok(Self {
            cx,
            driver,
            master_bus,
            sub_buses,
            room_reverb,
            listener_pos: Vec3::ZERO,
            listener_rot: Quat::IDENTITY,
            voices: BTreeMap::new(),
            next_id: 0,
        })
    }

    fn has_device(&self) -> bool {
        matches!(self.driver, FirewheelDriver::Cpal(_))
    }

    fn sample_rate(&self) -> u32 {
        match &self.driver {
            FirewheelDriver::Cpal(stream) => stream.info().sample_rate.get(),
            FirewheelDriver::Headless { sample_rate, .. } => *sample_rate,
        }
    }

    fn bus_node(&self, bus: AudioBus) -> NodeID {
        self.sub_buses.get(&bus).copied().unwrap_or(self.master_bus)
    }

    fn handle(&mut self, cmd: BackendCommand) -> bool {
        match cmd {
            BackendCommand::Play { sound, reply } => {
                let res = self.play_clip(&sound);
                let _ = reply.send(res);
            }
            BackendCommand::PlayGraph { request, reply } => {
                let res = self.play_graph(&request);
                let _ = reply.send(res);
            }
            BackendCommand::Stop(id) => {
                self.stop_voice(id);
            }
            BackendCommand::SetBus(bus, settings) => {
                let settings = settings.sanitized();
                let target = self.bus_node(bus);
                self.cx.queue_event_for(
                    target,
                    encode_bus_event(settings.gain, settings.low_pass_hz, settings.reverb),
                );
                let _ = self.cx.update();
            }
            BackendCommand::SetListener {
                position,
                orientation,
            } => {
                self.listener_pos = if position.is_finite() {
                    position
                } else {
                    Vec3::ZERO
                };
                self.listener_rot =
                    if orientation.is_finite() && orientation.length_squared() > 1e-8 {
                        orientation.normalize()
                    } else {
                        Quat::IDENTITY
                    };
                self.refresh_all_spatial_voices();
                let _ = self.cx.update();
            }
            BackendCommand::SetPosition { voice, position } => {
                if let Some(entry) = self.voices.get_mut(&voice)
                    && let Some(spatial) = entry.spatial.as_mut()
                {
                    spatial.position = if position.is_finite() {
                        position
                    } else {
                        Vec3::ZERO
                    };
                    let (gain_l, gain_r) = compute_spatial_gains(
                        Some(*spatial),
                        self.listener_pos,
                        self.listener_rot,
                        entry.occlusion_gain,
                    );
                    self.cx.queue_event_for(
                        entry.stage_node,
                        encode_voice_stage_event(gain_l, gain_r, entry.occlusion_low_pass_hz),
                    );
                    let _ = self.cx.update();
                }
            }
            BackendCommand::SetVoiceOcclusion {
                voice,
                gain_scale,
                low_pass_hz,
            } => {
                if let Some(entry) = self.voices.get_mut(&voice) {
                    entry.occlusion_gain = sane(gain_scale, 1.0, 0.0, 1.0);
                    entry.occlusion_low_pass_hz = sane(low_pass_hz, 20_000.0, 20.0, 20_000.0);
                    let (gain_l, gain_r) = compute_spatial_gains(
                        entry.spatial,
                        self.listener_pos,
                        self.listener_rot,
                        entry.occlusion_gain,
                    );
                    self.cx.queue_event_for(
                        entry.stage_node,
                        encode_voice_stage_event(gain_l, gain_r, entry.occlusion_low_pass_hz),
                    );
                    let _ = self.cx.update();
                }
            }
            BackendCommand::SetReverbEnvironment(env) => {
                let room_size = sane(env.room_size, 0.65, 0.0, 1.0);
                let damping = sane(env.damping, 0.4, 0.0, 1.0);
                for target in [self.room_reverb, self.master_bus] {
                    self.cx
                        .queue_event_for(target, encode_reverb_event(room_size, damping, 1.0));
                }
                let _ = self.cx.update();
            }
            BackendCommand::SetGraphParam {
                voice,
                name,
                value,
                reply,
            } => {
                let updated = self
                    .voices
                    .get(&voice)
                    .and_then(|entry| entry.compiled.as_ref())
                    .is_some_and(|compiled| compiled.set_param(&mut self.cx, &name, value));
                if updated {
                    let _ = self.cx.update();
                }
                let _ = reply.send(updated);
            }
            BackendCommand::CollectFinished => {
                self.collect_finished();
                if let FirewheelDriver::Cpal(stream) = &mut self.driver {
                    stream.log_status();
                }
                let _ = self.cx.update();
            }
            BackendCommand::RenderFrames { frames, reply } => {
                let out = self.render_headless_frames(frames);
                let _ = reply.send(out);
            }
            BackendCommand::ActiveVoiceCount { reply } => {
                self.collect_finished();
                let _ = reply.send(self.voices.len());
            }
            BackendCommand::Shutdown => return true,
        }
        false
    }

    fn play_clip(&mut self, sound: &PlaySound) -> Result<VoiceId, AudioError> {
        self.collect_finished();
        if self.voices.len() >= VOICE_LIMIT {
            return Err(AudioError::Capacity);
        }

        let clip = Arc::new(DecodedClip::from_file(&sound.path)?);
        let finished = Arc::new(AtomicBool::new(false));
        let spatial = sound.spatial.filter(|s| s.space != AudioSpace::Global);
        let (gain_l, gain_r) =
            compute_spatial_gains(spatial, self.listener_pos, self.listener_rot, 1.0);

        let stage_node = self
            .cx
            .add_node(
                VoiceStageNode {
                    gain_l,
                    gain_r,
                    low_pass_hz: 20_000.0,
                },
                None,
            )
            .map_err(fw_error)?;

        let player_node = self
            .cx
            .add_node(
                ClipPlayerNode {
                    clip: Some(clip),
                    gain: sane(sound.gain, 1.0, 0.0, 4.0),
                    pitch: sane(sound.pitch, 1.0, 0.125, 4.0),
                    looping: sound.looping,
                    finished: Some(finished.clone()),
                },
                None,
            )
            .map_err(|err| {
                let _ = self.cx.remove_node(stage_node);
                fw_error(err)
            })?;

        let bus_node = self.bus_node(sound.bus);
        if let Err(err) = self
            .cx
            .connect(player_node, stage_node, &[(0, 0), (1, 1)], false)
            .and_then(|_| {
                self.cx
                    .connect(stage_node, bus_node, &[(0, 0), (1, 1)], false)
            })
        {
            let _ = self.cx.remove_node(player_node);
            let _ = self.cx.remove_node(stage_node);
            return Err(fw_error(err));
        }

        let _ = self.cx.update();

        let id = VoiceId(self.next_id);
        self.next_id = self.next_id.wrapping_add(1);
        self.voices.insert(
            id,
            ActiveVoice {
                node_ids: vec![player_node, stage_node],
                stage_node,
                spatial,
                occlusion_gain: 1.0,
                occlusion_low_pass_hz: 20_000.0,
                finished: Some(finished),
                compiled: None,
            },
        );
        Ok(id)
    }

    fn play_graph(&mut self, request: &PlayAudioGraph) -> Result<VoiceId, AudioError> {
        self.collect_finished();
        if self.voices.len() >= VOICE_LIMIT {
            return Err(AudioError::Capacity);
        }

        let spatial = request.spatial.filter(|s| s.space != AudioSpace::Global);
        let (gain_l, gain_r) =
            compute_spatial_gains(spatial, self.listener_pos, self.listener_rot, 1.0);

        let stage_node = self
            .cx
            .add_node(
                VoiceStageNode {
                    gain_l,
                    gain_r,
                    low_pass_hz: 20_000.0,
                },
                None,
            )
            .map_err(fw_error)?;

        let compiled = match compile_audio_graph(
            &mut self.cx,
            &request.graph,
            stage_node,
            &request.clips,
            &request.parameters,
        ) {
            Ok(compiled) => compiled,
            Err(errors) => {
                let _ = self.cx.remove_node(stage_node);
                let msg = errors
                    .into_iter()
                    .map(|e| e.message)
                    .collect::<Vec<_>>()
                    .join("; ");
                return Err(AudioError::Backend(format!("audio graph invalid: {msg}")));
            }
        };

        let bus = request.bus.unwrap_or(compiled.output_bus);
        let bus_node = self.bus_node(bus);
        if let Err(err) = self
            .cx
            .connect(stage_node, bus_node, &[(0, 0), (1, 1)], false)
        {
            for id in &compiled.node_ids {
                let _ = self.cx.remove_node(*id);
            }
            let _ = self.cx.remove_node(stage_node);
            return Err(fw_error(err));
        }

        let _ = self.cx.update();

        let mut all_nodes = compiled.node_ids.clone();
        all_nodes.push(stage_node);

        let id = VoiceId(self.next_id);
        self.next_id = self.next_id.wrapping_add(1);
        self.voices.insert(
            id,
            ActiveVoice {
                node_ids: all_nodes,
                stage_node,
                spatial,
                occlusion_gain: 1.0,
                occlusion_low_pass_hz: 20_000.0,
                finished: None,
                compiled: Some(compiled),
            },
        );
        Ok(id)
    }

    fn stop_voice(&mut self, id: VoiceId) {
        if let Some(voice) = self.voices.remove(&id) {
            for node_id in voice.node_ids {
                let _ = self.cx.remove_node(node_id);
            }
            let _ = self.cx.update();
        }
    }

    fn collect_finished(&mut self) {
        let finished_ids: Vec<VoiceId> = self
            .voices
            .iter()
            .filter_map(|(&id, voice)| {
                voice
                    .finished
                    .as_ref()
                    .is_some_and(|flag| flag.load(Ordering::Relaxed))
                    .then_some(id)
            })
            .collect();
        if !finished_ids.is_empty() {
            for id in finished_ids {
                if let Some(voice) = self.voices.remove(&id) {
                    for node_id in voice.node_ids {
                        let _ = self.cx.remove_node(node_id);
                    }
                }
            }
            let _ = self.cx.update();
        }
    }

    fn refresh_all_spatial_voices(&mut self) {
        for voice in self.voices.values() {
            if voice.spatial.is_some() {
                let (gain_l, gain_r) = compute_spatial_gains(
                    voice.spatial,
                    self.listener_pos,
                    self.listener_rot,
                    voice.occlusion_gain,
                );
                self.cx.queue_event_for(
                    voice.stage_node,
                    encode_voice_stage_event(gain_l, gain_r, voice.occlusion_low_pass_hz),
                );
            }
        }
    }

    fn render_headless_frames(&mut self, frames: usize) -> Vec<[f32; 2]> {
        let _ = self.cx.update();
        let FirewheelDriver::Headless {
            processor,
            sample_rate,
            rendered_frames,
        } = &mut self.driver
        else {
            return Vec::new();
        };

        let mut out = Vec::with_capacity(frames);
        let mut remaining = frames;
        let mut interleaved = vec![0.0f32; HEADLESS_BLOCK_FRAMES * 2];

        while remaining > 0 {
            let chunk = remaining.min(HEADLESS_BLOCK_FRAMES);
            let slice = &mut interleaved[..chunk * 2];
            slice.fill(0.0);

            let input_adapter =
                InterleavedSlice::new(&[], 0, chunk).expect("empty 0-channel input slice is valid");
            let mut output_adapter = InterleavedSlice::new_mut(slice, 2, chunk)
                .expect("stereo output slice matches frame count");

            processor.process(
                &input_adapter,
                &mut output_adapter,
                BackendProcessInfo {
                    frames: chunk,
                    process_timestamp: None,
                    duration_since_stream_start: Duration::from_secs_f64(
                        *rendered_frames as f64 / f64::from(*sample_rate),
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
            *rendered_frames += chunk as u64;
            remaining -= chunk;
        }
        out
    }
}

fn fw_error(err: impl std::fmt::Display) -> AudioError {
    AudioError::Backend(format!("Firewheel: {err}"))
}

fn compute_spatial_gains(
    spatial: Option<SpatialSound>,
    listener_pos: Vec3,
    listener_rot: Quat,
    occlusion_gain: f32,
) -> (f32, f32) {
    let occ = sane(occlusion_gain, 1.0, 0.0, 1.0);
    let Some(spatial) = spatial.filter(|s| s.space != AudioSpace::Global) else {
        return (occ, occ);
    };

    let min = sane(spatial.min_distance, 1.0, 0.0, 1e8);
    let max = sane(spatial.max_distance, 100.0, 0.0, 1e9).max(min + 1e-4);

    let (delta, right) = if spatial.space == AudioSpace::Scene2D {
        let lp = listener_pos.truncate().extend(0.0);
        let ep = spatial.position.truncate().extend(0.0);
        let yaw = listener_rot.to_euler(EulerRot::ZYX).0;
        let rot_2d = Quat::from_rotation_z(yaw);
        (ep - lp, rot_2d * Vec3::X)
    } else {
        (spatial.position - listener_pos, listener_rot * Vec3::X)
    };

    let dist = delta.length();
    let atten = if dist <= min {
        1.0
    } else if dist >= max {
        0.0
    } else {
        1.0 - (dist - min) / (max - min)
    };

    let pan = if dist > 1e-5 {
        (delta / dist).dot(right).clamp(-1.0, 1.0)
    } else {
        0.0
    };

    let angle = (pan + 1.0) * FRAC_PI_4;
    let pan_l = (ops::cos(angle) * SQRT_2).min(1.0);
    let pan_r = (ops::sin(angle) * SQRT_2).min(1.0);
    let total = atten * occ;
    (pan_l * total, pan_r * total)
}

// ============================================================================
// Internal Firewheel Mixer & Voice Stage AudioNodes
// ============================================================================

fn encode_bus_event(gain: f32, low_pass_hz: f32, reverb: f32) -> NodeEventType {
    let mut bytes = [0u8; 36];
    bytes[0..4].copy_from_slice(&BUS_EVENT_TAG.to_le_bytes());
    bytes[4..8].copy_from_slice(&gain.to_le_bytes());
    bytes[8..12].copy_from_slice(&low_pass_hz.to_le_bytes());
    bytes[12..16].copy_from_slice(&reverb.to_le_bytes());
    NodeEventType::CustomBytes(bytes)
}

fn decode_bus_event(event: &NodeEventType) -> Option<(f32, f32, f32)> {
    let NodeEventType::CustomBytes(bytes) = event else {
        return None;
    };
    let tag = u32::from_le_bytes(bytes[0..4].try_into().ok()?);
    if tag != BUS_EVENT_TAG {
        return None;
    }
    Some((
        f32::from_le_bytes(bytes[4..8].try_into().ok()?),
        f32::from_le_bytes(bytes[8..12].try_into().ok()?),
        f32::from_le_bytes(bytes[12..16].try_into().ok()?),
    ))
}

fn encode_voice_stage_event(gain_l: f32, gain_r: f32, low_pass_hz: f32) -> NodeEventType {
    let mut bytes = [0u8; 36];
    bytes[0..4].copy_from_slice(&VOICE_EVENT_TAG.to_le_bytes());
    bytes[4..8].copy_from_slice(&gain_l.to_le_bytes());
    bytes[8..12].copy_from_slice(&gain_r.to_le_bytes());
    bytes[12..16].copy_from_slice(&low_pass_hz.to_le_bytes());
    NodeEventType::CustomBytes(bytes)
}

fn decode_voice_stage_event(event: &NodeEventType) -> Option<(f32, f32, f32)> {
    let NodeEventType::CustomBytes(bytes) = event else {
        return None;
    };
    let tag = u32::from_le_bytes(bytes[0..4].try_into().ok()?);
    if tag != VOICE_EVENT_TAG {
        return None;
    }
    Some((
        f32::from_le_bytes(bytes[4..8].try_into().ok()?),
        f32::from_le_bytes(bytes[8..12].try_into().ok()?),
        f32::from_le_bytes(bytes[12..16].try_into().ok()?),
    ))
}

#[derive(Default)]
struct BusStripNode;

impl AudioNode for BusStripNode {
    type Configuration = EmptyConfig;

    fn info(&self, _: &Self::Configuration) -> Result<AudioNodeInfo, NodeError> {
        Ok(AudioNodeInfo::new()
            .debug_name("bevy9_bus_strip")
            .channel_config(ChannelConfig::new(2, 4)))
    }

    fn construct_processor(
        &self,
        _: &Self::Configuration,
        cx: ConstructProcessorContext,
    ) -> Result<impl AudioNodeProcessor, NodeError> {
        let sr = cx.stream_info.sample_rate.get() as f32;
        Ok(BusStripProcessor {
            gain: 1.0,
            low_pass_hz: 20_000.0,
            reverb_send: 0.0,
            filter: StereoBiquad::new(BiquadMode::LowPass, 20_000.0, 0.707, sr),
        })
    }
}

struct BusStripProcessor {
    gain: f32,
    low_pass_hz: f32,
    reverb_send: f32,
    filter: StereoBiquad,
}

impl AudioNodeProcessor for BusStripProcessor {
    fn events(&mut self, _: &ProcInfo, events: &mut ProcEvents<'_>, _: &mut ProcExtra) {
        for event in events.drain() {
            if let Some((gain, lp, reverb)) = decode_bus_event(&event) {
                self.gain = gain.clamp(0.0, 1.0);
                self.low_pass_hz = lp.clamp(20.0, 20_000.0);
                self.reverb_send = reverb.clamp(0.0, 1.0);
            }
        }
    }

    fn process(
        &mut self,
        info: &ProcInfo,
        buffers: ProcBuffers<'_, '_>,
        _: &mut ProcExtra,
    ) -> ProcessStatus {
        let sr = info.sample_rate.get() as f32;
        let use_filter = self.low_pass_hz < 19_999.0;
        if use_filter {
            self.filter.update(self.low_pass_hz, 0.707, sr);
        }

        let in_l = buffers.inputs[0];
        let in_r = buffers.inputs[1];
        let (dry_l, rest) = buffers.outputs.split_at_mut(1);
        let (dry_r, rest) = rest.split_at_mut(1);
        let (wet_l, wet_r) = rest.split_at_mut(1);
        let dry_l = &mut dry_l[0];
        let dry_r = &mut dry_r[0];
        let wet_l = &mut wet_l[0];
        let wet_r = &mut wet_r[0];

        for i in 0..info.frames {
            let mut l = in_l[i] * self.gain;
            let mut r = in_r[i] * self.gain;
            if use_filter {
                l = self.filter.process_sample(0, l);
                r = self.filter.process_sample(1, r);
            }
            dry_l[i] = l;
            dry_r[i] = r;
            wet_l[i] = l * self.reverb_send;
            wet_r[i] = r * self.reverb_send;
        }
        ProcessStatus::OutputsModified
    }
}

#[derive(Default)]
struct MasterBusNode;

impl AudioNode for MasterBusNode {
    type Configuration = EmptyConfig;

    fn info(&self, _: &Self::Configuration) -> Result<AudioNodeInfo, NodeError> {
        Ok(AudioNodeInfo::new()
            .debug_name("bevy9_master_bus")
            .channel_config(ChannelConfig::new(2, 2)))
    }

    fn construct_processor(
        &self,
        _: &Self::Configuration,
        cx: ConstructProcessorContext,
    ) -> Result<impl AudioNodeProcessor, NodeError> {
        let sr = cx.stream_info.sample_rate.get() as f32;
        Ok(MasterBusProcessor {
            gain: 1.0,
            low_pass_hz: 20_000.0,
            reverb_mix: 0.0,
            filter: StereoBiquad::new(BiquadMode::LowPass, 20_000.0, 0.707, sr),
            reverb: ReverbProcessor::new(sr, 0.65, 0.4, 0.0),
        })
    }
}

struct MasterBusProcessor {
    gain: f32,
    low_pass_hz: f32,
    reverb_mix: f32,
    filter: StereoBiquad,
    reverb: ReverbProcessor,
}

impl AudioNodeProcessor for MasterBusProcessor {
    fn events(&mut self, _: &ProcInfo, events: &mut ProcEvents<'_>, _: &mut ProcExtra) {
        for event in events.drain() {
            if let Some((gain, lp, reverb)) = decode_bus_event(&event) {
                self.gain = gain.clamp(0.0, 1.0);
                self.low_pass_hz = lp.clamp(20.0, 20_000.0);
                self.reverb_mix = reverb.clamp(0.0, 1.0);
            } else if let Some((room_size, damping, _)) =
                crate::dsp_graph::decode_reverb_event(&event)
            {
                self.reverb.set_params(room_size, damping, self.reverb_mix);
            }
        }
    }

    fn process(
        &mut self,
        info: &ProcInfo,
        buffers: ProcBuffers<'_, '_>,
        _: &mut ProcExtra,
    ) -> ProcessStatus {
        let sr = info.sample_rate.get() as f32;
        let use_filter = self.low_pass_hz < 19_999.0;
        if use_filter {
            self.filter.update(self.low_pass_hz, 0.707, sr);
        }

        let in_l = buffers.inputs[0];
        let in_r = buffers.inputs[1];
        let (out_l, rest) = buffers.outputs.split_at_mut(1);
        let out_l = &mut out_l[0];
        let out_r = &mut rest[0];

        for i in 0..info.frames {
            let (mut l, mut r) = if self.reverb_mix > 0.001 {
                self.reverb
                    .process_stereo_sample(in_l[i], in_r[i], self.reverb_mix)
            } else {
                (in_l[i], in_r[i])
            };
            l *= self.gain;
            r *= self.gain;
            if use_filter {
                l = self.filter.process_sample(0, l);
                r = self.filter.process_sample(1, r);
            }
            out_l[i] = l;
            out_r[i] = r;
        }
        ProcessStatus::OutputsModified
    }
}

struct VoiceStageNode {
    gain_l: f32,
    gain_r: f32,
    low_pass_hz: f32,
}

impl AudioNode for VoiceStageNode {
    type Configuration = EmptyConfig;

    fn info(&self, _: &Self::Configuration) -> Result<AudioNodeInfo, NodeError> {
        Ok(AudioNodeInfo::new()
            .debug_name("bevy9_voice_stage")
            .channel_config(ChannelConfig::new(2, 2)))
    }

    fn construct_processor(
        &self,
        _: &Self::Configuration,
        cx: ConstructProcessorContext,
    ) -> Result<impl AudioNodeProcessor, NodeError> {
        let sr = cx.stream_info.sample_rate.get() as f32;
        Ok(VoiceStageProcessor {
            gain_l: self.gain_l,
            gain_r: self.gain_r,
            low_pass_hz: self.low_pass_hz,
            filter: StereoBiquad::new(BiquadMode::LowPass, self.low_pass_hz, 0.707, sr),
        })
    }
}

struct VoiceStageProcessor {
    gain_l: f32,
    gain_r: f32,
    low_pass_hz: f32,
    filter: StereoBiquad,
}

impl AudioNodeProcessor for VoiceStageProcessor {
    fn events(&mut self, _: &ProcInfo, events: &mut ProcEvents<'_>, _: &mut ProcExtra) {
        for event in events.drain() {
            if let Some((gl, gr, lp)) = decode_voice_stage_event(&event) {
                self.gain_l = gl.clamp(0.0, 2.0);
                self.gain_r = gr.clamp(0.0, 2.0);
                self.low_pass_hz = lp.clamp(20.0, 20_000.0);
            }
        }
    }

    fn process(
        &mut self,
        info: &ProcInfo,
        buffers: ProcBuffers<'_, '_>,
        _: &mut ProcExtra,
    ) -> ProcessStatus {
        let sr = info.sample_rate.get() as f32;
        let use_filter = self.low_pass_hz < 19_999.0;
        if use_filter {
            self.filter.update(self.low_pass_hz, 0.707, sr);
        }

        let in_l = buffers.inputs[0];
        let in_r = buffers.inputs[1];
        let (out_l, rest) = buffers.outputs.split_at_mut(1);
        let out_l = &mut out_l[0];
        let out_r = &mut rest[0];

        for i in 0..info.frames {
            let mut l = in_l[i] * self.gain_l;
            let mut r = in_r[i] * self.gain_r;
            if use_filter {
                l = self.filter.process_sample(0, l);
                r = self.filter.process_sample(1, r);
            }
            out_l[i] = l;
            out_r[i] = r;
        }
        ProcessStatus::OutputsModified
    }
}
