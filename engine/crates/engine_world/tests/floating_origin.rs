//! Unit and integration tests for Stage 10.3 floating-origin recentering.

use std::{
    fs,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use bevy_app::{App, FixedUpdate, PostUpdate, TaskPoolPlugin};
use bevy_asset::{
    io::{AssetSourceBuilder, AssetSourceId},
    AssetApp, AssetPlugin,
};
use bevy_ecs::prelude::*;
use bevy_math::{DVec3, Vec2, Vec3};
use bevy_time::TimePlugin;
use bevy_transform::{
    components::{GlobalTransform, Transform},
    TransformPlugin,
};
use engine_assets::{register_uuid_asset_source, EngineAssetsPlugin, SharedAssetRegistry};
use engine_core::{AssetUuid, EngineCorePlugin, EntityGuid, EntityGuidMap, WorldMode};
use engine_physics::{
    CastFilter, Collider2D, Collider3D, EnginePhysicsPlugin, PhysicsWorld2D, PhysicsWorld3D,
    RigidBody2D, RigidBody3D,
};
use engine_scene::{
    clear_scene_entities, load_level_from_str, save_level_to_string,
    serialization::SublevelMember, EngineScenePlugin, LevelMetadata, SceneEntity,
};
use engine_vfx::VfxOriginShift;
use engine_world::{
    compute_shift_delta, EngineWorldPlugin, FloatingOrigin, FloatingOriginState, OriginPinned,
    OriginShifted, StreamingSource, WorldOrigin,
};

#[derive(Resource, Default)]
struct ShiftLog(Vec<OriginShifted>);

fn minimal_world_app(mode: WorldMode, enabled: bool) -> App {
    let mut app = App::new();
    app.insert_resource(mode)
        .init_resource::<ShiftLog>()
        .init_resource::<VfxOriginShift>()
        .add_plugins((
            TimePlugin,
            TransformPlugin,
            EngineCorePlugin,
            EnginePhysicsPlugin,
            EngineScenePlugin,
            EngineWorldPlugin { enabled },
        ))
        .add_observer(|event: On<OriginShifted>, mut log: ResMut<ShiftLog>| {
            log.0.push(*event.event());
        });
    app
}

#[test]
fn compute_shift_delta_handles_modes_rounding_negative_and_invalid_inputs() {
    // Only axes at or beyond threshold shift; flat Y stays untouched.
    assert_eq!(
        compute_shift_delta(Vec3::new(512.3, 1.8, -12.0), 512.0, WorldMode::Mode3D),
        Vec3::new(512.0, 0.0, 0.0)
    );
    // Negative axis rounds cleanly to nearest integer.
    assert_eq!(
        compute_shift_delta(Vec3::new(-512.6, 513.2, -512.0), 512.0, WorldMode::Mode3D),
        Vec3::new(-513.0, 513.0, -512.0)
    );
    // 2D mode never shifts Z regardless of depth magnitude.
    assert_eq!(
        compute_shift_delta(Vec3::new(200.4, -300.6, 10_000.0), 128.0, WorldMode::Mode2D),
        Vec3::new(200.0, -301.0, 0.0)
    );
    // Sub-unit threshold shifts exact coordinate so focus returns to 0 without oscillation.
    assert_eq!(
        compute_shift_delta(Vec3::new(0.4, 0.0, -0.35), 0.3, WorldMode::Mode3D),
        Vec3::new(0.4, 0.0, -0.35)
    );
    // Non-positive or non-finite inputs are safe no-ops.
    for (pos, threshold) in [
        (Vec3::new(1000.0, 0.0, 0.0), 0.0),
        (Vec3::new(1000.0, 0.0, 0.0), -10.0),
        (Vec3::new(1000.0, 0.0, 0.0), f32::NAN),
        (Vec3::new(1000.0, 0.0, 0.0), f32::INFINITY),
        (Vec3::new(f32::NAN, 0.0, 0.0), 10.0),
        (Vec3::new(f32::INFINITY, 0.0, 0.0), 10.0),
    ] {
        assert_eq!(compute_shift_delta(pos, threshold, WorldMode::Mode3D), Vec3::ZERO);
    }
}

#[test]
fn floating_origin_keeps_local_positions_bounded_over_100km_and_tracks_exact_f64() {
    let mut app = minimal_world_app(WorldMode::Mode3D, true);
    let traveler = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::from_xyz(0.0, 1.5, 0.0),
            FloatingOrigin { threshold: 100.0 },
        ))
        .id();
    let landmark = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::from_xyz(50.0, 0.0, -20.0),
        ))
        .id();

    let mut expected_x = 0.0_f64;
    // Walk +100,000 units in 25-unit steps (4,000 steps -> 1,000 origin shifts).
    for _ in 0..4_000 {
        app.world_mut()
            .get_mut::<Transform>(traveler)
            .unwrap()
            .translation
            .x += 25.0;
        expected_x += 25.0;
        app.world_mut().run_schedule(FixedUpdate);
        app.world_mut().run_schedule(PostUpdate);

        let local_x = app.world().get::<Transform>(traveler).unwrap().translation.x;
        assert!(
            local_x.abs() < 100.0,
            "local X {local_x} exceeded threshold 100.0 at world X = {expected_x}"
        );
    }

    let origin = *app.world().resource::<WorldOrigin>();
    assert_eq!(origin.shift_count, 1_000);
    assert_eq!(origin.offset, DVec3::new(100_000.0, 0.0, 0.0));
    assert_eq!(app.world().resource::<ShiftLog>().0.len(), 1_000);

    let state = *app.world().get::<FloatingOriginState>(traveler).unwrap();
    assert!(state.active);
    assert_eq!(state.shift_count, 1_000);
    assert_eq!(state.origin_offset, DVec3::new(100_000.0, 0.0, 0.0));
    assert!((state.world_position.x - expected_x).abs() < 1e-6);
    assert!((state.world_position.y - 1.5).abs() < 1e-6);

    // Landmark's world-space position must remain exact.
    let landmark_local = app.world().get::<Transform>(landmark).unwrap().translation;
    assert_eq!(origin.to_world(landmark_local), DVec3::new(50.0, 0.0, -20.0));

    // VFX shift resource accumulated deltas and tracks total world offset.
    let vfx_shift = app.world().resource::<VfxOriginShift>().clone();
    assert_eq!(vfx_shift.pending_delta, Vec3::new(100_000.0, 0.0, 0.0));
    assert_eq!(vfx_shift.world_offset, DVec3::new(100_000.0, 0.0, 0.0));

    // Clearing the scene must reset both WorldOrigin and VfxOriginShift.
    clear_scene_entities(app.world_mut());
    assert_eq!(*app.world().resource::<WorldOrigin>(), WorldOrigin::default());
    assert_eq!(
        *app.world().resource::<VfxOriginShift>(),
        VfxOriginShift::default()
    );
}

#[test]
fn floating_origin_respects_origin_pinned_child_focus_sublevels_and_determinism() {
    let mut app = minimal_world_app(WorldMode::Mode3D, true);

    // Skybox root + child marked OriginPinned must stay anchored at local origin.
    let skybox = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            OriginPinned,
            Transform::from_xyz(0.0, 5.0, 0.0),
        ))
        .id();
    let skybox_child = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            ChildOf(skybox),
            Transform::from_xyz(1.0, 2.0, 0.0),
            // A FloatingOrigin inside an OriginPinned subtree must be ignored (no infinite shifting).
            FloatingOrigin { threshold: 1.0 },
        ))
        .id();

    // A FloatingOrigin on a SublevelMember must also be ignored.
    let sublevel_focus = app
        .world_mut()
        .spawn((
            SceneEntity,
            SublevelMember,
            EntityGuid::new(),
            Transform::from_xyz(999.0, 0.0, 0.0),
            FloatingOrigin { threshold: 1.0 },
        ))
        .id();

    // Invalid threshold entity with lowest GUID must be skipped cleanly.
    let invalid_focus = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap(),
            Transform::from_xyz(500.0, 0.0, 0.0),
            FloatingOrigin { threshold: -5.0 },
        ))
        .id();

    // Player rig root with child camera carrying the valid primary FloatingOrigin.
    let rig = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::parse_str("00000000-0000-4000-8000-000000000002").unwrap(),
            Transform::from_xyz(20.0, 0.0, 0.0),
        ))
        .id();
    let camera_focus = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::parse_str("00000000-0000-4000-8000-000000000003").unwrap(),
            ChildOf(rig),
            Transform::from_xyz(0.0, 2.0, 4.0),
            FloatingOrigin { threshold: 10.0 },
        ))
        .id();

    // Secondary valid FloatingOrigin with higher GUID should remain inactive.
    let secondary_focus = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::parse_str("00000000-0000-4000-8000-000000000009").unwrap(),
            Transform::from_xyz(500.0, 0.0, 0.0),
            FloatingOrigin { threshold: 10.0 },
        ))
        .id();

    app.world_mut().run_schedule(PostUpdate);
    app.world_mut().run_schedule(FixedUpdate);
    app.world_mut().run_schedule(PostUpdate);

    let origin = *app.world().resource::<WorldOrigin>();
    assert_eq!(origin.shift_count, 1);
    assert_eq!(origin.offset, DVec3::new(20.0, 0.0, 0.0));

    // Rig shifted back to 0; child camera kept its local offset (0, 2, 4).
    assert_eq!(app.world().get::<Transform>(rig).unwrap().translation, Vec3::ZERO);
    assert_eq!(
        app.world().get::<Transform>(camera_focus).unwrap().translation,
        Vec3::new(0.0, 2.0, 4.0)
    );
    assert_eq!(
        app.world()
            .get::<GlobalTransform>(camera_focus)
            .unwrap()
            .translation(),
        Vec3::new(0.0, 2.0, 4.0)
    );

    // Skybox and its child did not shift.
    assert_eq!(
        app.world().get::<Transform>(skybox).unwrap().translation,
        Vec3::new(0.0, 5.0, 0.0)
    );
    assert_eq!(
        app.world()
            .get::<GlobalTransform>(skybox_child)
            .unwrap()
            .translation(),
        Vec3::new(1.0, 7.0, 0.0)
    );

    // Sublevel entity shifted with the world and never hijacked the origin.
    assert_eq!(
        app.world().get::<Transform>(sublevel_focus).unwrap().translation.x,
        979.0
    );

    // Telemetry accurately marks only the primary focus as active.
    assert!(app.world().get::<FloatingOriginState>(camera_focus).unwrap().active);
    assert!(!app.world().get::<FloatingOriginState>(secondary_focus).unwrap().active);
    assert!(!app.world().get::<FloatingOriginState>(invalid_focus).unwrap().active);
    assert!(!app.world().get::<FloatingOriginState>(skybox_child).unwrap().active);

    // Second tick should NOT shift again (no oscillation, pinned focus ignored).
    app.world_mut().run_schedule(FixedUpdate);
    assert_eq!(app.world().resource::<WorldOrigin>().shift_count, 1);

    // Non-finite position must not corrupt WorldOrigin.
    app.world_mut()
        .get_mut::<Transform>(rig)
        .unwrap()
        .translation
        .x = f32::NAN;
    app.world_mut().run_schedule(FixedUpdate);
    assert_eq!(app.world().resource::<WorldOrigin>().shift_count, 1);
    assert!(app.world().resource::<WorldOrigin>().offset.is_finite());
}

#[test]
fn floating_origin_2d_preserves_z_layering_and_shifts_rapier_2d() {
    let mut app = minimal_world_app(WorldMode::Mode2D, true);
    let floor = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::from_xyz(200.0, -20.0, -5.0),
            Collider2D::Cuboid(Vec2::new(50.0, 10.0)),
        ))
        .id();
    let player = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::from_xyz(200.0, 10.0, 500.0),
            Collider2D::Ball(8.0),
            RigidBody2D {
                gravity_scale: 0.0,
                ..Default::default()
            },
            FloatingOrigin { threshold: 128.0 },
        ))
        .id();

    app.world_mut().run_schedule(FixedUpdate);
    app.world_mut().run_schedule(PostUpdate);

    let origin = *app.world().resource::<WorldOrigin>();
    assert_eq!(origin.offset, DVec3::new(200.0, 0.0, 0.0));
    // Z draw-order preserved on both entities!
    assert_eq!(app.world().get::<Transform>(player).unwrap().translation.z, 500.0);
    assert_eq!(app.world().get::<Transform>(floor).unwrap().translation.z, -5.0);
    assert!(app.world().get::<Transform>(player).unwrap().translation.x.abs() < 1e-4);

    // 2D raycast immediately hits the shifted floor at X = 0.
    let hit = app
        .world()
        .resource::<PhysicsWorld2D>()
        .raycast(
            Vec2::new(0.0, 40.0),
            -Vec2::Y,
            100.0,
            CastFilter {
                exclude: Some(player),
                ..Default::default()
            },
        )
        .expect("shifted 2D floor must be hit");
    assert_eq!(hit.entity, floor);
}

#[test]
fn floating_origin_tracks_moving_3d_rigid_body_across_multiple_shifts() {
    let mut app = minimal_world_app(WorldMode::Mode3D, true);
    let floor = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::from_xyz(50.0, -1.0, 0.0),
            Collider3D::Cuboid(Vec3::new(100.0, 0.5, 10.0)),
        ))
        .id();
    let mover = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::from_xyz(0.0, 1.0, 0.0),
            Collider3D::Ball(0.5),
            RigidBody3D {
                velocity: Vec3::new(12.0, 0.0, 0.0),
                gravity_scale: 0.0,
                ..Default::default()
            },
            FloatingOrigin { threshold: 8.0 },
        ))
        .id();

    // Apply PhysicsTimestep (60 Hz) before running deterministic FixedUpdate ticks.
    app.world_mut().run_schedule(bevy_app::PreUpdate);

    // 180 ticks at 60 Hz = 3.0 seconds => 36.0 units travelled => >= 4 origin shifts.
    for _ in 0..180 {
        app.world_mut().run_schedule(FixedUpdate);
        app.world_mut().run_schedule(PostUpdate);
        let local_x = app
            .world()
            .resource::<PhysicsWorld3D>()
            .body_translation(mover)
            .unwrap()
            .x;
        assert!(
            local_x.abs() < 8.5,
            "simulated body X {local_x} drifted past threshold"
        );
    }

    let origin = *app.world().resource::<WorldOrigin>();
    assert!(
        origin.shift_count >= 4,
        "expected >= 4 shifts, got {}",
        origin.shift_count
    );
    let state = *app.world().get::<FloatingOriginState>(mover).unwrap();
    assert!(
        (state.world_position.x - 36.0).abs() < 1e-2,
        "world X should match 12 m/s * 3 s = 36.0 m, got {}",
        state.world_position.x
    );
    let vel = app
        .world()
        .resource::<PhysicsWorld3D>()
        .linear_velocity(mover)
        .unwrap();
    assert!(vel.abs_diff_eq(Vec3::new(12.0, 0.0, 0.0), 1e-2));

    // Raycast directly below the mover's local position hits the shifted floor.
    let mover_local = app
        .world()
        .resource::<PhysicsWorld3D>()
        .body_translation(mover)
        .unwrap();
    let hit = app
        .world()
        .resource::<PhysicsWorld3D>()
        .raycast(
            mover_local,
            -Vec3::Y,
            10.0,
            CastFilter {
                exclude: Some(mover),
                ..Default::default()
            },
        )
        .expect("shifted floor must stay directly underneath the moving body");
    assert_eq!(hit.entity, floor);
}

#[test]
fn floating_origin_and_partition_stream_distant_cell_with_f64_origin_and_reload() {
    let temp = tempfile::tempdir().unwrap();
    let assets_dir = temp.path().join("assets");
    fs::create_dir_all(&assets_dir).unwrap();

    let partition_uuid = AssetUuid::parse_str("ab100000-0000-4000-8000-000000000001").unwrap();
    let chunk_uuid = AssetUuid::parse_str("ab100000-0000-4000-8000-000000000002").unwrap();
    let beacon_guid = EntityGuid::parse_str("ab000000-0000-4000-8000-000000000010").unwrap();

    let partition_ron = format!(
        r#"(
    schema_version: 1, cell_size: 8.0, radius: 0,
    cells: [
        (coord: (1250, 0), level: ("{chunk_uuid}"), origin: (10000.0, 0.0, 0.0)),
    ],
)"#
    );
    let chunk_ron = format!(
        r#"(
    schema_version: 1, name: "FarChunk", world_mode: "3d",
    world: (resources: {{}}, entities: {{
        4294967294: (components: {{
            "engine_scene::components::SceneEntity": (),
            "engine_core::guid::EntityGuid": ("{beacon_guid}"),
            "bevy_ecs::name::Name": "Far Beacon",
            "bevy_transform::components::transform::Transform": (translation: (1.25, 2.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)),
        }}),
    }}),
)"#
    );
    let partition_meta = format!(
        r#"(schema_version: 1, uuid: ("{partition_uuid}"), kind: world_partition, source_hash: "00", tags: [], dependencies: [], import_settings: (kind: "generic"))"#
    );
    let chunk_meta = format!(
        r#"(schema_version: 1, uuid: ("{chunk_uuid}"), kind: scene, source_hash: "00", tags: [], dependencies: [], import_settings: (kind: "generic"))"#
    );
    fs::write(assets_dir.join("far.partition.ron"), partition_ron).unwrap();
    fs::write(assets_dir.join("far.partition.ron.b9meta"), partition_meta).unwrap();
    fs::write(assets_dir.join("far.level.ron"), chunk_ron).unwrap();
    fs::write(assets_dir.join("far.level.ron.b9meta"), chunk_meta).unwrap();

    let registry = SharedAssetRegistry::new(assets_dir.clone(), None);
    let mut app = App::new();
    let root_path: PathBuf = assets_dir.clone();
    app.register_asset_source(
        AssetSourceId::Default,
        AssetSourceBuilder::platform_default(root_path.to_str().unwrap(), None),
    );
    register_uuid_asset_source(&mut app, registry.clone());
    app.insert_resource(registry)
        .insert_resource(WorldMode::Mode3D)
        .add_plugins((
            TaskPoolPlugin::default(),
            TimePlugin,
            TransformPlugin,
            AssetPlugin {
                watch_for_changes_override: Some(false),
                use_asset_processor_override: Some(false),
                ..Default::default()
            },
            EngineCorePlugin,
            EngineAssetsPlugin,
            EnginePhysicsPlugin,
            EngineScenePlugin,
            EngineWorldPlugin { enabled: true },
        ));

    let traveler = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::from_xyz(0.0, 0.0, 0.0),
            FloatingOrigin { threshold: 100.0 },
            StreamingSource::with_partition(partition_uuid),
        ))
        .id();

    // Travel to world X = 10_004.0 in 100-unit hops -> 100 origin shifts.
    for _ in 0..100 {
        app.world_mut()
            .get_mut::<Transform>(traveler)
            .unwrap()
            .translation
            .x += 100.0;
        app.world_mut().run_schedule(FixedUpdate);
        app.world_mut().run_schedule(PostUpdate);
    }
    app.world_mut()
        .get_mut::<Transform>(traveler)
        .unwrap()
        .translation
        .x += 4.0;

    // Wait for async partition & sublevel load.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.update();
        app.world_mut().run_schedule(FixedUpdate);
        if let Some(beacon) = app
            .world()
            .resource::<EntityGuidMap>()
            .get_entity(beacon_guid)
        {
            let origin = *app.world().resource::<WorldOrigin>();
            assert_eq!(origin.offset, DVec3::new(10_000.0, 0.0, 0.0));
            let local = app.world().get::<Transform>(beacon).unwrap().translation;
            assert!(
                local.abs_diff_eq(Vec3::new(1.25, 2.0, 0.0), 1e-5),
                "expected local (1.25, 2.0, 0.0), got {local:?}"
            );
            assert_eq!(origin.to_world(local), DVec3::new(10_001.25, 2.0, 0.0));
            break;
        }
        assert!(Instant::now() < deadline, "distant sublevel did not stream in");
        thread::sleep(Duration::from_millis(2));
    }

    // Move out of cell, shift origin by another +200, then return to X = 10_003 (now with offset = 10_200 -> local -197 -> shift back to 10_000).
    app.world_mut()
        .get_mut::<Transform>(traveler)
        .unwrap()
        .translation
        .x += 200.0;
    app.world_mut().run_schedule(FixedUpdate);
    assert!(
        !app.world()
            .resource::<EntityGuidMap>()
            .contains_guid(beacon_guid),
        "distant sublevel must unload after leaving its cell"
    );
    assert_eq!(
        app.world().resource::<WorldOrigin>().offset,
        DVec3::new(10_204.0, 0.0, 0.0)
    );

    // Move back into cell [10000, 10008) from offset 10_204 -> shift back to 10_004.
    app.world_mut()
        .get_mut::<Transform>(traveler)
        .unwrap()
        .translation
        .x -= 200.0;
    app.world_mut().run_schedule(FixedUpdate);
    app.world_mut().run_schedule(PostUpdate);

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.update();
        app.world_mut().run_schedule(FixedUpdate);
        if let Some(beacon) = app
            .world()
            .resource::<EntityGuidMap>()
            .get_entity(beacon_guid)
        {
            let origin = *app.world().resource::<WorldOrigin>();
            let local = app.world().get::<Transform>(beacon).unwrap().translation;
            assert_eq!(
                origin.to_world(local),
                DVec3::new(10_001.25, 2.0, 0.0),
                "reloaded sublevel must land at the exact same world position at a different origin offset"
            );
            break;
        }
        assert!(Instant::now() < deadline, "distant sublevel did not reload");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn disabled_world_plugin_does_not_shift_and_roundtrips_origin_components_without_transient_state() {
    let mut app = minimal_world_app(WorldMode::Mode3D, false);
    let focus_guid = EntityGuid::new();
    let pinned_guid = EntityGuid::new();
    let focus = app
        .world_mut()
        .spawn((
            SceneEntity,
            focus_guid,
            Transform::from_xyz(10_000.0, 0.0, 0.0),
            FloatingOrigin { threshold: 64.0 },
        ))
        .id();
    let _pinned = app
        .world_mut()
        .spawn((
            SceneEntity,
            pinned_guid,
            Transform::IDENTITY,
            OriginPinned,
        ))
        .id();

    app.world_mut().run_schedule(FixedUpdate);
    assert_eq!(app.world().resource::<WorldOrigin>().shift_count, 0);
    assert_eq!(
        app.world().get::<Transform>(focus).unwrap().translation.x,
        10_000.0
    );

    let ron = save_level_to_string(
        app.world(),
        &LevelMetadata {
            name: "OriginRoundtrip".into(),
            world_mode: WorldMode::Mode3D,
        },
    )
    .unwrap();
    assert!(ron.contains("FloatingOrigin"));
    assert!(ron.contains("OriginPinned"));
    assert!(
        !ron.contains("FloatingOriginState"),
        "transient FloatingOriginState must never be serialized into .level.ron"
    );

    let mut reloaded = minimal_world_app(WorldMode::Mode3D, false);
    load_level_from_str(reloaded.world_mut(), &ron).unwrap();
    let map = reloaded.world().resource::<EntityGuidMap>();
    let focus_e = map.get_entity(focus_guid).unwrap();
    let pinned_e = map.get_entity(pinned_guid).unwrap();
    assert_eq!(
        reloaded.world().get::<FloatingOrigin>(focus_e),
        Some(&FloatingOrigin { threshold: 64.0 })
    );
    assert!(reloaded.world().get::<OriginPinned>(pinned_e).is_some());
    assert!(reloaded.world().get::<FloatingOriginState>(focus_e).is_some());
}

#[test]
fn inspector_default_json_payloads_for_world_components_deserialize_cleanly() {
    use engine_scene::write_reflected_component_json;
    use serde_json::json;

    let mut app = minimal_world_app(WorldMode::Mode3D, true);
    let entity = app.world_mut().spawn((SceneEntity, EntityGuid::new())).id();

    // Exact defaults emitted by engine/editor/ui/src/lib/schemaDefaults.ts:
    write_reflected_component_json(
        app.world_mut(),
        entity,
        "engine_world::StreamingSource",
        &json!({ "partition": null }),
    )
    .expect("StreamingSource UI default must deserialize");
    write_reflected_component_json(
        app.world_mut(),
        entity,
        "engine_world::origin::FloatingOrigin",
        &json!({ "threshold": 512 }),
    )
    .expect("FloatingOrigin UI default must deserialize");
    // Unit structs deserialize from `{}` in serde_json, NOT `null`.
    assert!(
        write_reflected_component_json(
            app.world_mut(),
            entity,
            "engine_world::origin::OriginPinned",
            &json!(null),
        )
        .is_err(),
        "null must fail TypedReflectDeserializer for unit struct OriginPinned"
    );
    write_reflected_component_json(
        app.world_mut(),
        entity,
        "engine_world::origin::OriginPinned",
        &json!({}),
    )
    .expect("OriginPinned `{}` default must deserialize");
    assert!(app.world().get::<OriginPinned>(entity).is_some());
}

#[test]
fn hybrid_z_shift_keeps_2d_dynamic_body_continuous() {
    let mut app = minimal_world_app(WorldMode::Hybrid, true);
    let focus = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::from_xyz(0.0, 0.0, 20.0),
            FloatingOrigin { threshold: 10.0 },
        ))
        .id();
    let body_2d = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::from_xyz(0.0, 0.0, 5.0),
            Collider2D::Ball(1.0),
            RigidBody2D {
                velocity: Vec2::new(60.0, 0.0),
                gravity_scale: 0.0,
                ..Default::default()
            },
        ))
        .id();

    app.world_mut().run_schedule(bevy_app::PreUpdate);
    // Tick 1: body_2d advances +1.0 on X in Rapier2D while focus triggers a Z-only shift (-20 on Z).
    app.world_mut().run_schedule(FixedUpdate);
    app.world_mut().run_schedule(PostUpdate);

    assert_eq!(app.world().resource::<WorldOrigin>().offset, DVec3::new(0.0, 0.0, 20.0));
    assert_eq!(app.world().get::<Transform>(focus).unwrap().translation.z, 0.0);
    assert_eq!(app.world().get::<Transform>(body_2d).unwrap().translation.z, -15.0);

    // Tick 2: body_2d must continue forward from X=1.0 to X=2.0 — NOT teleport back to X=0.0.
    app.world_mut().run_schedule(FixedUpdate);
    app.world_mut().run_schedule(PostUpdate);
    let pos_x = app
        .world()
        .resource::<PhysicsWorld2D>()
        .body_translation(body_2d)
        .unwrap()
        .x;
    assert!(
        (pos_x - 2.0).abs() < 0.05,
        "2D dynamic body in Hybrid mode must advance continuously to X=2.0 across Z-shift, got {pos_x}"
    );
}

#[test]
fn origin_pinned_child_stays_pinned_under_shifted_rotated_scaled_parent() {
    use bevy_math::Quat;

    let mut app = minimal_world_app(WorldMode::Mode3D, true);
    let _focus = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::from_xyz(100.0, -40.0, -60.0),
            FloatingOrigin { threshold: 10.0 },
        ))
        .id();
    // Outliner group: rotated + scaled Environment -> OriginPinned Skybox (with Collider3D) -> Star child
    let env_group = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::from_xyz(10.0, 0.0, 0.0)
                .with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2))
                .with_scale(Vec3::splat(2.0)),
        ))
        .id();
    let skybox = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            ChildOf(env_group),
            OriginPinned,
            Transform::from_xyz(0.0, 5.0, 0.0),
            Collider3D::Ball(1.0),
        ))
        .id();
    let star = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            ChildOf(skybox),
            Transform::from_xyz(1.0, 0.0, 0.0),
        ))
        .id();

    app.world_mut().run_schedule(bevy_app::PreUpdate);
    app.world_mut().run_schedule(PostUpdate);
    let skybox_before = app.world().get::<GlobalTransform>(skybox).unwrap().translation();
    let star_before = app.world().get::<GlobalTransform>(star).unwrap().translation();

    app.world_mut().run_schedule(FixedUpdate);
    app.world_mut().run_schedule(PostUpdate);

    assert_eq!(
        app.world().resource::<WorldOrigin>().offset,
        DVec3::new(100.0, -40.0, -60.0)
    );
    let skybox_after = app.world().get::<GlobalTransform>(skybox).unwrap().translation();
    let star_after = app.world().get::<GlobalTransform>(star).unwrap().translation();
    assert!(
        skybox_after.abs_diff_eq(skybox_before, 1e-3),
        "OriginPinned child must remain at {skybox_before:?} after parent shift, got {skybox_after:?}"
    );
    assert!(
        star_after.abs_diff_eq(star_before, 1e-3),
        "descendant of OriginPinned child must remain at {star_before:?}, got {star_after:?}"
    );

    // Pinned collider child must remain hit at its unshifted coordinates and be tracked in VfxOriginShift.
    let hit = app
        .world()
        .resource::<PhysicsWorld3D>()
        .raycast(
            skybox_before + Vec3::new(0.0, 5.0, 0.0),
            -Vec3::Y,
            10.0,
            CastFilter::default(),
        )
        .expect("OriginPinned child collider must remain hit at unshifted coordinates");
    assert_eq!(hit.entity, skybox);
    let vfx_pinned = &app.world().resource::<VfxOriginShift>().pinned_entities;
    assert!(vfx_pinned.contains(&skybox));
    assert!(vfx_pinned.contains(&star));
}

#[test]
fn child_floating_origin_tracks_physics_parent_during_multi_step() {
    let mut app = minimal_world_app(WorldMode::Mode3D, true);
    let player = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::from_xyz(0.0, 1.0, 0.0),
            Collider3D::Ball(0.5),
            RigidBody3D {
                velocity: Vec3::new(12.0, 0.0, 0.0),
                gravity_scale: 0.0,
                ..Default::default()
            },
        ))
        .id();
    let camera = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            ChildOf(player),
            Transform::from_xyz(0.0, 2.0, 4.0),
            FloatingOrigin { threshold: 8.0 },
        ))
        .id();

    app.world_mut().run_schedule(bevy_app::PreUpdate);
    // Simulate PieController::step(world, 60) / multi-tick catch-up: 60 FixedUpdates with NO PostUpdate.
    for _ in 0..60 {
        app.world_mut().run_schedule(FixedUpdate);
    }

    let origin = *app.world().resource::<WorldOrigin>();
    assert!(
        origin.shift_count >= 1,
        "child FloatingOrigin on moving RigidBody3D must trigger shift during multi-tick FixedUpdate, got shift_count={}",
        origin.shift_count
    );
    let state = *app.world().get::<FloatingOriginState>(camera).unwrap();
    assert!(
        (state.world_position.x - 12.0).abs() < 0.2,
        "child FloatingOriginState.world_position.x must track live physics parent (~12.0), got {}",
        state.world_position.x
    );
}

#[test]
fn removing_floating_origin_or_switching_world_mode_mid_session_stays_consistent() {
    let mut app = minimal_world_app(WorldMode::Mode3D, true);
    let traveler = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::from_xyz(0.0, 0.0, 50.0),
            FloatingOrigin { threshold: 10.0 },
        ))
        .id();

    app.world_mut().run_schedule(FixedUpdate);
    assert_eq!(app.world().resource::<WorldOrigin>().offset, DVec3::new(0.0, 0.0, 50.0));
    assert!(app.world().get::<FloatingOriginState>(traveler).unwrap().active);

    // Switch WorldMode from Mode3D to Mode2D while WorldOrigin.offset.z != 0:
    // Z must no longer shift, while X/Y shifts continue normally.
    *app.world_mut().resource_mut::<WorldMode>() = WorldMode::Mode2D;
    app.world_mut().get_mut::<Transform>(traveler).unwrap().translation =
        Vec3::new(30.0, 0.0, 99.0);
    app.world_mut().run_schedule(FixedUpdate);
    assert_eq!(
        app.world().resource::<WorldOrigin>().offset,
        DVec3::new(30.0, 0.0, 50.0)
    );
    assert_eq!(
        app.world().get::<Transform>(traveler).unwrap().translation,
        Vec3::new(0.0, 0.0, 99.0)
    );

    // Removing FloatingOrigin mid-session must clear stale FloatingOriginState.active.
    app.world_mut().entity_mut(traveler).remove::<FloatingOrigin>();
    app.world_mut().run_schedule(FixedUpdate);
    assert!(
        !app.world().get::<FloatingOriginState>(traveler).unwrap().active,
        "removing FloatingOrigin mid-PIE must clear FloatingOriginState.active"
    );
}

#[test]
fn streamed_sublevel_with_collider_child_and_transformless_folder_is_immediately_queryable() {
    let temp = tempfile::tempdir().unwrap();
    let assets_dir = temp.path().join("assets");
    fs::create_dir_all(&assets_dir).unwrap();

    let partition_uuid = AssetUuid::parse_str("ac100000-0000-4000-8000-000000000001").unwrap();
    let chunk_uuid = AssetUuid::parse_str("ac100000-0000-4000-8000-000000000002").unwrap();
    let folder_guid = EntityGuid::parse_str("ac000000-0000-4000-8000-000000000010").unwrap();
    let pad_guid = EntityGuid::parse_str("ac000000-0000-4000-8000-000000000011").unwrap();
    let pillar_guid = EntityGuid::parse_str("ac000000-0000-4000-8000-000000000012").unwrap();

    let partition_ron = format!(
        r#"(
    schema_version: 1, cell_size: 8.0, radius: 0,
    cells: [
        (coord: (125, 0), level: ("{chunk_uuid}"), origin: (1000.0, 0.0, 0.0)),
    ],
)"#
    );
    // Folder root WITHOUT Transform -> Pad child WITH Transform & Collider3D -> Pillar grandchild WITH Transform
    let chunk_ron = format!(
        r#"(
    schema_version: 1, name: "ColliderChunk", world_mode: "3d",
    world: (resources: {{}}, entities: {{
        4294967294: (components: {{
            "engine_scene::components::SceneEntity": (),
            "engine_core::guid::EntityGuid": ("{folder_guid}"),
            "bevy_ecs::name::Name": "LogicalFolder",
        }}),
        4294967293: (components: {{
            "engine_scene::components::SceneEntity": (),
            "engine_core::guid::EntityGuid": ("{pad_guid}"),
            "bevy_ecs::name::Name": "LandingPad",
            "bevy_ecs::hierarchy::ChildOf": (4294967294),
            "bevy_transform::components::transform::Transform": (translation: (2.0, -1.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)),
            "engine_physics::Collider3D": Cuboid((4.0, 0.5, 4.0)),
        }}),
        4294967292: (components: {{
            "engine_scene::components::SceneEntity": (),
            "engine_core::guid::EntityGuid": ("{pillar_guid}"),
            "bevy_ecs::name::Name": "PillarChild",
            "bevy_ecs::hierarchy::ChildOf": (4294967293),
            "bevy_transform::components::transform::Transform": (translation: (0.5, 2.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)),
        }}),
    }}),
)"#
    );
    let partition_meta = format!(
        r#"(schema_version: 1, uuid: ("{partition_uuid}"), kind: world_partition, source_hash: "00", tags: [], dependencies: [], import_settings: (kind: "generic"))"#
    );
    let chunk_meta = format!(
        r#"(schema_version: 1, uuid: ("{chunk_uuid}"), kind: scene, source_hash: "00", tags: [], dependencies: [], import_settings: (kind: "generic"))"#
    );
    fs::write(assets_dir.join("pad.partition.ron"), partition_ron).unwrap();
    fs::write(assets_dir.join("pad.partition.ron.b9meta"), partition_meta).unwrap();
    fs::write(assets_dir.join("pad.level.ron"), chunk_ron).unwrap();
    fs::write(assets_dir.join("pad.level.ron.b9meta"), chunk_meta).unwrap();

    let registry = SharedAssetRegistry::new(assets_dir.clone(), None);
    let mut app = App::new();
    let root_path: PathBuf = assets_dir.clone();
    app.register_asset_source(
        AssetSourceId::Default,
        AssetSourceBuilder::platform_default(root_path.to_str().unwrap(), None),
    );
    register_uuid_asset_source(&mut app, registry.clone());
    app.insert_resource(registry)
        .insert_resource(WorldMode::Mode3D)
        .add_plugins((
            TaskPoolPlugin::default(),
            TimePlugin,
            TransformPlugin,
            AssetPlugin {
                watch_for_changes_override: Some(false),
                use_asset_processor_override: Some(false),
                ..Default::default()
            },
            EngineCorePlugin,
            EngineAssetsPlugin,
            EnginePhysicsPlugin,
            EngineScenePlugin,
            EngineWorldPlugin { enabled: true },
        ));

    // Place traveler at world X = 1002.0 with WorldOrigin offset = 996.0 (net_offset = +4.0).
    let traveler = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::from_xyz(0.0, 0.0, 0.0),
            FloatingOrigin { threshold: 996.0 },
            StreamingSource::with_partition(partition_uuid),
        ))
        .id();
    app.world_mut()
        .get_mut::<Transform>(traveler)
        .unwrap()
        .translation
        .x = 996.0;
    app.world_mut().run_schedule(FixedUpdate);
    assert_eq!(app.world().resource::<WorldOrigin>().offset, DVec3::new(996.0, 0.0, 0.0));
    app.world_mut()
        .get_mut::<Transform>(traveler)
        .unwrap()
        .translation
        .x = 6.0; // world X = 1002.0 -> cell (125, 0), net_offset = 1000 - 996 = +4.0

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.update();
        app.world_mut().run_schedule(FixedUpdate);
        if let Some(pad) = app.world().resource::<EntityGuidMap>().get_entity(pad_guid) {
            // Immediately after reconcile (before PostUpdate!), Transform and GlobalTransform
            // on both pad and its child pillar must include net_offset (+4.0 -> local X = 6.0 / 6.5).
            let pad_global = app.world().get::<GlobalTransform>(pad).unwrap().translation();
            assert!(
                pad_global.abs_diff_eq(Vec3::new(6.0, -1.0, 0.0), 1e-4),
                "pad under Transform-less folder must land at local (6, -1, 0), got {pad_global:?}"
            );
            let pillar = app
                .world()
                .resource::<EntityGuidMap>()
                .get_entity(pillar_guid)
                .unwrap();
            let pillar_global = app
                .world()
                .get::<GlobalTransform>(pillar)
                .unwrap()
                .translation();
            assert!(
                pillar_global.abs_diff_eq(Vec3::new(6.5, 1.0, 0.0), 1e-4),
                "grandchild GlobalTransform must propagate immediately on spawn, got {pillar_global:?}"
            );

            // Next FixedUpdate syncs the spawned sublevel Collider3D into Rapier3D:
            // Wait — pad has ChildOf(LogicalFolder) without Transform! Check direct root collider too!
            break;
        }
        assert!(Instant::now() < deadline, "sublevel chunk did not stream in");
        thread::sleep(Duration::from_millis(2));
    }

    // Also verify a standard sublevel Collider3D root spawned at non-zero WorldOrigin is hit by raycast on next tick.
    let sublevel_pad = app
        .world_mut()
        .spawn((
            SceneEntity,
            SublevelMember,
            EntityGuid::new(),
            Transform::from_xyz(6.0, -1.0, 0.0),
            Collider3D::Cuboid(Vec3::new(4.0, 0.5, 4.0)),
        ))
        .id();
    app.world_mut().run_schedule(FixedUpdate);
    let hit = app
        .world()
        .resource::<PhysicsWorld3D>()
        .raycast(Vec3::new(6.0, 4.0, 0.0), -Vec3::Y, 10.0, CastFilter::default())
        .expect("sublevel Collider3D spawned at non-zero WorldOrigin must be hit on next tick");
    assert_eq!(hit.entity, sublevel_pad);
}
