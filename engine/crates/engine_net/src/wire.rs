//! Deterministic little-endian binary wire codec, checksum validation, and MTU fragmentation.

use std::collections::{BTreeMap, HashMap};

use bevy_math::{Quat, Vec2, Vec3};
use engine_core::{AssetUuid, EntityGuid};
use serde::{Deserialize, Serialize};

use crate::{
    prediction::{PredictedInput, PredictedKinematics},
    rpc::RpcTarget,
    types::{ChannelKind, ClientId, NetError, NetId, NetOwner, NetTick, NetValue},
};

/// 4-byte magic prefix identifying `engine_net` datagrams (`"BV9N"`).
pub const NET_MAGIC: [u8; 4] = *b"BV9N";

/// Wire protocol version.
pub const NET_PROTOCOL_VERSION: u16 = 1;

/// Fixed byte size of [`PacketHeader`].
pub const PACKET_HEADER_BYTES: usize = 26;

/// Header flag indicating the payload carries a fragment envelope (`msg_id`, `frag_idx`, `frag_count`).
pub const FLAG_FRAGMENT: u8 = 0b0000_0001;

/// Header flag indicating the payload carries a reliable sequence number prefix (`u32`).
pub const FLAG_HAS_RELIABLE_SEQ: u8 = 0b0000_0010;

/// Byte length of the fragment envelope prepended to fragmented datagram payloads.
pub const FRAGMENT_HEADER_BYTES: usize = 8;

/// Maximum fragments allowed for a single logical message (bounds memory against malicious peers).
pub const MAX_FRAGMENTS_PER_MESSAGE: usize = 64;

/// Maximum logical message size accepted by the decoder (96 KiB).
pub const MAX_LOGICAL_MESSAGE_BYTES: usize = 96 * 1024;

/// Maximum string byte length accepted in a wire field.
pub const MAX_WIRE_STRING_BYTES: usize = 256;

/// Maximum entries accepted in an entity's replicated key-value state or RPC payload.
pub const MAX_WIRE_COLLECTION_ITEMS: usize = 128;

/// Maximum entities allowed inside a single snapshot section.
pub const MAX_SNAPSHOT_ENTITIES: usize = 2_048;

/// Bitmask flags inside [`EntityDeltaRecord`].
pub const DELTA_TRANSFORM: u8 = 1 << 0;
/// Bitmask flag for visibility updates.
pub const DELTA_VISIBILITY: u8 = 1 << 1;
/// Bitmask flag for predicted kinematics updates.
pub const DELTA_KINEMATICS: u8 = 1 << 2;
/// Bitmask flag for replicated key-value state updates.
pub const DELTA_STATE: u8 = 1 << 3;
/// Bitmask flag for ownership updates.
pub const DELTA_OWNER: u8 = 1 << 4;

/// Fixed 26-byte wire header prepended to every UDP/memory datagram.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketHeader {
    /// Protocol version ([`NET_PROTOCOL_VERSION`]).
    pub version: u16,
    /// Per-peer monotonic datagram sequence number.
    pub packet_seq: u32,
    /// Most recent remote `packet_seq` received from the peer.
    pub ack: u32,
    /// 32-bit selective ACK bitmask for `ack - 1 ..= ack - 32`.
    pub ack_bits: u32,
    /// Delivery channel.
    pub channel: ChannelKind,
    /// Bit flags ([`FLAG_FRAGMENT`], [`FLAG_HAS_RELIABLE_SEQ`]).
    pub flags: u8,
    /// Truncated 32-bit BLAKE3 integrity checksum over header + payload.
    pub checksum: u32,
    /// Byte length of the payload following this header.
    pub payload_len: u16,
}

impl PacketHeader {
    /// Computes the truncated 32-bit BLAKE3 checksum for this header and `payload`.
    #[must_use]
    pub fn compute_checksum(&self, payload: &[u8]) -> u32 {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&NET_MAGIC);
        hasher.update(&self.version.to_le_bytes());
        hasher.update(&self.packet_seq.to_le_bytes());
        hasher.update(&self.ack.to_le_bytes());
        hasher.update(&self.ack_bits.to_le_bytes());
        hasher.update(&[self.channel as u8, self.flags]);
        hasher.update(&[0_u8; 4]); // zeroed checksum slot
        hasher.update(&self.payload_len.to_le_bytes());
        hasher.update(payload);
        let digest = hasher.finalize();
        let b = digest.as_bytes();
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }
}

/// Encodes a [`PacketHeader`] + `payload` into a verified wire datagram.
pub fn encode_datagram(
    mut header: PacketHeader,
    payload: &[u8],
    mtu_bytes: u16,
) -> Result<Vec<u8>, NetError> {
    let total = PACKET_HEADER_BYTES + payload.len();
    if total > usize::from(mtu_bytes) {
        return Err(NetError::Wire(format!(
            "datagram size {total} exceeds MTU {mtu_bytes}"
        )));
    }
    header.version = NET_PROTOCOL_VERSION;
    header.payload_len = u16::try_from(payload.len())
        .map_err(|_| NetError::Wire("payload exceeds u16 length".into()))?;
    header.checksum = header.compute_checksum(payload);

    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&NET_MAGIC);
    out.extend_from_slice(&header.version.to_le_bytes());
    out.extend_from_slice(&header.packet_seq.to_le_bytes());
    out.extend_from_slice(&header.ack.to_le_bytes());
    out.extend_from_slice(&header.ack_bits.to_le_bytes());
    out.push(header.channel as u8);
    out.push(header.flags);
    out.extend_from_slice(&header.checksum.to_le_bytes());
    out.extend_from_slice(&header.payload_len.to_le_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

/// Decodes and checksum-verifies a raw datagram into `(PacketHeader, payload_slice)`.
pub fn decode_datagram(bytes: &[u8]) -> Result<(PacketHeader, &[u8]), NetError> {
    if bytes.len() < PACKET_HEADER_BYTES {
        return Err(NetError::Wire(format!(
            "datagram too short: {} bytes",
            bytes.len()
        )));
    }
    if bytes[0..4] != NET_MAGIC {
        return Err(NetError::Wire("invalid packet magic".into()));
    }
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    if version != NET_PROTOCOL_VERSION {
        return Err(NetError::Wire(format!(
            "unsupported protocol version {version} (expected {NET_PROTOCOL_VERSION})"
        )));
    }
    let packet_seq = u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]);
    let ack = u32::from_le_bytes([bytes[10], bytes[11], bytes[12], bytes[13]]);
    let ack_bits = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    let channel = ChannelKind::from_u8(bytes[18])
        .ok_or_else(|| NetError::Wire(format!("unknown channel {}", bytes[18])))?;
    let flags = bytes[19];
    let checksum = u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    let payload_len = u16::from_le_bytes([bytes[24], bytes[25]]);

    let payload = &bytes[PACKET_HEADER_BYTES..];
    if payload.len() != usize::from(payload_len) {
        return Err(NetError::Wire(format!(
            "payload length mismatch: header={payload_len}, actual={}",
            payload.len()
        )));
    }

    let header = PacketHeader {
        version,
        packet_seq,
        ack,
        ack_bits,
        channel,
        flags,
        checksum,
        payload_len,
    };
    let expected = header.compute_checksum(payload);
    if expected != checksum {
        return Err(NetError::Wire("datagram checksum mismatch".into()));
    }
    Ok((header, payload))
}

/// Compact replicated transform transmitted on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WireTransform {
    /// World or Floating-Origin-compensated translation.
    pub translation: Vec3,
    /// Rotation quaternion.
    pub rotation: Quat,
    /// Non-uniform scale.
    pub scale: Vec3,
}

impl Default for WireTransform {
    fn default() -> Self {
        Self {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }
    }
}

impl WireTransform {
    /// Returns `true` when two transforms match within wire replication tolerance.
    #[must_use]
    pub fn approx_eq(&self, other: &Self) -> bool {
        self.translation.abs_diff_eq(other.translation, 1e-4)
            && (self.rotation.abs_diff_eq(other.rotation, 1e-4)
                || self.rotation.abs_diff_eq(-other.rotation, 1e-4))
            && self.scale.abs_diff_eq(other.scale, 1e-4)
    }
}

/// Full creation descriptor sent when a replicated entity enters a client's relevancy set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntitySpawnRecord {
    /// Authoritative entity network identifier.
    pub net_id: NetId,
    /// Optional scene `EntityGuid` allowing clients to bind pre-authored scene entities.
    pub entity_guid: Option<EntityGuid>,
    /// Optional prefab asset UUID for spawning dynamic proxy visuals.
    pub prefab_uuid: Option<AssetUuid>,
    /// Entity display name (for debugging and remote proxy spawning).
    pub name: String,
    /// Current authority/prediction owner.
    pub owner: NetOwner,
    /// Initial transform.
    pub transform: WireTransform,
    /// Initial visibility (`true` = visible, `false` = hidden).
    pub visible: bool,
    /// Optional initial predicted kinematics.
    pub kinematics: Option<PredictedKinematics>,
    /// Initial custom key-value replicated state.
    pub state: BTreeMap<String, NetValue>,
}

/// Delta update record for an entity already present on a client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntityDeltaRecord {
    /// Authoritative entity network identifier.
    pub net_id: NetId,
    /// Bitmask of populated fields (`DELTA_*` constants).
    pub mask: u8,
    /// Updated transform when `DELTA_TRANSFORM` is set.
    pub transform: Option<WireTransform>,
    /// Updated visibility when `DELTA_VISIBILITY` is set.
    pub visible: Option<bool>,
    /// Updated kinematics when `DELTA_KINEMATICS` is set.
    pub kinematics: Option<PredictedKinematics>,
    /// Updated owner when `DELTA_OWNER` is set.
    pub owner: Option<NetOwner>,
    /// Changed or added replicated key-value entries when `DELTA_STATE` is set.
    pub state_upserts: BTreeMap<String, NetValue>,
    /// Removed replicated state keys when `DELTA_STATE` is set.
    pub state_removals: Vec<String>,
}

/// Single client input sample paired with its client simulation tick.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TimestampedInput {
    /// Client simulation tick when this input was sampled.
    pub tick: NetTick,
    /// Sampled movement and action payload.
    pub input: PredictedInput,
}

/// Logical protocol message encoded inside one or more datagrams.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum WireMessage {
    /// Client connection handshake request.
    ConnectRequest {
        /// Client random nonce for handshake correlation.
        client_nonce: u64,
        /// Human-readable client label.
        client_name: String,
        /// Compatibility fingerprint of `.net.ron` config.
        config_hash: [u8; 8],
    },
    /// Server connection acceptance assigning a [`ClientId`].
    ConnectAccept {
        /// Assigned client identifier.
        assigned_client_id: ClientId,
        /// Current authoritative server tick.
        server_tick: NetTick,
        /// Server fixed tick rate in Hz.
        tick_rate: u16,
        /// Server snapshot broadcast rate in Hz.
        snapshot_rate: u16,
    },
    /// Server rejection of a connection attempt.
    ConnectReject {
        /// Rejection explanation.
        reason: String,
    },
    /// Graceful peer disconnection notice.
    Disconnect {
        /// Disconnect reason string.
        reason: String,
    },
    /// Keepalive ping/pong carrying millisecond timestamps.
    Heartbeat {
        /// Sender timestamp in milliseconds.
        client_time_ms: u64,
        /// Echoed server timestamp in milliseconds.
        server_time_ms: u64,
    },
    /// Redundant batch of recent client inputs plus last acknowledged server snapshot tick.
    ClientInputBatch {
        /// Last server snapshot tick successfully applied by this client (for delta compression).
        acked_snapshot_tick: Option<NetTick>,
        /// Client input samples ordered oldest-to-newest.
        inputs: Vec<TimestampedInput>,
    },
    /// Authoritative server snapshot (full baseline when `baseline_tick` is `None`, else delta).
    WorldSnapshot {
        /// Authoritative server tick of this snapshot.
        server_tick: NetTick,
        /// Baseline tick this delta was computed against (`None` = full baseline).
        baseline_tick: Option<NetTick>,
        /// Last client input tick processed by the server for this recipient.
        acked_input_tick: Option<NetTick>,
        /// Server monotonic simulation clock in seconds.
        server_time_secs: f64,
        /// Entities entering this client's relevancy set.
        spawns: Vec<EntitySpawnRecord>,
        /// Entities whose replicated fields changed since `baseline_tick`.
        updates: Vec<EntityDeltaRecord>,
        /// Entities destroyed or leaving this client's relevancy set.
        despawns: Vec<NetId>,
    },
    /// Remote procedure call invocation.
    Rpc {
        /// Monotonic sender RPC correlation ID.
        rpc_id: u32,
        /// Registered RPC name.
        name: String,
        /// Intended target routing.
        target: RpcTarget,
        /// Originating client (`None` when sent by server).
        sender: Option<ClientId>,
        /// Optional target replicated entity.
        entity_net_id: Option<NetId>,
        /// Ordered typed arguments.
        payload: Vec<NetValue>,
    },
}

const TAG_CONNECT_REQUEST: u8 = 1;
const TAG_CONNECT_ACCEPT: u8 = 2;
const TAG_CONNECT_REJECT: u8 = 3;
const TAG_DISCONNECT: u8 = 4;
const TAG_HEARTBEAT: u8 = 5;
const TAG_CLIENT_INPUT_BATCH: u8 = 6;
const TAG_WORLD_SNAPSHOT: u8 = 7;
const TAG_RPC: u8 = 8;

/// Encodes a [`WireMessage`] into compact deterministic little-endian bytes.
pub fn encode_wire_message(msg: &WireMessage) -> Result<Vec<u8>, NetError> {
    let mut w = Writer::new();
    match msg {
        WireMessage::ConnectRequest {
            client_nonce,
            client_name,
            config_hash,
        } => {
            w.u8(TAG_CONNECT_REQUEST);
            w.u64(*client_nonce);
            w.str(client_name)?;
            w.bytes(config_hash);
        }
        WireMessage::ConnectAccept {
            assigned_client_id,
            server_tick,
            tick_rate,
            snapshot_rate,
        } => {
            w.u8(TAG_CONNECT_ACCEPT);
            w.u64(assigned_client_id.0);
            w.u32(server_tick.0);
            w.u16(*tick_rate);
            w.u16(*snapshot_rate);
        }
        WireMessage::ConnectReject { reason } => {
            w.u8(TAG_CONNECT_REJECT);
            w.str(reason)?;
        }
        WireMessage::Disconnect { reason } => {
            w.u8(TAG_DISCONNECT);
            w.str(reason)?;
        }
        WireMessage::Heartbeat {
            client_time_ms,
            server_time_ms,
        } => {
            w.u8(TAG_HEARTBEAT);
            w.u64(*client_time_ms);
            w.u64(*server_time_ms);
        }
        WireMessage::ClientInputBatch {
            acked_snapshot_tick,
            inputs,
        } => {
            if inputs.len() > MAX_WIRE_COLLECTION_ITEMS {
                return Err(NetError::Wire("too many inputs in batch".into()));
            }
            w.u8(TAG_CLIENT_INPUT_BATCH);
            w.opt_u32(acked_snapshot_tick.map(|t| t.0));
            w.u16(inputs.len() as u16);
            for item in inputs {
                w.u32(item.tick.0);
                w.vec3(item.input.move_axis);
                let bits = u8::from(item.input.jump) | (u8::from(item.input.sprint) << 1);
                w.u8(bits);
                w.u32(item.input.action_bits);
            }
        }
        WireMessage::WorldSnapshot {
            server_tick,
            baseline_tick,
            acked_input_tick,
            server_time_secs,
            spawns,
            updates,
            despawns,
        } => {
            if spawns.len() > MAX_SNAPSHOT_ENTITIES
                || updates.len() > MAX_SNAPSHOT_ENTITIES
                || despawns.len() > MAX_SNAPSHOT_ENTITIES
            {
                return Err(NetError::Wire("snapshot entity count exceeds limit".into()));
            }
            w.u8(TAG_WORLD_SNAPSHOT);
            w.u32(server_tick.0);
            w.opt_u32(baseline_tick.map(|t| t.0));
            w.opt_u32(acked_input_tick.map(|t| t.0));
            w.f64(*server_time_secs);

            w.u16(spawns.len() as u16);
            for spawn in spawns {
                w.u64(spawn.net_id.0);
                w.opt_uuid(spawn.entity_guid.map(|g| g.as_uuid()));
                w.opt_uuid(spawn.prefab_uuid.map(|u| u.as_uuid()));
                w.str(&spawn.name)?;
                w.owner(spawn.owner);
                w.transform(spawn.transform);
                w.u8(u8::from(spawn.visible));
                w.opt_kinematics(spawn.kinematics);
                w.state_map(&spawn.state)?;
            }

            w.u16(updates.len() as u16);
            for delta in updates {
                w.u64(delta.net_id.0);
                w.u8(delta.mask);
                if (delta.mask & DELTA_TRANSFORM) != 0 {
                    let tfm = delta.transform.ok_or_else(|| {
                        NetError::Wire("DELTA_TRANSFORM set without transform".into())
                    })?;
                    w.transform(tfm);
                }
                if (delta.mask & DELTA_VISIBILITY) != 0 {
                    let vis = delta.visible.ok_or_else(|| {
                        NetError::Wire("DELTA_VISIBILITY set without visibility".into())
                    })?;
                    w.u8(u8::from(vis));
                }
                if (delta.mask & DELTA_KINEMATICS) != 0 {
                    let kin = delta.kinematics.ok_or_else(|| {
                        NetError::Wire("DELTA_KINEMATICS set without kinematics".into())
                    })?;
                    w.kinematics(kin);
                }
                if (delta.mask & DELTA_OWNER) != 0 {
                    let owner = delta
                        .owner
                        .ok_or_else(|| NetError::Wire("DELTA_OWNER set without owner".into()))?;
                    w.owner(owner);
                }
                if (delta.mask & DELTA_STATE) != 0 {
                    w.state_map(&delta.state_upserts)?;
                    if delta.state_removals.len() > MAX_WIRE_COLLECTION_ITEMS {
                        return Err(NetError::Wire("too many state removals".into()));
                    }
                    w.u16(delta.state_removals.len() as u16);
                    for key in &delta.state_removals {
                        w.str(key)?;
                    }
                }
            }

            w.u16(despawns.len() as u16);
            for id in despawns {
                w.u64(id.0);
            }
        }
        WireMessage::Rpc {
            rpc_id,
            name,
            target,
            sender,
            entity_net_id,
            payload,
        } => {
            if payload.len() > MAX_WIRE_COLLECTION_ITEMS {
                return Err(NetError::Wire("too many RPC payload values".into()));
            }
            w.u8(TAG_RPC);
            w.u32(*rpc_id);
            w.str(name)?;
            w.rpc_target(*target);
            w.opt_u64(sender.map(|c| c.0));
            w.opt_u64(entity_net_id.map(|id| id.0));
            w.u16(payload.len() as u16);
            for val in payload {
                w.net_value(val)?;
            }
        }
    }

    if w.buf.len() > MAX_LOGICAL_MESSAGE_BYTES {
        return Err(NetError::Wire(format!(
            "encoded message size {} exceeds max {MAX_LOGICAL_MESSAGE_BYTES}",
            w.buf.len()
        )));
    }
    Ok(w.buf)
}

/// Decodes a [`WireMessage`] from compact little-endian bytes, enforcing strict bounds.
pub fn decode_wire_message(bytes: &[u8]) -> Result<WireMessage, NetError> {
    if bytes.len() > MAX_LOGICAL_MESSAGE_BYTES {
        return Err(NetError::Wire("message exceeds maximum logical size".into()));
    }
    let mut r = Reader::new(bytes);
    let tag = r.u8()?;
    let msg = match tag {
        TAG_CONNECT_REQUEST => {
            let client_nonce = r.u64()?;
            let client_name = r.str()?;
            let raw_hash = r.exact::<8>()?;
            WireMessage::ConnectRequest {
                client_nonce,
                client_name,
                config_hash: raw_hash,
            }
        }
        TAG_CONNECT_ACCEPT => WireMessage::ConnectAccept {
            assigned_client_id: ClientId(r.u64()?),
            server_tick: NetTick(r.u32()?),
            tick_rate: r.u16()?,
            snapshot_rate: r.u16()?,
        },
        TAG_CONNECT_REJECT => WireMessage::ConnectReject { reason: r.str()? },
        TAG_DISCONNECT => WireMessage::Disconnect { reason: r.str()? },
        TAG_HEARTBEAT => WireMessage::Heartbeat {
            client_time_ms: r.u64()?,
            server_time_ms: r.u64()?,
        },
        TAG_CLIENT_INPUT_BATCH => {
            let acked_snapshot_tick = r.opt_u32()?.map(NetTick);
            let count = usize::from(r.u16()?);
            if count > MAX_WIRE_COLLECTION_ITEMS {
                return Err(NetError::Wire("input batch exceeds limit".into()));
            }
            let mut inputs = Vec::with_capacity(count);
            for _ in 0..count {
                let tick = NetTick(r.u32()?);
                let move_axis = r.vec3()?;
                let bits = r.u8()?;
                let action_bits = r.u32()?;
                inputs.push(TimestampedInput {
                    tick,
                    input: PredictedInput {
                        move_axis,
                        jump: (bits & 1) != 0,
                        sprint: (bits & 2) != 0,
                        action_bits,
                    },
                });
            }
            WireMessage::ClientInputBatch {
                acked_snapshot_tick,
                inputs,
            }
        }
        TAG_WORLD_SNAPSHOT => {
            let server_tick = NetTick(r.u32()?);
            let baseline_tick = r.opt_u32()?.map(NetTick);
            let acked_input_tick = r.opt_u32()?.map(NetTick);
            let server_time_secs = r.f64()?;

            let spawn_count = usize::from(r.u16()?);
            if spawn_count > MAX_SNAPSHOT_ENTITIES {
                return Err(NetError::Wire("snapshot spawn count exceeds limit".into()));
            }
            let mut spawns = Vec::with_capacity(spawn_count);
            for _ in 0..spawn_count {
                let net_id = NetId(r.u64()?);
                let entity_guid = r.opt_uuid()?.map(EntityGuid::from_uuid);
                let prefab_uuid = r.opt_uuid()?.map(AssetUuid::from_uuid);
                let name = r.str()?;
                let owner = r.owner()?;
                let transform = r.transform()?;
                let visible = r.u8()? != 0;
                let kinematics = r.opt_kinematics()?;
                let state = r.state_map()?;
                spawns.push(EntitySpawnRecord {
                    net_id,
                    entity_guid,
                    prefab_uuid,
                    name,
                    owner,
                    transform,
                    visible,
                    kinematics,
                    state,
                });
            }

            let update_count = usize::from(r.u16()?);
            if update_count > MAX_SNAPSHOT_ENTITIES {
                return Err(NetError::Wire("snapshot update count exceeds limit".into()));
            }
            let mut updates = Vec::with_capacity(update_count);
            for _ in 0..update_count {
                let net_id = NetId(r.u64()?);
                let mask = r.u8()?;
                let transform = if (mask & DELTA_TRANSFORM) != 0 {
                    Some(r.transform()?)
                } else {
                    None
                };
                let visible = if (mask & DELTA_VISIBILITY) != 0 {
                    Some(r.u8()? != 0)
                } else {
                    None
                };
                let kinematics = if (mask & DELTA_KINEMATICS) != 0 {
                    Some(r.kinematics()?)
                } else {
                    None
                };
                let owner = if (mask & DELTA_OWNER) != 0 {
                    Some(r.owner()?)
                } else {
                    None
                };
                let (state_upserts, state_removals) = if (mask & DELTA_STATE) != 0 {
                    let upserts = r.state_map()?;
                    let rem_count = usize::from(r.u16()?);
                    if rem_count > MAX_WIRE_COLLECTION_ITEMS {
                        return Err(NetError::Wire("state removals exceed limit".into()));
                    }
                    let mut removals = Vec::with_capacity(rem_count);
                    for _ in 0..rem_count {
                        removals.push(r.str()?);
                    }
                    (upserts, removals)
                } else {
                    (BTreeMap::new(), Vec::new())
                };
                updates.push(EntityDeltaRecord {
                    net_id,
                    mask,
                    transform,
                    visible,
                    kinematics,
                    owner,
                    state_upserts,
                    state_removals,
                });
            }

            let despawn_count = usize::from(r.u16()?);
            if despawn_count > MAX_SNAPSHOT_ENTITIES {
                return Err(NetError::Wire("snapshot despawn count exceeds limit".into()));
            }
            let mut despawns = Vec::with_capacity(despawn_count);
            for _ in 0..despawn_count {
                despawns.push(NetId(r.u64()?));
            }

            WireMessage::WorldSnapshot {
                server_tick,
                baseline_tick,
                acked_input_tick,
                server_time_secs,
                spawns,
                updates,
                despawns,
            }
        }
        TAG_RPC => {
            let rpc_id = r.u32()?;
            let name = r.str()?;
            let target = r.rpc_target()?;
            let sender = r.opt_u64()?.map(ClientId);
            let entity_net_id = r.opt_u64()?.map(NetId);
            let count = usize::from(r.u16()?);
            if count > MAX_WIRE_COLLECTION_ITEMS {
                return Err(NetError::Wire("RPC payload exceeds limit".into()));
            }
            let mut payload = Vec::with_capacity(count);
            for _ in 0..count {
                payload.push(r.net_value()?);
            }
            WireMessage::Rpc {
                rpc_id,
                name,
                target,
                sender,
                entity_net_id,
                payload,
            }
        }
        other => {
            return Err(NetError::Wire(format!("unknown wire message tag {other}")));
        }
    };

    if r.remaining() != 0 {
        return Err(NetError::Wire(format!(
            "trailing {} unconsumed bytes in wire message",
            r.remaining()
        )));
    }
    Ok(msg)
}

/// Splits a logical payload into MTU-safe fragment payloads if it exceeds `max_unfragmented_payload`.
pub fn split_fragments(
    msg_id: u32,
    payload: &[u8],
    max_payload_bytes: usize,
) -> Result<Vec<(bool, Vec<u8>)>, NetError> {
    if payload.len() <= max_payload_bytes {
        return Ok(vec![(false, payload.to_vec())]);
    }
    if max_payload_bytes <= FRAGMENT_HEADER_BYTES {
        return Err(NetError::Wire(
            "MTU too small to fit fragment header".into(),
        ));
    }
    let chunk_size = max_payload_bytes - FRAGMENT_HEADER_BYTES;
    let frag_count = payload.len().div_ceil(chunk_size);
    if frag_count > MAX_FRAGMENTS_PER_MESSAGE {
        return Err(NetError::Wire(format!(
            "payload requires {frag_count} fragments (max {MAX_FRAGMENTS_PER_MESSAGE})"
        )));
    }
    let frag_count_u16 = frag_count as u16;
    let mut out = Vec::with_capacity(frag_count);
    for (idx, chunk) in payload.chunks(chunk_size).enumerate() {
        let mut buf = Vec::with_capacity(FRAGMENT_HEADER_BYTES + chunk.len());
        buf.extend_from_slice(&msg_id.to_le_bytes());
        buf.extend_from_slice(&(idx as u16).to_le_bytes());
        buf.extend_from_slice(&frag_count_u16.to_le_bytes());
        buf.extend_from_slice(chunk);
        out.push((true, buf));
    }
    Ok(out)
}

#[derive(Debug)]
struct PendingAssembly {
    created_secs: f64,
    total: usize,
    received: usize,
    chunks: Vec<Option<Vec<u8>>>,
}

/// Reassembles fragmented logical messages with bounded memory, duplicate-completion suppression,
/// and timeout expiry.
#[derive(Debug, Default)]
pub struct FragmentReassembler {
    pending: HashMap<u32, PendingAssembly>,
    completed_recent: std::collections::VecDeque<(u32, f64)>,
}

impl FragmentReassembler {
    /// Maximum incomplete fragment groups tracked simultaneously per peer.
    const MAX_PENDING_GROUPS: usize = 32;
    /// Maximum recently completed message IDs remembered to ignore duplicate trailing fragments.
    const MAX_COMPLETED_RECENT: usize = 128;
    /// Maximum age of an incomplete fragment group or completion tombstone before eviction.
    const EXPIRY_SECS: f64 = 3.0;

    /// Evicts stale incomplete fragment groups and expired completion tombstones older than `EXPIRY_SECS`.
    pub fn prune(&mut self, now_secs: f64) {
        self.pending
            .retain(|_, asm| now_secs - asm.created_secs <= Self::EXPIRY_SECS);
        while let Some(&(_, completed_at)) = self.completed_recent.front() {
            if now_secs - completed_at > Self::EXPIRY_SECS {
                self.completed_recent.pop_front();
            } else {
                break;
            }
        }
    }

    /// Feeds one fragment payload. Returns `Ok(Some(full_payload))` once all fragments arrive.
    pub fn push_fragment(
        &mut self,
        fragment_payload: &[u8],
        now_secs: f64,
    ) -> Result<Option<Vec<u8>>, NetError> {
        if fragment_payload.len() < FRAGMENT_HEADER_BYTES {
            return Err(NetError::Wire("fragment shorter than header".into()));
        }
        let msg_id = u32::from_le_bytes([
            fragment_payload[0],
            fragment_payload[1],
            fragment_payload[2],
            fragment_payload[3],
        ]);
        let frag_idx = usize::from(u16::from_le_bytes([
            fragment_payload[4],
            fragment_payload[5],
        ]));
        let frag_count = usize::from(u16::from_le_bytes([
            fragment_payload[6],
            fragment_payload[7],
        ]));
        if frag_count == 0
            || frag_count > MAX_FRAGMENTS_PER_MESSAGE
            || frag_idx >= frag_count
        {
            return Err(NetError::Wire(format!(
                "invalid fragment index {frag_idx}/{frag_count}"
            )));
        }
        let body = &fragment_payload[FRAGMENT_HEADER_BYTES..];

        self.prune(now_secs);
        if self.completed_recent.iter().any(|&(id, _)| id == msg_id) {
            return Ok(None);
        }
        if !self.pending.contains_key(&msg_id)
            && self.pending.len() >= Self::MAX_PENDING_GROUPS
            && let Some((&oldest_id, _)) = self
                .pending
                .iter()
                .min_by(|a, b| a.1.created_secs.total_cmp(&b.1.created_secs))
        {
            self.pending.remove(&oldest_id);
        }

        let entry = self.pending.entry(msg_id).or_insert_with(|| PendingAssembly {
            created_secs: now_secs,
            total: frag_count,
            received: 0,
            chunks: vec![None; frag_count],
        });
        if entry.total != frag_count {
            return Err(NetError::Wire("inconsistent fragment count".into()));
        }
        if entry.chunks[frag_idx].is_none() {
            entry.chunks[frag_idx] = Some(body.to_vec());
            entry.received += 1;
        }
        if entry.received == entry.total {
            let completed = self.pending.remove(&msg_id).ok_or_else(|| {
                NetError::Wire("missing completed fragment assembly".into())
            })?;
            if self.completed_recent.len() >= Self::MAX_COMPLETED_RECENT {
                self.completed_recent.pop_front();
            }
            self.completed_recent.push_back((msg_id, now_secs));
            let total_len: usize = completed
                .chunks
                .iter()
                .filter_map(|c| c.as_ref().map(Vec::len))
                .sum();
            if total_len > MAX_LOGICAL_MESSAGE_BYTES {
                return Err(NetError::Wire(
                    "reassembled message exceeds logical limit".into(),
                ));
            }
            let mut full = Vec::with_capacity(total_len);
            for chunk in completed.chunks.into_iter().flatten() {
                full.extend_from_slice(&chunk);
            }
            return Ok(Some(full));
        }
        Ok(None)
    }
}

struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    fn new() -> Self {
        Self {
            buf: Vec::with_capacity(128),
        }
    }
    fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn f64(&mut self, v: f64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn bytes(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }
    fn str(&mut self, s: &str) -> Result<(), NetError> {
        let raw = s.as_bytes();
        if raw.len() > MAX_WIRE_STRING_BYTES {
            return Err(NetError::Wire(format!(
                "string length {} exceeds max {MAX_WIRE_STRING_BYTES}",
                raw.len()
            )));
        }
        self.u16(raw.len() as u16);
        self.bytes(raw);
        Ok(())
    }
    fn opt_u32(&mut self, v: Option<u32>) {
        match v {
            Some(val) => {
                self.u8(1);
                self.u32(val);
            }
            None => self.u8(0),
        }
    }
    fn opt_u64(&mut self, v: Option<u64>) {
        match v {
            Some(val) => {
                self.u8(1);
                self.u64(val);
            }
            None => self.u8(0),
        }
    }
    fn opt_uuid(&mut self, v: Option<uuid::Uuid>) {
        match v {
            Some(u) => {
                self.u8(1);
                self.bytes(u.as_bytes());
            }
            None => self.u8(0),
        }
    }
    fn vec2(&mut self, v: Vec2) {
        self.f32(v.x);
        self.f32(v.y);
    }
    fn vec3(&mut self, v: Vec3) {
        self.f32(v.x);
        self.f32(v.y);
        self.f32(v.z);
    }
    fn quat(&mut self, q: Quat) {
        self.f32(q.x);
        self.f32(q.y);
        self.f32(q.z);
        self.f32(q.w);
    }
    fn transform(&mut self, t: WireTransform) {
        self.vec3(t.translation);
        self.quat(t.rotation);
        self.vec3(t.scale);
    }
    fn kinematics(&mut self, k: PredictedKinematics) {
        self.vec3(k.position);
        self.vec3(k.velocity);
        self.u8(u8::from(k.grounded));
    }
    fn opt_kinematics(&mut self, k: Option<PredictedKinematics>) {
        match k {
            Some(val) => {
                self.u8(1);
                self.kinematics(val);
            }
            None => self.u8(0),
        }
    }
    fn owner(&mut self, o: NetOwner) {
        match o {
            NetOwner::Server => self.u8(0),
            NetOwner::Client(id) => {
                self.u8(1);
                self.u64(id);
            }
            NetOwner::LocalHost => self.u8(2),
        }
    }
    fn rpc_target(&mut self, t: RpcTarget) {
        match t {
            RpcTarget::Server => self.u8(0),
            RpcTarget::AllClients => self.u8(1),
            RpcTarget::Client(id) => {
                self.u8(2);
                self.u64(id.0);
            }
            RpcTarget::AllExcept(id) => {
                self.u8(3);
                self.u64(id.0);
            }
        }
    }
    fn net_value(&mut self, v: &NetValue) -> Result<(), NetError> {
        match v {
            NetValue::Bool(b) => {
                self.u8(0);
                self.u8(u8::from(*b));
            }
            NetValue::Int(i) => {
                self.u8(1);
                self.i64(*i);
            }
            NetValue::Float(f) => {
                self.u8(2);
                self.f32(*f);
            }
            NetValue::Vec2(v2) => {
                self.u8(3);
                self.vec2(*v2);
            }
            NetValue::Vec3(v3) => {
                self.u8(4);
                self.vec3(*v3);
            }
            NetValue::Quat(q) => {
                self.u8(5);
                self.quat(*q);
            }
            NetValue::String(s) => {
                self.u8(6);
                self.str(s)?;
            }
        }
        Ok(())
    }
    fn state_map(&mut self, map: &BTreeMap<String, NetValue>) -> Result<(), NetError> {
        if map.len() > MAX_WIRE_COLLECTION_ITEMS {
            return Err(NetError::Wire("replicated state exceeds item limit".into()));
        }
        self.u16(map.len() as u16);
        for (k, v) in map {
            self.str(k)?;
            self.net_value(v)?;
        }
        Ok(())
    }
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }
    fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], NetError> {
        if self.remaining() < n {
            return Err(NetError::Wire(format!(
                "unexpected EOF: need {n} bytes, have {}",
                self.remaining()
            )));
        }
        let slice = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }
    fn exact<const N: usize>(&mut self) -> Result<[u8; N], NetError> {
        let slice = self.take(N)?;
        let mut arr = [0_u8; N];
        arr.copy_from_slice(slice);
        Ok(arr)
    }
    fn u8(&mut self) -> Result<u8, NetError> {
        Ok(self.exact::<1>()?[0])
    }
    fn u16(&mut self) -> Result<u16, NetError> {
        Ok(u16::from_le_bytes(self.exact::<2>()?))
    }
    fn u32(&mut self) -> Result<u32, NetError> {
        Ok(u32::from_le_bytes(self.exact::<4>()?))
    }
    fn u64(&mut self) -> Result<u64, NetError> {
        Ok(u64::from_le_bytes(self.exact::<8>()?))
    }
    fn i64(&mut self) -> Result<i64, NetError> {
        Ok(i64::from_le_bytes(self.exact::<8>()?))
    }
    fn f32(&mut self) -> Result<f32, NetError> {
        let v = f32::from_le_bytes(self.exact::<4>()?);
        if !v.is_finite() {
            return Err(NetError::Wire("non-finite f32 in wire payload".into()));
        }
        Ok(v)
    }
    fn f64(&mut self) -> Result<f64, NetError> {
        let v = f64::from_le_bytes(self.exact::<8>()?);
        if !v.is_finite() {
            return Err(NetError::Wire("non-finite f64 in wire payload".into()));
        }
        Ok(v)
    }
    fn str(&mut self) -> Result<String, NetError> {
        let len = usize::from(self.u16()?);
        if len > MAX_WIRE_STRING_BYTES {
            return Err(NetError::Wire(format!("wire string too long: {len}")));
        }
        let raw = self.take(len)?;
        String::from_utf8(raw.to_vec())
            .map_err(|_| NetError::Wire("invalid UTF-8 in wire string".into()))
    }
    fn opt_u32(&mut self) -> Result<Option<u32>, NetError> {
        match self.u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.u32()?)),
            other => Err(NetError::Wire(format!("invalid option tag {other}"))),
        }
    }
    fn opt_u64(&mut self) -> Result<Option<u64>, NetError> {
        match self.u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.u64()?)),
            other => Err(NetError::Wire(format!("invalid option tag {other}"))),
        }
    }
    fn opt_uuid(&mut self) -> Result<Option<uuid::Uuid>, NetError> {
        match self.u8()? {
            0 => Ok(None),
            1 => Ok(Some(uuid::Uuid::from_bytes(self.exact::<16>()?))),
            other => Err(NetError::Wire(format!("invalid uuid option tag {other}"))),
        }
    }
    fn vec2(&mut self) -> Result<Vec2, NetError> {
        Ok(Vec2::new(self.f32()?, self.f32()?))
    }
    fn vec3(&mut self) -> Result<Vec3, NetError> {
        Ok(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }
    fn quat(&mut self) -> Result<Quat, NetError> {
        let q = Quat::from_xyzw(self.f32()?, self.f32()?, self.f32()?, self.f32()?);
        let len_sq = q.length_squared();
        if len_sq < 1e-8 {
            return Err(NetError::Wire("degenerate zero quaternion".into()));
        }
        if (len_sq - 1.0).abs() <= 1e-5 {
            Ok(q)
        } else {
            Ok(q.normalize())
        }
    }
    fn transform(&mut self) -> Result<WireTransform, NetError> {
        Ok(WireTransform {
            translation: self.vec3()?,
            rotation: self.quat()?,
            scale: self.vec3()?,
        })
    }
    fn kinematics(&mut self) -> Result<PredictedKinematics, NetError> {
        Ok(PredictedKinematics {
            position: self.vec3()?,
            velocity: self.vec3()?,
            grounded: self.u8()? != 0,
        })
    }
    fn opt_kinematics(&mut self) -> Result<Option<PredictedKinematics>, NetError> {
        match self.u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.kinematics()?)),
            other => Err(NetError::Wire(format!(
                "invalid kinematics option tag {other}"
            ))),
        }
    }
    fn owner(&mut self) -> Result<NetOwner, NetError> {
        match self.u8()? {
            0 => Ok(NetOwner::Server),
            1 => Ok(NetOwner::Client(self.u64()?)),
            2 => Ok(NetOwner::LocalHost),
            other => Err(NetError::Wire(format!("invalid owner tag {other}"))),
        }
    }
    fn rpc_target(&mut self) -> Result<RpcTarget, NetError> {
        match self.u8()? {
            0 => Ok(RpcTarget::Server),
            1 => Ok(RpcTarget::AllClients),
            2 => Ok(RpcTarget::Client(ClientId(self.u64()?))),
            3 => Ok(RpcTarget::AllExcept(ClientId(self.u64()?))),
            other => Err(NetError::Wire(format!("invalid RPC target tag {other}"))),
        }
    }
    fn net_value(&mut self) -> Result<NetValue, NetError> {
        match self.u8()? {
            0 => Ok(NetValue::Bool(self.u8()? != 0)),
            1 => Ok(NetValue::Int(self.i64()?)),
            2 => Ok(NetValue::Float(self.f32()?)),
            3 => Ok(NetValue::Vec2(self.vec2()?)),
            4 => Ok(NetValue::Vec3(self.vec3()?)),
            5 => Ok(NetValue::Quat(self.quat()?)),
            6 => Ok(NetValue::String(self.str()?)),
            other => Err(NetError::Wire(format!("invalid NetValue tag {other}"))),
        }
    }
    fn state_map(&mut self) -> Result<BTreeMap<String, NetValue>, NetError> {
        let count = usize::from(self.u16()?);
        if count > MAX_WIRE_COLLECTION_ITEMS {
            return Err(NetError::Wire("replicated state map exceeds limit".into()));
        }
        let mut map = BTreeMap::new();
        for _ in 0..count {
            let k = self.str()?;
            let v = self.net_value()?;
            map.insert(k, v);
        }
        Ok(map)
    }
}
