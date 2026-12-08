//! Versioned `.net.ron` network profile asset, validation, and Bevy `AssetLoader`.

use std::{fs, path::Path};

use bevy_asset::{io::Reader, Asset, AssetLoader, LoadContext};
use bevy_reflect::{std_traits::ReflectDefault, Reflect, TypePath};
use engine_core::AssetUuid;
use engine_project_settings::{
    NetworkSettings, MAX_NET_INTERPOLATION_DELAY_MS, MAX_NET_MAX_CLIENTS, MAX_NET_MTU_BYTES,
    MAX_NET_PREDICTION_TICKS, MAX_NET_SNAPSHOT_RATE, MAX_NET_TICK_RATE, MIN_NET_DEFAULT_PORT,
    MIN_NET_MAX_CLIENTS, MIN_NET_MTU_BYTES, MIN_NET_PREDICTION_TICKS, MIN_NET_SNAPSHOT_RATE,
    MIN_NET_TICK_RATE,
};
use ron::ser::PrettyConfig;
use serde::{Deserialize, Serialize};

use crate::types::{ChannelKind, NetError, NetRole};

/// Current supported `.net.ron` schema version.
pub const CURRENT_NET_CONFIG_VERSION: u32 = 1;

/// Authority rule governing who may invoke a registered RPC name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Reflect, Serialize, Deserialize)]
#[reflect(Default, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum RpcAuthority {
    /// Any connected client (or server) may invoke this RPC.
    #[default]
    AnyClient,
    /// Only the owning client of the target replicated entity (or the server) may invoke it.
    OwnerOnly,
    /// Only the authoritative server may invoke or broadcast this RPC.
    ServerOnly,
}

/// Declarative policy entry for an RPC channel inside `.net.ron`.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[serde(default)]
pub struct RpcPolicyEntry {
    /// RPC method name (e.g. `"ping"`, `"interact"`, `"apply_impulse"`).
    pub name: String,
    /// Required caller authority.
    pub authority: RpcAuthority,
    /// Preferred delivery channel (`ReliableOrdered` or `Unreliable`).
    pub channel: ChannelKind,
    /// Maximum invocations per second per client (`0` = unlimited).
    pub max_per_second: u16,
}

impl Default for RpcPolicyEntry {
    fn default() -> Self {
        Self {
            name: "ping".to_owned(),
            authority: RpcAuthority::AnyClient,
            channel: ChannelKind::ReliableOrdered,
            max_per_second: 20,
        }
    }
}

/// Deterministic synthetic network impairment settings for PIE and testing.
#[derive(Debug, Clone, Copy, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Default, Clone, PartialEq)]
#[serde(default)]
pub struct ConditionerConfig {
    /// Master toggle for synthetic latency, jitter, packet loss, and duplication.
    pub enabled: bool,
    /// Base one-way latency in milliseconds (`0.0..=2000.0`).
    pub latency_ms: f32,
    /// Symmetric random jitter in milliseconds (`0.0..=1000.0`).
    pub jitter_ms: f32,
    /// Packet drop probability (`0.0..=0.95`).
    pub packet_loss: f32,
    /// Packet duplication probability (`0.0..=0.5`).
    pub duplicate_chance: f32,
    /// Deterministic PRNG seed for reproducible packet impairment.
    pub seed: u64,
}

impl Default for ConditionerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            latency_ms: 0.0,
            jitter_ms: 0.0,
            packet_loss: 0.0,
            duplicate_chance: 0.0,
            seed: 0x5EED_CAFE_0001_0004,
        }
    }
}

impl ConditionerConfig {
    /// Validates impairment ranges so timers and probabilities are finite and bounded.
    pub fn validate(&self) -> Result<(), NetError> {
        if !self.latency_ms.is_finite() || !(0.0..=2000.0).contains(&self.latency_ms) {
            return Err(NetError::InvalidConfig(
                "conditioner.latency_ms must be between 0 and 2000".into(),
            ));
        }
        if !self.jitter_ms.is_finite() || !(0.0..=1000.0).contains(&self.jitter_ms) {
            return Err(NetError::InvalidConfig(
                "conditioner.jitter_ms must be between 0 and 1000".into(),
            ));
        }
        if !self.packet_loss.is_finite() || !(0.0..=0.95).contains(&self.packet_loss) {
            return Err(NetError::InvalidConfig(
                "conditioner.packet_loss must be between 0.0 and 0.95".into(),
            ));
        }
        if !self.duplicate_chance.is_finite() || !(0.0..=0.5).contains(&self.duplicate_chance) {
            return Err(NetError::InvalidConfig(
                "conditioner.duplicate_chance must be between 0.0 and 0.5".into(),
            ));
        }
        Ok(())
    }
}

/// Client-side prediction and snapshot interpolation tuning inside `.net.ron`.
#[derive(Debug, Clone, Copy, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Default, Clone, PartialEq)]
#[serde(default)]
pub struct PredictionConfig {
    /// Enables client-side input prediction and server reconciliation.
    pub enabled: bool,
    /// Maximum number of unacknowledged client inputs kept in the replay ring (`4..=256`).
    pub max_prediction_ticks: u16,
    /// Number of redundant historical inputs piggybacked on each client input datagram (`1..=8`).
    pub input_redundancy: u8,
    /// Interpolation buffer delay in milliseconds (`0..=1000`).
    pub interpolation_delay_ms: u16,
    /// Maximum dead-reckoning extrapolation clamp in milliseconds (`0..=500`).
    pub max_extrapolation_ms: u16,
    /// Default position error threshold (world units) before triggering reconciliation replay.
    pub reconciliation_threshold: f32,
}

impl Default for PredictionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_prediction_ticks: 64,
            input_redundancy: 4,
            interpolation_delay_ms: 100,
            max_extrapolation_ms: 100,
            reconciliation_threshold: 0.02,
        }
    }
}

impl PredictionConfig {
    /// Validates prediction and interpolation parameters.
    pub fn validate(&self) -> Result<(), NetError> {
        if !(MIN_NET_PREDICTION_TICKS..=MAX_NET_PREDICTION_TICKS)
            .contains(&self.max_prediction_ticks)
        {
            return Err(NetError::InvalidConfig(format!(
                "prediction.max_prediction_ticks must be between {MIN_NET_PREDICTION_TICKS} and {MAX_NET_PREDICTION_TICKS}"
            )));
        }
        if !(1..=8).contains(&self.input_redundancy) {
            return Err(NetError::InvalidConfig(
                "prediction.input_redundancy must be between 1 and 8".into(),
            ));
        }
        if self.interpolation_delay_ms > MAX_NET_INTERPOLATION_DELAY_MS {
            return Err(NetError::InvalidConfig(format!(
                "prediction.interpolation_delay_ms must be <= {MAX_NET_INTERPOLATION_DELAY_MS}"
            )));
        }
        if self.max_extrapolation_ms > 500 {
            return Err(NetError::InvalidConfig(
                "prediction.max_extrapolation_ms must be <= 500".into(),
            ));
        }
        if !self.reconciliation_threshold.is_finite() || self.reconciliation_threshold < 0.0 {
            return Err(NetError::InvalidConfig(
                "prediction.reconciliation_threshold must be finite and >= 0".into(),
            ));
        }
        Ok(())
    }
}

/// Versioned `.net.ron` network session & replication profile asset.
#[derive(Asset, TypePath, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetConfigAsset {
    /// Schema format version ([`CURRENT_NET_CONFIG_VERSION`]).
    pub schema_version: u32,
    /// Human-readable profile name.
    pub name: String,
    /// Default role used when starting a session without CLI overrides.
    pub default_role: NetRole,
    /// Fixed simulation tick rate in Hz (`10..=128`).
    pub tick_rate: u16,
    /// Authoritative snapshot broadcast rate in Hz (`5..=128`, `<= tick_rate`).
    pub snapshot_rate: u16,
    /// Maximum simultaneous connected clients (`1..=256`).
    pub max_clients: u16,
    /// Default UDP listen/connect port (`1024..=65535`).
    pub default_port: u16,
    /// Maximum datagram payload size in bytes (`512..=1472`).
    pub mtu_bytes: u16,
    /// Peer inactivity timeout in seconds (`1.0..=120.0`).
    pub peer_timeout_secs: f32,
    /// Heartbeat keepalive interval in seconds (`0.1..=30.0`).
    pub heartbeat_interval_secs: f32,
    /// Number of historical server snapshots retained for baseline delta compression (`8..=128`).
    pub snapshot_history_size: u16,
    /// Optional prefab UUID spawned automatically by the server for newly joined players.
    pub player_prefab: Option<AssetUuid>,
    /// Client-side prediction and interpolation parameters.
    pub prediction: PredictionConfig,
    /// Optional synthetic latency/jitter/packet-loss conditioner defaults.
    pub conditioner: ConditionerConfig,
    /// Declarative RPC authority and rate-limit policies.
    pub rpc_policies: Vec<RpcPolicyEntry>,
    /// Number of simulated in-process loopback clients spawned in PIE preview (`0..=4`).
    pub pie_loopback_clients: u8,
}

impl Default for NetConfigAsset {
    fn default() -> Self {
        Self::from_project_settings(NetworkSettings::default())
    }
}

impl NetConfigAsset {
    /// Creates a starter `.net.ron` profile seeded from `[networking]` in `project.toml`.
    #[must_use]
    pub fn from_project_settings(settings: NetworkSettings) -> Self {
        Self {
            schema_version: CURRENT_NET_CONFIG_VERSION,
            name: "Default Network Profile".to_owned(),
            default_role: NetRole::ListenServer,
            tick_rate: settings.tick_rate,
            snapshot_rate: settings.snapshot_rate,
            max_clients: settings.max_clients,
            default_port: settings.default_port,
            mtu_bytes: settings.mtu_bytes,
            peer_timeout_secs: 10.0,
            heartbeat_interval_secs: 1.0,
            snapshot_history_size: 64,
            player_prefab: None,
            prediction: PredictionConfig {
                interpolation_delay_ms: settings.interpolation_delay_ms,
                max_prediction_ticks: settings.max_prediction_ticks,
                ..Default::default()
            },
            conditioner: ConditionerConfig::default(),
            rpc_policies: vec![
                RpcPolicyEntry {
                    name: "ping".to_owned(),
                    authority: RpcAuthority::AnyClient,
                    channel: ChannelKind::ReliableOrdered,
                    max_per_second: 10,
                },
                RpcPolicyEntry {
                    name: "interact".to_owned(),
                    authority: RpcAuthority::OwnerOnly,
                    channel: ChannelKind::ReliableOrdered,
                    max_per_second: 20,
                },
                RpcPolicyEntry {
                    name: "announce".to_owned(),
                    authority: RpcAuthority::ServerOnly,
                    channel: ChannelKind::ReliableOrdered,
                    max_per_second: 0,
                },
            ],
            pie_loopback_clients: 1,
        }
    }

    /// Computes a stable 8-byte compatibility fingerprint for connection handshakes.
    #[must_use]
    pub fn protocol_fingerprint(&self) -> [u8; 8] {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&self.schema_version.to_le_bytes());
        hasher.update(&self.tick_rate.to_le_bytes());
        hasher.update(&self.snapshot_rate.to_le_bytes());
        hasher.update(&self.mtu_bytes.to_le_bytes());
        let digest = hasher.finalize();
        let mut out = [0_u8; 8];
        out.copy_from_slice(&digest.as_bytes()[..8]);
        out
    }

    /// Validates all fields of this `.net.ron` profile.
    pub fn validate(&self) -> Result<(), NetError> {
        if self.schema_version != CURRENT_NET_CONFIG_VERSION {
            return Err(NetError::InvalidConfig(format!(
                "unsupported .net.ron schema_version {} (expected {CURRENT_NET_CONFIG_VERSION})",
                self.schema_version
            )));
        }
        if self.name.trim().is_empty() {
            return Err(NetError::InvalidConfig(
                "net config name must not be empty".into(),
            ));
        }
        if !(MIN_NET_TICK_RATE..=MAX_NET_TICK_RATE).contains(&self.tick_rate) {
            return Err(NetError::InvalidConfig(format!(
                "tick_rate must be between {MIN_NET_TICK_RATE} and {MAX_NET_TICK_RATE}"
            )));
        }
        if !(MIN_NET_SNAPSHOT_RATE..=MAX_NET_SNAPSHOT_RATE).contains(&self.snapshot_rate)
            || self.snapshot_rate > self.tick_rate
        {
            return Err(NetError::InvalidConfig(format!(
                "snapshot_rate must be between {MIN_NET_SNAPSHOT_RATE} and tick_rate ({})",
                self.tick_rate
            )));
        }
        if !(MIN_NET_MAX_CLIENTS..=MAX_NET_MAX_CLIENTS).contains(&self.max_clients) {
            return Err(NetError::InvalidConfig(format!(
                "max_clients must be between {MIN_NET_MAX_CLIENTS} and {MAX_NET_MAX_CLIENTS}"
            )));
        }
        if self.default_port < MIN_NET_DEFAULT_PORT {
            return Err(NetError::InvalidConfig(format!(
                "default_port must be >= {MIN_NET_DEFAULT_PORT}"
            )));
        }
        if !(MIN_NET_MTU_BYTES..=MAX_NET_MTU_BYTES).contains(&self.mtu_bytes) {
            return Err(NetError::InvalidConfig(format!(
                "mtu_bytes must be between {MIN_NET_MTU_BYTES} and {MAX_NET_MTU_BYTES}"
            )));
        }
        if !self.peer_timeout_secs.is_finite() || !(1.0..=120.0).contains(&self.peer_timeout_secs) {
            return Err(NetError::InvalidConfig(
                "peer_timeout_secs must be between 1.0 and 120.0".into(),
            ));
        }
        if !self.heartbeat_interval_secs.is_finite()
            || !(0.1..=30.0).contains(&self.heartbeat_interval_secs)
            || self.heartbeat_interval_secs >= self.peer_timeout_secs
        {
            return Err(NetError::InvalidConfig(
                "heartbeat_interval_secs must be between 0.1 and peer_timeout_secs".into(),
            ));
        }
        if !(8..=128).contains(&self.snapshot_history_size) {
            return Err(NetError::InvalidConfig(
                "snapshot_history_size must be between 8 and 128".into(),
            ));
        }
        if self.pie_loopback_clients > 4 {
            return Err(NetError::InvalidConfig(
                "pie_loopback_clients must be between 0 and 4".into(),
            ));
        }
        self.prediction.validate()?;
        self.conditioner.validate()?;

        let mut seen_names = std::collections::HashSet::new();
        for policy in &self.rpc_policies {
            let trimmed = policy.name.trim();
            if trimmed.is_empty() || trimmed.len() > 64 {
                return Err(NetError::InvalidConfig(
                    "RPC policy names must be 1..=64 characters".into(),
                ));
            }
            if !seen_names.insert(trimmed.to_owned()) {
                return Err(NetError::InvalidConfig(format!(
                    "duplicate RPC policy name '{trimmed}'"
                )));
            }
        }
        Ok(())
    }

    /// Number of fixed simulation ticks between consecutive authoritative snapshots.
    #[must_use]
    pub const fn snapshot_tick_interval(&self) -> u32 {
        let interval = (self.tick_rate / self.snapshot_rate) as u32;
        if interval == 0 {
            1
        } else {
            interval
        }
    }
}

/// Serializes a validated [`NetConfigAsset`] into formatted `.net.ron` text.
pub fn serialize_net_config_ron(config: &NetConfigAsset) -> Result<String, NetError> {
    config.validate()?;
    ron::ser::to_string_pretty(config, PrettyConfig::default())
        .map_err(|err| NetError::Ron(err.to_string()))
}

/// Parses and validates a [`NetConfigAsset`] from `.net.ron` text.
pub fn deserialize_net_config_ron(raw: &str) -> Result<NetConfigAsset, NetError> {
    let config: NetConfigAsset =
        ron::de::from_str(raw).map_err(|err| NetError::Ron(err.to_string()))?;
    config.validate()?;
    Ok(config)
}

/// Loads and validates a `.net.ron` file from disk.
pub fn load_net_config_from_file(path: &Path) -> Result<NetConfigAsset, NetError> {
    let raw = fs::read_to_string(path)?;
    deserialize_net_config_ron(&raw)
}

/// Normalizes a project-relative `.net.ron` asset path, rejecting path traversal.
#[must_use]
pub fn normalize_net_config_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim().replace('\\', "/");
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.contains(':')
        || trimmed.contains('#')
        || trimmed.split('/').any(|seg| seg.is_empty() || seg == "..")
    {
        return None;
    }
    let normalized = if trimmed.ends_with(".net.ron") {
        trimmed
    } else {
        format!("{trimmed}.net.ron")
    };
    Some(normalized)
}

/// Bevy [`AssetLoader`] for `.net.ron` network configuration files.
#[derive(Default, TypePath)]
pub struct NetConfigLoader;

impl AssetLoader for NetConfigLoader {
    type Asset = NetConfigAsset;
    type Settings = ();
    type Error = NetError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _load_context: &mut LoadContext<'_>,
    ) -> Result<Self::Asset, Self::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let text =
            String::from_utf8(bytes).map_err(|err| NetError::Ron(format!("invalid UTF-8: {err}")))?;
        deserialize_net_config_ron(&text)
    }

    fn extensions(&self) -> &[&str] {
        &["net.ron"]
    }
}
