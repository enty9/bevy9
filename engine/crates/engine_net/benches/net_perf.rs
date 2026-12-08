//! Performance benchmark for `engine_net`: snapshot/delta encoding, wire codec, and prediction replay.

use std::{collections::BTreeMap, time::Instant};

use bevy_math::{Quat, Vec3};
use engine_core::WorldMode;
use engine_net::{
    components::PredictedController,
    prediction::{
        simulate_predicted_step, EntityPredictionHistory, PredictedInput, PredictedKinematics,
    },
    snapshot::{
        build_client_snapshot_message, ClientRelevancyTracker, EntitySnapshot, SnapshotRingBuffer,
        SnapshotViewContext, WorldFrameSnapshot,
    },
    types::{ClientId, NetId, NetOwner, NetTick, NetValue},
    wire::{decode_wire_message, encode_wire_message, WireTransform},
};

fn build_frame(tick: u32, entity_count: usize, moving_fraction: usize) -> WorldFrameSnapshot {
    let mut entities = BTreeMap::new();
    for i in 0..entity_count {
        let net_id = NetId((i as u64) + 1);
        let moving = i % moving_fraction == 0;
        let x = (i % 50) as f32 * 2.0 + if moving { tick as f32 * 0.05 } else { 0.0 };
        let z = (i / 50) as f32 * 2.0;
        let mut state = BTreeMap::new();
        state.insert(
            "hp".to_owned(),
            NetValue::Int(if moving { 100 - i64::from(tick % 10) } else { 100 }),
        );
        entities.insert(
            net_id,
            EntitySnapshot {
                net_id,
                entity_guid: None,
                prefab_uuid: None,
                name: format!("Entity_{i}"),
                owner: NetOwner::Server,
                transform: WireTransform {
                    translation: Vec3::new(x, 0.0, z),
                    rotation: Quat::IDENTITY,
                    scale: Vec3::ONE,
                },
                visible: true,
                kinematics: None,
                state,
                priority: 100,
                relevancy_radius: 0.0,
                replicate_transform: true,
                replicate_visibility: true,
                replicate_state: true,
            },
        );
    }
    WorldFrameSnapshot {
        tick: NetTick(tick),
        server_time_secs: f64::from(tick) / 60.0,
        entities,
    }
}

fn main() {
    // 1. Baseline & delta snapshot build + binary wire roundtrip for 1,000 entities (10% active).
    const ENTITIES: usize = 1_000;
    const ITERATIONS: u32 = 200;

    let mut ring = SnapshotRingBuffer::new(32);
    let mut tracker = ClientRelevancyTracker::default();
    let baseline = build_frame(1, ENTITIES, 10);
    let baseline_msg = build_client_snapshot_message(
        SnapshotViewContext {
            client_id: ClientId(1),
            viewer_pos: Vec3::ZERO,
            viewer_scale: 1.0,
            mode: WorldMode::Mode3D,
            acked_input_tick: None,
        },
        &baseline,
        &ring,
        &mut tracker,
    );
    let baseline_bytes = encode_wire_message(&baseline_msg).expect("encode baseline");
    ring.push(baseline);
    tracker.acknowledge_snapshot(NetTick(1));

    let delta_start = Instant::now();
    let mut total_delta_bytes = 0_usize;
    for step in 2..(2 + ITERATIONS) {
        let frame = build_frame(step, ENTITIES, 10);
        let msg = build_client_snapshot_message(
            SnapshotViewContext {
                client_id: ClientId(1),
                viewer_pos: Vec3::ZERO,
                viewer_scale: 1.0,
                mode: WorldMode::Mode3D,
                acked_input_tick: Some(NetTick(step)),
            },
            &frame,
            &ring,
            &mut tracker,
        );
        let encoded = encode_wire_message(&msg).expect("encode delta");
        total_delta_bytes += encoded.len();
        let decoded = decode_wire_message(&encoded).expect("decode delta");
        assert_eq!(msg, decoded);
        ring.push(frame);
        tracker.acknowledge_snapshot(NetTick(step));
    }
    let delta_elapsed = delta_start.elapsed();
    let avg_delta_us = delta_elapsed.as_secs_f64() * 1e6 / f64::from(ITERATIONS);
    let avg_delta_bytes = total_delta_bytes / (ITERATIONS as usize);

    // 2. Client-side prediction 32-tick reconciliation replay benchmark.
    const RECONCILE_ITERS: u32 = 5_000;
    let controller = PredictedController::default();
    let fixed_dt = 1.0 / 60.0;
    let reconcile_start = Instant::now();
    let mut total_replayed = 0_usize;
    for iter in 0..RECONCILE_ITERS {
        let mut history = EntityPredictionHistory::new(64);
        let mut kin = PredictedKinematics {
            position: Vec3::ZERO,
            velocity: Vec3::ZERO,
            grounded: true,
        };
        for tick in 1..=33_u32 {
            let input = PredictedInput {
                move_axis: Vec3::new(1.0, 0.0, 0.25),
                jump: tick == 5,
                sprint: tick > 15,
                action_bits: iter,
            };
            simulate_predicted_step(&mut kin, &controller, input, fixed_dt);
            history.record(NetTick(tick), input, kin);
        }
        let auth = PredictedKinematics {
            position: Vec3::new(0.25, 0.0, 0.0),
            velocity: Vec3::new(6.0, 0.0, 0.0),
            grounded: true,
        };
        let res = history.reconcile(NetTick(1), auth, &mut kin, &controller, fixed_dt);
        assert!(res.corrected);
        total_replayed += res.replayed_ticks;
    }
    let reconcile_elapsed = reconcile_start.elapsed();
    let avg_reconcile_us = reconcile_elapsed.as_secs_f64() * 1e6 / f64::from(RECONCILE_ITERS);

    println!(
        "engine_net perf: entities={ENTITIES} baseline_bytes={} avg_delta_bytes={avg_delta_bytes} ({:.1}% compression) avg_delta_roundtrip={avg_delta_us:.1}us | reconcile_32_ticks={avg_reconcile_us:.2}us (replayed={total_replayed})",
        baseline_bytes.len(),
        100.0 * (1.0 - (avg_delta_bytes as f64 / baseline_bytes.len() as f64)),
    );
}
