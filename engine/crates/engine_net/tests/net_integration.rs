//! Comprehensive integration tests for Stage 10.4 `engine_net`.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use bevy_app::App;
use bevy_camera::visibility::Visibility;
use bevy_ecs::{name::Name, observer::On};
use bevy_math::{DVec3, Quat, Vec2, Vec3};
use bevy_transform::components::Transform;
use engine_core::{EngineCorePlugin, EntityGuid, WorldMode};
use engine_net::{
    components::{
        NetRemoteProxy, NetSession, NetworkView, PredictedController, PredictionSmoothing,
        Replicated, ReplicatedState,
    },
    config::{
        deserialize_net_config_ron, normalize_net_config_path, serialize_net_config_ron,
        ConditionerConfig, NetConfigAsset, PredictionConfig, RpcAuthority, RpcPolicyEntry,
    },
    prediction::{
        simulate_predicted_step, LocalPredictedInput, PredictedInput, PredictedKinematics,
    },
    reliability::{seq_gt, PeerReliability},
    rpc::{IncomingRpc, IncomingRpcInbox, OutboundRpc, OutboundRpcQueue, RpcTarget},
    session::{reset_net_runtime_state, step_net_runtime_world, NetOptions, NetRuntime},
    snapshot::{InterpolatedSample, SnapshotInterpolationBuffer},
    transport::{ConditionedTransport, MemoryNetHub, NetTransport},
    types::{ChannelKind, ClientId, NetId, NetOwner, NetRole, NetTick, NetValue, LOCAL_HOST_CLIENT_ID},
    wire::{
        decode_datagram, decode_wire_message, encode_datagram, encode_wire_message,
        split_fragments, FragmentReassembler, PacketHeader, WireMessage, WireTransform,
        NET_PROTOCOL_VERSION,
    },
    EngineNetPlugin,
};
use engine_project_settings::NetworkSettings;
use engine_scene::{serialization::SublevelMember, EngineScenePlugin, SceneEntity};
use engine_world::WorldOrigin;

fn build_net_app(mode: WorldMode) -> App {
    let mut app = App::new();
    app.insert_resource(mode)
        .insert_resource(WorldOrigin::default())
        .insert_resource(NetOptions::from_settings(
            NetworkSettings {
                enabled: true,
                ..Default::default()
            },
            true,
            false,
        ))
        .add_plugins((EngineCorePlugin, EngineScenePlugin, EngineNetPlugin));
    app
}

fn step_pair(server: &mut App, client: &mut App, ticks: u32, dt: f32) {
    for _ in 0..ticks {
        step_net_runtime_world(server.world_mut(), dt);
        step_net_runtime_world(client.world_mut(), dt);
    }
}

#[test]
fn net_config_asset_roundtrip_and_validation() {
    let config = NetConfigAsset::from_project_settings(NetworkSettings {
        enabled: true,
        tick_rate: 60,
        snapshot_rate: 20,
        ..Default::default()
    });
    let ron_text = serialize_net_config_ron(&config).expect("valid config serializes");
    let decoded = deserialize_net_config_ron(&ron_text).expect("valid config deserializes");
    assert_eq!(decoded, config);
    assert_eq!(decoded.snapshot_tick_interval(), 3);

    // Invalid schema version, snapshot_rate > tick_rate, duplicate RPC name, bad conditioner.
    let mut bad_version = config.clone();
    bad_version.schema_version = 99;
    assert!(bad_version.validate().is_err());

    let mut bad_rates = config.clone();
    bad_rates.tick_rate = 30;
    bad_rates.snapshot_rate = 60;
    assert!(bad_rates.validate().is_err());

    let mut dup_rpc = config.clone();
    dup_rpc.rpc_policies.push(RpcPolicyEntry {
        name: "ping".into(),
        ..Default::default()
    });
    assert!(dup_rpc.validate().is_err());

    let mut bad_loss = config.clone();
    bad_loss.conditioner.packet_loss = 1.5;
    assert!(bad_loss.validate().is_err());

    assert_eq!(
        normalize_net_config_path("net/arena"),
        Some("net/arena.net.ron".into())
    );
    assert_eq!(
        normalize_net_config_path("net/arena.net.ron"),
        Some("net/arena.net.ron".into())
    );
    assert!(normalize_net_config_path("../escape.net.ron").is_none());
    assert!(normalize_net_config_path("/abs/path.net.ron").is_none());
}

#[test]
fn wire_codec_checksum_corruption_and_fragment_reassembly() {
    let msg = WireMessage::Rpc {
        rpc_id: 42,
        name: "interact".into(),
        target: RpcTarget::AllExcept(ClientId(3)),
        sender: Some(ClientId(2)),
        entity_net_id: Some(NetId(999)),
        payload: vec![
            NetValue::Bool(true),
            NetValue::Int(-123_456),
            NetValue::Float(3.25),
            NetValue::Vec2(Vec2::new(1.5, -2.5)),
            NetValue::Vec3(Vec3::new(1.0, 2.0, 3.0)),
            NetValue::Quat(Quat::from_rotation_y(0.75)),
            NetValue::String("hello net".into()),
        ],
    };
    let encoded = encode_wire_message(&msg).expect("wire encode");
    let decoded = decode_wire_message(&encoded).expect("wire decode");
    assert_eq!(decoded, msg);

    // Datagram checksum catches bit flips.
    let header = PacketHeader {
        version: NET_PROTOCOL_VERSION,
        packet_seq: 7,
        ack: 5,
        ack_bits: 0b1011,
        channel: ChannelKind::ReliableOrdered,
        flags: 0,
        checksum: 0,
        payload_len: 0,
    };
    let mut dgram = encode_datagram(header, &encoded, 1200).expect("encode datagram");
    let (dec_hdr, dec_payload) = decode_datagram(&dgram).expect("valid datagram decodes");
    assert_eq!(dec_hdr.packet_seq, 7);
    assert_eq!(dec_payload, encoded.as_slice());

    let last = dgram.len() - 1;
    dgram[last] ^= 0xFF;
    assert!(decode_datagram(&dgram).is_err(), "corrupted payload must fail checksum");

    // Non-finite floats in raw wire bytes are rejected.
    let mut bad_input = encode_wire_message(&WireMessage::ClientInputBatch {
        acked_snapshot_tick: None,
        inputs: vec![engine_net::wire::TimestampedInput {
            tick: NetTick(1),
            input: PredictedInput::default(),
        }],
    })
    .unwrap();
    // Overwrite move_axis.x with NaN (bytes after tag(1)+opt(1)+count(2)+tick(4) = offset 8..12).
    bad_input[8..12].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(decode_wire_message(&bad_input).is_err());

    // Fragmentation and out-of-order reassembly.
    let large_payload: Vec<u8> = (0..5000_u32).map(|i| (i % 251) as u8).collect();
    let fragments = split_fragments(77, &large_payload, 600).expect("split fragments");
    assert!(fragments.len() >= 9);
    let mut reassembler = FragmentReassembler::default();
    let mut completed = None;
    for (is_frag, frag) in fragments.into_iter().rev() {
        assert!(is_frag);
        if let Some(full) = reassembler.push_fragment(&frag, 1.0).expect("push frag") {
            completed = Some(full);
        }
    }
    assert_eq!(completed.as_deref(), Some(large_payload.as_slice()));
}

#[test]
fn reliability_recovers_reliable_ordered_under_loss_jitter_and_duplication() {
    assert!(seq_gt(2, 1));
    assert!(seq_gt(0, u32::MAX));
    assert!(!seq_gt(u32::MAX, 0));

    let hub = MemoryNetHub::new();
    let cond = ConditionerConfig {
        enabled: true,
        latency_ms: 40.0,
        jitter_ms: 25.0,
        packet_loss: 0.25,
        duplicate_chance: 0.20,
        seed: 0x1234_5678,
    };
    let mut tx_a = ConditionedTransport::new(hub.register_endpoint(), cond);
    let mut tx_b = ConditionedTransport::new(hub.register_endpoint(), cond);
    let addr_a = tx_a.local_addr();
    let addr_b = tx_b.local_addr();

    let mut rel_a = PeerReliability::new(600, 0.0);
    let mut rel_b = PeerReliability::new(600, 0.0);

    // Send 30 reliable ordered messages including multi-fragment payloads!
    let expected: Vec<Vec<u8>> = (0..30_u32)
        .map(|i| {
            let size = if i % 7 == 0 { 1400 } else { 32 };
            let mut v = vec![(i % 200) as u8; size];
            v[0..4].copy_from_slice(&i.to_le_bytes());
            v
        })
        .collect();

    let mut received: Vec<Vec<u8>> = Vec::new();
    let mut next_send = 0_usize;
    let mut now = 0.0_f64;

    for _step in 0..800 {
        now += 0.016;
        if next_send < expected.len() {
            let dgrams = rel_a
                .send_message(ChannelKind::ReliableOrdered, &expected[next_send], now)
                .expect("send reliable");
            for d in dgrams {
                tx_a.send_to(addr_b, &d, now).unwrap();
            }
            next_send += 1;
        }

        for d in rel_a.poll_retransmissions(now).unwrap() {
            tx_a.send_to(addr_b, &d, now).unwrap();
        }
        for d in rel_b.poll_retransmissions(now).unwrap() {
            tx_b.send_to(addr_a, &d, now).unwrap();
        }

        for (_src, raw) in tx_b.poll_recv(now).unwrap() {
            for (_ch, msg) in rel_b.receive_datagram(&raw, now).unwrap() {
                received.push(msg);
            }
            // Send lightweight unreliable ACK feedback packet back to A.
            for d in rel_b.send_message(ChannelKind::Unreliable, b"ack", now).unwrap() {
                tx_b.send_to(addr_a, &d, now).unwrap();
            }
        }
        for (_src, raw) in tx_a.poll_recv(now).unwrap() {
            let _ = rel_a.receive_datagram(&raw, now).unwrap();
        }

        if received.len() == expected.len() && rel_a.in_flight_reliable_count() == 0 {
            break;
        }
    }

    assert_eq!(received.len(), expected.len(), "all 30 ordered messages must arrive");
    assert_eq!(received, expected, "reliable ordered delivery must preserve exact order and bytes");
    assert!(rel_a.metrics.retransmissions > 0, "25% loss must trigger retransmissions");
    assert!(rel_a.metrics.rtt_ms > 10.0, "RTT metric should reflect synthetic latency");
}

#[test]
fn snapshot_delta_compression_relevancy_and_dynamic_spawn_despawn() {
    let hub = MemoryNetHub::new();
    let server_tx = hub.register_endpoint();
    let server_addr = server_tx.local_addr();
    let client_tx = hub.register_endpoint();

    let config = NetConfigAsset {
        snapshot_history_size: 16,
        prediction: PredictionConfig {
            interpolation_delay_ms: 0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut server = build_net_app(WorldMode::Mode3D);
    let mut client = build_net_app(WorldMode::Mode3D);

    // Pre-authored scene entity shared by GUID on both server and client.
    let shared_guid = EntityGuid::new();
    let server_shared = server
        .world_mut()
        .spawn((
            SceneEntity,
            shared_guid,
            Name::new("SharedBeacon"),
            Transform::from_xyz(1.0, 2.0, 3.0),
            Visibility::Inherited,
            Replicated::default(),
            ReplicatedState {
                values: BTreeMap::from([("score".into(), NetValue::Int(10))]),
            },
        ))
        .id();
    let client_shared = client
        .world_mut()
        .spawn((
            SceneEntity,
            shared_guid,
            Name::new("SharedBeacon"),
            Transform::from_xyz(0.0, 0.0, 0.0),
            Visibility::Inherited,
            Replicated::default(),
            ReplicatedState::default(),
        ))
        .id();

    // Relevancy-scoped distant dynamic entity on server only (`relevancy_radius = 10.0`).
    let server_distant = server
        .world_mut()
        .spawn((
            SceneEntity,
            Name::new("DistantCrate"),
            Transform::from_xyz(50.0, 0.0, 0.0),
            Visibility::Inherited,
            Replicated {
                relevancy_radius: 10.0,
                ..Default::default()
            },
        ))
        .id();

    // Client avatar viewer at origin on server.
    let _server_viewer = server
        .world_mut()
        .spawn((
            SceneEntity,
            Name::new("ClientViewer"),
            Transform::from_xyz(0.0, 0.0, 0.0),
            Replicated {
                owner: NetOwner::Client(1),
                ..Default::default()
            },
            NetworkView::default(),
        ))
        .id();

    server
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Server, config.clone(), server_tx, None)
        .unwrap();
    client
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Client, config, client_tx, Some(server_addr))
        .unwrap();

    step_pair(&mut server, &mut client, 20, 1.0 / 60.0);
    client.update();

    assert!(client.world().resource::<NetRuntime>().is_connected());
    assert_eq!(
        client.world().resource::<NetRuntime>().local_client_id(),
        Some(ClientId(1))
    );

    // Pre-authored scene entity bound without duplicating, transform & state replicated!
    let client_shared_tfm = *client.world().get::<Transform>(client_shared).unwrap();
    assert!(client_shared_tfm.translation.abs_diff_eq(Vec3::new(1.0, 2.0, 3.0), 1e-3));
    assert_eq!(
        client
            .world()
            .get::<ReplicatedState>(client_shared)
            .unwrap()
            .get("score"),
        Some(&NetValue::Int(10))
    );

    // Distant crate outside relevancy_radius=10 must NOT be spawned on client yet.
    let distant_net_id = NetId(server.world().get::<Replicated>(server_distant).unwrap().net_id);
    assert!(
        client
            .world()
            .resource::<NetRuntime>()
            .entity_for_net_id(distant_net_id)
            .is_none(),
        "out-of-relevancy entity must be culled"
    );

    // Move distant crate within relevancy radius, mutate shared entity, and remove a state key.
    server.world_mut().get_mut::<Transform>(server_distant).unwrap().translation =
        Vec3::new(4.0, 0.0, 0.0);
    server.world_mut().get_mut::<Transform>(server_shared).unwrap().translation =
        Vec3::new(9.0, 2.0, -3.0);
    server
        .world_mut()
        .get_mut::<ReplicatedState>(server_shared)
        .unwrap()
        .remove("score");
    server
        .world_mut()
        .get_mut::<ReplicatedState>(server_shared)
        .unwrap()
        .set("phase", NetValue::String("active".into()));

    step_pair(&mut server, &mut client, 15, 1.0 / 60.0);
    client.update();

    let proxy_entity = client
        .world()
        .resource::<NetRuntime>()
        .entity_for_net_id(distant_net_id)
        .expect("crate entering relevancy must spawn on client");
    assert!(client.world().get::<NetRemoteProxy>(proxy_entity).is_some());
    assert!(client.world().get::<SublevelMember>(proxy_entity).is_some());

    let updated_tfm = *client.world().get::<Transform>(client_shared).unwrap();
    assert!(updated_tfm.translation.abs_diff_eq(Vec3::new(9.0, 2.0, -3.0), 1e-3));
    let updated_state = client.world().get::<ReplicatedState>(client_shared).unwrap();
    assert!(updated_state.get("score").is_none());
    assert_eq!(
        updated_state.get("phase"),
        Some(&NetValue::String("active".into()))
    );

    // Move crate outside relevancy*1.1 hysteresis (> 11.0): proxy must despawn on client.
    server.world_mut().get_mut::<Transform>(server_distant).unwrap().translation =
        Vec3::new(30.0, 0.0, 0.0);
    step_pair(&mut server, &mut client, 15, 1.0 / 60.0);
    assert!(
        client
            .world()
            .resource::<NetRuntime>()
            .entity_for_net_id(distant_net_id)
            .is_none(),
        "remote proxy leaving relevancy must despawn"
    );

    // Verify reset_net_runtime_state leaves scene-authored entity intact and shuts down cleanly.
    reset_net_runtime_state(client.world_mut());
    assert!(!client.world().resource::<NetRuntime>().is_active());
    assert!(client.world().get_entity(client_shared).is_ok());
}

#[test]
fn client_side_prediction_and_reconciliation_under_latency_and_packet_loss() {
    let hub = MemoryNetHub::new();
    let server_tx = hub.register_endpoint();
    let server_addr = server_tx.local_addr();
    let client_tx = hub.register_endpoint();

    let config = NetConfigAsset {
        conditioner: ConditionerConfig {
            enabled: true,
            latency_ms: 40.0, // ~80 ms RTT
            jitter_ms: 8.0,
            packet_loss: 0.12,
            duplicate_chance: 0.05,
            seed: 0xDEAD_BEEF,
        },
        prediction: PredictionConfig {
            enabled: true,
            max_prediction_ticks: 64,
            input_redundancy: 6,
            interpolation_delay_ms: 50,
            max_extrapolation_ms: 100,
            reconciliation_threshold: 0.02,
        },
        ..Default::default()
    };

    let mut server = build_net_app(WorldMode::Mode3D);
    let mut client = build_net_app(WorldMode::Mode3D);

    let avatar_guid = EntityGuid::new();
    let controller = PredictedController {
        move_speed: 6.0,
        smoothing_rate: 0.0, // instant snap so we verify exact math convergence
        ..Default::default()
    };

    let server_avatar = server
        .world_mut()
        .spawn((
            SceneEntity,
            avatar_guid,
            Name::new("Player1"),
            Transform::from_xyz(0.0, 0.0, 0.0),
            Replicated {
                owner: NetOwner::Client(1),
                ..Default::default()
            },
            controller,
        ))
        .id();
    let client_avatar = client
        .world_mut()
        .spawn((
            SceneEntity,
            avatar_guid,
            Name::new("Player1"),
            Transform::from_xyz(0.0, 0.0, 0.0),
            Replicated {
                owner: NetOwner::Client(1),
                ..Default::default()
            },
            controller,
        ))
        .id();

    server
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Server, config.clone(), server_tx, None)
        .unwrap();
    client
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Client, config, client_tx, Some(server_addr))
        .unwrap();

    // Complete handshake under latency & packet loss.
    client.world_mut().resource_mut::<LocalPredictedInput>().override_keyboard = true;
    step_pair(&mut server, &mut client, 60, 1.0 / 60.0);
    assert!(client.world().resource::<NetRuntime>().is_connected());

    // Drive forward + jump inputs on the client for 45 ticks.
    for t in 0..45_u32 {
        client.world_mut().resource_mut::<LocalPredictedInput>().current = PredictedInput {
            move_axis: Vec3::new(1.0, 0.0, 0.0),
            jump: t == 5,
            sprint: false,
            action_bits: 0,
        };
        step_pair(&mut server, &mut client, 1, 1.0 / 60.0);
    }

    // Inject an authoritative server knockback that client could not predict!
    {
        let mut kin = server
            .world_mut()
            .get_mut::<PredictedKinematics>(server_avatar)
            .unwrap();
        kin.position.x -= 2.5;
        let new_pos = kin.position;
        server
            .world_mut()
            .get_mut::<Transform>(server_avatar)
            .unwrap()
            .translation = new_pos;
    }

    // Continue walking for 20 ticks, then stop and allow snapshots to settle.
    for _ in 0..20 {
        client.world_mut().resource_mut::<LocalPredictedInput>().current = PredictedInput {
            move_axis: Vec3::new(1.0, 0.0, 0.0),
            jump: false,
            sprint: false,
            action_bits: 0,
        };
        step_pair(&mut server, &mut client, 1, 1.0 / 60.0);
    }
    client.world_mut().resource_mut::<LocalPredictedInput>().current = PredictedInput::default();
    step_pair(&mut server, &mut client, 60, 1.0 / 60.0);

    let server_pos = server.world().get::<Transform>(server_avatar).unwrap().translation;
    let client_pos = client.world().get::<Transform>(client_avatar).unwrap().translation;
    let reconciliations = client.world().resource::<NetRuntime>().reconciliation_count();

    assert!(
        reconciliations >= 1,
        "authoritative knockback must trigger client reconciliation"
    );
    assert!(
        server_pos.distance(client_pos) < 0.15,
        "client predicted position {client_pos} must converge to server {server_pos}"
    );
    assert!(server_pos.x > 1.5, "avatar should have advanced forward along +X");

    // Verify 2D mode prediction step as well.
    let mut kin_2d = PredictedKinematics {
        position: Vec3::ZERO,
        velocity: Vec3::ZERO,
        grounded: true,
    };
    let ctrl_2d = PredictedController {
        move_speed: 100.0,
        gravity: 0.0,
        mode_2d: true,
        ..Default::default()
    };
    simulate_predicted_step(
        &mut kin_2d,
        &ctrl_2d,
        PredictedInput {
            move_axis: Vec3::new(3.0, 4.0, 0.0), // deliberately > 1.0 to test anti-speedhack clamp
            ..Default::default()
        },
        0.5,
    );
    assert!(
        (kin_2d.position.length() - 50.0).abs() < 1e-3,
        "2D prediction must clamp diagonal input length to 1.0"
    );
}

#[test]
fn rpc_routing_and_authority_enforcement() {
    let hub = MemoryNetHub::new();
    let server_tx = hub.register_endpoint();
    let server_addr = server_tx.local_addr();
    let c1_tx = hub.register_endpoint();
    let c2_tx = hub.register_endpoint();

    let config = NetConfigAsset {
        rpc_policies: vec![
            RpcPolicyEntry {
                name: "ping".into(),
                authority: RpcAuthority::AnyClient,
                channel: ChannelKind::ReliableOrdered,
                max_per_second: 5,
            },
            RpcPolicyEntry {
                name: "owner_action".into(),
                authority: RpcAuthority::OwnerOnly,
                channel: ChannelKind::ReliableOrdered,
                max_per_second: 10,
            },
            RpcPolicyEntry {
                name: "admin_reset".into(),
                authority: RpcAuthority::ServerOnly,
                channel: ChannelKind::ReliableOrdered,
                max_per_second: 0,
            },
        ],
        ..Default::default()
    };

    let mut server = build_net_app(WorldMode::Mode3D);
    let mut c1 = build_net_app(WorldMode::Mode3D);
    let mut c2 = build_net_app(WorldMode::Mode3D);

    let observed_server = Arc::new(Mutex::new(Vec::<String>::new()));
    let obs_clone = Arc::clone(&observed_server);
    server.add_observer(move |ev: On<IncomingRpc>| {
        obs_clone.lock().unwrap().push(ev.event().name.clone());
    });

    // Entity owned by Client 1.
    let owned_guid = EntityGuid::new();
    let owned_net_id = NetId::from_entity_guid(owned_guid);
    server.world_mut().spawn((
        SceneEntity,
        owned_guid,
        Transform::default(),
        Replicated {
            owner: NetOwner::Client(1),
            ..Default::default()
        },
    ));

    server
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Server, config.clone(), server_tx, None)
        .unwrap();
    c1.world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Client, config.clone(), c1_tx, Some(server_addr))
        .unwrap();
    c2.world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Client, config, c2_tx, Some(server_addr))
        .unwrap();

    for _ in 0..15 {
        step_net_runtime_world(server.world_mut(), 1.0 / 60.0);
        step_net_runtime_world(c1.world_mut(), 1.0 / 60.0);
        step_net_runtime_world(c2.world_mut(), 1.0 / 60.0);
    }
    assert_eq!(server.world().resource::<NetRuntime>().peer_count(), 2);

    // 1. Client 1 sends valid OwnerOnly RPC -> accepted.
    c1.world_mut().resource_mut::<OutboundRpcQueue>().send(OutboundRpc {
        name: "owner_action".into(),
        target: RpcTarget::Server,
        entity_net_id: Some(owned_net_id),
        channel: ChannelKind::ReliableOrdered,
        payload: vec![NetValue::String("open".into())],
    });
    // 2. Client 2 spoofs OwnerOnly RPC for Client 1's entity -> rejected by server!
    c2.world_mut().resource_mut::<OutboundRpcQueue>().send(OutboundRpc {
        name: "owner_action".into(),
        target: RpcTarget::Server,
        entity_net_id: Some(owned_net_id),
        channel: ChannelKind::ReliableOrdered,
        payload: vec![],
    });
    // 3. Client 1 attempts ServerOnly RPC -> rejected by server!
    c1.world_mut().resource_mut::<OutboundRpcQueue>().send(OutboundRpc {
        name: "admin_reset".into(),
        target: RpcTarget::Server,
        entity_net_id: None,
        channel: ChannelKind::ReliableOrdered,
        payload: vec![],
    });
    // 4. Client 1 attempts illegal client->AllClients broadcast -> rejected locally!
    c1.world_mut().resource_mut::<OutboundRpcQueue>().send(OutboundRpc {
        name: "ping".into(),
        target: RpcTarget::AllClients,
        entity_net_id: None,
        channel: ChannelKind::ReliableOrdered,
        payload: vec![],
    });
    // 5. Server sends AllExcept(Client 1) -> only Client 2 receives it!
    server
        .world_mut()
        .resource_mut::<OutboundRpcQueue>()
        .send(OutboundRpc {
            name: "announce".into(),
            target: RpcTarget::AllExcept(ClientId(1)),
            entity_net_id: None,
            channel: ChannelKind::ReliableOrdered,
            payload: vec![NetValue::Int(777)],
        });

    for _ in 0..15 {
        step_net_runtime_world(server.world_mut(), 1.0 / 60.0);
        step_net_runtime_world(c1.world_mut(), 1.0 / 60.0);
        step_net_runtime_world(c2.world_mut(), 1.0 / 60.0);
    }

    assert_eq!(observed_server.lock().unwrap().as_slice(), &["owner_action"]);
    assert_eq!(server.world().resource::<NetRuntime>().rejected_rpcs(), 2);
    assert_eq!(c1.world().resource::<NetRuntime>().rejected_rpcs(), 1);

    let c1_inbox = c1.world_mut().resource_mut::<IncomingRpcInbox>().drain_all();
    let c2_inbox = c2.world_mut().resource_mut::<IncomingRpcInbox>().drain_all();
    assert!(c1_inbox.is_empty(), "Client 1 was excluded from AllExcept");
    assert_eq!(c2_inbox.len(), 1);
    assert_eq!(c2_inbox[0].name, "announce");
    assert_eq!(c2_inbox[0].payload, vec![NetValue::Int(777)]);
}

#[test]
fn real_udp_loopback_replicates_transform_state_and_rpc() {
    let mut config = NetConfigAsset::default();
    config.prediction.interpolation_delay_ms = 0;

    let mut server = build_net_app(WorldMode::Mode3D);
    let mut client = build_net_app(WorldMode::Mode3D);

    let guid = EntityGuid::new();
    server.world_mut().spawn((
        SceneEntity,
        guid,
        Name::new("UdpTarget"),
        Transform::from_xyz(12.5, 3.0, -4.5),
        Replicated::default(),
        ReplicatedState {
            values: BTreeMap::from([("tag".into(), NetValue::String("udp_ok".into()))]),
        },
    ));
    let client_entity = client
        .world_mut()
        .spawn((
            SceneEntity,
            guid,
            Name::new("UdpTarget"),
            Transform::default(),
            Replicated::default(),
            ReplicatedState::default(),
        ))
        .id();

    let server_addr = server
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_udp_server(false, "127.0.0.1:0", config.clone())
        .expect("bind UDP server");
    client
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_udp_client(&server_addr.to_string(), config)
        .expect("bind UDP client");

    let mut connected = false;
    for _ in 0..80 {
        step_net_runtime_world(server.world_mut(), 1.0 / 60.0);
        step_net_runtime_world(client.world_mut(), 1.0 / 60.0);
        client.update();
        if client.world().resource::<NetRuntime>().is_connected()
            && client
                .world()
                .get::<ReplicatedState>(client_entity)
                .unwrap()
                .get("tag")
                == Some(&NetValue::String("udp_ok".into()))
        {
            connected = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(connected, "UDP loopback handshake and snapshot replication must succeed");

    let tfm = *client.world().get::<Transform>(client_entity).unwrap();
    assert!(tfm.translation.abs_diff_eq(Vec3::new(12.5, 3.0, -4.5), 1e-3));

    // Send reliable RPC over real UDP.
    server
        .world_mut()
        .resource_mut::<OutboundRpcQueue>()
        .send(OutboundRpc {
            name: "udp_ping".into(),
            target: RpcTarget::AllClients,
            entity_net_id: None,
            channel: ChannelKind::ReliableOrdered,
            payload: vec![NetValue::Int(99)],
        });

    let mut got_rpc = false;
    for _ in 0..40 {
        step_net_runtime_world(server.world_mut(), 1.0 / 60.0);
        step_net_runtime_world(client.world_mut(), 1.0 / 60.0);
        let msgs = client.world_mut().resource_mut::<IncomingRpcInbox>().drain_all();
        if msgs.iter().any(|m| m.name == "udp_ping" && m.payload == vec![NetValue::Int(99)]) {
            got_rpc = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(got_rpc, "reliable RPC must arrive over UDP loopback");

    server.world_mut().resource_mut::<NetRuntime>().shutdown();
    client.world_mut().resource_mut::<NetRuntime>().shutdown();
}

#[test]
fn snapshot_interpolation_and_floating_origin_compensation() {
    // 1. Interpolation + clamped extrapolation.
    let mut buf = SnapshotInterpolationBuffer::default();
    buf.push(InterpolatedSample {
        server_time_secs: 1.0,
        tick: NetTick(1),
        transform: WireTransform {
            translation: Vec3::new(0.0, 0.0, 0.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        },
        visible: true,
        state: BTreeMap::new(),
    });
    buf.push(InterpolatedSample {
        server_time_secs: 2.0,
        tick: NetTick(2),
        transform: WireTransform {
            translation: Vec3::new(10.0, 0.0, 0.0),
            rotation: Quat::from_rotation_y(core::f32::consts::FRAC_PI_2),
            scale: Vec3::splat(2.0),
        },
        visible: true,
        state: BTreeMap::new(),
    });

    let (mid, _, _) = buf.sample(1.5, 0.1).unwrap();
    assert!(mid.translation.abs_diff_eq(Vec3::new(5.0, 0.0, 0.0), 1e-4));
    assert!(mid.scale.abs_diff_eq(Vec3::splat(1.5), 1e-4));

    // Extrapolation past 2.0s must clamp at 0.1s (+1.0m, NOT +50.0m!).
    let (extrap, _, _) = buf.sample(7.0, 0.1).unwrap();
    assert!(extrap.translation.abs_diff_eq(Vec3::new(11.0, 0.0, 0.0), 1e-3));

    // 2. Floating Origin compensation between shifted server and shifted client.
    let hub = MemoryNetHub::new();
    let server_tx = hub.register_endpoint();
    let server_addr = server_tx.local_addr();
    let client_tx = hub.register_endpoint();

    let mut config = NetConfigAsset::default();
    config.prediction.interpolation_delay_ms = 0;

    let mut server = build_net_app(WorldMode::Mode3D);
    let mut client = build_net_app(WorldMode::Mode3D);
    server.world_mut().resource_mut::<WorldOrigin>().offset = DVec3::new(10_000.0, 0.0, 0.0);
    client.world_mut().resource_mut::<WorldOrigin>().offset = DVec3::new(9_950.0, 0.0, 0.0);

    let guid = EntityGuid::new();
    // Server local X = 5.0 => world X = 10_005.0 => client local X should be 55.0!
    server.world_mut().spawn((
        SceneEntity,
        guid,
        Transform::from_xyz(5.0, 1.0, 0.0),
        Replicated::default(),
    ));
    let client_ent = client
        .world_mut()
        .spawn((SceneEntity, guid, Transform::default(), Replicated::default()))
        .id();

    server
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Server, config.clone(), server_tx, None)
        .unwrap();
    client
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Client, config, client_tx, Some(server_addr))
        .unwrap();

    step_pair(&mut server, &mut client, 20, 1.0 / 60.0);
    client.update();

    let local = client.world().get::<Transform>(client_ent).unwrap().translation;
    assert!(
        local.abs_diff_eq(Vec3::new(55.0, 1.0, 0.0), 1e-2),
        "Floating Origin compensated local position should be (55, 1, 0), got {local}"
    );
}

#[test]
fn pie_loopback_listen_server_connects_simulated_clients_and_echoes_ping() {
    let mut app = build_net_app(WorldMode::Mode3D);
    app.world_mut().resource_mut::<NetOptions>().editor_mode = true;
    app.world_mut().spawn((
        SceneEntity,
        EntityGuid::new(),
        NetSession {
            auto_start: true,
            role: NetRole::ListenServer,
            pie_loopback_clients: 2,
            ..Default::default()
        },
    ));
    app.world_mut().spawn((
        SceneEntity,
        EntityGuid::new(),
        Transform::from_xyz(0.0, 0.0, 0.0),
        Replicated {
            owner: NetOwner::LocalHost,
            ..Default::default()
        },
        PredictedController::default(),
    ));

    // Tick fixed schedule to auto-start PIE loopback and complete simulated client handshakes.
    for _ in 0..30 {
        app.world_mut().run_schedule(bevy_app::FixedUpdate);
    }

    let telemetry = app.world().resource::<NetRuntime>().telemetry(true);
    assert!(telemetry.active);
    assert_eq!(telemetry.role, "listen_server");
    assert_eq!(telemetry.local_client_id, Some(LOCAL_HOST_CLIENT_ID.0));
    assert_eq!(telemetry.peers.len(), 2);
    assert!(telemetry.peers.iter().all(|p| p.simulated));

    // Broadcast a ping RPC -> simulated PIE clients echo "pong" back to server!
    app.world_mut()
        .resource_mut::<OutboundRpcQueue>()
        .send(OutboundRpc {
            name: "ping".into(),
            target: RpcTarget::AllClients,
            entity_net_id: None,
            channel: ChannelKind::ReliableOrdered,
            payload: vec![NetValue::Int(123)],
        });
    for _ in 0..10 {
        app.world_mut().run_schedule(bevy_app::FixedUpdate);
    }

    let pongs: Vec<_> = app
        .world_mut()
        .resource_mut::<IncomingRpcInbox>()
        .drain_all()
        .into_iter()
        .filter(|r| r.name == "pong")
        .collect();
    assert_eq!(pongs.len(), 2, "both simulated PIE clients must echo pong");

    // Verify smoothing component exists and reset cleans everything up.
    assert!(
        app.world_mut()
            .query::<&PredictionSmoothing>()
            .iter(app.world())
            .count()
            >= 1
    );
    reset_net_runtime_state(app.world_mut());
    assert!(!app.world().resource::<NetRuntime>().is_active());
}

#[test]
fn reliability_handles_32_packet_gap_ordered_buffer_flood_and_fragment_dedup() {
    // 1. Exactly 31 dropped packets (diff == 32) must not panic or corrupt ack_bits.
    let mut sender = PeerReliability::new(1200, 0.0);
    let mut receiver = PeerReliability::new(1200, 0.0);
    let mut sent = Vec::new();
    for i in 0..33_u32 {
        let dgrams = sender
            .send_message(ChannelKind::Unreliable, &i.to_le_bytes(), f64::from(i) * 0.01)
            .unwrap();
        sent.push(dgrams.into_iter().next().unwrap());
    }
    // Deliver seq=1, drop seq=2..=32 (31 packets), deliver seq=33 (diff == 32).
    let r1 = receiver.receive_datagram(&sent[0], 0.0).unwrap();
    assert_eq!(r1.len(), 1);
    let r33 = receiver.receive_datagram(&sent[32], 0.33).unwrap();
    assert_eq!(r33.len(), 1);

    // Reply from receiver must ACK seq=33 and seq=1 (bit 31), and NOT falsely ACK dropped seq=2..=32.
    let ack_dgram = receiver
        .send_message(ChannelKind::Unreliable, b"ack", 0.34)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    let (ack_hdr, _) = decode_datagram(&ack_dgram).unwrap();
    assert_eq!(ack_hdr.ack, 33);
    assert_eq!(
        ack_hdr.ack_bits,
        1_u32 << 31,
        "only seq=1 (33-32) should be set in ack_bits, got {:#034b}",
        ack_hdr.ack_bits
    );

    // 2. FragmentReassembler must ignore duplicate fragments arriving AFTER message completion.
    let payload: Vec<u8> = (0..1200_u32).map(|i| (i % 251) as u8).collect();
    let frags = split_fragments(99, &payload, 600).unwrap();
    assert!(frags.len() >= 2);
    let mut reassembler = FragmentReassembler::default();
    let mut assembled = None;
    for (_, f) in &frags {
        if let Some(full) = reassembler.push_fragment(f, 1.0).unwrap() {
            assembled = Some(full);
        }
    }
    assert_eq!(assembled.as_deref(), Some(payload.as_slice()));
    for (_, f) in &frags {
        assert!(
            reassembler.push_fragment(f, 1.05).unwrap().is_none(),
            "duplicate fragments of already-completed msg_id must not re-emit message"
        );
    }

    // 3. Far-future ReliableOrdered packets must not poison ordered_receive_buffer for legitimate seq 2 & 3.
    let mut flood_rx = PeerReliability::new(1200, 0.0);
    for seq in 1000..1300_u32 {
        let mut body = Vec::with_capacity(8);
        body.extend_from_slice(&seq.to_le_bytes());
        body.extend_from_slice(b"junk");
        let hdr = PacketHeader {
            version: NET_PROTOCOL_VERSION,
            packet_seq: seq,
            ack: 0,
            ack_bits: 0,
            channel: ChannelKind::ReliableOrdered,
            flags: engine_net::wire::FLAG_HAS_RELIABLE_SEQ,
            checksum: 0,
            payload_len: 0,
        };
        let raw = encode_datagram(hdr, &body, 1200).unwrap();
        let _ = flood_rx.receive_datagram(&raw, 0.1).unwrap();
    }
    // Now deliver legitimate seq=2, seq=3, then seq=1 -> all three must drain in order!
    let make_ordered = |pseq: u32, rseq: u32, data: &[u8]| {
        let mut body = Vec::with_capacity(4 + data.len());
        body.extend_from_slice(&rseq.to_le_bytes());
        body.extend_from_slice(data);
        let hdr = PacketHeader {
            version: NET_PROTOCOL_VERSION,
            packet_seq: pseq,
            ack: 0,
            ack_bits: 0,
            channel: ChannelKind::ReliableOrdered,
            flags: engine_net::wire::FLAG_HAS_RELIABLE_SEQ,
            checksum: 0,
            payload_len: 0,
        };
        encode_datagram(hdr, &body, 1200).unwrap()
    };
    assert!(flood_rx
        .receive_datagram(&make_ordered(2001, 2, b"two"), 0.2)
        .unwrap()
        .is_empty());
    assert!(flood_rx
        .receive_datagram(&make_ordered(2002, 3, b"three"), 0.2)
        .unwrap()
        .is_empty());
    let drained = flood_rx
        .receive_datagram(&make_ordered(2003, 1, b"one"), 0.2)
        .unwrap();
    let payloads: Vec<&[u8]> = drained.iter().map(|(_, b)| b.as_slice()).collect();
    assert_eq!(
        payloads,
        vec![b"one".as_slice(), b"two".as_slice(), b"three".as_slice()],
        "far-future packets must not poison ordered_receive_buffer"
    );
}

#[test]
fn full_baseline_fallback_cleans_despawned_proxies_and_scene_entity_relevancy_reentry() {
    let hub = MemoryNetHub::new();
    let server_tx = hub.register_endpoint();
    let server_addr = server_tx.local_addr();
    let client_tx = hub.register_endpoint();

    let config = NetConfigAsset {
        tick_rate: 60,
        snapshot_rate: 60, // snapshot every tick so ring buffer (size 8) rolls quickly
        snapshot_history_size: 8,
        prediction: PredictionConfig {
            interpolation_delay_ms: 0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut server = build_net_app(WorldMode::Mode3D);
    let mut client = build_net_app(WorldMode::Mode3D);

    // Client viewer at origin.
    server.world_mut().spawn((
        SceneEntity,
        Name::new("Viewer"),
        Transform::from_xyz(0.0, 0.0, 0.0),
        Replicated {
            owner: NetOwner::Client(1),
            ..Default::default()
        },
        NetworkView::default(),
    ));

    // Dynamic server-only entity that will be despawned while client is stalled.
    let dynamic_ent = server
        .world_mut()
        .spawn((
            SceneEntity,
            Name::new("TransientLoot"),
            Transform::from_xyz(2.0, 0.0, 0.0),
            Replicated::default(),
        ))
        .id();

    // Scene-authored entity with relevancy radius 10.0 on BOTH server and client.
    let scene_guid = EntityGuid::new();
    let server_scene_ent = server
        .world_mut()
        .spawn((
            SceneEntity,
            scene_guid,
            Name::new("ScopedDoor"),
            Transform::from_xyz(3.0, 0.0, 0.0),
            Visibility::Inherited,
            Replicated {
                relevancy_radius: 10.0,
                ..Default::default()
            },
        ))
        .id();
    let client_scene_ent = client
        .world_mut()
        .spawn((
            SceneEntity,
            scene_guid,
            Name::new("ScopedDoor"),
            Transform::from_xyz(3.0, 0.0, 0.0),
            Visibility::Inherited,
            Replicated {
                relevancy_radius: 10.0,
                ..Default::default()
            },
        ))
        .id();

    server
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Server, config.clone(), server_tx, None)
        .unwrap();
    client
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Client, config, client_tx, Some(server_addr))
        .unwrap();

    step_pair(&mut server, &mut client, 10, 1.0 / 60.0);
    client.update();

    let dynamic_net_id = NetId(server.world().get::<Replicated>(dynamic_ent).unwrap().net_id);
    assert!(client
        .world()
        .resource::<NetRuntime>()
        .entity_for_net_id(dynamic_net_id)
        .is_some());
    // Client has 2 remote proxies: `Viewer` (server-only) and `TransientLoot`.
    assert_eq!(
        client
            .world_mut()
            .query::<&NetRemoteProxy>()
            .iter(client.world())
            .count(),
        2
    );

    // Part A: Scene entity moves out of relevancy (> 11.0). Client hides it and MUST KEEP IT HIDDEN on subsequent ticks/updates!
    server
        .world_mut()
        .get_mut::<Transform>(server_scene_ent)
        .unwrap()
        .translation = Vec3::new(40.0, 0.0, 0.0);
    step_pair(&mut server, &mut client, 8, 1.0 / 60.0);
    client.update();
    assert_eq!(
        *client.world().get::<Visibility>(client_scene_ent).unwrap(),
        Visibility::Hidden,
        "scene entity out of relevancy must stay Visibility::Hidden after Update"
    );

    // Teleport scene entity to (-4, 0, 0) and re-enter relevancy: must snap cleanly & become visible!
    server
        .world_mut()
        .get_mut::<Transform>(server_scene_ent)
        .unwrap()
        .translation = Vec3::new(-4.0, 0.0, 0.0);
    step_pair(&mut server, &mut client, 4, 1.0 / 60.0);
    client.update();
    assert_eq!(
        *client.world().get::<Visibility>(client_scene_ent).unwrap(),
        Visibility::Inherited,
        "scene entity re-entering relevancy must become visible again"
    );
    let reentry_pos = client
        .world()
        .get::<Transform>(client_scene_ent)
        .unwrap()
        .translation;
    assert!(
        reentry_pos.abs_diff_eq(Vec3::new(-4.0, 0.0, 0.0), 1e-3),
        "re-entering scene entity should snap to (-4, 0, 0), got {reentry_pos}"
    );

    // Part B: Despawn dynamic entity on server while stalling client for > snapshot_history_size (15 ticks)
    // and dropping packets via 100% loss conditioner on server so the despawn delta is lost and baseline is evicted.
    server
        .world_mut()
        .resource_mut::<NetRuntime>()
        .set_conditioner(ConditionerConfig {
            enabled: true,
            packet_loss: 0.95,
            seed: 7,
            ..Default::default()
        })
        .unwrap();
    server.world_mut().despawn(dynamic_ent);
    // Advance server 20 ticks without stepping client so client's acked baseline is evicted from ring (size 8).
    for _ in 0..20 {
        step_net_runtime_world(server.world_mut(), 1.0 / 60.0);
    }
    // Restore clean link; server must send full baseline (baseline_tick=None) and client MUST despawn zombie proxy!
    server
        .world_mut()
        .resource_mut::<NetRuntime>()
        .set_conditioner(ConditionerConfig::default())
        .unwrap();
    step_pair(&mut server, &mut client, 5, 1.0 / 60.0);
    assert!(
        client
            .world()
            .resource::<NetRuntime>()
            .entity_for_net_id(dynamic_net_id)
            .is_none(),
        "full-baseline fallback after ring-buffer eviction must despawn stale NetRemoteProxy"
    );
    assert_eq!(
        client
            .world_mut()
            .query::<&NetRemoteProxy>()
            .iter(client.world())
            .count(),
        1,
        "only Viewer proxy should remain after TransientLoot despawn"
    );
}

#[test]
fn remote_predicted_controller_interpolates_and_owned_non_predicted_updates() {
    let hub = MemoryNetHub::new();
    let server_tx = hub.register_endpoint();
    let server_addr = server_tx.local_addr();
    let client_tx = hub.register_endpoint();

    let config = NetConfigAsset {
        prediction: PredictionConfig {
            interpolation_delay_ms: 0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut server = build_net_app(WorldMode::Mode3D);
    let mut client = build_net_app(WorldMode::Mode3D);

    // 1. Remote player avatar with PredictedController owned by LocalHost (NOT Client 1!).
    let remote_player_guid = EntityGuid::new();
    let server_remote_player = server
        .world_mut()
        .spawn((
            SceneEntity,
            remote_player_guid,
            Name::new("HostPlayer"),
            Transform::from_xyz(0.0, 0.0, 0.0),
            Replicated {
                owner: NetOwner::LocalHost,
                ..Default::default()
            },
            PredictedController::default(),
        ))
        .id();
    let client_remote_player = client
        .world_mut()
        .spawn((
            SceneEntity,
            remote_player_guid,
            Name::new("HostPlayer"),
            Transform::from_xyz(0.0, 0.0, 0.0),
            Replicated {
                owner: NetOwner::LocalHost,
                ..Default::default()
            },
            PredictedController::default(),
        ))
        .id();

    // 2. Client 1-owned entity WITHOUT PredictedController (e.g. server-driven companion drone).
    let drone_guid = EntityGuid::new();
    let server_drone = server
        .world_mut()
        .spawn((
            SceneEntity,
            drone_guid,
            Name::new("OwnedDrone"),
            Transform::from_xyz(0.0, 2.0, 0.0),
            Replicated {
                owner: NetOwner::Client(1),
                ..Default::default()
            },
        ))
        .id();
    let client_drone = client
        .world_mut()
        .spawn((
            SceneEntity,
            drone_guid,
            Name::new("OwnedDrone"),
            Transform::from_xyz(0.0, 2.0, 0.0),
            Replicated {
                owner: NetOwner::Client(1),
                ..Default::default()
            },
        ))
        .id();

    server
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Server, config.clone(), server_tx, None)
        .unwrap();
    client
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Client, config, client_tx, Some(server_addr))
        .unwrap();

    step_pair(&mut server, &mut client, 10, 1.0 / 60.0);
    client.update();

    // Move both entities on server.
    server
        .world_mut()
        .get_mut::<Transform>(server_remote_player)
        .unwrap()
        .translation = Vec3::new(10.0, 0.0, 4.0);
    server
        .world_mut()
        .get_mut::<Transform>(server_drone)
        .unwrap()
        .translation = Vec3::new(7.0, 2.0, -3.0);

    step_pair(&mut server, &mut client, 10, 1.0 / 60.0);
    client.update();

    let remote_pos = client
        .world()
        .get::<Transform>(client_remote_player)
        .unwrap()
        .translation;
    assert!(
        remote_pos.abs_diff_eq(Vec3::new(10.0, 0.0, 4.0), 1e-2),
        "remote PredictedController must interpolate on non-owning client, got {remote_pos}"
    );

    let drone_pos = client
        .world()
        .get::<Transform>(client_drone)
        .unwrap()
        .translation;
    assert!(
        drone_pos.abs_diff_eq(Vec3::new(7.0, 2.0, -3.0), 1e-2),
        "client-owned entity without PredictedController must still replicate Transform, got {drone_pos}"
    );
}

#[test]
fn prediction_duplicate_ack_no_false_reconcile_and_server_input_tick_wraparound() {
    use engine_net::prediction::{EntityPredictionHistory, ServerInputBuffer};
    use engine_net::wire::TimestampedInput;

    // 1. ServerInputBuffer must pop in true wrapping chronological order across u32::MAX -> 0.
    let mut server_buf = ServerInputBuffer::default();
    let ticks = [u32::MAX - 1, u32::MAX, 0, 1];
    let batch: Vec<TimestampedInput> = ticks
        .iter()
        .enumerate()
        .map(|(idx, &t)| TimestampedInput {
            tick: NetTick(t),
            input: PredictedInput {
                action_bits: idx as u32 + 1,
                ..Default::default()
            },
        })
        .collect();
    server_buf.ingest_batch(ClientId(1), &batch);
    let popped = server_buf.pop_inputs_for_tick(ClientId(1), 4);
    let popped_ticks: Vec<u32> = popped.iter().map(|i| i.tick.0).collect();
    assert_eq!(
        popped_ticks,
        vec![u32::MAX - 1, u32::MAX, 0, 1],
        "ServerInputBuffer must preserve wrapping tick order across u32::MAX -> 0"
    );
    assert_eq!(server_buf.last_processed_tick(ClientId(1)), Some(NetTick(1)));

    // 2. Duplicate acked_tick with matching authoritative state must NOT trigger false reconciliation.
    let ctrl = PredictedController {
        move_speed: 6.0,
        smoothing_rate: 0.0,
        ..Default::default()
    };
    let dt = 1.0 / 60.0;
    let mut history = EntityPredictionHistory::new(64);
    let mut kin = PredictedKinematics {
        position: Vec3::ZERO,
        velocity: Vec3::ZERO,
        grounded: true,
    };
    let mut state_at_10 = kin;
    for t in 1..=15_u32 {
        let inp = PredictedInput {
            move_axis: Vec3::new(1.0, 0.0, 0.0),
            ..Default::default()
        };
        simulate_predicted_step(&mut kin, &ctrl, inp, dt);
        history.record(NetTick(t), inp, kin);
        if t == 10 {
            state_at_10 = kin;
        }
    }
    let first = history.reconcile(NetTick(10), state_at_10, &mut kin, &ctrl, dt);
    assert!(!first.corrected);
    let duplicate = history.reconcile(NetTick(10), state_at_10, &mut kin, &ctrl, dt);
    assert!(
        !duplicate.corrected,
        "duplicate acked_tick with unchanged authoritative state must NOT trigger false reconciliation (err={})",
        duplicate.position_error
    );

    // Genuine knockback at the same acked_tick (server applied impulse without advancing input) MUST still reconcile!
    let mut knocked = state_at_10;
    knocked.position.x -= 1.0;
    let real_reconcile = history.reconcile(NetTick(10), knocked, &mut kin, &ctrl, dt);
    assert!(
        real_reconcile.corrected,
        "authoritative divergence at repeated acked_tick must still trigger reconciliation"
    );
}

#[test]
fn client_timeout_and_reconnect_with_same_address() {
    let hub = MemoryNetHub::new();
    let server_tx = hub.register_endpoint();
    let server_addr = server_tx.local_addr();
    let client_tx = hub.register_endpoint();

    let config = NetConfigAsset {
        peer_timeout_secs: 1.5,
        heartbeat_interval_secs: 0.25,
        ..Default::default()
    };

    let mut server = build_net_app(WorldMode::Mode3D);
    let mut client = build_net_app(WorldMode::Mode3D);

    server
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Server, config.clone(), server_tx, None)
        .unwrap();
    client
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Client, config.clone(), client_tx, Some(server_addr))
        .unwrap();

    step_pair(&mut server, &mut client, 20, 1.0 / 60.0);
    assert!(client.world().resource::<NetRuntime>().is_connected());

    // Freeze server (simulating server hang/link outage) for > 1.5s while client keeps ticking.
    for _ in 0..120 {
        step_net_runtime_world(client.world_mut(), 1.0 / 60.0);
    }
    assert!(
        !client.world().resource::<NetRuntime>().is_connected(),
        "client must time out and report disconnected after peer_timeout_secs without server packets"
    );

    // Server comes back online -> client must cleanly reconnect!
    step_pair(&mut server, &mut client, 40, 1.0 / 60.0);
    assert!(
        client.world().resource::<NetRuntime>().is_connected(),
        "client must cleanly reconnect after timeout once server resumes"
    );
}

#[test]
fn dynamic_prefab_hydration_and_player_prefab_lifecycle() {
    use engine_assets::{AssetRegistry, SharedAssetRegistry};
    use engine_scene::components::MeshPrimitive3d;
    use engine_scene::prefab::save_prefab_to_file;
    use tempfile::tempdir;

    let tmp = tempdir().unwrap();
    let assets_dir = tmp.path().join("assets");
    std::fs::create_dir_all(assets_dir.join("prefabs")).unwrap();
    let prefab_abs = assets_dir.join("prefabs/player_pawn.prefab.ron");

    // Author a real `.prefab.ron` with MeshPrimitive3d + PredictedController.
    {
        let mut authoring = build_net_app(WorldMode::Mode3D);
        let root = authoring
            .world_mut()
            .spawn((
                SceneEntity,
                EntityGuid::new(),
                Name::new("PlayerPawnPrefab"),
                Transform::from_xyz(0.0, 1.0, 0.0),
                Visibility::Inherited,
                MeshPrimitive3d::Sphere { radius: 0.5 },
                Replicated::default(),
                PredictedController::default(),
            ))
            .id();
        save_prefab_to_file(
            authoring.world_mut(),
            root,
            &prefab_abs,
            "prefabs/player_pawn.prefab.ron",
            Some("PlayerPawnPrefab"),
        )
        .expect("save prefab");
    }

    // Scan AssetRegistry on both server and client to obtain the `.prefab.ron` UUID.
    let shared_srv = SharedAssetRegistry::new(assets_dir.clone(), None);
    let mut reg_srv = AssetRegistry::from_shared(shared_srv);
    reg_srv.scan_all().unwrap();
    let prefab_uuid = reg_srv
        .get_by_path("prefabs/player_pawn.prefab.ron")
        .expect("prefab indexed")
        .uuid;

    let shared_cli = SharedAssetRegistry::new(assets_dir.clone(), None);
    let mut reg_cli = AssetRegistry::from_shared(shared_cli);
    reg_cli.scan_all().unwrap();

    let hub = MemoryNetHub::new();
    let server_tx = hub.register_endpoint();
    let server_addr = server_tx.local_addr();
    let client_tx = hub.register_endpoint();

    let config = NetConfigAsset {
        player_prefab: Some(prefab_uuid),
        prediction: PredictionConfig {
            interpolation_delay_ms: 0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut server = build_net_app(WorldMode::Mode3D);
    server.insert_resource(reg_srv);
    let mut client = build_net_app(WorldMode::Mode3D);
    client.insert_resource(reg_cli);

    server
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Server, config.clone(), server_tx, None)
        .unwrap();
    client
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Client, config, client_tx, Some(server_addr))
        .unwrap();

    step_pair(&mut server, &mut client, 20, 1.0 / 60.0);
    client.update();

    assert!(client.world().resource::<NetRuntime>().is_connected());

    // Server auto-spawned player_prefab owned by Client(1), and client hydrated MeshPrimitive3d + PredictedController!
    let client_hydrated: Vec<_> = client
        .world_mut()
        .query::<(&NetRemoteProxy, &Replicated, &MeshPrimitive3d, &PredictedController, &SublevelMember)>()
        .iter(client.world())
        .map(|(_, rep, mesh, _, _)| (rep.owner, *mesh))
        .collect();
    assert_eq!(
        client_hydrated.len(),
        1,
        "client must hydrate full MeshPrimitive3d prefab when spawn.prefab_uuid is set"
    );
    assert_eq!(client_hydrated[0].0, NetOwner::Client(1));
    assert!(matches!(client_hydrated[0].1, MeshPrimitive3d::Sphere { .. }));

    // Graceful client disconnect must despawn server's auto-spawned player_prefab entity!
    client.world_mut().resource_mut::<NetRuntime>().shutdown();
    for _ in 0..5 {
        step_net_runtime_world(server.world_mut(), 1.0 / 60.0);
    }
    assert_eq!(server.world().resource::<NetRuntime>().peer_count(), 0);
    assert_eq!(
        server
            .world_mut()
            .query::<&NetRemoteProxy>()
            .iter(server.world())
            .count(),
        0,
        "disconnecting client must despawn its auto-spawned player_prefab on server"
    );
}

#[test]
fn live_floating_origin_shift_mid_prediction_with_smoothing_and_initial_state() {
    let hub = MemoryNetHub::new();
    let server_tx = hub.register_endpoint();
    let server_addr = server_tx.local_addr();
    let client_tx = hub.register_endpoint();

    let config = NetConfigAsset {
        prediction: PredictionConfig {
            enabled: true,
            interpolation_delay_ms: 0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut server = build_net_app(WorldMode::Mode3D);
    let mut client = build_net_app(WorldMode::Mode3D);

    let guid = EntityGuid::new();
    let ctrl = PredictedController {
        move_speed: 6.0,
        smoothing_rate: 12.0,
        ..Default::default()
    };
    let server_avatar = server
        .world_mut()
        .spawn((
            SceneEntity,
            guid,
            Name::new("Traveler"),
            Transform::from_xyz(0.0, 0.0, 0.0),
            Visibility::Hidden,
            Replicated {
                owner: NetOwner::Client(1),
                ..Default::default()
            },
            ReplicatedState {
                values: BTreeMap::from([("hp".into(), NetValue::Int(100))]),
            },
            ctrl,
        ))
        .id();
    let client_avatar = client
        .world_mut()
        .spawn((
            SceneEntity,
            guid,
            Name::new("Traveler"),
            Transform::from_xyz(0.0, 0.0, 0.0),
            Visibility::Inherited,
            Replicated {
                owner: NetOwner::Client(1),
                ..Default::default()
            },
            ReplicatedState::default(),
            ctrl,
        ))
        .id();

    server
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Server, config.clone(), server_tx, None)
        .unwrap();
    client
        .world_mut()
        .resource_mut::<NetRuntime>()
        .start_with_transport(NetRole::Client, config, client_tx, Some(server_addr))
        .unwrap();

    client.world_mut().resource_mut::<LocalPredictedInput>().override_keyboard = true;
    step_pair(&mut server, &mut client, 10, 1.0 / 60.0);

    // Verify initial spawn state & visibility propagated to locally predicted entity!
    assert_eq!(
        client
            .world()
            .get::<ReplicatedState>(client_avatar)
            .unwrap()
            .get("hp"),
        Some(&NetValue::Int(100)),
        "initial spawn ReplicatedState must sync to locally predicted entity"
    );
    assert_eq!(
        *client.world().get::<Visibility>(client_avatar).unwrap(),
        Visibility::Hidden,
        "initial spawn Visibility must sync to locally predicted entity"
    );

    // Reveal entity on server via delta visibility and walk forward while triggering a live
    // WorldOrigin shift + server knockback with smoothing_rate > 0!
    *server.world_mut().get_mut::<Visibility>(server_avatar).unwrap() = Visibility::Inherited;
    client.world_mut().resource_mut::<LocalPredictedInput>().current = PredictedInput {
        move_axis: Vec3::new(1.0, 0.0, 0.0),
        ..Default::default()
    };
    step_pair(&mut server, &mut client, 15, 1.0 / 60.0);
    assert_eq!(
        *client.world().get::<Visibility>(client_avatar).unwrap(),
        Visibility::Inherited,
        "DELTA_VISIBILITY must sync to locally predicted entity"
    );

    // Inject knockback on server to populate non-zero PredictionSmoothing.visual_offset on client.
    server
        .world_mut()
        .get_mut::<PredictedKinematics>(server_avatar)
        .unwrap()
        .position
        .x -= 1.0;
    step_pair(&mut server, &mut client, 6, 1.0 / 60.0);
    assert!(
        client
            .world()
            .get::<PredictionSmoothing>(client_avatar)
            .unwrap()
            .visual_offset
            .length()
            > 0.1,
        "smoothing_rate > 0 should retain visual_offset right after reconciliation"
    );

    // Simulate a live Floating Origin shift (+512.0 along X) on the client!
    let pre_shift_world_x = client.world().resource::<WorldOrigin>().offset.x
        + f64::from(
            client
                .world()
                .get::<Transform>(client_avatar)
                .unwrap()
                .translation
                .x,
        );
    client.world_mut().resource_mut::<WorldOrigin>().offset.x += 512.0;
    client
        .world_mut()
        .get_mut::<Transform>(client_avatar)
        .unwrap()
        .translation
        .x -= 512.0;
    client.update();

    let post_shift_world_x = client.world().resource::<WorldOrigin>().offset.x
        + f64::from(
            client
                .world()
                .get::<Transform>(client_avatar)
                .unwrap()
                .translation
                .x,
        );
    assert!(
        (post_shift_world_x - pre_shift_world_x).abs() < 0.25,
        "live WorldOrigin shift during PredictionSmoothing must not pop world position (pre={pre_shift_world_x}, post={post_shift_world_x})"
    );
}
