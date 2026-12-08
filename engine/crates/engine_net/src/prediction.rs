//! Deterministic client-side input prediction, redundant input transmission, and server reconciliation.

use std::collections::{BTreeMap, VecDeque};

use bevy_ecs::{component::Component, resource::Resource};
use bevy_math::Vec3;
use bevy_reflect::{std_traits::ReflectDefault, Reflect};
use serde::{Deserialize, Serialize};

use crate::{
    components::PredictedController,
    types::{ClientId, NetId, NetTick},
    wire::TimestampedInput,
};

/// Deterministic player input sampled once per fixed network tick.
#[derive(Debug, Clone, Copy, Default, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Default, Clone, PartialEq)]
pub struct PredictedInput {
    /// Desired movement direction (`XZ` in 3D, `XY` in 2D); clamped to unit length on simulation.
    pub move_axis: Vec3,
    /// Jump button state.
    pub jump: bool,
    /// Sprint modifier state.
    pub sprint: bool,
    /// Custom gameplay action bitmask.
    pub action_bits: u32,
}

impl PredictedInput {
    /// Returns a sanitized copy with non-finite components zeroed and length clamped to `<= 1.0`.
    #[must_use]
    pub fn sanitized(self) -> Self {
        let mut axis = if self.move_axis.is_finite() {
            self.move_axis
        } else {
            Vec3::ZERO
        };
        let len_sq = axis.length_squared();
        if len_sq > 1.0 {
            axis /= len_sq.sqrt();
        }
        Self {
            move_axis: axis,
            jump: self.jump,
            sprint: self.sprint,
            action_bits: self.action_bits,
        }
    }
}

/// Authoritative and predicted kinematic state of a [`PredictedController`] entity.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Default, Clone, PartialEq)]
pub struct PredictedKinematics {
    /// Logical simulation position.
    pub position: Vec3,
    /// Current linear velocity.
    pub velocity: Vec3,
    /// Whether the controller is currently resting on `ground_y`.
    pub grounded: bool,
}

impl PredictedKinematics {
    /// Returns `true` if `self` matches `other` within wire tolerance.
    #[must_use]
    pub fn approx_eq(&self, other: &Self) -> bool {
        self.position.abs_diff_eq(other.position, 1e-4)
            && self.velocity.abs_diff_eq(other.velocity, 1e-4)
            && self.grounded == other.grounded
    }
}

/// Programmatic or keyboard-driven local input source fed into the client's predicted entity.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct LocalPredictedInput {
    /// Active input sampled on the next fixed tick.
    pub current: PredictedInput,
    /// When `true`, skips automatic keyboard sampling (useful for deterministic tests and scripts).
    pub override_keyboard: bool,
}

/// Pure deterministic fixed-step movement integrator executed identically on both client and server.
pub fn simulate_predicted_step(
    kinematics: &mut PredictedKinematics,
    controller: &PredictedController,
    raw_input: PredictedInput,
    dt: f32,
) {
    if !dt.is_finite() || dt <= 0.0 {
        return;
    }
    let input = raw_input.sanitized();
    let speed = controller.move_speed.max(0.0)
        * if input.sprint {
            controller.sprint_multiplier.max(1.0)
        } else {
            1.0
        };

    if controller.mode_2d {
        if controller.gravity.abs() <= 1e-5 {
            // Top-down 2D movement.
            kinematics.velocity.x = input.move_axis.x * speed;
            kinematics.velocity.y = input.move_axis.y * speed;
            kinematics.velocity.z = 0.0;
            kinematics.position += kinematics.velocity * dt;
            kinematics.grounded = true;
        } else {
            // Side-scrolling 2D platformer.
            kinematics.velocity.x = input.move_axis.x * speed;
            kinematics.velocity.z = 0.0;
            if kinematics.grounded && input.jump {
                kinematics.velocity.y = controller.jump_speed.max(0.0);
                kinematics.grounded = false;
            }
            kinematics.velocity.y -= controller.gravity * dt;
            kinematics.position += kinematics.velocity * dt;
            if kinematics.position.y <= controller.ground_y {
                kinematics.position.y = controller.ground_y;
                if kinematics.velocity.y < 0.0 {
                    kinematics.velocity.y = 0.0;
                }
                kinematics.grounded = true;
            }
        }
    } else {
        // 3D ground + jump controller.
        let horiz = Vec3::new(input.move_axis.x, 0.0, input.move_axis.z);
        let horiz_clamped = if horiz.length_squared() > 1.0 {
            horiz.normalize()
        } else {
            horiz
        };
        kinematics.velocity.x = horiz_clamped.x * speed;
        kinematics.velocity.z = horiz_clamped.z * speed;

        if kinematics.grounded && input.jump {
            kinematics.velocity.y = controller.jump_speed.max(0.0);
            kinematics.grounded = false;
        }
        if controller.gravity.abs() > 1e-5 {
            kinematics.velocity.y -= controller.gravity * dt;
        }
        kinematics.position += kinematics.velocity * dt;
        if kinematics.position.y <= controller.ground_y {
            kinematics.position.y = controller.ground_y;
            if kinematics.velocity.y < 0.0 {
                kinematics.velocity.y = 0.0;
            }
            kinematics.grounded = true;
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct PredictedFrameRecord {
    tick: NetTick,
    input: PredictedInput,
    result: PredictedKinematics,
}

/// Outcome returned when reconciling client prediction against an authoritative server snapshot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReconciliationResult {
    /// Whether a misprediction exceeded `reconciliation_threshold` and triggered a replay.
    pub corrected: bool,
    /// Euclidean position discrepancy between predicted and authoritative state at `acked_tick`.
    pub position_error: f32,
    /// Visual delta `(old_predicted_pos - new_predicted_pos)` for smooth visual correction.
    pub visual_delta: Vec3,
    /// Number of buffered inputs replayed after rewinding to authoritative state.
    pub replayed_ticks: usize,
}

/// Per-entity client prediction history and reconciliation engine.
#[derive(Debug, Clone)]
pub struct EntityPredictionHistory {
    max_ticks: usize,
    records: VecDeque<PredictedFrameRecord>,
    last_acked: Option<(NetTick, PredictedKinematics)>,
}

impl EntityPredictionHistory {
    /// Creates a bounded prediction history retaining up to `max_ticks` unacknowledged inputs.
    #[must_use]
    pub fn new(max_ticks: usize) -> Self {
        let cap = max_ticks.clamp(4, 256);
        Self {
            max_ticks: cap,
            records: VecDeque::with_capacity(cap),
            last_acked: None,
        }
    }

    /// Records a locally predicted tick after calling [`simulate_predicted_step`].
    pub fn record(&mut self, tick: NetTick, input: PredictedInput, result: PredictedKinematics) {
        if self.records.len() >= self.max_ticks {
            self.records.pop_front();
        }
        self.records.push_back(PredictedFrameRecord {
            tick,
            input,
            result,
        });
    }

    /// Returns up to `count` most recent inputs ordered oldest-to-newest for redundant UDP sending.
    #[must_use]
    pub fn recent_inputs(&self, count: usize) -> Vec<TimestampedInput> {
        let take = count.min(self.records.len());
        let start = self.records.len().saturating_sub(take);
        self.records
            .iter()
            .skip(start)
            .map(|r| TimestampedInput {
                tick: r.tick,
                input: r.input,
            })
            .collect()
    }

    /// Number of unacknowledged predicted ticks currently buffered.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Returns `true` when no unacknowledged inputs are buffered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Reconciles `kinematics` against authoritative server state at `acked_tick`, replaying
    /// all newer buffered inputs when discrepancy exceeds `controller.reconciliation_threshold`.
    pub fn reconcile(
        &mut self,
        acked_tick: NetTick,
        authoritative: PredictedKinematics,
        kinematics: &mut PredictedKinematics,
        controller: &PredictedController,
        fixed_dt: f32,
    ) -> ReconciliationResult {
        // Ignore stale snapshots whose acknowledged input tick is older than a tick we already reconciled.
        if let Some((prev_tick, _)) = self.last_acked
            && prev_tick.is_newer_than(acked_tick)
        {
            return ReconciliationResult {
                corrected: false,
                position_error: 0.0,
                visual_delta: Vec3::ZERO,
                replayed_ticks: 0,
            };
        }

        // Discard all records strictly older than `acked_tick`.
        while let Some(front) = self.records.front() {
            if acked_tick.is_newer_than(front.tick) {
                self.records.pop_front();
            } else {
                break;
            }
        }

        // Check predicted state recorded at `acked_tick`, or the previously reconciled state if
        // a follow-up snapshot repeats the same `acked_tick` (e.g., while an input packet is in flight).
        let matched_state = if self.records.front().is_some_and(|r| r.tick == acked_tick) {
            self.records.pop_front().map(|r| r.result)
        } else if let Some((prev_tick, prev_state)) = self.last_acked
            && prev_tick == acked_tick
        {
            Some(prev_state)
        } else {
            None
        };

        let reference_pos = matched_state.map_or(kinematics.position, |r| r.position);
        let reference_vel = matched_state.map_or(kinematics.velocity, |r| r.velocity);
        let reference_grounded = matched_state.map_or(kinematics.grounded, |r| r.grounded);

        let pos_err = reference_pos.distance(authoritative.position);
        let vel_err = reference_vel.distance(authoritative.velocity);
        let threshold = controller.reconciliation_threshold.max(0.0);

        self.last_acked = Some((acked_tick, authoritative));

        if pos_err <= threshold
            && vel_err <= threshold.max(0.05)
            && reference_grounded == authoritative.grounded
        {
            return ReconciliationResult {
                corrected: false,
                position_error: pos_err,
                visual_delta: Vec3::ZERO,
                replayed_ticks: 0,
            };
        }

        let old_pos = kinematics.position;
        let mut replayed = authoritative;
        let mut replayed_ticks = 0;

        for rec in &mut self.records {
            simulate_predicted_step(&mut replayed, controller, rec.input, fixed_dt);
            rec.result = replayed;
            replayed_ticks += 1;
        }

        *kinematics = replayed;
        ReconciliationResult {
            corrected: true,
            position_error: pos_err,
            visual_delta: old_pos - replayed.position,
            replayed_ticks,
        }
    }
}

/// Client-side collection of per-entity prediction histories.
#[derive(Debug, Default)]
pub struct ClientPredictionState {
    /// Per-entity histories indexed by [`NetId`].
    pub entities: BTreeMap<NetId, EntityPredictionHistory>,
    /// Latest local input tick sent to the server.
    pub local_input_tick: NetTick,
    /// Total reconciliations performed in the active session.
    pub reconciliation_count: u64,
    /// Position error (world units) of the most recent reconciliation.
    pub last_reconciliation_error: f32,
    /// Peak reconciliation error observed in the active session.
    pub max_reconciliation_error: f32,
}

impl ClientPredictionState {
    /// Resets all prediction histories and counters.
    pub fn clear(&mut self) {
        self.entities.clear();
        self.local_input_tick = NetTick(0);
        self.reconciliation_count = 0;
        self.last_reconciliation_error = 0.0;
        self.max_reconciliation_error = 0.0;
    }
}

/// Server-side bounded input intake queue per client with deduplication and anti-speedhack limits.
#[derive(Debug, Default)]
pub struct ServerInputBuffer {
    per_client: BTreeMap<ClientId, ClientInputQueue>,
}

#[derive(Debug, Default)]
struct ClientInputQueue {
    last_processed_tick: Option<NetTick>,
    pending: BTreeMap<u32, PredictedInput>,
    last_input: PredictedInput,
}

impl ServerInputBuffer {
    const MAX_QUEUED_PER_CLIENT: usize = 32;
    const MAX_FORWARD_TICK_JUMP: u32 = 1024;

    fn oldest_pending_tick(pending: &BTreeMap<u32, PredictedInput>) -> Option<NetTick> {
        let mut iter = pending.keys().copied().map(NetTick);
        let mut oldest = iter.next()?;
        for tick in iter {
            if oldest.is_newer_than(tick) {
                oldest = tick;
            }
        }
        Some(oldest)
    }

    /// Ingests a redundant client input batch, ignoring ticks already processed or overflowing bounds.
    pub fn ingest_batch(&mut self, client_id: ClientId, inputs: &[TimestampedInput]) {
        let queue = self.per_client.entry(client_id).or_default();
        for item in inputs {
            if let Some(last) = queue.last_processed_tick {
                if !item.tick.is_newer_than(last) {
                    continue;
                }
                if item.tick.0.wrapping_sub(last.0) > Self::MAX_FORWARD_TICK_JUMP {
                    continue;
                }
            }
            if queue.pending.len() >= Self::MAX_QUEUED_PER_CLIENT
                && !queue.pending.contains_key(&item.tick.0)
            {
                // Drop chronologically oldest queued tick (wrapping-safe) so latency spikes
                // don't accumulate unbounded backlog.
                if let Some(oldest) = Self::oldest_pending_tick(&queue.pending) {
                    queue.pending.remove(&oldest.0);
                }
            }
            queue.pending.insert(item.tick.0, item.input.sanitized());
        }
    }

    /// Pops up to `max_steps` chronological inputs (wrapping-safe) for `client_id` to simulate on this server tick.
    pub fn pop_inputs_for_tick(
        &mut self,
        client_id: ClientId,
        max_steps: usize,
    ) -> Vec<TimestampedInput> {
        let Some(queue) = self.per_client.get_mut(&client_id) else {
            return Vec::new();
        };
        let mut popped = Vec::with_capacity(max_steps);
        while popped.len() < max_steps {
            let Some(next_tick) = Self::oldest_pending_tick(&queue.pending) else {
                break;
            };
            if let Some(input) = queue.pending.remove(&next_tick.0) {
                queue.last_processed_tick = Some(next_tick);
                queue.last_input = input;
                popped.push(TimestampedInput {
                    tick: next_tick,
                    input,
                });
            }
        }
        popped
    }

    /// Returns the most recent input tick authoritatively processed for `client_id`.
    #[must_use]
    pub fn last_processed_tick(&self, client_id: ClientId) -> Option<NetTick> {
        self.per_client
            .get(&client_id)
            .and_then(|q| q.last_processed_tick)
    }

    /// Removes all queued input state when a client disconnects.
    pub fn remove_client(&mut self, client_id: ClientId) {
        self.per_client.remove(&client_id);
    }

    /// Clears all client input buffers.
    pub fn clear(&mut self) {
        self.per_client.clear();
    }
}
