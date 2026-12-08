//! End-to-end BRP & PIE integration tests for Stage 10.3 Terrain & Foliage authoring in
//! `engine_editor_bridge`.

use std::{
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use bevy_app::{App, Update};
use bevy_asset::Assets;
use bevy_ecs::prelude::*;
use bevy_mesh::{Mesh, MeshPlugin, VertexAttributeValues};
use bevy_remote::RemoteMethods;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use bevy_transform::{components::Transform, TransformPlugin};
use engine_assets::{
    configure_asset_plugin_for_project, register_uuid_asset_source, AssetRegistry,
    EngineAssetsPlugin, SharedAssetRegistry,
};
use engine_core::{AssetUuid, EngineCorePlugin, EntityGuid, EntityGuidMap, ProjectPaths, WorldMode};
use engine_editor_bridge::{brp::build_remote_plugin, PieController, PieSessionState};
use engine_physics::{EnginePhysicsPlugin, PhysicsOptions};
use engine_project_settings::TerrainSettings;
use engine_protocol::METHOD_ASSET_SPAWN_IN_VIEWPORT;
use engine_scene::{
    despawn_subtree, load_level_from_str, respawn_subtree_from_snapshot, save_prefab_to_file,
    snapshot_subtree, EngineScenePlugin,
};
use engine_terrain::{
    EngineTerrainPlugin, FoliageAsset, FoliageInstanceEntity, TerrainAsset, TerrainBrushTool,
    TerrainChunk, TerrainColliderChild, TerrainLiveState, TerrainOptions,
};
use serde_json::{json, Value};

fn build_editor_app(project_root: PathBuf) -> App {
    let assets_dir = project_root.join("assets");
    let scenes_dir = project_root.join("scenes");
    let scripts_dir = project_root.join("scripts");
    std::fs::create_dir_all(&assets_dir).unwrap();
    std::fs::create_dir_all(&scenes_dir).unwrap();
    std::fs::create_dir_all(&scripts_dir).unwrap();

    let paths = ProjectPaths {
        manifest_path: project_root.join("project.toml"),
        root_dir: project_root,
        assets_dir: assets_dir.clone(),
        scenes_dir: scenes_dir.clone(),
        scripts_dir,
    };
    let shared = SharedAssetRegistry::new(assets_dir, Some(scenes_dir));
    let (asset_plugin, _) = configure_asset_plugin_for_project(&paths, false);

    let mut app = App::new();
    app.insert_resource(WorldMode::Mode3D)
        .insert_resource(paths)
        .insert_resource(shared.clone())
        .insert_resource(PhysicsOptions {
            simulate: false,
            debug: false,
        })
        .insert_resource(TerrainOptions::from_settings(
            TerrainSettings {
                enabled: true,
                max_foliage_instances: 4096,
            },
            true,
        ));
    register_uuid_asset_source(&mut app, shared);
    app.add_plugins((
        bevy_app::TaskPoolPlugin::default(),
        TimePlugin,
        TransformPlugin,
        asset_plugin,
        EngineCorePlugin,
        EngineAssetsPlugin,
        EngineScenePlugin,
        EnginePhysicsPlugin,
        EngineTerrainPlugin,
        build_remote_plugin(),
    ));
    app.init_resource::<PieSessionState>();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1.0 / 60.0,
    )));
    app
}

fn call_brp_raw(
    app: &mut App,
    method: &str,
    params: Option<Value>,
) -> Result<Value, bevy_remote::BrpError> {
    let sys_id = match *app
        .world()
        .resource::<RemoteMethods>()
        .get(method)
        .unwrap_or_else(|| panic!("BRP method '{method}' not registered"))
    {
        bevy_remote::RemoteMethodSystemId::Instant(id) => id,
        bevy_remote::RemoteMethodSystemId::Watching(_) => panic!("unexpected watching method"),
    };
    app.world_mut()
        .run_system_with(sys_id, params)
        .expect("BRP system run failed")
}

fn call_brp(app: &mut App, method: &str, params: Option<Value>) -> Value {
    call_brp_raw(app, method, params)
        .unwrap_or_else(|err| panic!("BRP '{method}' failed: {}", err.message))
}

fn pump_until(app: &mut App, mut cond: impl FnMut(&mut App) -> bool, label: &str) {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        app.update();
        if cond(app) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for: {label}");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn terrain_and_foliage_brp_sculpt_scatter_undo_redo_save_and_pie_guard() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = build_editor_app(tmp.path().to_path_buf());
    app.world_mut()
        .resource_mut::<AssetRegistry>()
        .scan_all()
        .unwrap();

    // 1. Create a Terrain asset + spawn its entity via BRP.
    let created = call_brp(
        &mut app,
        "engine.terrain.create",
        Some(json!({
            "relative_path": "terrain/test_hills",
            "rows": 17,
            "columns": 17,
            "size": [32.0, 32.0],
            "spawn_entity": true,
            "name": "Test Hills"
        })),
    );
    let terrain_guid = created["entity_guid"].as_str().unwrap().to_owned();
    let terrain_uuid = AssetUuid::parse_str(created["record"]["uuid"].as_str().unwrap()).unwrap();
    assert!(tmp.path().join("assets/terrain/test_hills.terrain.ron").is_file());
    assert!(tmp
        .path()
        .join("assets/terrain/test_hills.terrain.ron.b9meta")
        .is_file());

    pump_until(
        &mut app,
        |a| {
            let info = call_brp(a, "engine.terrain.inspect", Some(json!({ "entity_guid": terrain_guid })));
            info["loaded"].as_bool() == Some(true) && info["has_collider"].as_bool() == Some(true)
        },
        "terrain asset hydration & collider creation",
    );

    // 2. Sculpt height + paint layer via BRP, verify height & undo/redo!
    let stroke = call_brp(
        &mut app,
        "engine.terrain.apply_brush",
        Some(json!({
            "entity_guid": terrain_guid,
            "center_xz": [0.0, 0.0],
            "brush": {
                "mode": "raise",
                "radius": 6.0,
                "strength": 3.0,
                "falloff": "smooth"
            }
        })),
    );
    assert!(stroke["modified_vertices"].as_u64().unwrap() > 0);
    assert_eq!(stroke["heights_changed"].as_bool(), Some(true));

    let info_after = call_brp(
        &mut app,
        "engine.terrain.inspect",
        Some(json!({ "entity_guid": terrain_guid })),
    );
    assert!(info_after["height_max"].as_f64().unwrap() >= 2.9);
    assert_eq!(info_after["unsaved_edits"].as_bool(), Some(true));
    assert_eq!(info_after["can_undo"].as_bool(), Some(true));

    let undone = call_brp(
        &mut app,
        "engine.terrain.undo",
        Some(json!({ "entity_guid": terrain_guid })),
    );
    assert_eq!(undone["applied"].as_bool(), Some(true));
    let info_undone = call_brp(
        &mut app,
        "engine.terrain.inspect",
        Some(json!({ "entity_guid": terrain_guid })),
    );
    assert!(info_undone["height_max"].as_f64().unwrap().abs() < 1e-3);

    let redone = call_brp(
        &mut app,
        "engine.terrain.redo",
        Some(json!({ "entity_guid": terrain_guid })),
    );
    assert_eq!(redone["applied"].as_bool(), Some(true));

    // Save sculpted terrain to disk and confirm file updates.
    let saved = call_brp(
        &mut app,
        "engine.terrain.save",
        Some(json!({ "entity_guid": terrain_guid })),
    );
    assert_eq!(saved["saved"].as_bool(), Some(true));
    let reloaded_disk =
        engine_terrain::load_terrain_from_file(&tmp.path().join("assets/terrain/test_hills.terrain.ron"))
            .unwrap();
    assert!(reloaded_disk.sample_height_local(0.0, 0.0).unwrap() >= 2.9);

    // 3. Create Foliage asset + spawn entity via viewport drop (`METHOD_ASSET_SPAWN_IN_VIEWPORT`)!
    let f_created = call_brp(
        &mut app,
        "engine.foliage.create",
        Some(json!({
            "relative_path": "terrain/test_foliage",
            "spawn_entity": false
        })),
    );
    let foliage_uuid = f_created["record"]["uuid"].as_str().unwrap().to_owned();
    let dropped = call_brp(
        &mut app,
        METHOD_ASSET_SPAWN_IN_VIEWPORT,
        Some(json!({
            "uuid": foliage_uuid,
            "x": 120.0,
            "y": 120.0
        })),
    );
    let foliage_guid = dropped["guid"].as_str().unwrap().to_owned();

    pump_until(
        &mut app,
        |a| {
            let info = call_brp(
                a,
                "engine.foliage.inspect",
                Some(json!({ "entity_guid": foliage_guid })),
            );
            info["loaded"].as_bool() == Some(true)
        },
        "foliage asset load",
    );

    // Scatter species 0 onto linked terrain, hydrate instances, undo/redo, and save.
    let scattered = call_brp(
        &mut app,
        "engine.foliage.scatter",
        Some(json!({
            "entity_guid": foliage_guid,
            "species_index": 0,
            "target_count": 35,
            "seed": 99,
            "clear_existing_species": true
        })),
    );
    let placed = scattered["placed"].as_u64().unwrap() as usize;
    assert!(placed >= 10);
    app.update();
    let hydrated = app
        .world_mut()
        .query_filtered::<Entity, With<FoliageInstanceEntity>>()
        .iter(app.world())
        .count();
    assert_eq!(hydrated, placed);

    let f_saved = call_brp(
        &mut app,
        "engine.foliage.save",
        Some(json!({ "entity_guid": foliage_guid })),
    );
    assert_eq!(f_saved["saved"].as_bool(), Some(true));

    // 4. Arm viewport brush tool, then enter PIE -> brush tool MUST auto-deactivate and edits rejected!
    let _ = call_brp(
        &mut app,
        "engine.terrain.tool_state",
        Some(json!({
            "target": "terrain",
            "target_entity": terrain_guid
        })),
    );
    assert!(app.world().resource::<TerrainBrushTool>().is_active());

    PieController::play(app.world_mut()).unwrap();
    assert!(
        !app.world().resource::<TerrainBrushTool>().is_active(),
        "entering PIE must disarm active viewport brush tool"
    );
    assert!(
        call_brp_raw(
            &mut app,
            "engine.terrain.apply_brush",
            Some(json!({
                "entity_guid": terrain_guid,
                "center_xz": [0.0, 0.0],
                "brush": { "mode": "raise", "radius": 3.0, "strength": 1.0 }
            })),
        )
        .is_err(),
        "terrain edits must be rejected during PIE"
    );
    assert!(
        call_brp_raw(
            &mut app,
            "engine.foliage.scatter",
            Some(json!({
                "entity_guid": foliage_guid,
                "species_index": 0,
                "target_count": 10
            })),
        )
        .is_err(),
        "foliage edits must be rejected during PIE"
    );
    PieController::stop(app.world_mut()).unwrap();
    let _ = (terrain_uuid, Update);
}

#[test]
fn sandbox_3d_terrain_foliage_pie_step_and_stop_restores_ball() {
    let sample_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../samples/sandbox_3d");
    let mut app = build_editor_app(sample_root.clone());
    app.world_mut()
        .resource_mut::<AssetRegistry>()
        .scan_all()
        .unwrap();

    let scene_ron =
        std::fs::read_to_string(sample_root.join("scenes/terrain_foliage.level.ron")).unwrap();
    load_level_from_str(app.world_mut(), &scene_ron).unwrap();

    pump_until(
        &mut app,
        |a| {
            let has_col = a
                .world_mut()
                .query_filtered::<Entity, With<TerrainColliderChild>>()
                .iter(a.world())
                .count()
                == 1;
            let has_foliage = a
                .world_mut()
                .query_filtered::<Entity, With<FoliageInstanceEntity>>()
                .iter(a.world())
                .count()
                >= 100;
            has_col && has_foliage
        },
        "sandbox_3d terrain_foliage hydration",
    );

    let ball_guid = EntityGuid::parse_str("ed200000-0000-4000-8000-000000000103").unwrap();
    let initial_y = {
        let ball = app
            .world()
            .resource::<EntityGuidMap>()
            .get_entity(ball_guid)
            .unwrap();
        app.world().get::<Transform>(ball).unwrap().translation.y
    };
    assert!((initial_y - 8.0).abs() < 1e-3);

    PieController::step(app.world_mut(), 120).unwrap();

    let after_step_pos = {
        let ball = app
            .world()
            .resource::<EntityGuidMap>()
            .get_entity(ball_guid)
            .unwrap();
        app.world().get::<Transform>(ball).unwrap().translation
    };
    let terrain_ground = app
        .world()
        .resource::<Assets<TerrainAsset>>()
        .iter()
        .next()
        .and_then(|(_, t)| t.sample_height_local(after_step_pos.x, after_step_pos.z))
        .unwrap();
    assert!(
        after_step_pos.y < initial_y - 1.0 && after_step_pos.y > terrain_ground + 0.35,
        "ball should fall and rest on terrain heightfield during PIE step (pos={after_step_pos:?}, ground={terrain_ground})"
    );
    assert!(!app.world().resource::<Assets<FoliageAsset>>().is_empty());

    PieController::stop(app.world_mut()).unwrap();
    let restored_y = {
        let ball = app
            .world()
            .resource::<EntityGuidMap>()
            .get_entity(ball_guid)
            .unwrap();
        app.world().get::<Transform>(ball).unwrap().translation.y
    };
    assert!(
        (restored_y - initial_y).abs() < 1e-4,
        "PIE Stop must restore ball back to y={initial_y}, got {restored_y}"
    );
}

#[test]
fn incremental_chunk_rebuilds_unsaved_pie_persistence_delete_undo_prefab_and_remapping() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = build_editor_app(tmp.path().to_path_buf());
    app.add_plugins(MeshPlugin);
    app.world_mut()
        .resource_mut::<AssetRegistry>()
        .scan_all()
        .unwrap();

    // 1. Create a 33x33 terrain (with default chunk_cells = 32 -> adjust chunk_cells to 16 for 2x2 chunks).
    let created = call_brp(
        &mut app,
        "engine.terrain.create",
        Some(json!({
            "relative_path": "terrain/chunked",
            "rows": 33,
            "columns": 33,
            "size": [32.0, 32.0],
            "spawn_entity": true,
            "name": "Chunked Terrain"
        })),
    );
    let terrain_guid_str = created["entity_guid"].as_str().unwrap().to_owned();
    let terrain_guid = EntityGuid::parse_str(&terrain_guid_str).unwrap();

    // Wait for hydration, then switch chunk_cells to 16 so we have 4 distinct chunks ([0,0]..[1,1]).
    pump_until(
        &mut app,
        |a| {
            let info = call_brp(
                a,
                "engine.terrain.inspect",
                Some(json!({ "entity_guid": terrain_guid_str })),
            );
            info["loaded"].as_bool() == Some(true)
        },
        "initial chunked terrain load",
    );
    let terrain_entity = app
        .world()
        .resource::<EntityGuidMap>()
        .get_entity(terrain_guid)
        .unwrap();
    {
        let handle = app
            .world()
            .get::<TerrainLiveState>(terrain_entity)
            .unwrap()
            .handle
            .clone()
            .unwrap();
        let mut assets = app.world_mut().resource_mut::<Assets<TerrainAsset>>();
        assets.get_mut_untracked(&handle).unwrap().chunk_cells = 16;
    }
    app.update();
    app.update();

    let initial_chunks: std::collections::BTreeMap<[u32; 2], Entity> = app
        .world_mut()
        .query::<(Entity, &TerrainChunk)>()
        .iter(app.world())
        .map(|(e, c)| (c.coord, e))
        .collect();
    assert_eq!(initial_chunks.len(), 4, "33x33 with chunk_cells=16 must have 4 chunks");

    // 2. Corner Raise brush hitting ONLY chunk [0, 0] (center = [-12, -12], r = 2.0):
    //    Must rebuild incrementally WITHOUT despawning/respawning chunk entities!
    let stroke = call_brp(
        &mut app,
        "engine.terrain.apply_brush",
        Some(json!({
            "entity_guid": terrain_guid_str,
            "center_xz": [-12.0, -12.0],
            "brush": {
                "mode": "raise",
                "radius": 2.0,
                "strength": 4.0,
                "falloff": "smooth"
            }
        })),
    );
    assert_eq!(stroke["dirty_chunks"].as_u64(), Some(1));
    // Pump 3 full frames (including PostUpdate Assets::track_assets!) to prove NO spurious AssetEvent::Modified full_rebuild happens!
    for _ in 0..3 {
        app.update();
    }
    let after_raise_chunks: std::collections::BTreeMap<[u32; 2], Entity> = app
        .world_mut()
        .query::<(Entity, &TerrainChunk)>()
        .iter(app.world())
        .map(|(e, c)| (c.coord, e))
        .collect();
    assert_eq!(
        initial_chunks, after_raise_chunks,
        "incremental Raise brush must update dirty chunk mesh in-place without full chunk despawn/respawn"
    );
    // Verify corner chunk [0, 0] mesh actually updated while opposite chunk [1, 1] stayed flat!
    {
        let live = app.world().get::<TerrainLiveState>(terrain_entity).unwrap();
        let meshes = app.world().resource::<Assets<Mesh>>();
        let mesh_00 = meshes.get(&live.chunks[&[0, 0]].1).unwrap();
        let VertexAttributeValues::Float32x3(pos00) =
            mesh_00.attribute(Mesh::ATTRIBUTE_POSITION).unwrap()
        else {
            panic!("expected Float32x3 positions");
        };
        assert!(pos00.iter().any(|p| p[1] > 3.5), "chunk [0,0] must reflect raised peak");
        let mesh_11 = meshes.get(&live.chunks[&[1, 1]].1).unwrap();
        let VertexAttributeValues::Float32x3(pos11) =
            mesh_11.attribute(Mesh::ATTRIBUTE_POSITION).unwrap()
        else {
            panic!("expected Float32x3 positions");
        };
        assert!(pos11.iter().all(|p| p[1].abs() < 1e-4), "chunk [1,1] must remain untouched");
    }

    // 3. PaintLayer stroke must NOT trigger full chunk rebuild OR collider rebuild!
    let paint = call_brp(
        &mut app,
        "engine.terrain.apply_brush",
        Some(json!({
            "entity_guid": terrain_guid_str,
            "center_xz": [10.0, 10.0],
            "brush": {
                "mode": "paint_layer",
                "radius": 5.0,
                "strength": 1.0,
                "falloff": "flat",
                "layer_index": 2
            }
        })),
    );
    assert_eq!(paint["splat_changed"].as_bool(), Some(true));
    assert_eq!(paint["heights_changed"].as_bool(), Some(false));
    assert!(
        !app.world()
            .get::<TerrainLiveState>(terrain_entity)
            .unwrap()
            .collider_dirty,
        "PaintLayer must not dirty Rapier heightfield collider"
    );
    for _ in 0..3 {
        app.update();
    }
    let after_paint_chunks: std::collections::BTreeMap<[u32; 2], Entity> = app
        .world_mut()
        .query::<(Entity, &TerrainChunk)>()
        .iter(app.world())
        .map(|(e, c)| (c.coord, e))
        .collect();
    assert_eq!(
        initial_chunks, after_paint_chunks,
        "PaintLayer must never despawn/respawn terrain chunk meshes"
    );

    // 4. Delete + Undo (`snapshot_subtree` -> `despawn_subtree` -> `respawn_subtree_from_snapshot`)
    //    AND `save_prefab_to_file` on hydrated Terrain must NOT leak chunks/colliders or fail!
    let sub_snap = snapshot_subtree(app.world(), terrain_entity).unwrap();
    assert!(!sub_snap.ron.contains("Heightfield"), "subtree snapshot must exclude TerrainColliderChild");

    let prefab_path = tmp.path().join("assets/prefabs/chunked.prefab.ron");
    let (_, prefab_entity_count) = save_prefab_to_file(
        app.world_mut(),
        terrain_entity,
        &prefab_path,
        "prefabs/chunked.prefab.ron",
        Some("ChunkedPrefab"),
    )
    .expect("creating prefab from hydrated Terrain must ignore non-scene runtime chunks/colliders");
    assert_eq!(prefab_entity_count, 1);

    despawn_subtree(app.world_mut(), terrain_entity);
    assert_eq!(
        app.world_mut()
            .query_filtered::<Entity, With<TerrainColliderChild>>()
            .iter(app.world())
            .count(),
        0
    );
    let respawned = respawn_subtree_from_snapshot(app.world_mut(), &sub_snap).unwrap();
    app.update();
    app.update();
    assert_eq!(
        app.world_mut()
            .query_filtered::<Entity, With<TerrainColliderChild>>()
            .iter(app.world())
            .count(),
        1,
        "Undo of deleted Terrain must hydrate exactly 1 TerrainColliderChild (zero ghost colliders)"
    );
    let _ = respawned;

    // 5. Translate Terrain, then spawn Foliage via `METHOD_ASSET_SPAWN_IN_VIEWPORT` and verify it
    //    aligns transform and scatters cleanly!
    let terrain_entity = app
        .world()
        .resource::<EntityGuidMap>()
        .get_entity(terrain_guid)
        .unwrap();
    let moved_tfm = Transform::from_xyz(40.0, 3.0, -15.0);
    *app.world_mut().get_mut::<Transform>(terrain_entity).unwrap() = moved_tfm;

    // Re-apply an UNSAVED sculpt stroke at center (0, 0) for PIE persistence & undo-resnap checks!
    let _ = call_brp(
        &mut app,
        "engine.terrain.apply_brush",
        Some(json!({
            "entity_guid": terrain_guid_str,
            "center_xz": [0.0, 0.0],
            "brush": {
                "mode": "raise",
                "radius": 6.0,
                "strength": 5.0,
                "falloff": "flat"
            }
        })),
    );

    let f_created = call_brp(
        &mut app,
        "engine.foliage.create",
        Some(json!({
            "relative_path": "terrain/moved_foliage",
            "spawn_entity": false
        })),
    );
    let f_uuid = f_created["record"]["uuid"].as_str().unwrap().to_owned();
    let dropped = call_brp(
        &mut app,
        METHOD_ASSET_SPAWN_IN_VIEWPORT,
        Some(json!({
            "uuid": f_uuid,
            "x": 200.0,
            "y": 150.0
        })),
    );
    let foliage_guid_str = dropped["guid"].as_str().unwrap().to_owned();
    let foliage_guid = EntityGuid::parse_str(&foliage_guid_str).unwrap();
    let foliage_entity = app
        .world()
        .resource::<EntityGuidMap>()
        .get_entity(foliage_guid)
        .unwrap();
    assert_eq!(
        *app.world().get::<Transform>(foliage_entity).unwrap(),
        moved_tfm,
        "dropping .foliage.ron in viewport with a linked Terrain must align its Transform"
    );

    pump_until(
        &mut app,
        |a| {
            let info = call_brp(
                a,
                "engine.foliage.inspect",
                Some(json!({ "entity_guid": foliage_guid_str })),
            );
            info["loaded"].as_bool() == Some(true)
        },
        "moved foliage load",
    );

    // Scatter species 0 AND species 2 WITHOUT saving to disk yet!
    let _ = call_brp(
        &mut app,
        "engine.foliage.scatter",
        Some(json!({
            "entity_guid": foliage_guid_str,
            "species_index": 0,
            "target_count": 20,
            "seed": 11,
            "clear_existing_species": true
        })),
    );
    let sc2 = call_brp(
        &mut app,
        "engine.foliage.scatter",
        Some(json!({
            "entity_guid": foliage_guid_str,
            "species_index": 2,
            "target_count": 15,
            "seed": 22,
            "clear_existing_species": false
        })),
    );
    let sp2_count = sc2["placed"].as_u64().unwrap() as usize;
    assert!(sp2_count >= 5);
    app.update();

    // 6. Unsaved Terrain sculpt + unsaved Foliage + Undo stacks MUST survive PIE Play -> Step -> Stop!
    PieController::step(app.world_mut(), 10).unwrap();
    PieController::stop(app.world_mut()).unwrap();
    for _ in 0..5 {
        app.update();
    }
    let post_pie_terrain = call_brp(
        &mut app,
        "engine.terrain.inspect",
        Some(json!({ "entity_guid": terrain_guid_str })),
    );
    assert!(
        post_pie_terrain["height_max"].as_f64().unwrap() >= 4.9,
        "unsaved sculpted terrain height must survive PIE Stop! got {post_pie_terrain}"
    );
    assert_eq!(post_pie_terrain["unsaved_edits"].as_bool(), Some(true));
    assert_eq!(post_pie_terrain["can_undo"].as_bool(), Some(true));

    let post_pie_foliage = call_brp(
        &mut app,
        "engine.foliage.inspect",
        Some(json!({ "entity_guid": foliage_guid_str })),
    );
    assert!(post_pie_foliage["total_instances"].as_u64().unwrap() >= sp2_count as u64);
    assert_eq!(post_pie_foliage["unsaved_edits"].as_bool(), Some(true));
    assert_eq!(post_pie_foliage["can_undo"].as_bool(), Some(true));

    // 7. Undoing the terrain sculpt must automatically resnap linked foliage down to flat y = 0!
    let _ = call_brp(
        &mut app,
        "engine.terrain.undo",
        Some(json!({ "entity_guid": terrain_guid_str })),
    );
    app.update();
    {
        let t_entity = app
            .world()
            .resource::<EntityGuidMap>()
            .get_entity(terrain_guid)
            .unwrap();
        let f_entity = app
            .world()
            .resource::<EntityGuidMap>()
            .get_entity(foliage_guid)
            .unwrap();
        let t_handle = app
            .world()
            .get::<TerrainLiveState>(t_entity)
            .unwrap()
            .handle
            .clone()
            .unwrap();
        let f_handle = app
            .world()
            .get::<engine_terrain::FoliageLiveState>(f_entity)
            .unwrap()
            .handle
            .clone()
            .unwrap();
        let terrain = app.world().resource::<Assets<TerrainAsset>>().get(&t_handle).unwrap();
        let foliage = app.world().resource::<Assets<FoliageAsset>>().get(&f_handle).unwrap();
        for inst in &foliage.instances {
            let expected_y = terrain
                .sample_height_local(inst.position[0], inst.position[2])
                .unwrap();
            assert!(
                (inst.position[1] - expected_y).abs() < 1e-2,
                "terrain Undo must auto-resnap linked foliage to surface y={expected_y}, got {}",
                inst.position[1]
            );
        }
    }

    // 8. Species deletion with `source_indices` remaps surviving species indices without corruption!
    let pre_delete_info = call_brp(
        &mut app,
        "engine.foliage.inspect",
        Some(json!({ "entity_guid": foliage_guid_str })),
    );
    let sp0_before = pre_delete_info["species_counts"][0].as_u64().unwrap();
    let sp2_before = pre_delete_info["species_counts"][2].as_u64().unwrap();
    let old_species = pre_delete_info["species"].as_array().unwrap().clone();
    // Delete species #1 (Bush), keeping [0 (Grass), 2 (Tree), 3 (Rock)] -> new indices [0, 1, 2].
    let _ = call_brp(
        &mut app,
        "engine.foliage.update_species",
        Some(json!({
            "entity_guid": foliage_guid_str,
            "species": [old_species[0], old_species[2], old_species[3]],
            "source_indices": [0, 2, 3]
        })),
    );
    let post_delete_info = call_brp(
        &mut app,
        "engine.foliage.inspect",
        Some(json!({ "entity_guid": foliage_guid_str })),
    );
    assert_eq!(post_delete_info["species_counts"][0].as_u64(), Some(sp0_before));
    assert_eq!(post_delete_info["species_counts"][1].as_u64(), Some(sp2_before));

    // 9. Terrain layer deletion with `source_indices` remaps splat weights AND RollingHills respects `height_scale` & layer count!
    let _ = call_brp(
        &mut app,
        "engine.terrain.apply_brush",
        Some(json!({
            "entity_guid": terrain_guid_str,
            "center_xz": [10.0, 10.0],
            "brush": {
                "mode": "paint_layer",
                "radius": 5.0,
                "strength": 1.0,
                "falloff": "flat",
                "layer_index": 2
            }
        })),
    );
    let t_info = call_brp(
        &mut app,
        "engine.terrain.inspect",
        Some(json!({ "entity_guid": terrain_guid_str })),
    );
    let old_layers = t_info["layers"].as_array().unwrap().clone();
    // Delete layer #1 (Dirt), keeping [0 (Grass), 2 (Rock), 3 (Snow)] with height_scale = 2.0.
    // Layer 2 (Rock) painted at (10, 10) must remap cleanly to channel 1!
    let _ = call_brp(
        &mut app,
        "engine.terrain.update_layers",
        Some(json!({
            "entity_guid": terrain_guid_str,
            "layers": [old_layers[0], old_layers[2], old_layers[3]],
            "source_indices": [0, 2, 3],
            "height_scale": 2.0
        })),
    );
    {
        let t_entity = app
            .world()
            .resource::<EntityGuidMap>()
            .get_entity(terrain_guid)
            .unwrap();
        let t_handle = app
            .world()
            .get::<TerrainLiveState>(t_entity)
            .unwrap()
            .handle
            .clone()
            .unwrap();
        let terrain = app.world().resource::<Assets<TerrainAsset>>().get(&t_handle).unwrap();
        let splat = terrain.sample_splat_local(10.0, 10.0).unwrap();
        assert!(
            splat[1] > 0.85 && splat[2] < 0.05 && splat[3] < 0.01,
            "deleting layer 1 must remap Rock splat weights from channel 2 to channel 1, got {splat:?}"
        );
    }

    // Generate RollingHills with amplitude = 4.0 on this height_scale = 2.0, 3-layer terrain!
    let _ = call_brp(
        &mut app,
        "engine.terrain.generate",
        Some(json!({
            "entity_guid": terrain_guid_str,
            "action": { "kind": "rolling_hills", "amplitude": 4.0 }
        })),
    );
    let gen_info = call_brp(
        &mut app,
        "engine.terrain.inspect",
        Some(json!({ "entity_guid": terrain_guid_str })),
    );
    let max_h = gen_info["height_max"].as_f64().unwrap();
    assert!(
        max_h > 2.0 && max_h < 5.5,
        "RollingHills amplitude=4.0 with height_scale=2.0 must not double height (got max={max_h})"
    );
    {
        let t_entity = app
            .world()
            .resource::<EntityGuidMap>()
            .get_entity(terrain_guid)
            .unwrap();
        let t_handle = app
            .world()
            .get::<TerrainLiveState>(t_entity)
            .unwrap()
            .handle
            .clone()
            .unwrap();
        let terrain = app.world().resource::<Assets<TerrainAsset>>().get(&t_handle).unwrap();
        assert!(
            terrain.splat_weights.iter().all(|w| w[3] == 0),
            "3-layer terrain RollingHills auto-paint must leave channel 3 strictly 0"
        );
    }
}
