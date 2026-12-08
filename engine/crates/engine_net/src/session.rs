//! Active client/server network runtime, handshake, peer management, replication loop, and PIE loopback preview.

use std::{
    collections::{BTreeMap, VecDeque},
    net::SocketAddr,
    sync::atomic::{AtomicU64, Ordering},
};

use bevy_asset::{AssetServer, Assets, Handle};
use bevy_camera::visibility::Visibility;
use bevy_ecs::{
    entity::Entity,
    hierarchy::Children,
    name::Name,
    query::Without,
    resource::Resource,
    world::World,
};
use bevy_input::{keyboard::KeyCode, ButtonInput};
use bevy_math::{DVec3, Vec3};
use bevy_time::{Fixed, Time};
use bevy_transform::components::Transform;
use engine_assets::AssetRegistry;
use engine_core::{AssetUuid, EntityGuid, EntityGuidMap, WorldMode};
use engine_project_settings::NetworkSettings;
use engine_scene::{
    components::SceneEntity,
    prefab::spawn_prefab_from_file,
    serialization::SublevelMember,
};
use engine_world::WorldOrigin;
use serde::{Deserialize, Serialize};

use crate::{
    components::{
        NetRemoteProxy, NetSession, NetworkView, PredictedController, PredictionSmoothing,
        Replicated, ReplicatedState,
    },
    config::{ConditionerConfig, NetConfigAsset},
    prediction::{
        simulate_predicted_step, ClientPredictionState, EntityPredictionHistory, LocalPredictedInput,
        PredictedInput, PredictedKinematics, ServerInputBuffer,
    },
    reliability::{PeerLinkMetrics, PeerReliability},
    rpc::{
        IncomingRpc, IncomingRpcInbox, OutboundRpc, OutboundRpcQueue, RpcLogEntry,
        RpcPolicyRegistry, RpcTarget,
    },
    snapshot::{
        build_client_snapshot_message, ClientRelevancyTracker, EntitySnapshot, InterpolatedSample,
        SnapshotInterpolationBuffer, SnapshotRingBuffer, SnapshotViewContext, WorldFrameSnapshot,
    },
    transport::{
        ConditionedTransport, MemoryNetHub, MemoryNetTransport, NetTransport, TransportAddr,
        UdpNetTransport,
    },
    types::{
        ChannelKind, ClientId, NetError, NetId, NetOwner, NetRole, NetTick, NetValue,
        DYNAMIC_NET_ID_BIT, LOCAL_HOST_CLIENT_ID,
    },
    wire::{
        decode_wire_message, encode_wire_message, EntityDeltaRecord, EntitySpawnRecord,
        TimestampedInput, WireMessage, WireTransform, DELTA_KINEMATICS, DELTA_OWNER, DELTA_STATE,
        DELTA_TRANSFORM, DELTA_VISIBILITY,
    },
};

/// Runtime feature toggles and CLI launch overrides for `engine_net`.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct NetOptions {
    /// Master enable switch from `[networking] enabled` in `project.toml`.
    pub enabled: bool,
    /// Project manifest networking defaults.
    pub settings: NetworkSettings,
    /// When `true`, network fixed-tick and interpolation systems execute (disabled in Editor Edit mode).
    pub simulate: bool,
    /// `true` when running inside the Editor Host (`engine_runtime --editor`).
    pub editor_mode: bool,
    /// Optional CLI/test role override taking precedence over scene [`NetSession::role`].
    pub role_override: Option<NetRole>,
    /// Optional CLI/test UDP bind address override.
    pub bind_override: Option<String>,
    /// Optional CLI/test UDP server connect address override.
    pub connect_override: Option<String>,
    /// Optional editor override for PIE loopback client count.
    pub pie_loopback_clients_override: Option<u8>,
    /// Optional editor/BRP synthetic network conditioner override persisted across PIE restarts.
    pub conditioner_override: Option<ConditionerConfig>,
}

impl NetOptions {
    /// Constructs [`NetOptions`] from `project.toml` defaults and execution mode flags.
    #[must_use]
    pub fn from_settings(settings: NetworkSettings, simulate: bool, editor_mode: bool) -> Self {
        Self {
            enabled: settings.enabled,
            settings,
            simulate,
            editor_mode,
            role_override: None,
            bind_override: None,
            connect_override: None,
            pie_loopback_clients_override: None,
            conditioner_override: None,
        }
    }
}

/// Telemetry snapshot for one connected peer exposed to Inspector & BRP.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeerTelemetry {
    /// Assigned client ID.
    pub client_id: u64,
    /// Peer display name.
    pub name: String,
    /// Transport address string (`udp://...` or `mem://...`).
    pub address: String,
    /// Whether this peer is an in-process PIE loopback test client.
    pub simulated: bool,
    /// Smoothed round-trip time in milliseconds.
    pub rtt_ms: f32,
    /// RTT jitter in milliseconds.
    pub jitter_ms: f32,
    /// Packet loss ratio (`0.0..=1.0`).
    pub packet_loss: f32,
    /// Transmit bandwidth in bytes/sec.
    pub tx_bytes_per_sec: f32,
    /// Receive bandwidth in bytes/sec.
    pub rx_bytes_per_sec: f32,
    /// Total datagrams sent to this peer.
    pub packets_sent: u64,
    /// Total datagrams received from this peer.
    pub packets_received: u64,
    /// Total reliable retransmissions.
    pub retransmissions: u64,
    /// Last snapshot tick acknowledged by this peer.
    pub acked_snapshot_tick: Option<u32>,
    /// Last input tick processed for this peer.
    pub acked_input_tick: Option<u32>,
}

/// Session-wide networking telemetry snapshot exposed to Inspector & BRP.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NetTelemetrySnapshot {
    /// Whether `[networking]` is enabled for this project.
    pub enabled: bool,
    /// Whether a live session is currently running.
    pub active: bool,
    /// Active role (`"offline"`, `"server"`, `"client"`, `"listen_server"`).
    pub role: String,
    /// Local transport bind address, if bound.
    pub local_address: Option<String>,
    /// Assigned client ID when running as client or listen server.
    pub local_client_id: Option<u64>,
    /// Whether the client handshake with the server has completed.
    pub connected: bool,
    /// Current fixed simulation tick.
    pub tick: u32,
    /// Configured fixed tick rate (Hz).
    pub tick_rate: u16,
    /// Configured snapshot broadcast rate (Hz).
    pub snapshot_rate: u16,
    /// Number of currently tracked replicated entities.
    pub replicated_count: usize,
    /// Total authoritative snapshots sent (server) or received (client).
    pub snapshots_processed: u64,
    /// Total client-side prediction reconciliations triggered.
    pub reconciliation_count: u64,
    /// Most recent reconciliation error (world units).
    pub last_reconciliation_error: f32,
    /// Peak reconciliation error observed (world units).
    pub max_reconciliation_error: f32,
    /// Number of unauthorized or rate-limited RPCs rejected.
    pub rejected_rpcs: u64,
    /// Connected peer link statistics.
    pub peers: Vec<PeerTelemetry>,
    /// Recent RPC activity log entries.
    pub recent_rpcs: Vec<RpcLogEntry>,
    /// Active network conditioner configuration.
    pub conditioner: ConditionerConfig,
}

static NEXT_CLIENT_NONCE: AtomicU64 = AtomicU64::new(1);

fn alloc_client_nonce() -> u64 {
    0xBEEF_0001_0000_0000_u64.wrapping_add(NEXT_CLIENT_NONCE.fetch_add(1, Ordering::Relaxed))
}

#[derive(Debug)]
struct ServerPeer {
    client_id: ClientId,
    client_nonce: u64,
    name: String,
    addr: TransportAddr,
    simulated: bool,
    reliability: PeerReliability,
    relevancy: ClientRelevancyTracker,
    last_heard_secs: f64,
    last_heartbeat_secs: f64,
    spawned_player_entity: Option<Entity>,
}

/// Lightweight in-process client speaking the real binary wire protocol over [`MemoryNetHub`]
/// so PIE users immediately see live handshakes, snapshot ACKs, RTT/loss, and RPC round-trips.
struct SimulatedLoopbackClient {
    name: String,
    server_addr: TransportAddr,
    transport: ConditionedTransport<MemoryNetTransport>,
    reliability: PeerReliability,
    assigned_id: Option<ClientId>,
    last_snapshot_tick: Option<NetTick>,
    input_tick: NetTick,
    last_connect_attempt_secs: f64,
    last_heartbeat_secs: f64,
    config_hash: [u8; 8],
    nonce: u64,
}

impl SimulatedLoopbackClient {
    fn new(
        idx: u8,
        server_addr: TransportAddr,
        transport: MemoryNetTransport,
        config: &NetConfigAsset,
        now_secs: f64,
    ) -> Self {
        let mut cond = config.conditioner;
        cond.seed = cond.seed.wrapping_add(u64::from(idx) * 0x9E37_79B9 + 1);
        Self {
            name: format!("PIE Client {}", idx + 1),
            server_addr,
            transport: ConditionedTransport::new(transport, cond),
            reliability: PeerReliability::new(config.mtu_bytes, now_secs),
            assigned_id: None,
            last_snapshot_tick: None,
            input_tick: NetTick(0),
            last_connect_attempt_secs: -10.0,
            last_heartbeat_secs: now_secs,
            config_hash: config.protocol_fingerprint(),
            nonce: 0xC11E_0000 + u64::from(idx + 1),
        }
    }

    fn set_conditioner(&mut self, mut cond: ConditionerConfig, idx: u8) {
        cond.seed = cond.seed.wrapping_add(u64::from(idx) * 0x9E37_79B9 + 1);
        self.transport.set_conditioner(cond);
    }

    fn step(&mut self, now_secs: f64, heartbeat_interval: f64) {
        if let Ok(packets) = self.transport.poll_recv(now_secs) {
            for (_src, raw) in packets {
                if let Ok(messages) = self.reliability.receive_datagram(&raw, now_secs) {
                    for (_ch, bytes) in messages {
                        if let Ok(msg) = decode_wire_message(&bytes) {
                            match msg {
                                WireMessage::ConnectAccept {
                                    assigned_client_id, ..
                                } => {
                                    self.assigned_id = Some(assigned_client_id);
                                }
                                WireMessage::WorldSnapshot { server_tick, .. } => {
                                    if self
                                        .last_snapshot_tick
                                        .is_none_or(|prev| server_tick.is_newer_than(prev))
                                    {
                                        self.last_snapshot_tick = Some(server_tick);
                                    }
                                }
                                WireMessage::Rpc {
                                    rpc_id,
                                    name,
                                    entity_net_id,
                                    payload,
                                    ..
                                } if name == "ping" => {
                                    // Echo ping back as pong to exercise round-trip RPCs in PIE.
                                    let reply = WireMessage::Rpc {
                                        rpc_id: rpc_id.wrapping_add(1),
                                        name: "pong".to_owned(),
                                        target: RpcTarget::Server,
                                        sender: self.assigned_id,
                                        entity_net_id,
                                        payload,
                                    };
                                    self.send_wire(ChannelKind::ReliableOrdered, &reply, now_secs);
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }

        if let Ok(retransmits) = self.reliability.poll_retransmissions(now_secs) {
            for dgram in retransmits {
                let _ = self.transport.send_to(self.server_addr, &dgram, now_secs);
            }
        }

        if self.assigned_id.is_none() {
            if now_secs - self.last_connect_attempt_secs >= 0.25 {
                self.last_connect_attempt_secs = now_secs;
                let req = WireMessage::ConnectRequest {
                    client_nonce: self.nonce,
                    client_name: self.name.clone(),
                    config_hash: self.config_hash,
                };
                self.send_wire(ChannelKind::Unreliable, &req, now_secs);
            }
            return;
        }

        self.input_tick = self.input_tick.wrapping_add(1);
        let batch = WireMessage::ClientInputBatch {
            acked_snapshot_tick: self.last_snapshot_tick,
            inputs: vec![TimestampedInput {
                tick: self.input_tick,
                input: PredictedInput::default(),
            }],
        };
        self.send_wire(ChannelKind::Unreliable, &batch, now_secs);

        if now_secs - self.last_heartbeat_secs >= heartbeat_interval {
            self.last_heartbeat_secs = now_secs;
            let hb = WireMessage::Heartbeat {
                client_time_ms: (now_secs * 1000.0) as u64,
                server_time_ms: 0,
            };
            self.send_wire(ChannelKind::Unreliable, &hb, now_secs);
        }
    }

    fn send_wire(&mut self, channel: ChannelKind, msg: &WireMessage, now_secs: f64) {
        if let Ok(encoded) = encode_wire_message(msg)
            && let Ok(dgrams) = self.reliability.send_message(channel, &encoded, now_secs)
        {
            for dgram in dgrams {
                let _ = self.transport.send_to(self.server_addr, &dgram, now_secs);
            }
        }
    }
}

/// Central ECS resource owning the active networking transport, peers, snapshots, prediction, and RPC routing.
#[derive(Resource)]
pub struct NetRuntime {
    active: bool,
    role: NetRole,
    config: NetConfigAsset,
    bound_config_asset: Option<(AssetUuid, Handle<NetConfigAsset>)>,

    transport: Option<Box<dyn NetTransport>>,
    server_addr: Option<TransportAddr>,
    local_client_id: Option<ClientId>,
    connected: bool,
    client_nonce: u64,
    last_connect_attempt_secs: f64,
    last_heartbeat_secs: f64,
    last_server_heard_secs: f64,

    tick: NetTick,
    sim_time_secs: f64,
    next_dynamic_net_id: u64,
    next_client_id: u64,
    next_rpc_id: u32,

    // Server-side state.
    peers_by_id: BTreeMap<ClientId, ServerPeer>,
    addr_to_client: BTreeMap<TransportAddr, ClientId>,
    snapshot_ring: SnapshotRingBuffer,
    server_inputs: ServerInputBuffer,
    rpc_policies: RpcPolicyRegistry,

    // Client-side state.
    client_reliability: Option<PeerReliability>,
    last_applied_snapshot_tick: Option<NetTick>,
    last_server_time_secs: f64,
    client_clock_offset_secs: f64,
    has_clock_sync: bool,
    prediction: ClientPredictionState,
    net_id_to_entity: BTreeMap<NetId, Entity>,

    // Diagnostics & PIE simulated loopback clients.
    snapshots_processed: u64,
    rejected_rpcs: u64,
    recent_rpcs: VecDeque<RpcLogEntry>,
    loopback_clients: Vec<SimulatedLoopbackClient>,
}

impl Default for NetRuntime {
    fn default() -> Self {
        Self {
            active: false,
            role: NetRole::Offline,
            config: NetConfigAsset::default(),
            bound_config_asset: None,
            transport: None,
            server_addr: None,
            local_client_id: None,
            connected: false,
            client_nonce: 0xBEEF_0001,
            last_connect_attempt_secs: -10.0,
            last_heartbeat_secs: 0.0,
            last_server_heard_secs: 0.0,
            tick: NetTick(0),
            sim_time_secs: 0.0,
            next_dynamic_net_id: 1,
            next_client_id: 1,
            next_rpc_id: 1,
            peers_by_id: BTreeMap::new(),
            addr_to_client: BTreeMap::new(),
            snapshot_ring: SnapshotRingBuffer::new(64),
            server_inputs: ServerInputBuffer::default(),
            rpc_policies: RpcPolicyRegistry::default(),
            client_reliability: None,
            last_applied_snapshot_tick: None,
            last_server_time_secs: 0.0,
            client_clock_offset_secs: 0.0,
            has_clock_sync: false,
            prediction: ClientPredictionState::default(),
            net_id_to_entity: BTreeMap::new(),
            snapshots_processed: 0,
            rejected_rpcs: 0,
            recent_rpcs: VecDeque::with_capacity(64),
            loopback_clients: Vec::new(),
        }
    }
}

impl NetRuntime {
    const MAX_RPC_LOG: usize = 48;

    /// Returns `true` when an active transport session is running.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.active
    }

    /// Returns the active [`NetRole`].
    #[must_use]
    pub const fn role(&self) -> NetRole {
        self.role
    }

    /// Returns the active [`NetConfigAsset`].
    #[must_use]
    pub const fn config(&self) -> &NetConfigAsset {
        &self.config
    }

    /// Returns the current simulation [`NetTick`].
    #[must_use]
    pub const fn tick(&self) -> NetTick {
        self.tick
    }

    /// Returns the assigned local [`ClientId`], if connected as a client or running as a listen server.
    #[must_use]
    pub const fn local_client_id(&self) -> Option<ClientId> {
        self.local_client_id
    }

    /// Returns `true` if a client has completed its server handshake (or if authoritative).
    #[must_use]
    pub const fn is_connected(&self) -> bool {
        self.connected
    }

    /// Returns the bound local [`TransportAddr`], if a transport is active.
    #[must_use]
    pub fn local_addr(&self) -> Option<TransportAddr> {
        self.transport.as_ref().map(|t| t.local_addr())
    }

    /// Number of currently connected remote peers.
    #[must_use]
    pub fn peer_count(&self) -> usize {
        if self.role.is_authoritative() {
            self.peers_by_id.len()
        } else if self.connected {
            1
        } else {
            0
        }
    }

    /// Returns the list of currently connected server peer [`ClientId`]s.
    #[must_use]
    pub fn connected_clients(&self) -> Vec<ClientId> {
        self.peers_by_id.keys().copied().collect()
    }

    /// Returns client-side prediction reconciliation count.
    #[must_use]
    pub const fn reconciliation_count(&self) -> u64 {
        self.prediction.reconciliation_count
    }

    /// Returns the most recent prediction reconciliation error (world units).
    #[must_use]
    pub const fn last_reconciliation_error(&self) -> f32 {
        self.prediction.last_reconciliation_error
    }

    /// Returns the number of rejected unauthorized/rate-limited RPCs.
    #[must_use]
    pub const fn rejected_rpcs(&self) -> u64 {
        self.rejected_rpcs
    }

    /// Resolves a live ECS [`Entity`] from its [`NetId`].
    #[must_use]
    pub fn entity_for_net_id(&self, net_id: NetId) -> Option<Entity> {
        self.net_id_to_entity.get(&net_id).copied()
    }

    /// Returns the cached [`Handle<NetConfigAsset>`] bound for `uuid`, if already requested.
    #[must_use]
    pub fn bound_config_handle(&self, uuid: AssetUuid) -> Option<Handle<NetConfigAsset>> {
        self.bound_config_asset
            .as_ref()
            .and_then(|(bound_id, handle)| (*bound_id == uuid).then(|| handle.clone()))
    }

    /// Updates live synthetic impairment settings on the active transport and any PIE loopback clients.
    pub fn set_conditioner(&mut self, config: ConditionerConfig) -> Result<(), NetError> {
        config.validate()?;
        self.config.conditioner = config;
        if let Some(transport) = self.transport.as_mut() {
            transport.set_conditioner(config);
        }
        for (idx, sim) in self.loopback_clients.iter_mut().enumerate() {
            sim.set_conditioner(config, idx as u8);
        }
        Ok(())
    }

    /// Starts a live session with an explicitly provided [`NetTransport`] (UDP or in-memory).
    pub fn start_with_transport<T: NetTransport + 'static>(
        &mut self,
        role: NetRole,
        config: NetConfigAsset,
        transport: T,
        server_addr: Option<TransportAddr>,
    ) -> Result<(), NetError> {
        config.validate()?;
        self.shutdown();
        if role == NetRole::Offline {
            return Ok(());
        }
        if role == NetRole::Client && server_addr.is_none() {
            return Err(NetError::InvalidConfig(
                "client role requires a server TransportAddr".into(),
            ));
        }

        let conditioned = ConditionedTransport::new(transport, config.conditioner);
        self.snapshot_ring = SnapshotRingBuffer::new(usize::from(config.snapshot_history_size));
        self.rpc_policies = RpcPolicyRegistry::from_entries(&config.rpc_policies);
        self.client_reliability = if role == NetRole::Client {
            Some(PeerReliability::new(config.mtu_bytes, 0.0))
        } else {
            None
        };
        self.role = role;
        self.config = config;
        self.transport = Some(Box::new(conditioned));
        self.server_addr = server_addr;
        self.local_client_id = match role {
            NetRole::ListenServer => Some(LOCAL_HOST_CLIENT_ID),
            NetRole::Server | NetRole::Client | NetRole::Offline => None,
        };
        self.client_nonce = alloc_client_nonce();
        self.connected = role.is_authoritative();
        self.active = true;
        Ok(())
    }

    /// Starts a real UDP server or listen server bound to `bind_addr`.
    pub fn start_udp_server(
        &mut self,
        listen_server: bool,
        bind_addr: &str,
        config: NetConfigAsset,
    ) -> Result<SocketAddr, NetError> {
        let udp = UdpNetTransport::bind(bind_addr)?;
        let bound = udp.socket_addr();
        let role = if listen_server {
            NetRole::ListenServer
        } else {
            NetRole::Server
        };
        self.start_with_transport(role, config, udp, None)?;
        Ok(bound)
    }

    /// Starts a real UDP client connecting to `server_addr`.
    pub fn start_udp_client(
        &mut self,
        server_addr: &str,
        config: NetConfigAsset,
    ) -> Result<SocketAddr, NetError> {
        let remote: SocketAddr = server_addr.parse().map_err(|err| {
            NetError::InvalidConfig(format!("invalid server address '{server_addr}': {err}"))
        })?;
        let bind_addr = if remote.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" };
        let udp = UdpNetTransport::bind(bind_addr)?;
        let local = udp.socket_addr();
        self.start_with_transport(
            NetRole::Client,
            config,
            udp,
            Some(TransportAddr::Udp(remote)),
        )?;
        Ok(local)
    }

    /// Starts an in-process PIE loopback server (`ListenServer` or `Server`) with `loopback_clients`
    /// simulated wire peers speaking over [`MemoryNetHub`].
    pub fn start_pie_loopback(
        &mut self,
        role: NetRole,
        config: NetConfigAsset,
        loopback_clients: u8,
    ) -> Result<(), NetError> {
        let hub = MemoryNetHub::new();
        let server_transport = hub.register_endpoint();
        let server_addr = server_transport.local_addr();
        let effective_role = if role.is_authoritative() {
            role
        } else {
            NetRole::ListenServer
        };
        self.start_with_transport(effective_role, config.clone(), server_transport, None)?;
        let count = loopback_clients.min(4);
        for idx in 0..count {
            let client_transport = hub.register_endpoint();
            self.loopback_clients.push(SimulatedLoopbackClient::new(
                idx,
                server_addr,
                client_transport,
                &config,
                self.sim_time_secs,
            ));
        }
        Ok(())
    }

    /// Gracefully shuts down the active session, closing sockets and clearing all peer/buffer state.
    pub fn shutdown(&mut self) {
        if self.active
            && let Some(transport) = self.transport.as_mut()
        {
            let disconnect = WireMessage::Disconnect {
                reason: "session_shutdown".to_owned(),
            };
            if let Ok(encoded) = encode_wire_message(&disconnect) {
                if self.role.is_authoritative() {
                    for peer in self.peers_by_id.values_mut() {
                        if let Ok(dgrams) = peer.reliability.send_message(
                            ChannelKind::Unreliable,
                            &encoded,
                            self.sim_time_secs,
                        ) {
                            for dgram in dgrams {
                                let _ = transport.send_to(peer.addr, &dgram, self.sim_time_secs);
                            }
                        }
                    }
                } else if let (Some(addr), Some(rel)) =
                    (self.server_addr, self.client_reliability.as_mut())
                    && let Ok(dgrams) =
                        rel.send_message(ChannelKind::Unreliable, &encoded, self.sim_time_secs)
                {
                    for dgram in dgrams {
                        let _ = transport.send_to(addr, &dgram, self.sim_time_secs);
                    }
                }
            }
        }

        self.active = false;
        self.role = NetRole::Offline;
        self.transport = None;
        self.server_addr = None;
        self.local_client_id = None;
        self.connected = false;
        self.tick = NetTick(0);
        self.sim_time_secs = 0.0;
        self.next_dynamic_net_id = 1;
        self.next_client_id = 1;
        self.peers_by_id.clear();
        self.addr_to_client.clear();
        self.snapshot_ring.clear();
        self.server_inputs.clear();
        self.client_reliability = None;
        self.last_applied_snapshot_tick = None;
        self.last_server_time_secs = 0.0;
        self.client_clock_offset_secs = 0.0;
        self.has_clock_sync = false;
        self.prediction.clear();
        self.net_id_to_entity.clear();
        self.snapshots_processed = 0;
        self.rejected_rpcs = 0;
        self.recent_rpcs.clear();
        self.loopback_clients.clear();
        self.last_connect_attempt_secs = -10.0;
        self.last_heartbeat_secs = 0.0;
        self.last_server_heard_secs = 0.0;
    }

    /// Builds a JSON-serializable telemetry snapshot for the editor Inspector / BRP.
    #[must_use]
    pub fn telemetry(&self, enabled: bool) -> NetTelemetrySnapshot {
        let mut peers = Vec::new();
        if self.role.is_authoritative() {
            for peer in self.peers_by_id.values() {
                let m = peer.reliability.metrics;
                peers.push(PeerTelemetry {
                    client_id: peer.client_id.0,
                    name: peer.name.clone(),
                    address: peer.addr.to_string(),
                    simulated: peer.simulated,
                    rtt_ms: m.rtt_ms,
                    jitter_ms: m.jitter_ms,
                    packet_loss: m.packet_loss,
                    tx_bytes_per_sec: m.tx_bytes_per_sec,
                    rx_bytes_per_sec: m.rx_bytes_per_sec,
                    packets_sent: m.packets_sent,
                    packets_received: m.packets_received,
                    retransmissions: m.retransmissions,
                    acked_snapshot_tick: peer.relevancy.last_acked_snapshot_tick.map(|t| t.0),
                    acked_input_tick: self
                        .server_inputs
                        .last_processed_tick(peer.client_id)
                        .map(|t| t.0),
                });
            }
        } else if let (Some(addr), Some(rel)) = (self.server_addr, self.client_reliability.as_ref())
        {
            let m: PeerLinkMetrics = rel.metrics;
            peers.push(PeerTelemetry {
                client_id: 0,
                name: "Authoritative Server".to_owned(),
                address: addr.to_string(),
                simulated: false,
                rtt_ms: m.rtt_ms,
                jitter_ms: m.jitter_ms,
                packet_loss: m.packet_loss,
                tx_bytes_per_sec: m.tx_bytes_per_sec,
                rx_bytes_per_sec: m.rx_bytes_per_sec,
                packets_sent: m.packets_sent,
                packets_received: m.packets_received,
                retransmissions: m.retransmissions,
                acked_snapshot_tick: self.last_applied_snapshot_tick.map(|t| t.0),
                acked_input_tick: Some(self.prediction.local_input_tick.0),
            });
        }

        NetTelemetrySnapshot {
            enabled,
            active: self.active,
            role: self.role.as_str().to_owned(),
            local_address: self.local_addr().map(|a| a.to_string()),
            local_client_id: self.local_client_id.map(|c| c.0),
            connected: self.connected,
            tick: self.tick.0,
            tick_rate: self.config.tick_rate,
            snapshot_rate: self.config.snapshot_rate,
            replicated_count: self.net_id_to_entity.len(),
            snapshots_processed: self.snapshots_processed,
            reconciliation_count: self.prediction.reconciliation_count,
            last_reconciliation_error: self.prediction.last_reconciliation_error,
            max_reconciliation_error: self.prediction.max_reconciliation_error,
            rejected_rpcs: self.rejected_rpcs,
            peers,
            recent_rpcs: self.recent_rpcs.iter().cloned().collect(),
            conditioner: self.config.conditioner,
        }
    }

    fn alloc_dynamic_net_id(&mut self) -> NetId {
        let id = DYNAMIC_NET_ID_BIT | self.next_dynamic_net_id;
        self.next_dynamic_net_id = self.next_dynamic_net_id.wrapping_add(1);
        NetId(id)
    }

    fn alloc_rpc_id(&mut self) -> u32 {
        let id = self.next_rpc_id;
        self.next_rpc_id = self.next_rpc_id.wrapping_add(1);
        id
    }

    fn log_rpc(
        &mut self,
        direction: &str,
        name: &str,
        sender: Option<ClientId>,
        entity_net_id: Option<NetId>,
        summary: String,
    ) {
        if self.recent_rpcs.len() >= Self::MAX_RPC_LOG {
            self.recent_rpcs.pop_front();
        }
        self.recent_rpcs.push_back(RpcLogEntry {
            tick: self.tick.0,
            direction: direction.to_owned(),
            name: name.to_owned(),
            sender: sender.map(|c| c.0),
            entity_net_id: entity_net_id.map(|id| id.0),
            summary,
        });
    }
}

/// Resets the active network session, closes sockets, despawns remote proxies, and clears queues.
pub fn reset_net_runtime_state(world: &mut World) {
    if let Some(mut runtime) = world.get_resource_mut::<NetRuntime>() {
        runtime.shutdown();
        runtime.bound_config_asset = None;
    }
    if let Some(mut outbox) = world.get_resource_mut::<OutboundRpcQueue>() {
        outbox.pending.clear();
    }
    if let Some(mut inbox) = world.get_resource_mut::<IncomingRpcInbox>() {
        inbox.messages.clear();
    }
    if let Some(mut local_input) = world.get_resource_mut::<LocalPredictedInput>() {
        local_input.current = PredictedInput::default();
    }

    let proxies: Vec<Entity> = {
        let mut q = world.query_filtered::<Entity, bevy_ecs::query::With<NetRemoteProxy>>();
        q.iter(world).collect()
    };
    for entity in proxies {
        if world.get_entity(entity).is_ok() {
            world.despawn(entity);
        }
    }

    // Clear transient runtime buffers on scene-authored entities so repeated PIE runs start clean.
    let entities_with_runtime: Vec<Entity> = {
        let mut q = world.query::<Entity>();
        q.iter(world).collect()
    };
    for entity in entities_with_runtime {
        if let Ok(mut e) = world.get_entity_mut(entity) {
            e.remove::<(
                SnapshotInterpolationBuffer,
                PredictionSmoothing,
                PredictedKinematics,
            )>();
        }
    }
}

/// Fixed-timestep networking system executed inside `NetFixedSystems`.
pub fn net_fixed_tick_system(world: &mut World) {
    let options = world
        .get_resource::<NetOptions>()
        .cloned()
        .unwrap_or_default();
    if !options.enabled || !options.simulate {
        return;
    }

    let fixed_dt = world
        .get_resource::<Time<Fixed>>()
        .map_or(1.0 / 60.0, |t| t.delta_secs())
        .clamp(1.0 / 240.0, 0.25);

    sample_keyboard_input(world);
    ensure_session_started(world, &options);

    let is_active = world
        .get_resource::<NetRuntime>()
        .is_some_and(NetRuntime::is_active);
    if !is_active {
        return;
    }

    step_net_runtime_world(world, fixed_dt);
}

/// Advances the active [`NetRuntime`] by one deterministic fixed tick of `fixed_dt` seconds.
///
/// Exposed publicly so headless multi-world integration tests can step server & client apps
/// in lockstep without wall-clock sleeps.
pub fn step_net_runtime_world(world: &mut World, fixed_dt: f32) {
    let world_mode = world
        .get_resource::<WorldMode>()
        .copied()
        .unwrap_or_default();
    let world_origin = world
        .get_resource::<WorldOrigin>()
        .map_or(DVec3::ZERO, |o| o.offset);

    let outbound_rpcs = world
        .get_resource_mut::<OutboundRpcQueue>()
        .map(|mut q| q.drain_all())
        .unwrap_or_default();
    let local_input = world
        .get_resource::<LocalPredictedInput>()
        .map(|i| i.current)
        .unwrap_or_default();

    let mut delivered_rpcs: Vec<IncomingRpc> = Vec::new();

    world.resource_scope(|world, mut runtime: bevy_ecs::world::Mut<NetRuntime>| {
        if !runtime.active {
            return;
        }
        runtime.tick = runtime.tick.wrapping_add(1);
        runtime.sim_time_secs += f64::from(fixed_dt);
        let now_secs = runtime.sim_time_secs;

        // Assign deterministic NetIds to scene-authored Replicated entities and keep index fresh.
        sync_replicated_entity_index(world, &mut runtime);

        // Step any in-process PIE loopback clients before draining the server inbox.
        let hb_interval = f64::from(runtime.config.heartbeat_interval_secs);
        for sim in &mut runtime.loopback_clients {
            sim.step(now_secs, hb_interval);
        }

        if runtime.role.is_authoritative() {
            step_server_tick(
                world,
                &mut runtime,
                fixed_dt,
                now_secs,
                world_mode,
                world_origin,
                local_input,
                outbound_rpcs,
                &mut delivered_rpcs,
            );
        } else if runtime.role == NetRole::Client {
            step_client_tick(
                world,
                &mut runtime,
                fixed_dt,
                now_secs,
                world_origin,
                local_input,
                outbound_rpcs,
                &mut delivered_rpcs,
            );
        }
    });

    // Trigger ECS Observer events & populate inbox outside the resource scope.
    for rpc in delivered_rpcs {
        if let Some(mut inbox) = world.get_resource_mut::<IncomingRpcInbox>() {
            inbox.push(rpc.clone());
        }
        world.trigger(rpc);
    }
}

fn is_entity_locally_predicted(
    owner: NetOwner,
    local_client_id: Option<ClientId>,
    has_predicted_controller: bool,
    prediction_enabled: bool,
) -> bool {
    prediction_enabled
        && has_predicted_controller
        && local_client_id.is_some_and(|cid| owner.is_owned_by(cid))
}

/// Variable-timestep `Update` system smoothly interpolating remote entities and decaying
/// client-side prediction visual offsets.
pub fn net_update_interpolation_system(world: &mut World) {
    let options = world
        .get_resource::<NetOptions>()
        .cloned()
        .unwrap_or_default();
    if !options.enabled || !options.simulate {
        return;
    }

    let dt = world
        .get_resource::<Time>()
        .map_or(1.0 / 60.0, |t| t.delta_secs())
        .clamp(0.0, 0.25);
    let world_origin = world
        .get_resource::<WorldOrigin>()
        .map_or(DVec3::ZERO, |o| o.offset);

    let (is_client, prediction_enabled, render_time, max_extrap, local_client_id) = {
        let Some(runtime) = world.get_resource::<NetRuntime>() else {
            return;
        };
        if !runtime.active {
            return;
        }
        let interp_delay = f64::from(runtime.config.prediction.interpolation_delay_ms) * 0.001;
        let max_extrap = f64::from(runtime.config.prediction.max_extrapolation_ms) * 0.001;
        let estimated_server_time = if runtime.has_clock_sync {
            runtime.sim_time_secs + runtime.client_clock_offset_secs
        } else {
            runtime.last_server_time_secs
        };
        (
            runtime.role == NetRole::Client,
            runtime.config.prediction.enabled,
            estimated_server_time - interp_delay,
            max_extrap,
            runtime.local_client_id,
        )
    };

    if is_client {
        let mut q = world.query::<(
            &Replicated,
            Option<&PredictedController>,
            &SnapshotInterpolationBuffer,
            &mut Transform,
            Option<&mut Visibility>,
            Option<&mut ReplicatedState>,
        )>();
        for (rep, controller, buffer, mut tfm, vis, state) in q.iter_mut(world) {
            if is_entity_locally_predicted(
                rep.owner,
                local_client_id,
                controller.is_some(),
                prediction_enabled,
            ) {
                continue;
            }
            if let Some((wire_tfm, visible, sampled_state)) = buffer.sample(render_time, max_extrap)
            {
                if rep.replicate_transform {
                    tfm.translation = (wire_tfm.translation.as_dvec3() - world_origin).as_vec3();
                    tfm.rotation = wire_tfm.rotation;
                    tfm.scale = wire_tfm.scale;
                }
                if rep.replicate_visibility
                    && let Some(mut v) = vis
                {
                    *v = if visible {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    };
                }
                if rep.replicate_state
                    && let Some(mut rs) = state
                    && rs.values != *sampled_state
                {
                    rs.values = sampled_state.clone();
                }
            }
        }
    }

    // Smooth visual reconciliation offset back to zero ONLY for locally predicted client entities.
    if is_client && prediction_enabled {
        let mut smooth_q = world.query::<(
            &Replicated,
            &PredictedController,
            &PredictedKinematics,
            &mut PredictionSmoothing,
            &mut Transform,
        )>();
        for (rep, controller, kinematics, mut smoothing, mut tfm) in smooth_q.iter_mut(world) {
            if !local_client_id.is_some_and(|cid| rep.owner.is_owned_by(cid)) {
                continue;
            }
            if controller.smoothing_rate <= 0.0 {
                smoothing.visual_offset = Vec3::ZERO;
            } else {
                let decay = bevy_math::ops::exp(-controller.smoothing_rate * dt);
                smoothing.visual_offset *= decay;
                if smoothing.visual_offset.length_squared() < 1e-6 {
                    smoothing.visual_offset = Vec3::ZERO;
                }
            }
            let local_logical = (kinematics.position.as_dvec3() - world_origin).as_vec3();
            tfm.translation = local_logical + smoothing.visual_offset;
        }
    }
}

fn sample_keyboard_input(world: &mut World) {
    let override_kb = world
        .get_resource::<LocalPredictedInput>()
        .is_some_and(|i| i.override_keyboard);
    if override_kb {
        return;
    }
    let Some(keys) = world.get_resource::<ButtonInput<KeyCode>>() else {
        return;
    };
    let mut axis = Vec3::ZERO;
    if keys.pressed(KeyCode::KeyD) || keys.pressed(KeyCode::ArrowRight) {
        axis.x += 1.0;
    }
    if keys.pressed(KeyCode::KeyA) || keys.pressed(KeyCode::ArrowLeft) {
        axis.x -= 1.0;
    }
    if keys.pressed(KeyCode::KeyW) || keys.pressed(KeyCode::ArrowUp) {
        axis.z -= 1.0;
        axis.y += 1.0;
    }
    if keys.pressed(KeyCode::KeyS) || keys.pressed(KeyCode::ArrowDown) {
        axis.z += 1.0;
        axis.y -= 1.0;
    }
    let jump = keys.pressed(KeyCode::Space);
    let sprint = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    if let Some(mut local) = world.get_resource_mut::<LocalPredictedInput>() {
        local.current.move_axis = axis;
        local.current.jump = jump;
        local.current.sprint = sprint;
    }
}

fn ensure_session_started(world: &mut World, options: &NetOptions) {
    let already_active = world
        .get_resource::<NetRuntime>()
        .is_some_and(NetRuntime::is_active);
    if already_active {
        return;
    }

    // Read authored NetSession component deterministically (sorted by EntityGuid then Entity).
    let session = {
        let mut q = world.query::<(Entity, Option<&EntityGuid>, &NetSession)>();
        let mut sessions: Vec<(Option<EntityGuid>, Entity, NetSession)> = q
            .iter(world)
            .map(|(e, guid, s)| (guid.copied(), e, s.clone()))
            .collect();
        if sessions.len() > 1 {
            tracing::warn!(
                count = sessions.len(),
                "multiple NetSession entities found in world; picking deterministically by EntityGuid"
            );
            sessions.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        }
        sessions.into_iter().next().map(|(_, _, s)| s)
    };

    let auto_start = session.as_ref().map_or(options.role_override.is_some(), |s| {
        s.auto_start || options.role_override.is_some()
    });
    if !auto_start {
        return;
    }

    // Load `.net.ron` config asset if referenced by NetSession.
    let config_uuid = session.as_ref().and_then(|s| s.net_config);
    let mut resolved_config = NetConfigAsset::from_project_settings(options.settings);
    if let Some(uuid) = config_uuid {
        let handle = {
            let existing = world
                .resource::<NetRuntime>()
                .bound_config_asset
                .as_ref()
                .and_then(|(bound_id, h)| (*bound_id == uuid).then(|| h.clone()));
            if let Some(h) = existing {
                Some(h)
            } else {
                let loaded = world
                    .get_resource::<AssetServer>()
                    .map(|s| s.load::<NetConfigAsset>(format!("uuid://{uuid}.net.ron")));
                if let Some(ref h) = loaded {
                    world.resource_mut::<NetRuntime>().bound_config_asset =
                        Some((uuid, h.clone()));
                }
                loaded
            }
        };
        if let Some(handle) = handle {
            if let Some(loaded) = world
                .get_resource::<Assets<NetConfigAsset>>()
                .and_then(|assets| assets.get(&handle))
            {
                resolved_config = loaded.clone();
            } else if let Some(server) = world.get_resource::<AssetServer>()
                && !matches!(
                    server.load_state(handle.id()),
                    bevy_asset::LoadState::Failed(_)
                )
            {
                // Still loading from disk/pak; wait until next tick.
                return;
            }
        }
    }
    if let Some(cond) = options.conditioner_override {
        resolved_config.conditioner = cond;
    }

    let role = options.role_override.unwrap_or_else(|| {
        session
            .as_ref()
            .map_or(resolved_config.default_role, |s| s.role)
    });
    if role == NetRole::Offline {
        return;
    }

    let bind_addr = options
        .bind_override
        .clone()
        .or_else(|| {
            session
                .as_ref()
                .map(|s| s.bind_address.clone())
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_else(|| format!("127.0.0.1:{}", resolved_config.default_port));
    let connect_addr = options
        .connect_override
        .clone()
        .or_else(|| {
            session
                .as_ref()
                .map(|s| s.connect_address.clone())
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_else(|| format!("127.0.0.1:{}", resolved_config.default_port));
    let loopback_clients = options.pie_loopback_clients_override.unwrap_or_else(|| {
        session
            .as_ref()
            .map_or(resolved_config.pie_loopback_clients, |s| {
                s.pie_loopback_clients
            })
    });

    let mut runtime = world.resource_mut::<NetRuntime>();
    let result = if options.editor_mode
        && options.role_override.is_none()
        && options.bind_override.is_none()
        && role.is_authoritative()
        && loopback_clients > 0
    {
        runtime
            .start_pie_loopback(role, resolved_config, loopback_clients)
            .map(|()| "pie-loopback".to_owned())
    } else {
        match role {
            NetRole::Server => runtime
                .start_udp_server(false, &bind_addr, resolved_config)
                .map(|a| a.to_string()),
            NetRole::ListenServer => runtime
                .start_udp_server(true, &bind_addr, resolved_config)
                .map(|a| a.to_string()),
            NetRole::Client => runtime
                .start_udp_client(&connect_addr, resolved_config)
                .map(|a| a.to_string()),
            NetRole::Offline => Ok("offline".to_owned()),
        }
    };

    match result {
        Ok(addr) => {
            tracing::info!(role = %role, addr = %addr, "engine_net session started");
        }
        Err(err) => {
            tracing::error!(role = %role, error = %err, "failed to start engine_net session");
        }
    }
}

fn sync_replicated_entity_index(world: &mut World, runtime: &mut NetRuntime) {
    runtime.net_id_to_entity.clear();
    let mut unassigned: Vec<(Entity, Option<EntityGuid>)> = Vec::new();
    {
        let mut q = world.query::<(Entity, &Replicated, Option<&EntityGuid>)>();
        for (entity, rep, guid) in q.iter(world) {
            if rep.net_id == 0 {
                unassigned.push((entity, guid.copied()));
            } else {
                runtime.net_id_to_entity.insert(NetId(rep.net_id), entity);
            }
        }
    }

    for (entity, guid) in unassigned {
        let assigned = if let Some(g) = guid {
            NetId::from_entity_guid(g)
        } else if runtime.role.is_authoritative() {
            runtime.alloc_dynamic_net_id()
        } else {
            continue;
        };
        if let Some(mut rep) = world.get_mut::<Replicated>(entity) {
            rep.net_id = assigned.0;
        }
        runtime.net_id_to_entity.insert(assigned, entity);
    }

    // Ensure every PredictedController entity has a PredictedKinematics component initialized.
    let missing_kinematics: Vec<(Entity, Vec3)> = {
        let mut q = world.query_filtered::<(Entity, &Transform), (
            bevy_ecs::query::With<PredictedController>,
            Without<PredictedKinematics>,
        )>();
        let origin = world
            .get_resource::<WorldOrigin>()
            .map_or(DVec3::ZERO, |o| o.offset);
        q.iter(world)
            .map(|(e, t)| (e, (origin + t.translation.as_dvec3()).as_vec3()))
            .collect()
    };
    for (entity, world_pos) in missing_kinematics {
        if let Ok(mut e) = world.get_entity_mut(entity) {
            e.insert((
                PredictedKinematics {
                    position: world_pos,
                    velocity: Vec3::ZERO,
                    grounded: true,
                },
                PredictionSmoothing::default(),
            ));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn step_server_tick(
    world: &mut World,
    runtime: &mut NetRuntime,
    fixed_dt: f32,
    now_secs: f64,
    world_mode: WorldMode,
    world_origin: DVec3,
    local_input: PredictedInput,
    outbound_rpcs: Vec<OutboundRpc>,
    delivered_rpcs: &mut Vec<IncomingRpc>,
) {
    // 1. Poll incoming datagrams from transport.
    let incoming_datagrams = runtime
        .transport
        .as_mut()
        .and_then(|t| t.poll_recv(now_secs).ok())
        .unwrap_or_default();

    let mut inbound_messages: Vec<(TransportAddr, Vec<u8>)> = Vec::new();
    for (src, raw) in incoming_datagrams {
        if let Some(&client_id) = runtime.addr_to_client.get(&src) {
            if let Some(peer) = runtime.peers_by_id.get_mut(&client_id)
                && let Ok(ready) = peer.reliability.receive_datagram(&raw, now_secs)
            {
                peer.last_heard_secs = now_secs;
                for (_ch, bytes) in ready {
                    inbound_messages.push((src, bytes));
                }
            }
        } else {
            // Unregistered sender: try decoding handshake directly via a temporary reliability pass.
            let mut temp = PeerReliability::new(runtime.config.mtu_bytes, now_secs);
            if let Ok(ready) = temp.receive_datagram(&raw, now_secs) {
                for (_ch, bytes) in ready {
                    if let Ok(WireMessage::ConnectRequest {
                        client_nonce,
                        client_name,
                        config_hash,
                    }) = decode_wire_message(&bytes)
                    {
                        handle_server_connect_request(
                            world,
                            runtime,
                            src,
                            temp,
                            client_nonce,
                            client_name,
                            config_hash,
                            now_secs,
                        );
                        break;
                    }
                }
            }
        }
    }

    // 2. Process decoded wire messages from connected peers.
    for (src, bytes) in inbound_messages {
        let Some(&client_id) = runtime.addr_to_client.get(&src) else {
            continue;
        };
        let Ok(msg) = decode_wire_message(&bytes) else {
            continue;
        };
        match msg {
            WireMessage::ConnectRequest {
                client_nonce,
                client_name,
                config_hash,
            } => {
                let same_nonce = runtime
                    .peers_by_id
                    .get(&client_id)
                    .is_some_and(|p| p.client_nonce == client_nonce);
                if same_nonce {
                    // Re-send ConnectAccept if the client missed the original acceptance packet.
                    let accept = WireMessage::ConnectAccept {
                        assigned_client_id: client_id,
                        server_tick: runtime.tick,
                        tick_rate: runtime.config.tick_rate,
                        snapshot_rate: runtime.config.snapshot_rate,
                    };
                    send_to_peer(runtime, client_id, ChannelKind::Unreliable, &accept, now_secs);
                } else {
                    // Client restarted or timed out locally and reconnected from the same address.
                    disconnect_server_peer(world, runtime, client_id);
                    handle_server_connect_request(
                        world,
                        runtime,
                        src,
                        PeerReliability::new(runtime.config.mtu_bytes, now_secs),
                        client_nonce,
                        client_name,
                        config_hash,
                        now_secs,
                    );
                }
            }
            WireMessage::Disconnect { .. } => {
                disconnect_server_peer(world, runtime, client_id);
            }
            WireMessage::Heartbeat { client_time_ms, .. } => {
                let pong = WireMessage::Heartbeat {
                    client_time_ms,
                    server_time_ms: (now_secs * 1000.0) as u64,
                };
                send_to_peer(runtime, client_id, ChannelKind::Unreliable, &pong, now_secs);
            }
            WireMessage::ClientInputBatch {
                acked_snapshot_tick,
                inputs,
            } => {
                if let Some(peer) = runtime.peers_by_id.get_mut(&client_id)
                    && let Some(snap_tick) = acked_snapshot_tick
                {
                    peer.relevancy.acknowledge_snapshot(snap_tick);
                }
                runtime.server_inputs.ingest_batch(client_id, &inputs);
            }
            WireMessage::Rpc {
                rpc_id,
                name,
                target,
                entity_net_id,
                payload,
                ..
            } => {
                // Enforce client RPC routing and policy authority.
                if target != RpcTarget::Server {
                    runtime.rejected_rpcs += 1;
                    runtime.log_rpc(
                        "rejected",
                        &name,
                        Some(client_id),
                        entity_net_id,
                        "clients may only target Server".to_owned(),
                    );
                    continue;
                }
                let entity_owner = entity_net_id
                    .and_then(|id| runtime.net_id_to_entity.get(&id).copied())
                    .and_then(|e| world.get::<Replicated>(e))
                    .map(|r| r.owner);
                if let Err(reason) = runtime.rpc_policies.authorize_client_rpc(
                    client_id,
                    &name,
                    entity_owner,
                    now_secs,
                ) {
                    runtime.rejected_rpcs += 1;
                    runtime.log_rpc("rejected", &name, Some(client_id), entity_net_id, reason);
                    continue;
                }
                runtime.log_rpc(
                    "in",
                    &name,
                    Some(client_id),
                    entity_net_id,
                    format!("{} args", payload.len()),
                );
                delivered_rpcs.push(IncomingRpc {
                    rpc_id,
                    name,
                    sender: Some(client_id),
                    entity_net_id,
                    payload,
                    received_tick: runtime.tick,
                });
            }
            WireMessage::ConnectAccept { .. }
            | WireMessage::ConnectReject { .. }
            | WireMessage::WorldSnapshot { .. } => {}
        }
    }

    // 3. Evict timed-out peers & poll reliable retransmissions + heartbeats.
    let timeout = f64::from(runtime.config.peer_timeout_secs);
    let hb_interval = f64::from(runtime.config.heartbeat_interval_secs);
    let timed_out: Vec<ClientId> = runtime
        .peers_by_id
        .iter()
        .filter(|(_, p)| now_secs - p.last_heard_secs > timeout)
        .map(|(&id, _)| id)
        .collect();
    for cid in timed_out {
        tracing::info!(client = %cid, "peer timed out");
        disconnect_server_peer(world, runtime, cid);
    }

    let peer_ids: Vec<ClientId> = runtime.peers_by_id.keys().copied().collect();
    for cid in peer_ids {
        let mut out_dgrams = Vec::new();
        let mut peer_addr = None;
        if let Some(peer) = runtime.peers_by_id.get_mut(&cid) {
            peer_addr = Some(peer.addr);
            if let Ok(retransmits) = peer.reliability.poll_retransmissions(now_secs) {
                out_dgrams.extend(retransmits);
            }
            if now_secs - peer.last_heartbeat_secs >= hb_interval {
                peer.last_heartbeat_secs = now_secs;
                let hb = WireMessage::Heartbeat {
                    client_time_ms: 0,
                    server_time_ms: (now_secs * 1000.0) as u64,
                };
                if let Ok(encoded) = encode_wire_message(&hb)
                    && let Ok(d) = peer
                        .reliability
                        .send_message(ChannelKind::Unreliable, &encoded, now_secs)
                {
                    out_dgrams.extend(d);
                }
            }
        }
        if let (Some(addr), Some(transport)) = (peer_addr, runtime.transport.as_mut()) {
            for dgram in out_dgrams {
                let _ = transport.send_to(addr, &dgram, now_secs);
            }
        }
    }

    // 4. Advance authoritative PredictedController entities for ListenServer host and remote clients.
    simulate_authoritative_controllers(world, runtime, fixed_dt, world_origin, local_input);

    // 5. Dispatch outbound server RPCs.
    for rpc in outbound_rpcs {
        let rpc_id = runtime.alloc_rpc_id();
        let channel = runtime
            .rpc_policies
            .get(&rpc.name)
            .map_or(rpc.channel, |p| p.channel);
        let wire_msg = WireMessage::Rpc {
            rpc_id,
            name: rpc.name.clone(),
            target: rpc.target,
            sender: if runtime.role == NetRole::ListenServer && rpc.target == RpcTarget::Server {
                Some(LOCAL_HOST_CLIENT_ID)
            } else {
                None
            },
            entity_net_id: rpc.entity_net_id,
            payload: rpc.payload.clone(),
        };
        runtime.log_rpc(
            "out",
            &rpc.name,
            runtime.local_client_id,
            rpc.entity_net_id,
            format!("{:?} ({} args)", rpc.target, rpc.payload.len()),
        );
        match rpc.target {
            RpcTarget::Server => {
                delivered_rpcs.push(IncomingRpc {
                    rpc_id,
                    name: rpc.name,
                    sender: runtime.local_client_id,
                    entity_net_id: rpc.entity_net_id,
                    payload: rpc.payload,
                    received_tick: runtime.tick,
                });
            }
            RpcTarget::AllClients => {
                if runtime.role == NetRole::ListenServer {
                    delivered_rpcs.push(IncomingRpc {
                        rpc_id,
                        name: rpc.name.clone(),
                        sender: None,
                        entity_net_id: rpc.entity_net_id,
                        payload: rpc.payload.clone(),
                        received_tick: runtime.tick,
                    });
                }
                let targets: Vec<ClientId> = runtime.peers_by_id.keys().copied().collect();
                for cid in targets {
                    send_to_peer(runtime, cid, channel, &wire_msg, now_secs);
                }
            }
            RpcTarget::Client(cid) => {
                if cid == LOCAL_HOST_CLIENT_ID && runtime.role == NetRole::ListenServer {
                    delivered_rpcs.push(IncomingRpc {
                        rpc_id,
                        name: rpc.name,
                        sender: None,
                        entity_net_id: rpc.entity_net_id,
                        payload: rpc.payload,
                        received_tick: runtime.tick,
                    });
                } else {
                    send_to_peer(runtime, cid, channel, &wire_msg, now_secs);
                }
            }
            RpcTarget::AllExcept(excluded) => {
                if runtime.role == NetRole::ListenServer && excluded != LOCAL_HOST_CLIENT_ID {
                    delivered_rpcs.push(IncomingRpc {
                        rpc_id,
                        name: rpc.name.clone(),
                        sender: None,
                        entity_net_id: rpc.entity_net_id,
                        payload: rpc.payload.clone(),
                        received_tick: runtime.tick,
                    });
                }
                let targets: Vec<ClientId> = runtime
                    .peers_by_id
                    .keys()
                    .copied()
                    .filter(|&cid| cid != excluded)
                    .collect();
                for cid in targets {
                    send_to_peer(runtime, cid, channel, &wire_msg, now_secs);
                }
            }
        }
    }

    // 6. Capture and broadcast authoritative snapshots at `snapshot_rate`.
    let interval = runtime.config.snapshot_tick_interval();
    if runtime.tick.0.is_multiple_of(interval) {
        let frame = capture_world_snapshot(world, runtime.tick, now_secs, world_origin);
        let viewer_positions = collect_client_viewers(world, world_origin);
        let client_ids: Vec<ClientId> = runtime.peers_by_id.keys().copied().collect();

        for cid in client_ids {
            let (viewer_pos, viewer_scale) = viewer_positions
                .get(&cid)
                .copied()
                .unwrap_or((Vec3::ZERO, 1.0));
            let acked_input = runtime.server_inputs.last_processed_tick(cid);
            let msg = {
                let Some(peer) = runtime.peers_by_id.get_mut(&cid) else {
                    continue;
                };
                build_client_snapshot_message(
                    SnapshotViewContext {
                        client_id: cid,
                        viewer_pos,
                        viewer_scale,
                        mode: world_mode,
                        acked_input_tick: acked_input,
                    },
                    &frame,
                    &runtime.snapshot_ring,
                    &mut peer.relevancy,
                )
            };
            send_to_peer(runtime, cid, ChannelKind::Unreliable, &msg, now_secs);
            runtime.snapshots_processed += 1;
        }

        runtime.snapshot_ring.push(frame);
    }
}

#[allow(clippy::too_many_arguments)]
fn step_client_tick(
    world: &mut World,
    runtime: &mut NetRuntime,
    fixed_dt: f32,
    now_secs: f64,
    world_origin: DVec3,
    local_input: PredictedInput,
    outbound_rpcs: Vec<OutboundRpc>,
    delivered_rpcs: &mut Vec<IncomingRpc>,
) {
    let Some(server_addr) = runtime.server_addr else {
        return;
    };

    // 1. Poll incoming datagrams from server.
    let incoming_datagrams = runtime
        .transport
        .as_mut()
        .and_then(|t| t.poll_recv(now_secs).ok())
        .unwrap_or_default();

    let mut inbound_messages = Vec::new();
    for (src, raw) in incoming_datagrams {
        if src != server_addr {
            continue;
        }
        if let Some(rel) = runtime.client_reliability.as_mut()
            && let Ok(ready) = rel.receive_datagram(&raw, now_secs)
        {
            runtime.last_server_heard_secs = now_secs;
            for (_ch, bytes) in ready {
                inbound_messages.push(bytes);
            }
        }
    }

    // 2. Process incoming messages from server.
    for bytes in inbound_messages {
        let Ok(msg) = decode_wire_message(&bytes) else {
            continue;
        };
        match msg {
            WireMessage::ConnectAccept {
                assigned_client_id,
                server_tick,
                ..
            } => {
                if runtime.connected && runtime.local_client_id == Some(assigned_client_id) {
                    continue;
                }
                runtime.local_client_id = Some(assigned_client_id);
                runtime.connected = true;
                runtime.tick = server_tick;
                runtime.last_applied_snapshot_tick = None;
                runtime.has_clock_sync = false;
                runtime.last_server_heard_secs = now_secs;
                tracing::info!(
                    client = %assigned_client_id,
                    server_tick = server_tick.0,
                    "connected to authoritative server"
                );
            }
            WireMessage::ConnectReject { reason } => {
                tracing::warn!(reason = %reason, "server rejected connection");
                runtime.connected = false;
            }
            WireMessage::Disconnect { reason } => {
                tracing::info!(reason = %reason, "disconnected by server");
                runtime.connected = false;
                runtime.local_client_id = None;
                runtime.last_applied_snapshot_tick = None;
                runtime.has_clock_sync = false;
            }
            WireMessage::Heartbeat { .. } => {}
            WireMessage::WorldSnapshot {
                server_tick,
                baseline_tick,
                acked_input_tick,
                server_time_secs,
                spawns,
                updates,
                despawns,
            } => {
                if runtime
                    .last_applied_snapshot_tick
                    .is_some_and(|prev| !server_tick.is_newer_than(prev))
                {
                    continue;
                }
                runtime.last_applied_snapshot_tick = Some(server_tick);
                runtime.last_server_time_secs = server_time_secs;
                runtime.snapshots_processed += 1;

                let sample_offset = server_time_secs - now_secs;
                if !runtime.has_clock_sync {
                    runtime.client_clock_offset_secs = sample_offset;
                    runtime.has_clock_sync = true;
                } else {
                    runtime.client_clock_offset_secs =
                        0.9 * runtime.client_clock_offset_secs + 0.1 * sample_offset;
                }

                apply_client_snapshot(
                    world,
                    runtime,
                    server_tick,
                    baseline_tick,
                    acked_input_tick,
                    server_time_secs,
                    fixed_dt,
                    world_origin,
                    spawns,
                    updates,
                    despawns,
                );
            }
            WireMessage::Rpc {
                rpc_id,
                name,
                sender,
                entity_net_id,
                payload,
                ..
            } => {
                runtime.log_rpc(
                    "in",
                    &name,
                    sender,
                    entity_net_id,
                    format!("{} args", payload.len()),
                );
                delivered_rpcs.push(IncomingRpc {
                    rpc_id,
                    name,
                    sender,
                    entity_net_id,
                    payload,
                    received_tick: runtime.tick,
                });
            }
            WireMessage::ConnectRequest { .. } | WireMessage::ClientInputBatch { .. } => {}
        }
    }

    // 3. Poll reliable retransmissions.
    if let (Some(rel), Some(transport)) = (
        runtime.client_reliability.as_mut(),
        runtime.transport.as_mut(),
    ) && let Ok(retransmits) = rel.poll_retransmissions(now_secs)
    {
        for dgram in retransmits {
            let _ = transport.send_to(server_addr, &dgram, now_secs);
        }
    }

    // 3.5. Detect server inactivity timeout on connected clients and reset cleanly for reconnection.
    let timeout = f64::from(runtime.config.peer_timeout_secs);
    if runtime.connected && now_secs - runtime.last_server_heard_secs > timeout {
        tracing::warn!(timeout_secs = timeout, "server connection timed out");
        runtime.connected = false;
        runtime.local_client_id = None;
        runtime.last_applied_snapshot_tick = None;
        runtime.has_clock_sync = false;
        runtime.client_reliability = Some(PeerReliability::new(runtime.config.mtu_bytes, now_secs));
        runtime.client_nonce = alloc_client_nonce();
        runtime.prediction.clear();
        runtime.last_connect_attempt_secs = now_secs - 1.0;
    }

    // 4. Send handshake if not yet connected.
    if !runtime.connected {
        if now_secs - runtime.last_connect_attempt_secs >= 0.25 {
            runtime.last_connect_attempt_secs = now_secs;
            let req = WireMessage::ConnectRequest {
                client_nonce: runtime.client_nonce,
                client_name: "Bevy9 Client".to_owned(),
                config_hash: runtime.config.protocol_fingerprint(),
            };
            send_to_server(runtime, ChannelKind::Unreliable, &req, now_secs);
        }
        return;
    }

    // 5. Client-side prediction step + redundant input packet transmission.
    if let Some(local_cid) = runtime.local_client_id {
        runtime.prediction.local_input_tick = runtime.prediction.local_input_tick.wrapping_add(1);
        let input_tick = runtime.prediction.local_input_tick;
        let max_hist = usize::from(runtime.config.prediction.max_prediction_ticks);
        let redundancy = usize::from(runtime.config.prediction.input_redundancy);

        let mut redundant_inputs = vec![TimestampedInput {
            tick: input_tick,
            input: local_input.sanitized(),
        }];

        if runtime.config.prediction.enabled {
            let mut q = world.query::<(
                &Replicated,
                &PredictedController,
                &mut PredictedKinematics,
                &mut Transform,
                Option<&PredictionSmoothing>,
            )>();
            for (rep, controller, mut kinematics, mut tfm, smoothing) in q.iter_mut(world) {
                if !rep.owner.is_owned_by(local_cid) {
                    continue;
                }
                let sanitized = local_input.sanitized();
                simulate_predicted_step(&mut kinematics, controller, sanitized, fixed_dt);
                let offset = smoothing.map_or(Vec3::ZERO, |s| s.visual_offset);
                tfm.translation = (kinematics.position.as_dvec3() - world_origin).as_vec3() + offset;

                let hist = runtime
                    .prediction
                    .entities
                    .entry(NetId(rep.net_id))
                    .or_insert_with(|| EntityPredictionHistory::new(max_hist));
                hist.record(input_tick, sanitized, *kinematics);
                redundant_inputs = hist.recent_inputs(redundancy);
            }
        }

        let batch = WireMessage::ClientInputBatch {
            acked_snapshot_tick: runtime.last_applied_snapshot_tick,
            inputs: redundant_inputs,
        };
        send_to_server(runtime, ChannelKind::Unreliable, &batch, now_secs);
    }

    // 6. Send outbound client RPCs (strictly validating target == Server).
    for rpc in outbound_rpcs {
        if rpc.target != RpcTarget::Server {
            runtime.rejected_rpcs += 1;
            runtime.log_rpc(
                "rejected",
                &rpc.name,
                runtime.local_client_id,
                rpc.entity_net_id,
                "client cannot broadcast or address other clients directly".to_owned(),
            );
            continue;
        }
        let rpc_id = runtime.alloc_rpc_id();
        let channel = runtime
            .rpc_policies
            .get(&rpc.name)
            .map_or(rpc.channel, |p| p.channel);
        let msg = WireMessage::Rpc {
            rpc_id,
            name: rpc.name.clone(),
            target: RpcTarget::Server,
            sender: runtime.local_client_id,
            entity_net_id: rpc.entity_net_id,
            payload: rpc.payload.clone(),
        };
        runtime.log_rpc(
            "out",
            &rpc.name,
            runtime.local_client_id,
            rpc.entity_net_id,
            format!("Server ({} args)", rpc.payload.len()),
        );
        send_to_server(runtime, channel, &msg, now_secs);
    }

    // 7. Periodic client heartbeat keepalive.
    let hb_interval = f64::from(runtime.config.heartbeat_interval_secs);
    if now_secs - runtime.last_heartbeat_secs >= hb_interval {
        runtime.last_heartbeat_secs = now_secs;
        let hb = WireMessage::Heartbeat {
            client_time_ms: (now_secs * 1000.0) as u64,
            server_time_ms: 0,
        };
        send_to_server(runtime, ChannelKind::Unreliable, &hb, now_secs);
    }
}

fn mark_hierarchy_sublevel_member(world: &mut World, root: Entity) {
    let mut stack = vec![root];
    while let Some(entity) = stack.pop() {
        if let Some(children) = world.get::<Children>(entity) {
            stack.extend(children.iter());
        }
        if let Ok(mut e) = world.get_entity_mut(entity) {
            e.insert(SublevelMember);
        }
    }
}

fn try_spawn_prefab_by_uuid(world: &mut World, uuid: AssetUuid, translation: Vec3) -> Option<Entity> {
    let (abs_path, key) = {
        let registry = world.get_resource::<AssetRegistry>()?;
        let abs = registry.resolve_abs_path(uuid)?;
        let key = registry
            .shared()
            .resolve_path(uuid)
            .unwrap_or_else(|| uuid.to_string());
        (abs, key)
    };
    let (root, _guid) =
        spawn_prefab_from_file(world, &abs_path, &key, None, Some(translation)).ok()?;
    mark_hierarchy_sublevel_member(world, root);
    Some(root)
}

#[allow(clippy::too_many_arguments)]
fn handle_server_connect_request(
    world: &mut World,
    runtime: &mut NetRuntime,
    src: TransportAddr,
    mut reliability: PeerReliability,
    client_nonce: u64,
    client_name: String,
    config_hash: [u8; 8],
    now_secs: f64,
) {
    let expected_hash = runtime.config.protocol_fingerprint();
    let reject_reason = if config_hash != expected_hash {
        Some("incompatible network configuration hash".to_owned())
    } else if runtime.peers_by_id.len() >= usize::from(runtime.config.max_clients) {
        Some("server is full".to_owned())
    } else {
        None
    };

    if let Some(reason) = reject_reason {
        let reject = WireMessage::ConnectReject { reason };
        if let (Ok(encoded), Some(transport)) =
            (encode_wire_message(&reject), runtime.transport.as_mut())
            && let Ok(dgrams) =
                reliability.send_message(ChannelKind::Unreliable, &encoded, now_secs)
        {
            for dgram in dgrams {
                let _ = transport.send_to(src, &dgram, now_secs);
            }
        }
        return;
    }

    let client_id = ClientId(runtime.next_client_id);
    runtime.next_client_id += 1;
    let simulated = matches!(src, TransportAddr::Memory(_)) && !runtime.loopback_clients.is_empty();

    let spawned_player_entity = if let Some(player_prefab) = runtime.config.player_prefab
        && let Some(root) = try_spawn_prefab_by_uuid(world, player_prefab, Vec3::ZERO)
    {
        let dyn_id = runtime.alloc_dynamic_net_id();
        if let Some(mut rep) = world.get_mut::<Replicated>(root) {
            rep.net_id = dyn_id.0;
            rep.owner = NetOwner::Client(client_id.0);
            rep.prefab_uuid = Some(player_prefab);
        } else if let Ok(mut e) = world.get_entity_mut(root) {
            e.insert(Replicated {
                net_id: dyn_id.0,
                owner: NetOwner::Client(client_id.0),
                prefab_uuid: Some(player_prefab),
                ..Default::default()
            });
        }
        if let Ok(mut e) = world.get_entity_mut(root) {
            e.insert((NetRemoteProxy, SublevelMember));
        }
        runtime.net_id_to_entity.insert(dyn_id, root);
        Some(root)
    } else {
        None
    };

    runtime.addr_to_client.insert(src, client_id);
    runtime.peers_by_id.insert(
        client_id,
        ServerPeer {
            client_id,
            client_nonce,
            name: client_name,
            addr: src,
            simulated,
            reliability,
            relevancy: ClientRelevancyTracker::default(),
            last_heard_secs: now_secs,
            last_heartbeat_secs: now_secs,
            spawned_player_entity,
        },
    );

    let accept = WireMessage::ConnectAccept {
        assigned_client_id: client_id,
        server_tick: runtime.tick,
        tick_rate: runtime.config.tick_rate,
        snapshot_rate: runtime.config.snapshot_rate,
    };
    send_to_peer(runtime, client_id, ChannelKind::Unreliable, &accept, now_secs);
}

fn disconnect_server_peer(world: &mut World, runtime: &mut NetRuntime, client_id: ClientId) {
    if let Some(peer) = runtime.peers_by_id.remove(&client_id) {
        runtime.addr_to_client.remove(&peer.addr);
        if let Some(player_ent) = peer.spawned_player_entity
            && world.get_entity(player_ent).is_ok()
        {
            if let Some(rep) = world.get::<Replicated>(player_ent) {
                runtime.net_id_to_entity.remove(&NetId(rep.net_id));
            }
            world.despawn(player_ent);
        }
    }
    runtime.server_inputs.remove_client(client_id);
    runtime.rpc_policies.remove_client(client_id);
}

fn send_to_peer(
    runtime: &mut NetRuntime,
    client_id: ClientId,
    channel: ChannelKind,
    msg: &WireMessage,
    now_secs: f64,
) {
    let Ok(encoded) = encode_wire_message(msg) else {
        return;
    };
    let (addr, dgrams) = {
        let Some(peer) = runtime.peers_by_id.get_mut(&client_id) else {
            return;
        };
        let Ok(dgrams) = peer.reliability.send_message(channel, &encoded, now_secs) else {
            return;
        };
        (peer.addr, dgrams)
    };
    if let Some(transport) = runtime.transport.as_mut() {
        for dgram in dgrams {
            let _ = transport.send_to(addr, &dgram, now_secs);
        }
    }
}

fn send_to_server(
    runtime: &mut NetRuntime,
    channel: ChannelKind,
    msg: &WireMessage,
    now_secs: f64,
) {
    let (Some(addr), Some(rel), Some(transport)) = (
        runtime.server_addr,
        runtime.client_reliability.as_mut(),
        runtime.transport.as_mut(),
    ) else {
        return;
    };
    if let Ok(encoded) = encode_wire_message(msg)
        && let Ok(dgrams) = rel.send_message(channel, &encoded, now_secs)
    {
        for dgram in dgrams {
            let _ = transport.send_to(addr, &dgram, now_secs);
        }
    }
}

fn simulate_authoritative_controllers(
    world: &mut World,
    runtime: &mut NetRuntime,
    fixed_dt: f32,
    world_origin: DVec3,
    local_input: PredictedInput,
) {
    // Pop up to 4 buffered inputs per client per server tick to catch up after brief jitter
    // while preventing speedhack burst abuse.
    let client_ids: Vec<ClientId> = runtime.peers_by_id.keys().copied().collect();
    let mut inputs_by_client: BTreeMap<ClientId, Vec<TimestampedInput>> = BTreeMap::new();
    for cid in client_ids {
        let popped = runtime.server_inputs.pop_inputs_for_tick(cid, 4);
        if !popped.is_empty() {
            inputs_by_client.insert(cid, popped);
        }
    }

    let is_listen = runtime.role == NetRole::ListenServer;
    let mut q = world.query::<(
        &Replicated,
        &PredictedController,
        &mut PredictedKinematics,
        &mut Transform,
    )>();
    for (rep, controller, mut kinematics, mut tfm) in q.iter_mut(world) {
        match rep.owner {
            NetOwner::LocalHost if is_listen => {
                simulate_predicted_step(&mut kinematics, controller, local_input, fixed_dt);
                tfm.translation = (kinematics.position.as_dvec3() - world_origin).as_vec3();
            }
            NetOwner::Client(cid_raw) => {
                if let Some(batch) = inputs_by_client.get(&ClientId(cid_raw)) {
                    for item in batch {
                        simulate_predicted_step(&mut kinematics, controller, item.input, fixed_dt);
                    }
                    tfm.translation = (kinematics.position.as_dvec3() - world_origin).as_vec3();
                }
            }
            _ => {}
        }
    }
}

fn capture_world_snapshot(
    world: &mut World,
    tick: NetTick,
    server_time_secs: f64,
    world_origin: DVec3,
) -> WorldFrameSnapshot {
    let mut entities = BTreeMap::new();
    let mut q = world.query::<(
        &Replicated,
        Option<&EntityGuid>,
        Option<&Name>,
        Option<&Transform>,
        Option<&Visibility>,
        Option<&PredictedKinematics>,
        Option<&ReplicatedState>,
    )>();
    for (rep, guid, name, tfm, vis, kin, state) in q.iter(world) {
        if rep.net_id == 0 {
            continue;
        }
        let net_id = NetId(rep.net_id);
        let transform = tfm.map_or_else(WireTransform::default, |t| {
            let translation = (world_origin + t.translation.as_dvec3()).as_vec3();
            WireTransform {
                translation: if translation.is_finite() {
                    translation
                } else {
                    Vec3::ZERO
                },
                rotation: if t.rotation.is_finite() && t.rotation.length_squared() >= 1e-8 {
                    t.rotation.normalize()
                } else {
                    bevy_math::Quat::IDENTITY
                },
                scale: if t.scale.is_finite() { t.scale } else { Vec3::ONE },
            }
        });
        let visible = vis.is_none_or(|v| !matches!(v, Visibility::Hidden));
        entities.insert(
            net_id,
            EntitySnapshot {
                net_id,
                entity_guid: guid.copied(),
                prefab_uuid: rep.prefab_uuid,
                name: name.map_or_else(|| format!("NetEntity_{}", rep.net_id), |n| n.as_str().to_owned()),
                owner: rep.owner,
                transform,
                visible,
                kinematics: kin.copied(),
                state: state.map_or_else(BTreeMap::new, |s| s.values.clone()),
                priority: rep.priority,
                relevancy_radius: rep.relevancy_radius,
                replicate_transform: rep.replicate_transform,
                replicate_visibility: rep.replicate_visibility,
                replicate_state: rep.replicate_state,
            },
        );
    }
    WorldFrameSnapshot {
        tick,
        server_time_secs,
        entities,
    }
}

fn collect_client_viewers(world: &mut World, world_origin: DVec3) -> BTreeMap<ClientId, (Vec3, f32)> {
    let mut viewers = BTreeMap::new();
    let mut q = world.query::<(&Replicated, &Transform, Option<&NetworkView>)>();
    for (rep, tfm, view) in q.iter(world) {
        let client_id = match rep.owner {
            NetOwner::Client(id) => Some(ClientId(id)),
            NetOwner::LocalHost => Some(LOCAL_HOST_CLIENT_ID),
            NetOwner::Server => None,
        };
        let Some(cid) = client_id else {
            continue;
        };
        let world_pos = (world_origin + tfm.translation.as_dvec3()).as_vec3();
        let scale = view.map_or(1.0, |v| v.relevancy_scale);
        // Prefer an explicit NetworkView entity over a generic owned entity.
        if view.is_some() || !viewers.contains_key(&cid) {
            viewers.insert(cid, (world_pos, scale));
        }
    }
    viewers
}

#[allow(clippy::too_many_arguments)]
fn apply_client_snapshot(
    world: &mut World,
    runtime: &mut NetRuntime,
    server_tick: NetTick,
    baseline_tick: Option<NetTick>,
    acked_input_tick: Option<NetTick>,
    server_time_secs: f64,
    fixed_dt: f32,
    world_origin: DVec3,
    spawns: Vec<EntitySpawnRecord>,
    updates: Vec<EntityDeltaRecord>,
    mut despawns: Vec<NetId>,
) {
    let local_cid = runtime.local_client_id;
    let prediction_enabled = runtime.config.prediction.enabled;
    let mut touched_ids = std::collections::HashSet::with_capacity(
        spawns.len() + updates.len() + despawns.len(),
    );

    // 1. Process spawns (bind existing scene EntityGuid/NetId, hydrate prefab, or spawn NetRemoteProxy).
    for spawn in spawns {
        touched_ids.insert(spawn.net_id);
        let existing = runtime
            .net_id_to_entity
            .get(&spawn.net_id)
            .copied()
            .filter(|&e| world.get_entity(e).is_ok())
            .or_else(|| {
                spawn.entity_guid.and_then(|g| {
                    world
                        .get_resource::<EntityGuidMap>()
                        .and_then(|m| m.get_entity(g))
                })
            });

        let local_tfm = Transform {
            translation: (spawn.transform.translation.as_dvec3() - world_origin).as_vec3(),
            rotation: spawn.transform.rotation,
            scale: spawn.transform.scale,
        };
        let visibility = if spawn.visible {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };

        let (entity, is_new_entity) = if let Some(entity) = existing {
            if let Some(mut rep) = world.get_mut::<Replicated>(entity) {
                rep.net_id = spawn.net_id.0;
                rep.owner = spawn.owner;
            }
            (entity, false)
        } else if let Some(prefab_uuid) = spawn.prefab_uuid
            && let Some(root) = try_spawn_prefab_by_uuid(world, prefab_uuid, local_tfm.translation)
        {
            if let Some(mut rep) = world.get_mut::<Replicated>(root) {
                rep.net_id = spawn.net_id.0;
                rep.owner = spawn.owner;
                rep.prefab_uuid = Some(prefab_uuid);
            } else if let Ok(mut e) = world.get_entity_mut(root) {
                e.insert(Replicated {
                    net_id: spawn.net_id.0,
                    owner: spawn.owner,
                    prefab_uuid: Some(prefab_uuid),
                    ..Default::default()
                });
            }
            if let Ok(mut e) = world.get_entity_mut(root) {
                e.insert((
                    SublevelMember,
                    NetRemoteProxy,
                    local_tfm,
                    visibility,
                    ReplicatedState {
                        values: spawn.state.clone(),
                    },
                ));
                if let Some(kin) = spawn.kinematics {
                    e.insert(kin);
                }
            }
            (root, true)
        } else {
            let mut entity_cmd = world.spawn((
                SceneEntity,
                SublevelMember,
                NetRemoteProxy,
                Name::new(spawn.name.clone()),
                local_tfm,
                visibility,
                Replicated {
                    net_id: spawn.net_id.0,
                    owner: spawn.owner,
                    prefab_uuid: spawn.prefab_uuid,
                    ..Default::default()
                },
                ReplicatedState {
                    values: spawn.state.clone(),
                },
            ));
            if let Some(kin) = spawn.kinematics {
                entity_cmd.insert(kin);
            }
            (entity_cmd.id(), true)
        };

        runtime.net_id_to_entity.insert(spawn.net_id, entity);

        let is_local_predicted = is_entity_locally_predicted(
            spawn.owner,
            local_cid,
            world.get::<PredictedController>(entity).is_some(),
            prediction_enabled,
        );

        if is_local_predicted {
            if let Some(mut vis) = world.get_mut::<Visibility>(entity) {
                *vis = visibility;
            }
            if let Some(mut rs) = world.get_mut::<ReplicatedState>(entity) {
                rs.values = spawn.state;
            } else if !spawn.state.is_empty()
                && let Ok(mut e) = world.get_entity_mut(entity)
            {
                e.insert(ReplicatedState { values: spawn.state });
            }
            if let (Some(auth_kin), Some(acked_tick)) = (spawn.kinematics, acked_input_tick) {
                reconcile_client_entity(
                    world,
                    runtime,
                    entity,
                    spawn.net_id,
                    acked_tick,
                    auth_kin,
                    fixed_dt,
                    world_origin,
                );
            } else if let Some(auth_kin) = spawn.kinematics
                && runtime
                    .prediction
                    .entities
                    .get(&spawn.net_id)
                    .is_none_or(EntityPredictionHistory::is_empty)
            {
                if let Some(mut k) = world.get_mut::<PredictedKinematics>(entity) {
                    *k = auth_kin;
                } else if let Ok(mut e) = world.get_entity_mut(entity) {
                    e.insert(auth_kin);
                }
                if let Some(mut tfm) = world.get_mut::<Transform>(entity) {
                    tfm.translation = (auth_kin.position.as_dvec3() - world_origin).as_vec3();
                    tfm.rotation = spawn.transform.rotation;
                    tfm.scale = spawn.transform.scale;
                }
            }
        } else {
            let had_interp_buffer = world.get::<SnapshotInterpolationBuffer>(entity).is_some();
            if !had_interp_buffer && let Ok(mut e) = world.get_entity_mut(entity) {
                e.insert(SnapshotInterpolationBuffer::default());
            }
            if let Some(mut buf) = world.get_mut::<SnapshotInterpolationBuffer>(entity) {
                buf.push(InterpolatedSample {
                    server_time_secs,
                    tick: server_tick,
                    transform: spawn.transform,
                    visible: spawn.visible,
                    state: spawn.state.clone(),
                });
            }
            // Snap immediately on initial spawn or relevancy re-entry; preserve smooth interpolation
            // if an already-active entity was resent inside a full-baseline recovery snapshot.
            if is_new_entity || !had_interp_buffer {
                if let Some(mut tfm) = world.get_mut::<Transform>(entity) {
                    tfm.translation = local_tfm.translation;
                    tfm.rotation = local_tfm.rotation;
                    tfm.scale = local_tfm.scale;
                }
                if let Some(mut vis) = world.get_mut::<Visibility>(entity) {
                    *vis = visibility;
                }
            }
            if let Some(mut rs) = world.get_mut::<ReplicatedState>(entity) {
                rs.values = spawn.state;
            } else if !spawn.state.is_empty()
                && let Ok(mut e) = world.get_entity_mut(entity)
            {
                e.insert(ReplicatedState { values: spawn.state });
            }
        }
    }

    // 2. Process delta updates.
    for delta in updates {
        touched_ids.insert(delta.net_id);
        let Some(&entity) = runtime.net_id_to_entity.get(&delta.net_id) else {
            continue;
        };
        if world.get_entity(entity).is_err() {
            runtime.net_id_to_entity.remove(&delta.net_id);
            continue;
        }
        if (delta.mask & DELTA_OWNER) != 0
            && let Some(owner) = delta.owner
            && let Some(mut rep) = world.get_mut::<Replicated>(entity)
        {
            rep.owner = owner;
        }

        let owner = world
            .get::<Replicated>(entity)
            .map_or(NetOwner::Server, |r| r.owner);
        let is_local_predicted = is_entity_locally_predicted(
            owner,
            local_cid,
            world.get::<PredictedController>(entity).is_some(),
            prediction_enabled,
        );

        if is_local_predicted {
            if (delta.mask & DELTA_KINEMATICS) != 0
                && let (Some(auth_kin), Some(acked_tick)) = (delta.kinematics, acked_input_tick)
            {
                reconcile_client_entity(
                    world,
                    runtime,
                    entity,
                    delta.net_id,
                    acked_tick,
                    auth_kin,
                    fixed_dt,
                    world_origin,
                );
            }
            if (delta.mask & DELTA_TRANSFORM) != 0
                && let Some(wire_tfm) = delta.transform
                && let Some(mut tfm) = world.get_mut::<Transform>(entity)
            {
                tfm.rotation = wire_tfm.rotation;
                tfm.scale = wire_tfm.scale;
            }
            if (delta.mask & DELTA_VISIBILITY) != 0
                && let Some(visible) = delta.visible
                && let Some(mut vis) = world.get_mut::<Visibility>(entity)
            {
                *vis = if visible {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                };
            }
            if (delta.mask & DELTA_STATE) != 0 {
                apply_state_delta(world, entity, &delta.state_upserts, &delta.state_removals);
            }
            continue;
        }

        // Compose new sample from previous latest sample + delta fields.
        let prev_sample = world
            .get::<SnapshotInterpolationBuffer>(entity)
            .and_then(SnapshotInterpolationBuffer::latest)
            .cloned()
            .unwrap_or_else(|| {
                let current_tfm = world.get::<Transform>(entity).copied().unwrap_or_default();
                let current_vis = world
                    .get::<Visibility>(entity)
                    .is_none_or(|v| !matches!(v, Visibility::Hidden));
                let current_state = world
                    .get::<ReplicatedState>(entity)
                    .map_or_else(BTreeMap::new, |s| s.values.clone());
                InterpolatedSample {
                    server_time_secs,
                    tick: server_tick,
                    transform: WireTransform {
                        translation: (world_origin + current_tfm.translation.as_dvec3()).as_vec3(),
                        rotation: current_tfm.rotation,
                        scale: current_tfm.scale,
                    },
                    visible: current_vis,
                    state: current_state,
                }
            });

        let mut next_state = prev_sample.state;
        if (delta.mask & DELTA_STATE) != 0 {
            for k in &delta.state_removals {
                next_state.remove(k);
            }
            for (k, v) in &delta.state_upserts {
                next_state.insert(k.clone(), v.clone());
            }
            apply_state_delta(world, entity, &delta.state_upserts, &delta.state_removals);
        }

        let next_sample = InterpolatedSample {
            server_time_secs,
            tick: server_tick,
            transform: if (delta.mask & DELTA_TRANSFORM) != 0 {
                delta.transform.unwrap_or(prev_sample.transform)
            } else {
                prev_sample.transform
            },
            visible: if (delta.mask & DELTA_VISIBILITY) != 0 {
                delta.visible.unwrap_or(prev_sample.visible)
            } else {
                prev_sample.visible
            },
            state: next_state,
        };

        if world.get::<SnapshotInterpolationBuffer>(entity).is_none()
            && let Ok(mut e) = world.get_entity_mut(entity)
        {
            e.insert(SnapshotInterpolationBuffer::default());
        }
        if let Some(mut buf) = world.get_mut::<SnapshotInterpolationBuffer>(entity) {
            buf.push(next_sample);
        }
    }

    // 2.5. On a full-baseline snapshot (`baseline_tick == None`), any previously tracked entity
    //      omitted from `spawns` is no longer relevant or has been destroyed on the server.
    if baseline_tick.is_none() {
        for &tracked_id in runtime.net_id_to_entity.keys() {
            if !touched_ids.contains(&tracked_id) {
                despawns.push(tracked_id);
            }
        }
    }

    // 3. Process despawns (despawn remote dynamic proxies, hide & drop interpolation buffer on scene entities).
    for id in despawns {
        touched_ids.insert(id);
        runtime.prediction.entities.remove(&id);
        let Some(&entity) = runtime.net_id_to_entity.get(&id) else {
            continue;
        };
        if world.get_entity(entity).is_err() {
            runtime.net_id_to_entity.remove(&id);
            continue;
        }
        if world.get::<NetRemoteProxy>(entity).is_some() {
            world.despawn(entity);
            runtime.net_id_to_entity.remove(&id);
        } else {
            if let Some(mut vis) = world.get_mut::<Visibility>(entity) {
                *vis = Visibility::Hidden;
            }
            if let Ok(mut e) = world.get_entity_mut(entity) {
                e.remove::<SnapshotInterpolationBuffer>();
            }
        }
    }

    // 4. Confirm stationary remote entities omitted by delta compression at `server_time_secs`
    //    so interpolation never extrapolates stale velocity after an entity stops moving.
    let stationary_entities: Vec<Entity> = runtime
        .net_id_to_entity
        .iter()
        .filter(|(id, _)| !touched_ids.contains(id))
        .map(|(_, &e)| e)
        .collect();
    for entity in stationary_entities {
        if let Some(mut buf) = world.get_mut::<SnapshotInterpolationBuffer>(entity)
            && let Some(latest) = buf.latest().cloned()
            && server_time_secs > latest.server_time_secs
        {
            buf.push(InterpolatedSample {
                server_time_secs,
                tick: server_tick,
                transform: latest.transform,
                visible: latest.visible,
                state: latest.state,
            });
        }
    }
}

fn apply_state_delta(
    world: &mut World,
    entity: Entity,
    upserts: &BTreeMap<String, NetValue>,
    removals: &[String],
) {
    if world.get::<ReplicatedState>(entity).is_none()
        && !upserts.is_empty()
        && let Ok(mut e) = world.get_entity_mut(entity)
    {
        e.insert(ReplicatedState::default());
    }
    if let Some(mut rs) = world.get_mut::<ReplicatedState>(entity) {
        for k in removals {
            rs.values.remove(k);
        }
        for (k, v) in upserts {
            rs.values.insert(k.clone(), v.clone());
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn reconcile_client_entity(
    world: &mut World,
    runtime: &mut NetRuntime,
    entity: Entity,
    net_id: NetId,
    acked_tick: NetTick,
    auth_kinematics: PredictedKinematics,
    fixed_dt: f32,
    world_origin: DVec3,
) {
    let Some(controller) = world.get::<PredictedController>(entity).copied() else {
        return;
    };
    let mut kinematics = world
        .get::<PredictedKinematics>(entity)
        .copied()
        .unwrap_or(auth_kinematics);

    let max_hist = usize::from(runtime.config.prediction.max_prediction_ticks);
    let hist = runtime
        .prediction
        .entities
        .entry(net_id)
        .or_insert_with(|| EntityPredictionHistory::new(max_hist));

    let result = hist.reconcile(
        acked_tick,
        auth_kinematics,
        &mut kinematics,
        &controller,
        fixed_dt,
    );

    if let Some(mut k) = world.get_mut::<PredictedKinematics>(entity) {
        *k = kinematics;
    }

    if result.corrected {
        runtime.prediction.reconciliation_count += 1;
        runtime.prediction.last_reconciliation_error = result.position_error;
        if result.position_error > runtime.prediction.max_reconciliation_error {
            runtime.prediction.max_reconciliation_error = result.position_error;
        }
        if world.get::<PredictionSmoothing>(entity).is_none()
            && let Ok(mut e) = world.get_entity_mut(entity)
        {
            e.insert(PredictionSmoothing::default());
        }
        if let Some(mut smooth) = world.get_mut::<PredictionSmoothing>(entity) {
            if controller.smoothing_rate > 0.0 {
                smooth.visual_offset += result.visual_delta;
            } else {
                smooth.visual_offset = Vec3::ZERO;
            }
            smooth.last_correction = result.visual_delta;
        }
        let offset = world
            .get::<PredictionSmoothing>(entity)
            .map_or(Vec3::ZERO, |s| s.visual_offset);
        if let Some(mut tfm) = world.get_mut::<Transform>(entity) {
            tfm.translation = (kinematics.position.as_dvec3() - world_origin).as_vec3() + offset;
        }
    }
}
