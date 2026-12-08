//! Remote Procedure Calls (RPCs), authority validation, rate-limiting, and ECS/Rhai dispatch queues.

use std::collections::{BTreeMap, HashMap, VecDeque};

use bevy_ecs::{event::Event, resource::Resource};
use bevy_reflect::{std_traits::ReflectDefault, Reflect};
use serde::{Deserialize, Serialize};

use crate::{
    config::{RpcAuthority, RpcPolicyEntry},
    types::{ChannelKind, ClientId, NetId, NetOwner, NetTick, NetValue},
};

/// Routing destination of an RPC invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Reflect, Serialize, Deserialize)]
#[reflect(Default, Clone, PartialEq)]
#[serde(tag = "kind", content = "client_id", rename_all = "snake_case")]
pub enum RpcTarget {
    /// Send from a client (or listen host) to the authoritative server.
    #[default]
    Server,
    /// Broadcast from the server to all connected clients (and local listen host).
    AllClients,
    /// Send from the server to one specific connected client.
    Client(ClientId),
    /// Broadcast from the server to every connected client except the specified client.
    AllExcept(ClientId),
}

/// Outbound RPC request queued by game systems, Rhai scripts, or editor BRP tools.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutboundRpc {
    /// Registered RPC name.
    pub name: String,
    /// Routing destination.
    pub target: RpcTarget,
    /// Optional target entity [`NetId`] (used for `OwnerOnly` authority checks and entity dispatch).
    pub entity_net_id: Option<NetId>,
    /// Delivery channel (`ReliableOrdered` by default).
    pub channel: ChannelKind,
    /// Ordered typed arguments.
    pub payload: Vec<NetValue>,
}

/// Queue of outbound RPCs drained each network tick by [`crate::session::NetRuntime`].
#[derive(Resource, Debug, Default)]
pub struct OutboundRpcQueue {
    /// Pending outbound RPC invocations.
    pub pending: VecDeque<OutboundRpc>,
}

impl OutboundRpcQueue {
    /// Enqueues an RPC to be sent on the next network tick.
    pub fn send(&mut self, rpc: OutboundRpc) {
        self.pending.push_back(rpc);
    }

    /// Drains all queued outbound RPCs.
    pub fn drain_all(&mut self) -> Vec<OutboundRpc> {
        self.pending.drain(..).collect()
    }
}

/// Delivered RPC received from a peer (or dispatched locally on `ListenServer`), emitted as an
/// ECS [`Event`] observer trigger and buffered in [`IncomingRpcInbox`].
#[derive(Event, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IncomingRpc {
    /// Correlation ID assigned by sender.
    pub rpc_id: u32,
    /// RPC method name.
    pub name: String,
    /// Originating client ID (`None` when sent by the authoritative server).
    pub sender: Option<ClientId>,
    /// Optional target replicated entity [`NetId`].
    pub entity_net_id: Option<NetId>,
    /// Ordered typed arguments.
    pub payload: Vec<NetValue>,
    /// Local network tick when this RPC was delivered.
    pub received_tick: NetTick,
}

/// Resource inbox buffering recently delivered [`IncomingRpc`]s for systems and Rhai scripts.
#[derive(Resource, Debug, Default)]
pub struct IncomingRpcInbox {
    /// Unconsumed RPCs available for gameplay systems / Rhai polling.
    pub messages: VecDeque<IncomingRpc>,
}

impl IncomingRpcInbox {
    const MAX_BUFFERED: usize = 256;

    /// Appends a delivered RPC, dropping the oldest if overflowing.
    pub fn push(&mut self, rpc: IncomingRpc) {
        if self.messages.len() >= Self::MAX_BUFFERED {
            self.messages.pop_front();
        }
        self.messages.push_back(rpc);
    }

    /// Drains all unread incoming RPCs.
    pub fn drain_all(&mut self) -> Vec<IncomingRpc> {
        self.messages.drain(..).collect()
    }
}

/// Summary record displayed in the editor Network Debugger RPC log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcLogEntry {
    /// Network tick when the RPC was sent, delivered, or rejected.
    pub tick: u32,
    /// Direction (`"in"`, `"out"`, or `"rejected"`).
    pub direction: String,
    /// RPC name.
    pub name: String,
    /// Sender client ID, if applicable.
    pub sender: Option<u64>,
    /// Optional target entity `NetId`.
    pub entity_net_id: Option<u64>,
    /// Human-readable payload summary or rejection reason.
    pub summary: String,
}

/// Authority and per-client rate-limit enforcement table loaded from `.net.ron`.
#[derive(Debug, Default)]
pub struct RpcPolicyRegistry {
    policies: BTreeMap<String, RpcPolicyEntry>,
    rate_windows: HashMap<(ClientId, String), (f64, u16)>,
}

impl RpcPolicyRegistry {
    /// Builds a policy registry from `.net.ron` policy entries.
    #[must_use]
    pub fn from_entries(entries: &[RpcPolicyEntry]) -> Self {
        let mut policies = BTreeMap::new();
        for entry in entries {
            policies.insert(entry.name.clone(), entry.clone());
        }
        Self {
            policies,
            rate_windows: HashMap::new(),
        }
    }

    /// Registers or replaces an RPC policy at runtime.
    pub fn register(&mut self, entry: RpcPolicyEntry) {
        self.policies.insert(entry.name.clone(), entry);
    }

    /// Looks up the policy for `name`, if explicitly configured.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&RpcPolicyEntry> {
        self.policies.get(name)
    }

    /// Validates whether `sender` (a remote client) is authorized to invoke `name` on an entity
    /// with `entity_owner` at timestamp `now_secs`.
    pub fn authorize_client_rpc(
        &mut self,
        sender: ClientId,
        name: &str,
        entity_owner: Option<NetOwner>,
        now_secs: f64,
    ) -> Result<(), String> {
        let Some(policy) = self.policies.get(name) else {
            // Unlisted RPCs default to `AnyClient` so rapid prototyping in Rhai works,
            // while explicit `ServerOnly` / `OwnerOnly` entries are strictly enforced.
            return Ok(());
        };

        match policy.authority {
            RpcAuthority::ServerOnly => {
                return Err(format!(
                    "RPC '{name}' is server_only and cannot be invoked by {sender}"
                ));
            }
            RpcAuthority::OwnerOnly => {
                let authorized = entity_owner.is_some_and(|owner| owner.is_owned_by(sender));
                if !authorized {
                    return Err(format!(
                        "RPC '{name}' requires entity ownership (caller {sender} does not own target)"
                    ));
                }
            }
            RpcAuthority::AnyClient => {}
        }

        if policy.max_per_second > 0 {
            let key = (sender, name.to_owned());
            let entry = self.rate_windows.entry(key).or_insert((now_secs, 0));
            if now_secs - entry.0 >= 1.0 {
                *entry = (now_secs, 0);
            }
            if entry.1 >= policy.max_per_second {
                return Err(format!(
                    "RPC '{name}' rate limit exceeded for {sender} (max {}/s)",
                    policy.max_per_second
                ));
            }
            entry.1 += 1;
        }

        Ok(())
    }

    /// Removes rate-limit tracking for a disconnected client.
    pub fn remove_client(&mut self, client_id: ClientId) {
        self.rate_windows.retain(|(cid, _), _| *cid != client_id);
    }
}
