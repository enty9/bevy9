//! Stage 10.4 client/server network replication, delta snapshots, RPCs, and client-side prediction.
//!
//! Provides:
//! - Isolated [`EngineNetPlugin`] gated by `[networking]` in `project.toml` ([`NetOptions`])
//! - Versioned `.net.ron` profile assets ([`NetConfigAsset`]) with `.b9meta`/UUID support
//! - Pluggable datagram transport ([`UdpNetTransport`], [`MemoryNetTransport`]) and deterministic
//!   [`ConditionedTransport`] (latency, jitter, reordering, packet loss, duplication)
//! - Reliability layer with 32-bit selective ACKs, RFC-6298 RTT/RTO, MTU fragmentation, and
//!   ordered/unordered reliable + unreliable channels
//! - Authoritative snapshot capture, baseline delta compression, spatial interest management,
//!   and smooth remote entity [`SnapshotInterpolationBuffer`]
//! - Authority-validated [`OutboundRpc`] / [`IncomingRpc`] system with rate-limiting
//! - Deterministic [`PredictedController`] client-side prediction and server reconciliation

pub mod components;
pub mod config;
pub mod gizmos;
pub mod prediction;
pub mod reliability;
pub mod rpc;
pub mod session;
pub mod snapshot;
pub mod transport;
pub mod types;
pub mod wire;

/// Commonly used networking types, components, resources, and helpers.
pub mod prelude {
    pub use crate::{
        components::{
            NetRemoteProxy, NetSession, NetworkView, PredictedController, PredictionSmoothing,
            Replicated, ReplicatedState,
        },
        config::{
            deserialize_net_config_ron, load_net_config_from_file, normalize_net_config_path,
            serialize_net_config_ron, ConditionerConfig, NetConfigAsset, NetConfigLoader,
            PredictionConfig, RpcAuthority, RpcPolicyEntry, CURRENT_NET_CONFIG_VERSION,
        },
        gizmos::NetDebugOptions,
        prediction::{
            simulate_predicted_step, LocalPredictedInput, PredictedInput, PredictedKinematics,
            ReconciliationResult,
        },
        reliability::PeerLinkMetrics,
        rpc::{
            IncomingRpc, IncomingRpcInbox, OutboundRpc, OutboundRpcQueue, RpcLogEntry,
            RpcPolicyRegistry, RpcTarget,
        },
        session::{
            reset_net_runtime_state, step_net_runtime_world, NetOptions, NetRuntime,
            NetTelemetrySnapshot, PeerTelemetry,
        },
        snapshot::{InterpolatedSample, SnapshotInterpolationBuffer},
        transport::{
            ConditionedTransport, MemoryNetHub, MemoryNetTransport, NetTransport, TransportAddr,
            UdpNetTransport,
        },
        types::{
            ChannelKind, ClientId, NetError, NetId, NetOwner, NetRole, NetTick, NetValue,
            LOCAL_HOST_CLIENT_ID,
        },
        EngineNetPlugin, NetFixedSystems, NetUpdateSystems,
    };
}

use bevy_app::{App, FixedUpdate, Plugin, Update};
use bevy_asset::{AssetApp, AssetServer};
use bevy_ecs::{
    observer::On,
    schedule::{common_conditions::resource_exists, IntoScheduleConfigs, SystemSet},
    system::Commands,
};
use bevy_gizmos::{config::GizmoConfigStore, gizmos::GizmoStorage};
use engine_core::schedule::{EngineFixedSet, EngineSet};
use engine_scene::{serialization::SceneCleared, SceneSerializationFilter};

pub use prelude::*;

/// Fixed-timestep networking systems (gated by Play/Pause/Step in Editor PIE).
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NetFixedSystems;

/// Variable-timestep networking systems (remote snapshot interpolation and visual smoothing).
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NetUpdateSystems;

/// Bevy plugin registering `engine_net` reflected components, `.net.ron` loader, runtime
/// replication/prediction/RPC systems, and editor debug gizmos.
#[derive(Debug, Default, Clone, Copy)]
pub struct EngineNetPlugin;

impl Plugin for EngineNetPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<NetRole>()
            .register_type::<ClientId>()
            .register_type::<NetId>()
            .register_type::<NetTick>()
            .register_type::<NetOwner>()
            .register_type::<ChannelKind>()
            .register_type::<NetValue>()
            .register_type::<RpcAuthority>()
            .register_type::<RpcPolicyEntry>()
            .register_type::<RpcTarget>()
            .register_type::<ConditionerConfig>()
            .register_type::<PredictionConfig>()
            .register_type::<PredictedInput>()
            .register_type::<PredictedKinematics>()
            .register_type::<NetSession>()
            .register_type::<Replicated>()
            .register_type::<ReplicatedState>()
            .register_type::<PredictedController>()
            .register_type::<NetworkView>();

        {
            let mut filter = app
                .world_mut()
                .get_resource_or_init::<SceneSerializationFilter>();
            filter.allow::<NetSession>();
            filter.allow::<Replicated>();
            filter.allow::<ReplicatedState>();
            filter.allow::<PredictedController>();
            filter.allow::<NetworkView>();
        }

        if !app.world().contains_resource::<NetOptions>() {
            app.init_resource::<NetOptions>();
        }
        app.init_resource::<NetRuntime>()
            .init_resource::<NetDebugOptions>()
            .init_resource::<LocalPredictedInput>()
            .init_resource::<OutboundRpcQueue>()
            .init_resource::<IncomingRpcInbox>();

        if app.world().contains_resource::<AssetServer>() {
            app.init_asset::<NetConfigAsset>()
                .init_asset_loader::<NetConfigLoader>();
        }

        app.add_observer(|_: On<SceneCleared>, mut commands: Commands| {
            commands.queue(reset_net_runtime_state);
        });

        app.add_systems(
            FixedUpdate,
            session::net_fixed_tick_system
                .in_set(NetFixedSystems)
                .in_set(EngineFixedSet::Gameplay),
        )
        .add_systems(
            Update,
            session::net_update_interpolation_system
                .in_set(NetUpdateSystems)
                .in_set(EngineSet::Gameplay),
        );

        if app.world().contains_resource::<GizmoConfigStore>() {
            app.add_systems(
                Update,
                gizmos::draw_net_gizmos
                    .run_if(resource_exists::<GizmoStorage<bevy_gizmos::config::DefaultGizmoConfigGroup, ()>>)
                    .in_set(EngineSet::EditorSync),
            );
        }
    }
}
