//! Server snapshot capture, baseline delta compression, spatial interest management, and client interpolation.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use bevy_ecs::component::Component;
use bevy_math::Vec3;
use engine_core::{AssetUuid, EntityGuid, WorldMode};

use crate::{
    prediction::PredictedKinematics,
    types::{ClientId, NetId, NetOwner, NetTick, NetValue},
    wire::{
        EntityDeltaRecord, EntitySpawnRecord, WireMessage, WireTransform, DELTA_KINEMATICS,
        DELTA_OWNER, DELTA_STATE, DELTA_TRANSFORM, DELTA_VISIBILITY,
    },
};

/// Authoritative snapshot of a single replicated entity at a server tick.
#[derive(Debug, Clone, PartialEq)]
pub struct EntitySnapshot {
    /// Authoritative network ID.
    pub net_id: NetId,
    /// Optional scene-authored `EntityGuid`.
    pub entity_guid: Option<EntityGuid>,
    /// Optional prefab UUID for dynamic client spawning.
    pub prefab_uuid: Option<AssetUuid>,
    /// Display name.
    pub name: String,
    /// Current authority/prediction owner.
    pub owner: NetOwner,
    /// Replicated world-space (Floating-Origin-compensated) transform.
    pub transform: WireTransform,
    /// Replicated visibility.
    pub visible: bool,
    /// Optional authoritative predicted kinematics.
    pub kinematics: Option<PredictedKinematics>,
    /// Replicated key-value state map.
    pub state: BTreeMap<String, NetValue>,
    /// Scheduling priority.
    pub priority: u8,
    /// Spatial relevancy radius (`0.0` = always relevant).
    pub relevancy_radius: f32,
    /// Which component groups are enabled for replication.
    pub replicate_transform: bool,
    /// Whether visibility is replicated.
    pub replicate_visibility: bool,
    /// Whether custom key-value state is replicated.
    pub replicate_state: bool,
}

impl EntitySnapshot {
    /// Converts this full snapshot into a wire [`EntitySpawnRecord`].
    #[must_use]
    pub fn to_spawn_record(&self) -> EntitySpawnRecord {
        EntitySpawnRecord {
            net_id: self.net_id,
            entity_guid: self.entity_guid,
            prefab_uuid: self.prefab_uuid,
            name: self.name.clone(),
            owner: self.owner,
            transform: self.transform,
            visible: self.visible,
            kinematics: self.kinematics,
            state: if self.replicate_state {
                self.state.clone()
            } else {
                BTreeMap::new()
            },
        }
    }

    /// Computes a compact [`EntityDeltaRecord`] relative to `baseline`, or `None` if unchanged.
    #[must_use]
    pub fn diff_from(&self, baseline: &Self) -> Option<EntityDeltaRecord> {
        let mut mask = 0_u8;
        let transform = if self.replicate_transform && !self.transform.approx_eq(&baseline.transform)
        {
            mask |= DELTA_TRANSFORM;
            Some(self.transform)
        } else {
            None
        };
        let visible = if self.replicate_visibility && self.visible != baseline.visible {
            mask |= DELTA_VISIBILITY;
            Some(self.visible)
        } else {
            None
        };
        let kinematics = match (self.kinematics, baseline.kinematics) {
            (Some(curr), Some(prev)) if !curr.approx_eq(&prev) => {
                mask |= DELTA_KINEMATICS;
                Some(curr)
            }
            (Some(curr), None) => {
                mask |= DELTA_KINEMATICS;
                Some(curr)
            }
            _ => None,
        };
        let owner = if self.owner != baseline.owner {
            mask |= DELTA_OWNER;
            Some(self.owner)
        } else {
            None
        };

        let mut state_upserts = BTreeMap::new();
        let mut state_removals = Vec::new();
        if self.replicate_state {
            for (k, v) in &self.state {
                let unchanged = baseline.state.get(k).is_some_and(|prev| prev.approx_eq(v));
                if !unchanged {
                    state_upserts.insert(k.clone(), v.clone());
                }
            }
            for k in baseline.state.keys() {
                if !self.state.contains_key(k) {
                    state_removals.push(k.clone());
                }
            }
            if !state_upserts.is_empty() || !state_removals.is_empty() {
                mask |= DELTA_STATE;
            }
        }

        if mask == 0 {
            return None;
        }
        Some(EntityDeltaRecord {
            net_id: self.net_id,
            mask,
            transform,
            visible,
            kinematics,
            owner,
            state_upserts,
            state_removals,
        })
    }
}

/// Complete authoritative snapshot of all replicated entities at a single server tick.
#[derive(Debug, Clone)]
pub struct WorldFrameSnapshot {
    /// Server fixed tick when this snapshot was captured.
    pub tick: NetTick,
    /// Server monotonic clock in seconds.
    pub server_time_secs: f64,
    /// Replicated entities indexed by [`NetId`].
    pub entities: BTreeMap<NetId, EntitySnapshot>,
}

/// Bounded ring buffer of historical authoritative server snapshots for delta compression.
#[derive(Debug)]
pub struct SnapshotRingBuffer {
    capacity: usize,
    frames: VecDeque<WorldFrameSnapshot>,
}

impl SnapshotRingBuffer {
    /// Creates a ring buffer retaining up to `capacity` historical frames.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.clamp(8, 128);
        Self {
            capacity: cap,
            frames: VecDeque::with_capacity(cap),
        }
    }

    /// Pushes a new frame, evicting the oldest if full.
    pub fn push(&mut self, frame: WorldFrameSnapshot) {
        if self.frames.len() >= self.capacity {
            self.frames.pop_front();
        }
        self.frames.push_back(frame);
    }

    /// Looks up a historical frame by exact [`NetTick`].
    #[must_use]
    pub fn get(&self, tick: NetTick) -> Option<&WorldFrameSnapshot> {
        self.frames.iter().rev().find(|f| f.tick == tick)
    }

    /// Returns the most recently recorded snapshot frame.
    #[must_use]
    pub fn latest(&self) -> Option<&WorldFrameSnapshot> {
        self.frames.back()
    }

    /// Clears all buffered snapshots.
    pub fn clear(&mut self) {
        self.frames.clear();
    }
}

/// Per-client interest-management relevancy tracking for accurate delta compression.
#[derive(Debug, Default)]
pub struct ClientRelevancyTracker {
    /// Entities currently considered relevant for this client (used for hysteresis).
    pub current_relevant: BTreeSet<NetId>,
    /// Historical relevant `NetId` sets keyed by server snapshot tick.
    history: VecDeque<(NetTick, BTreeSet<NetId>)>,
    /// Last snapshot tick acknowledged by the client.
    pub last_acked_snapshot_tick: Option<NetTick>,
}

impl ClientRelevancyTracker {
    const HISTORY_CAP: usize = 128;

    /// Records the client's acknowledged server snapshot tick.
    pub fn acknowledge_snapshot(&mut self, tick: NetTick) {
        if self
            .last_acked_snapshot_tick
            .is_none_or(|prev| tick.is_newer_than(prev))
        {
            self.last_acked_snapshot_tick = Some(tick);
        }
    }

    fn record_sent(&mut self, tick: NetTick, relevant: BTreeSet<NetId>) {
        if self.history.len() >= Self::HISTORY_CAP {
            self.history.pop_front();
        }
        self.current_relevant = relevant.clone();
        self.history.push_back((tick, relevant));
    }

    fn relevant_at(&self, tick: NetTick) -> Option<&BTreeSet<NetId>> {
        self.history
            .iter()
            .rev()
            .find(|(t, _)| *t == tick)
            .map(|(_, set)| set)
    }
}

/// Computes whether `entity` is spatially relevant to `client_id` viewing from `viewer_pos`.
///
/// Entities owned by `client_id` or with `relevancy_radius <= 0.0` are always relevant.
/// Previously relevant entities receive a 10% exit hysteresis margin to prevent boundary thrashing.
#[must_use]
pub fn is_entity_relevant(
    entity: &EntitySnapshot,
    client_id: ClientId,
    viewer_pos: Vec3,
    viewer_scale: f32,
    mode: WorldMode,
    was_relevant: bool,
) -> bool {
    if entity.owner.is_owned_by(client_id) || entity.relevancy_radius <= 0.0 {
        return true;
    }
    let effective_radius = entity.relevancy_radius * viewer_scale.max(0.1)
        * if was_relevant { 1.1 } else { 1.0 };
    let dist_sq = match mode {
        WorldMode::Mode2D => {
            let dx = entity.transform.translation.x - viewer_pos.x;
            let dy = entity.transform.translation.y - viewer_pos.y;
            dx * dx + dy * dy
        }
        WorldMode::Mode3D | WorldMode::Hybrid => {
            entity.transform.translation.distance_squared(viewer_pos)
        }
    };
    dist_sq <= effective_radius * effective_radius
}

/// Viewer parameters for spatial interest management when building a client snapshot.
#[derive(Debug, Clone, Copy)]
pub struct SnapshotViewContext {
    /// Recipient client identifier.
    pub client_id: ClientId,
    /// Client spatial viewer position in world coordinates.
    pub viewer_pos: Vec3,
    /// Multiplier applied to entity `relevancy_radius`.
    pub viewer_scale: f32,
    /// Active dimensional mode (`Mode2D` vs `Mode3D`/`Hybrid`).
    pub mode: WorldMode,
    /// Most recent client input tick authoritatively processed by the server.
    pub acked_input_tick: Option<NetTick>,
}

/// Builds an authoritative [`WireMessage::WorldSnapshot`] for `view.client_id`, applying spatial
/// relevancy culling and baseline delta compression when the client's acknowledged baseline is
/// still present in `ring`.
pub fn build_client_snapshot_message(
    view: SnapshotViewContext,
    current: &WorldFrameSnapshot,
    ring: &SnapshotRingBuffer,
    tracker: &mut ClientRelevancyTracker,
) -> WireMessage {
    let mut relevant_ids = BTreeSet::new();
    let mut ordered_relevant: Vec<&EntitySnapshot> = Vec::new();

    for entity in current.entities.values() {
        let was_rel = tracker.current_relevant.contains(&entity.net_id);
        if is_entity_relevant(
            entity,
            view.client_id,
            view.viewer_pos,
            view.viewer_scale,
            view.mode,
            was_rel,
        ) {
            relevant_ids.insert(entity.net_id);
            ordered_relevant.push(entity);
        }
    }
    // Sort by descending priority then ascending NetId for deterministic ordering.
    ordered_relevant.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.net_id.cmp(&b.net_id)));

    let baseline_pair = tracker
        .last_acked_snapshot_tick
        .and_then(|t| Some((t, ring.get(t)?, tracker.relevant_at(t)?)));

    let mut spawns = Vec::new();
    let mut updates = Vec::new();
    let mut despawns = Vec::new();
    let baseline_tick;

    if let Some((base_tick, base_frame, base_relevant)) = baseline_pair {
        baseline_tick = Some(base_tick);
        for entity in ordered_relevant {
            if !base_relevant.contains(&entity.net_id) {
                spawns.push(entity.to_spawn_record());
            } else if let Some(prev) = base_frame.entities.get(&entity.net_id) {
                if let Some(delta) = entity.diff_from(prev) {
                    updates.push(delta);
                }
            } else {
                spawns.push(entity.to_spawn_record());
            }
        }
        for &prev_id in base_relevant {
            if !relevant_ids.contains(&prev_id) {
                despawns.push(prev_id);
            }
        }
    } else {
        baseline_tick = None;
        for entity in ordered_relevant {
            spawns.push(entity.to_spawn_record());
        }
        for &prev_id in &tracker.current_relevant {
            if !relevant_ids.contains(&prev_id) {
                despawns.push(prev_id);
            }
        }
    }

    tracker.record_sent(current.tick, relevant_ids);

    WireMessage::WorldSnapshot {
        server_tick: current.tick,
        baseline_tick,
        acked_input_tick: view.acked_input_tick,
        server_time_secs: current.server_time_secs,
        spawns,
        updates,
        despawns,
    }
}

/// Single timestamped remote state sample stored in [`SnapshotInterpolationBuffer`].
#[derive(Debug, Clone, PartialEq)]
pub struct InterpolatedSample {
    /// Authoritative server clock timestamp in seconds.
    pub server_time_secs: f64,
    /// Server fixed tick.
    pub tick: NetTick,
    /// Sampled world transform.
    pub transform: WireTransform,
    /// Sampled visibility.
    pub visible: bool,
    /// Sampled custom replicated state.
    pub state: BTreeMap<String, NetValue>,
}

/// Client-side interpolation buffer attached to remote non-predicted replicated entities.
#[derive(Component, Debug, Clone, Default)]
pub struct SnapshotInterpolationBuffer {
    samples: VecDeque<InterpolatedSample>,
}

impl SnapshotInterpolationBuffer {
    const MAX_SAMPLES: usize = 32;

    /// Inserts a chronological snapshot sample, ignoring out-of-order samples older than the tail.
    pub fn push(&mut self, sample: InterpolatedSample) {
        if let Some(last) = self.samples.back() {
            if sample.server_time_secs < last.server_time_secs {
                return;
            }
            if sample.tick == last.tick {
                if let Some(back) = self.samples.back_mut() {
                    *back = sample;
                }
                return;
            }
        }
        if self.samples.len() >= Self::MAX_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
    }

    /// Returns the number of buffered samples.
    #[must_use]
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    /// Returns `true` when no samples have been buffered yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Returns the most recently received sample.
    #[must_use]
    pub fn latest(&self) -> Option<&InterpolatedSample> {
        self.samples.back()
    }

    /// Evaluates the smoothly interpolated transform, visibility, and state at `render_time_secs`.
    ///
    /// Clamps dead-reckoning extrapolation past the latest sample to `max_extrapolation_secs`.
    #[must_use]
    pub fn sample(
        &self,
        render_time_secs: f64,
        max_extrapolation_secs: f64,
    ) -> Option<(WireTransform, bool, &BTreeMap<String, NetValue>)> {
        let first = self.samples.front()?;
        let last = self.samples.back()?;

        if self.samples.len() == 1 || render_time_secs <= first.server_time_secs {
            return Some((first.transform, first.visible, &first.state));
        }

        if render_time_secs >= last.server_time_secs {
            let extra = (render_time_secs - last.server_time_secs)
                .clamp(0.0, max_extrapolation_secs.max(0.0));
            if extra <= 1e-6 {
                return Some((last.transform, last.visible, &last.state));
            }
            let prev = &self.samples[self.samples.len() - 2];
            let span = (last.server_time_secs - prev.server_time_secs).max(1e-4);
            let vel = (last.transform.translation - prev.transform.translation) / (span as f32);
            let mut extrapolated = last.transform;
            extrapolated.translation += vel * (extra as f32);
            return Some((extrapolated, last.visible, &last.state));
        }

        // Find bracketing pair `[a, b]` with `a.server_time_secs <= render_time_secs <= b.server_time_secs`.
        for idx in 0..self.samples.len() - 1 {
            let a = &self.samples[idx];
            let b = &self.samples[idx + 1];
            if render_time_secs >= a.server_time_secs && render_time_secs <= b.server_time_secs {
                let span = (b.server_time_secs - a.server_time_secs).max(1e-6);
                let alpha = ((render_time_secs - a.server_time_secs) / span).clamp(0.0, 1.0) as f32;
                let transform = WireTransform {
                    translation: a.transform.translation.lerp(b.transform.translation, alpha),
                    rotation: a.transform.rotation.slerp(b.transform.rotation, alpha),
                    scale: a.transform.scale.lerp(b.transform.scale, alpha),
                };
                return Some((transform, a.visible, &a.state));
            }
        }

        Some((last.transform, last.visible, &last.state))
    }
}
