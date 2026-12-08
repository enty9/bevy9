//! Core identifiers, roles, channels, and dynamically typed replication values for `engine_net`.

use core::fmt;

use bevy_math::{Quat, Vec2, Vec3};
use bevy_reflect::{std_traits::ReflectDefault, Reflect};
use engine_core::EntityGuid;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Local host client identifier used in [`NetRole::ListenServer`] sessions.
pub const LOCAL_HOST_CLIENT_ID: ClientId = ClientId(0);

/// High bit set on server-allocated dynamic [`NetId`]s so they never collide with
/// [`EntityGuid`]-derived scene entity IDs.
pub const DYNAMIC_NET_ID_BIT: u64 = 1_u64 << 63;

/// Active network topology role of an engine instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Reflect, Serialize, Deserialize)]
#[reflect(Default, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum NetRole {
    /// Networking inactive; single-player local simulation.
    #[default]
    Offline,
    /// Headless or windowed authoritative server accepting remote clients.
    Server,
    /// Remote client connecting to an authoritative server.
    Client,
    /// Authoritative server that also hosts a local player (`LOCAL_HOST_CLIENT_ID`).
    ListenServer,
}

impl NetRole {
    /// Returns `true` if this instance holds simulation authority (`Server` or `ListenServer`).
    #[must_use]
    pub const fn is_authoritative(self) -> bool {
        matches!(self, Self::Server | Self::ListenServer)
    }

    /// Returns `true` if this instance acts as a remote client.
    #[must_use]
    pub const fn is_client(self) -> bool {
        matches!(self, Self::Client)
    }

    /// Returns `true` if networking is active (not [`Self::Offline`]).
    #[must_use]
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Offline)
    }

    /// Returns the `snake_case` string label for telemetry and Rhai scripts.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::Server => "server",
            Self::Client => "client",
            Self::ListenServer => "listen_server",
        }
    }
}

impl fmt::Display for NetRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Unique identifier assigned by the server to each connected client peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Reflect, Serialize, Deserialize)]
#[reflect(Default, Clone, PartialEq)]
pub struct ClientId(pub u64);

impl fmt::Display for ClientId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "client:{}", self.0)
    }
}

/// Stable 64-bit network identifier shared between server and clients for a replicated entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Reflect, Serialize, Deserialize)]
#[reflect(Default, Clone, PartialEq)]
pub struct NetId(pub u64);

impl NetId {
    /// Unassigned sentinel ID (`0`).
    pub const UNASSIGNED: Self = Self(0);

    /// Derives a deterministic, non-zero scene [`NetId`] from an authored [`EntityGuid`].
    ///
    /// Clears [`DYNAMIC_NET_ID_BIT`] so scene-authored IDs and server-allocated dynamic IDs
    /// occupy disjoint namespaces.
    #[must_use]
    pub fn from_entity_guid(guid: EntityGuid) -> Self {
        let digest = blake3::hash(guid.as_uuid().as_bytes());
        let bytes = digest.as_bytes();
        let raw = u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]) & !DYNAMIC_NET_ID_BIT;
        Self(if raw == 0 { 1 } else { raw })
    }

    /// Returns `true` when this ID is a non-zero assigned identifier.
    #[must_use]
    pub const fn is_assigned(self) -> bool {
        self.0 != 0
    }

    /// Returns `true` when this ID was dynamically allocated on the server at runtime.
    #[must_use]
    pub const fn is_dynamic(self) -> bool {
        (self.0 & DYNAMIC_NET_ID_BIT) != 0
    }
}

impl fmt::Display for NetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "net:{:#018x}", self.0)
    }
}

/// Monotonic fixed-step simulation tick counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Reflect, Serialize, Deserialize)]
#[reflect(Default, Clone, PartialEq)]
pub struct NetTick(pub u32);

impl NetTick {
    /// Advances the tick counter by `steps` using wrapping arithmetic.
    #[must_use]
    pub const fn wrapping_add(self, steps: u32) -> Self {
        Self(self.0.wrapping_add(steps))
    }

    /// Returns `true` if `self` is strictly newer than `other` in wrapping 32-bit tick space.
    #[must_use]
    pub const fn is_newer_than(self, other: Self) -> bool {
        self.0 != other.0 && self.0.wrapping_sub(other.0) < (1_u32 << 31)
    }
}

/// Authority and prediction ownership of a replicated entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Reflect, Serialize, Deserialize)]
#[reflect(Default, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum NetOwner {
    /// Simulated exclusively by the authoritative server; clients interpolate remote snapshots.
    #[default]
    Server,
    /// Owned by a specific connected client (`ClientId`) which predicts local inputs and
    /// reconciles against authoritative server snapshots.
    Client(u64),
    /// Assigned dynamically to the first connecting client or local listen-server host.
    LocalHost,
}

impl NetOwner {
    /// Returns `true` if `client_id` owns this entity.
    #[must_use]
    pub const fn is_owned_by(self, client_id: ClientId) -> bool {
        match self {
            Self::Client(id) => id == client_id.0,
            Self::LocalHost => client_id.0 == LOCAL_HOST_CLIENT_ID.0,
            Self::Server => false,
        }
    }
}

/// Transport delivery guarantee channel.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Reflect, Serialize, Deserialize)]
#[reflect(Default, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    /// Fire-and-forget datagrams (used for state snapshots and redundant input windows).
    #[default]
    Unreliable = 0,
    /// Retransmitted until acknowledged and delivered strictly in send order (handshakes, RPCs).
    ReliableOrdered = 1,
    /// Retransmitted until acknowledged and delivered immediately upon arrival.
    ReliableUnordered = 2,
}

impl ChannelKind {
    /// Converts a raw wire byte into a [`ChannelKind`].
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Unreliable),
            1 => Some(Self::ReliableOrdered),
            2 => Some(Self::ReliableUnordered),
            _ => None,
        }
    }
}

/// Compact dynamically typed value replicated in [`crate::components::ReplicatedState`] and RPC payloads.
#[derive(Debug, Clone, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Clone, PartialEq)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum NetValue {
    /// Boolean flag.
    Bool(bool),
    /// Signed 64-bit integer.
    Int(i64),
    /// 32-bit floating-point scalar.
    Float(f32),
    /// 2D vector.
    Vec2(Vec2),
    /// 3D vector.
    Vec3(Vec3),
    /// Unit quaternion rotation.
    Quat(Quat),
    /// UTF-8 string value (bounded on the wire).
    String(String),
}

impl Default for NetValue {
    fn default() -> Self {
        Self::Bool(false)
    }
}

impl NetValue {
    /// Returns `true` when two [`NetValue`]s match within floating-point tolerance (`1e-4`).
    #[must_use]
    pub fn approx_eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Int(a), Self::Int(b)) => a == b,
            (Self::Float(a), Self::Float(b)) => {
                (a.is_nan() && b.is_nan()) || (*a - *b).abs() <= 1e-4
            }
            (Self::Vec2(a), Self::Vec2(b)) => a.abs_diff_eq(*b, 1e-4),
            (Self::Vec3(a), Self::Vec3(b)) => a.abs_diff_eq(*b, 1e-4),
            (Self::Quat(a), Self::Quat(b)) => {
                a.abs_diff_eq(*b, 1e-4) || a.abs_diff_eq(-*b, 1e-4)
            }
            (Self::String(a), Self::String(b)) => a == b,
            _ => false,
        }
    }
}

/// Errors returned by `engine_net` configuration, wire decoding, transport, or RPC validation.
#[derive(Debug, Error)]
pub enum NetError {
    /// Underlying OS or socket I/O error.
    #[error("network I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// Malformed or truncated wire packet.
    #[error("wire codec error: {0}")]
    Wire(String),
    /// Invalid `.net.ron` configuration or runtime parameter.
    #[error("invalid network configuration: {0}")]
    InvalidConfig(String),
    /// RON parsing or serialization error.
    #[error("network RON error: {0}")]
    Ron(String),
    /// Rejected RPC or authority violation.
    #[error("network authority error: {0}")]
    Authority(String),
}
