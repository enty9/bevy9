//! Scene-serializable ECS components and runtime networking markers for `engine_net`.

use std::collections::BTreeMap;

use bevy_ecs::{component::Component, reflect::ReflectComponent};
use bevy_math::Vec3;
use bevy_reflect::{std_traits::ReflectDefault, Reflect};
use engine_core::AssetUuid;
use serde::{Deserialize, Serialize};

use crate::types::{NetOwner, NetRole, NetValue};

/// Scene-authored networking session descriptor referencing a `.net.ron` profile asset.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Component, Default, Clone, PartialEq)]
pub struct NetSession {
    /// UUID of the `.net.ron` profile asset governing tick rate, RPC policies, and prediction.
    pub net_config: Option<AssetUuid>,
    /// Automatically start the session when gameplay / PIE begins.
    pub auto_start: bool,
    /// Session topology role (`Offline`, `Server`, `Client`, or `ListenServer`).
    pub role: NetRole,
    /// Local UDP bind address for `Server` / `ListenServer` (e.g. `"127.0.0.1:7777"`).
    pub bind_address: String,
    /// Server UDP address for `Client` (e.g. `"127.0.0.1:7777"`).
    pub connect_address: String,
    /// Number of in-process loopback clients simulated automatically during PIE (`0..=4`).
    pub pie_loopback_clients: u8,
}

impl Default for NetSession {
    fn default() -> Self {
        Self {
            net_config: None,
            auto_start: true,
            role: NetRole::ListenServer,
            bind_address: "127.0.0.1:7777".to_owned(),
            connect_address: "127.0.0.1:7777".to_owned(),
            pie_loopback_clients: 1,
        }
    }
}

/// Marks an entity for state replication across server and clients.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default, Clone, PartialEq)]
pub struct Replicated {
    /// Explicit network ID (`0` derives a deterministic ID from [`engine_core::EntityGuid`]
    /// for scene-authored entities, or allocates a dynamic ID on the server).
    pub net_id: u64,
    /// Simulation authority / prediction owner (`Server`, `Client(id)`, or `LocalHost`).
    pub owner: NetOwner,
    /// Replicate `Transform` (translation, rotation, scale) with delta compression.
    pub replicate_transform: bool,
    /// Replicate `Visibility` state.
    pub replicate_visibility: bool,
    /// Replicate custom [`ReplicatedState`] key-value fields.
    pub replicate_state: bool,
    /// Scheduling priority (`1..=255`, higher sends earlier under bandwidth pressure).
    pub priority: u8,
    /// Spatial interest-management relevancy radius in world units (`0.0` = globally relevant).
    pub relevancy_radius: f32,
    /// Optional prefab UUID spawned on clients when this entity is dynamically created at runtime.
    pub prefab_uuid: Option<AssetUuid>,
}

impl Default for Replicated {
    fn default() -> Self {
        Self {
            net_id: 0,
            owner: NetOwner::Server,
            replicate_transform: true,
            replicate_visibility: true,
            replicate_state: true,
            priority: 100,
            relevancy_radius: 0.0,
            prefab_uuid: None,
        }
    }
}

/// Key-value dynamic gameplay state replicated alongside an entity's [`Replicated`] component.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default, Clone, PartialEq)]
pub struct ReplicatedState {
    /// Replicated fields addressed by string key (accessible from Rust and Rhai `net.set_state` / `net.get_state`).
    pub values: BTreeMap<String, NetValue>,
}

impl ReplicatedState {
    /// Inserts or updates a replicated field.
    pub fn set(&mut self, key: impl Into<String>, value: NetValue) {
        self.values.insert(key.into(), value);
    }

    /// Reads a replicated field by key.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&NetValue> {
        self.values.get(key)
    }

    /// Removes a replicated field by key.
    pub fn remove(&mut self, key: &str) -> Option<NetValue> {
        self.values.remove(key)
    }
}

/// Deterministic kinematic movement controller supporting client-side prediction & server reconciliation.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default, Clone, PartialEq)]
pub struct PredictedController {
    /// Base horizontal movement speed in world units per second.
    pub move_speed: f32,
    /// Speed multiplier when `sprint` is held.
    pub sprint_multiplier: f32,
    /// Instantaneous upward jump velocity impulse.
    pub jump_speed: f32,
    /// Downward gravitational acceleration (positive value, e.g. `20.0`; `0.0` for top-down).
    pub gravity: f32,
    /// Ground plane Y coordinate for deterministic landing.
    pub ground_y: f32,
    /// When `true`, movement operates in 2D XY space instead of 3D XZ + Y.
    pub mode_2d: bool,
    /// Position discrepancy threshold in world units triggering rewind + replay reconciliation.
    pub reconciliation_threshold: f32,
    /// Visual error decay rate (`1/sec`) smoothing sudden reconciliations (`0.0` = instant snap).
    pub smoothing_rate: f32,
}

impl Default for PredictedController {
    fn default() -> Self {
        Self {
            move_speed: 6.0,
            sprint_multiplier: 1.5,
            jump_speed: 8.0,
            gravity: 20.0,
            ground_y: 0.0,
            mode_2d: false,
            reconciliation_threshold: 0.02,
            smoothing_rate: 14.0,
        }
    }
}

/// Marks a client-owned entity whose position defines the client's spatial relevancy observer.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default, Clone, PartialEq)]
pub struct NetworkView {
    /// Multiplier applied to entity `relevancy_radius` for this viewer (`1.0` = standard).
    pub relevancy_scale: f32,
}

impl Default for NetworkView {
    fn default() -> Self {
        Self {
            relevancy_scale: 1.0,
        }
    }
}

/// Non-serialized marker attached to dynamically spawned remote proxy entities on clients.
///
/// Remote proxies are also tagged with [`engine_scene::serialization::SublevelMember`] so they
/// are never persisted into `.level.ron` files or pre-PIE snapshots.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct NetRemoteProxy;

/// Runtime visual offset applied after client-side reconciliation and decayed smoothly in `Update`.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct PredictionSmoothing {
    /// Current residual visual offset added to logical predicted translation.
    pub visual_offset: Vec3,
    /// Most recent reconciliation error vector (for editor debug gizmo visualization).
    pub last_correction: Vec3,
}
