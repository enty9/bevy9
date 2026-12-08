//! Integration tests verifying Terrain heightfield/mesh/Rapier3D parity, brushes,
//! Foliage scatter/culling/resnap, physics simulation, scene round-trip, and Floating Origin continuity.

use bevy_app::{App, FixedUpdate, PostUpdate, Update};
use bevy_asset::Assets;
use bevy_camera::{visibility::Visibility, Camera, Camera3d};
use bevy_ecs::prelude::*;
use bevy_math::{DVec3, Quat, Vec2, Vec3};
use bevy_mesh::{Mesh, VertexAttributeValues};
use bevy_time::{Fixed, Time, TimePlugin};
use bevy_transform::{components::Transform, TransformPlugin};
use engine_core::{AssetUuid, EngineCorePlugin, EntityGuid, WorldMode};
use engine_physics::{
    BodyKind, CastFilter, Collider3D, EnginePhysicsPlugin, Gravity, PhysicsOptions,
    PhysicsWorld3D, RigidBody3D,
};
use engine_scene::{
    load_level_from_str, save_level_to_string, EngineScenePlugin, LevelMetadata, SceneEntity,
};
use engine_terrain::{
    apply_terrain_brush, build_all_chunk_meshes, build_heightfield_collider,
    compute_foliage_from_terrain, deserialize_foliage_ron, deserialize_terrain_ron,
    paint_foliage_brush, paint_foliage_brush_with_transform, raycast_terrain_entity,
    resnap_foliage_to_terrain, resnap_foliage_to_terrain_with_transform,
    scatter_foliage_on_terrain, scatter_foliage_on_terrain_with_transform, serialize_foliage_ron,
    serialize_terrain_ron, BrushFalloff, EditorBrushTarget, EngineTerrainPlugin, Foliage,
    FoliageAsset, FoliageBrushMode, FoliageBrushParams, FoliageCluster, FoliageInstanceEntity,
    FoliageLiveState, FoliageScatterParams, Terrain, TerrainAsset, TerrainBrushMode,
    TerrainBrushParams, TerrainBrushTool, TerrainChunk, TerrainColliderChild, TerrainLiveState,
    TerrainOptions,
};
use engine_world::{EngineWorldPlugin, FloatingOrigin, WorldOrigin};

fn advance_fixed(app: &mut App, steps: usize) {
    let dt = app.world().resource::<Time<Fixed>>().timestep();
    for _ in 0..steps {
        app.world_mut().resource_mut::<Time<Fixed>>().advance_by(dt);
        app.world_mut().run_schedule(FixedUpdate);
        app.world_mut().run_schedule(PostUpdate);
    }
}

#[test]
fn terrain_heightfield_matches_mesh_and_rapier_raycast_on_asymmetric_grid() {
    let mut terrain = TerrainAsset::flat(3, 5, [20.0, 10.0]);
    terrain.height_scale = 2.0;
    for r in 0..terrain.rows {
        for c in 0..terrain.columns {
            let idx = terrain.sample_index(r, c);
            terrain.heights[idx] = 0.5 * (c as f32)
                + 1.3 * (r as f32)
                + if r == 0 && c == 4 { 3.5 } else { 0.0 }
                + if r == 2 && c == 0 { 2.0 } else { 0.0 }
                + if r == 1 && c == 2 { 1.75 } else { 0.0 };
        }
    }

    let mut app = App::new();
    app.add_plugins((TimePlugin, TransformPlugin, EngineCorePlugin, EnginePhysicsPlugin));
    app.insert_resource(PhysicsOptions {
        simulate: true,
        debug: false,
    });
    app.insert_resource(Gravity {
        xy: Vec2::ZERO,
        xyz: Vec3::ZERO,
    });

    app.world_mut().spawn((
        Transform::IDENTITY,
        RigidBody3D {
            kind: BodyKind::Static,
            ..Default::default()
        },
        build_heightfield_collider(&terrain),
    ));

    advance_fixed(&mut app, 2);

    let physics = app.world().resource::<PhysicsWorld3D>();

    for r in 0..terrain.rows - 1 {
        for c in 0..terrain.columns - 1 {
            for (fx, fz) in [(0.2, 0.2), (0.8, 0.2), (0.2, 0.8), (0.75, 0.75), (0.5, 0.5)] {
                let x = terrain.sample_x(c) + fx * terrain.cell_spacing().x;
                let z = terrain.sample_z(r) + fz * terrain.cell_spacing().y;
                let expected_y = terrain
                    .sample_height_local(x, z)
                    .expect("interior sample inside bounds");

                let cpu_hit = terrain
                    .raycast_local(Vec3::new(x, 50.0, z), Vec3::NEG_Y, 100.0)
                    .expect("CPU raycast should hit terrain");
                assert!(
                    (cpu_hit.position.y - expected_y).abs() < 1e-3,
                    "CPU raycast mismatch at ({x}, {z}): cpu={}, expected={expected_y}",
                    cpu_hit.position.y
                );

                let rapier_hit = physics
                    .raycast(Vec3::new(x, 50.0, z), Vec3::NEG_Y, 100.0, CastFilter::default())
                    .unwrap_or_else(|| panic!("Rapier3D raycast missed heightfield at ({x}, {z})"));
                let rapier_y = 50.0 - rapier_hit.distance;
                assert!(
                    (rapier_y - expected_y).abs() < 1e-2,
                    "Rapier3D Heightfield mismatch at cell ({r},{c}) frac ({fx},{fz}) world ({x},{z}): rapier_y={rapier_y}, expected_y={expected_y}"
                );
            }
        }
    }
}

#[test]
fn terrain_and_foliage_ron_validation_and_roundtrip() {
    let terrain = TerrainAsset::rolling_hills(17, 17, [32.0, 32.0], 5.0);
    let ron = serialize_terrain_ron(&terrain).expect("rolling hills should serialize");
    let decoded = deserialize_terrain_ron(&ron).expect("rolling hills should deserialize");
    assert_eq!(terrain, decoded);

    // Invalid terrain variants must be rejected.
    let mut bad = terrain.clone();
    bad.schema_version = 99;
    assert!(bad.validate().is_err());

    let mut bad_nan = terrain.clone();
    bad_nan.heights[0] = f32::NAN;
    assert!(bad_nan.validate().is_err());

    let mut bad_len = terrain.clone();
    bad_len.heights.pop();
    assert!(bad_len.validate().is_err());

    let mut bad_size = terrain.clone();
    bad_size.size = [0.0, 10.0];
    assert!(bad_size.validate().is_err());

    let mut bad_layers = terrain.clone();
    bad_layers.layers.clear();
    assert!(bad_layers.validate().is_err());

    // Foliage validation & round-trip.
    let mut foliage = FoliageAsset::default();
    let placed = scatter_foliage_on_terrain(
        &mut foliage,
        &terrain,
        &FoliageScatterParams {
            species_index: 0,
            target_count: 40,
            seed: 7,
            clear_existing_species: true,
            max_total_instances: 1000,
        },
    )
    .expect("scatter should succeed");
    assert!(placed > 0);
    let f_ron = serialize_foliage_ron(&foliage).expect("foliage should serialize");
    let f_decoded = deserialize_foliage_ron(&f_ron).expect("foliage should deserialize");
    assert_eq!(foliage, f_decoded);

    let mut bad_foliage = foliage.clone();
    bad_foliage.instances[0].species = 99;
    assert!(bad_foliage.validate().is_err());

    let mut bad_scale = foliage.clone();
    bad_scale.instances[0].scale = -1.0;
    assert!(bad_scale.validate().is_err());
}

#[test]
fn terrain_brushes_modify_heights_splats_and_keep_chunk_seam_normals_identical() {
    let mut terrain = TerrainAsset::flat(33, 33, [32.0, 32.0]);
    terrain.chunk_cells = 16; // 2x2 chunks meeting right along row=16, col=16 (x=0, z=0)

    // 1. Raise right across the central chunk seam `(0, 0)`.
    let raise = apply_terrain_brush(
        &mut terrain,
        Vec2::ZERO,
        &TerrainBrushParams {
            mode: TerrainBrushMode::Raise,
            radius: 6.0,
            strength: 2.5,
            falloff: BrushFalloff::Smooth,
            ..Default::default()
        },
        1.0,
    )
    .unwrap();
    assert!(raise.heights_changed);
    assert!(!raise.splat_changed);
    assert_eq!(raise.dirty_chunks.len(), 4, "center stroke spans all 4 chunks");
    let peak = terrain.sample_height_local(0.0, 0.0).unwrap();
    assert!((peak - 2.5).abs() < 1e-4);

    // Verify seam vertices between chunk [0,0] and chunk [0,1] share exact positions and normals!
    let chunks = build_all_chunk_meshes(&terrain);
    assert_eq!(chunks.len(), 4);
    let mesh_00 = &chunks[0].1;
    let mesh_01 = &chunks[1].1;
    let (VertexAttributeValues::Float32x3(pos00), VertexAttributeValues::Float32x3(norm00)) = (
        mesh_00.attribute(Mesh::ATTRIBUTE_POSITION).unwrap(),
        mesh_00.attribute(Mesh::ATTRIBUTE_NORMAL).unwrap(),
    ) else {
        panic!("expected Float32x3 attributes");
    };
    let (VertexAttributeValues::Float32x3(pos01), VertexAttributeValues::Float32x3(norm01)) = (
        mesh_01.attribute(Mesh::ATTRIBUTE_POSITION).unwrap(),
        mesh_01.attribute(Mesh::ATTRIBUTE_NORMAL).unwrap(),
    ) else {
        panic!("expected Float32x3 attributes");
    };
    // Right edge of chunk [0,0] (local col = 16) vs left edge of chunk [0,1] (local col = 0).
    for lr in 0..=16_usize {
        let idx_right = lr * 17 + 16;
        let idx_left = lr * 17;
        assert_eq!(pos00[idx_right], pos01[idx_left]);
        assert_eq!(norm00[idx_right], norm01[idx_left]);
    }

    // 2. Smooth reduces sharp peak.
    let smooth = apply_terrain_brush(
        &mut terrain,
        Vec2::ZERO,
        &TerrainBrushParams {
            mode: TerrainBrushMode::Smooth,
            radius: 6.0,
            strength: 0.8,
            falloff: BrushFalloff::Flat,
            ..Default::default()
        },
        1.0,
    )
    .unwrap();
    assert!(smooth.heights_changed);
    assert!(terrain.sample_height_local(0.0, 0.0).unwrap() < peak);

    // 3. Flatten brings center to exact target height 1.25.
    let _ = apply_terrain_brush(
        &mut terrain,
        Vec2::ZERO,
        &TerrainBrushParams {
            mode: TerrainBrushMode::Flatten,
            radius: 4.0,
            strength: 1.0,
            falloff: BrushFalloff::Flat,
            target_height: Some(1.25),
            ..Default::default()
        },
        1.0,
    )
    .unwrap();
    assert!((terrain.sample_height_local(0.0, 0.0).unwrap() - 1.25).abs() < 1e-4);

    // 4. Noise displaces surface non-trivially.
    let before_noise = terrain.heights.clone();
    let noise_res = apply_terrain_brush(
        &mut terrain,
        Vec2::new(6.0, 6.0),
        &TerrainBrushParams {
            mode: TerrainBrushMode::Noise,
            radius: 5.0,
            strength: 1.0,
            falloff: BrushFalloff::Smooth,
            noise_scale: 0.5,
            noise_seed: 42,
            ..Default::default()
        },
        1.0,
    )
    .unwrap();
    assert!(noise_res.heights_changed);
    assert_ne!(terrain.heights, before_noise);

    // 5. PaintLayer shifts splat weight to layer 2 while preserving exact sum == 255.
    let paint = apply_terrain_brush(
        &mut terrain,
        Vec2::new(-8.0, -8.0),
        &TerrainBrushParams {
            mode: TerrainBrushMode::PaintLayer,
            radius: 5.0,
            strength: 0.9,
            falloff: BrushFalloff::Flat,
            layer_index: 2,
            ..Default::default()
        },
        1.0,
    )
    .unwrap();
    assert!(paint.splat_changed);
    assert!(!paint.heights_changed);
    for w in &terrain.splat_weights {
        assert_eq!(
            u16::from(w[0]) + u16::from(w[1]) + u16::from(w[2]) + u16::from(w[3]),
            255
        );
    }
    let splat_here = terrain.sample_splat_local(-8.0, -8.0).unwrap();
    assert!(splat_here[2] > 0.85);
}

#[test]
fn foliage_scatter_enforces_spacing_layer_filter_erase_and_resnap() {
    let mut terrain = TerrainAsset::flat(33, 33, [32.0, 32.0]);
    // Paint only the positive-X half with Layer 2 (Rock).
    let _ = apply_terrain_brush(
        &mut terrain,
        Vec2::new(8.0, 0.0),
        &TerrainBrushParams {
            mode: TerrainBrushMode::PaintLayer,
            radius: 7.0,
            strength: 1.0,
            falloff: BrushFalloff::Flat,
            layer_index: 2,
            ..Default::default()
        },
        1.0,
    )
    .unwrap();

    let mut foliage = FoliageAsset::default();
    foliage.species[3].preferred_layer = Some(2);
    foliage.species[3].min_layer_weight = 0.7;
    foliage.species[3].min_spacing = 1.5;

    let placed = scatter_foliage_on_terrain(
        &mut foliage,
        &terrain,
        &FoliageScatterParams {
            species_index: 3,
            target_count: 60,
            seed: 123,
            clear_existing_species: true,
            max_total_instances: 1000,
        },
    )
    .unwrap();
    assert!(placed >= 10, "expected rocks inside painted rock disk, got {placed}");

    // Verify layer filter + pairwise minimum spacing!
    for (i, a) in foliage.instances.iter().enumerate() {
        let w = terrain.sample_splat_local(a.position[0], a.position[2]).unwrap();
        assert!(w[2] >= 0.7, "instance placed outside preferred layer");
        for b in foliage.instances.iter().skip(i + 1) {
            let d = Vec2::new(a.position[0] - b.position[0], a.position[2] - b.position[2]).length();
            assert!(d + 1e-4 >= 1.5, "min_spacing violated: {d}");
        }
    }

    // Raise terrain underneath and verify resnap pulls every instance up to the new height!
    let _ = apply_terrain_brush(
        &mut terrain,
        Vec2::new(8.0, 0.0),
        &TerrainBrushParams {
            mode: TerrainBrushMode::Raise,
            radius: 10.0,
            strength: 3.0,
            falloff: BrushFalloff::Flat,
            ..Default::default()
        },
        1.0,
    )
    .unwrap();
    let snapped = resnap_foliage_to_terrain(&mut foliage, &terrain);
    assert_eq!(snapped, foliage.instances.len());
    for inst in &foliage.instances {
        let h = terrain.sample_height_local(inst.position[0], inst.position[2]).unwrap();
        assert!((inst.position[1] - h).abs() < 1e-3);
    }

    // Erase brush clears the central patch.
    let erased = paint_foliage_brush(
        &mut foliage,
        &terrain,
        Vec2::new(8.0, 0.0),
        &FoliageBrushParams {
            mode: FoliageBrushMode::Erase,
            species_index: 3,
            radius: 12.0,
            density: 1,
            erase_all_species: false,
            seed: 9,
            max_total_instances: 1000,
        },
    )
    .unwrap();
    assert_eq!(erased.removed, placed);
    assert!(foliage.instances.is_empty());
}

#[test]
fn terrain_physics_ball_lands_on_heightfield_and_survives_floating_origin_shift() {
    let mut app = App::new();
    app.insert_resource(WorldMode::Mode3D);
    app.insert_resource(TerrainOptions {
        enabled: true,
        editor: false,
        max_foliage_instances: 1024,
    });
    app.add_plugins((
        TimePlugin,
        TransformPlugin,
        EngineCorePlugin,
        EngineScenePlugin,
        EnginePhysicsPlugin,
        EngineTerrainPlugin,
        EngineWorldPlugin { enabled: true },
    ));
    app.insert_resource(PhysicsOptions {
        simulate: true,
        debug: false,
    });

    // Insert a flat elevated plateau at y = 2.0 (height_scale = 1.0) so a dynamic ball dropped
    // from y = 5.0 must land and rest at y ~= 2.5 (ball radius = 0.5).
    let mut terrain_asset = TerrainAsset::flat(17, 17, [64.0, 64.0]);
    for h in &mut terrain_asset.heights {
        *h = 2.0;
    }
    let terrain_handle = app
        .world_mut()
        .resource_mut::<Assets<TerrainAsset>>()
        .add(terrain_asset.clone());

    let mut foliage_asset = FoliageAsset::default();
    foliage_asset.species[0].preferred_layer = None;
    foliage_asset.species[0].cull_distance = 30.0;
    let scattered = scatter_foliage_on_terrain(
        &mut foliage_asset,
        &terrain_asset,
        &FoliageScatterParams {
            species_index: 0,
            target_count: 25,
            seed: 55,
            clear_existing_species: true,
            max_total_instances: 1024,
        },
    )
    .unwrap();
    assert!(scattered >= 10);
    let foliage_handle = app
        .world_mut()
        .resource_mut::<Assets<FoliageAsset>>()
        .add(foliage_asset);

    let terrain_guid = EntityGuid::new();
    let terrain_entity = app
        .world_mut()
        .spawn((
            SceneEntity,
            terrain_guid,
            Transform::IDENTITY,
            Visibility::default(),
            Terrain {
                asset: Some(AssetUuid::new()),
                generate_collider: true,
                cast_shadows: true,
            },
            TerrainLiveState {
                bound_uuid: Some(AssetUuid::new()),
                handle: Some(terrain_handle),
                collider_enabled: true,
                cast_shadows: true,
                full_rebuild: true,
                material_dirty: true,
                collider_dirty: true,
                ..Default::default()
            },
        ))
        .id();
    // Keep bound_uuid matching Terrain::asset so sync_terrain_assets doesn't overwrite handle.
    let t_uuid = app.world().get::<Terrain>(terrain_entity).unwrap().asset;
    app.world_mut()
        .get_mut::<TerrainLiveState>(terrain_entity)
        .unwrap()
        .bound_uuid = t_uuid;

    let f_uuid = Some(AssetUuid::new());
    let foliage_entity = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::IDENTITY,
            Visibility::default(),
            Foliage {
                asset: f_uuid,
                terrain_entity: Some(terrain_guid),
                density_scale: 1.0,
                wind_scale: 1.0,
            },
            FoliageLiveState {
                bound_uuid: f_uuid,
                handle: Some(foliage_handle),
                last_density_scale: 1.0,
                last_wind_scale: 1.0,
                needs_rebuild: true,
                ..Default::default()
            },
        ))
        .id();

    let ball = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::from_xyz(0.0, 5.0, 0.0),
            RigidBody3D {
                kind: BodyKind::Dynamic,
                ..Default::default()
            },
            Collider3D::Ball(0.5),
            FloatingOrigin { threshold: 10.0 },
        ))
        .id();

    // Camera near origin so foliage clusters are visible.
    let cam = app
        .world_mut()
        .spawn((
            Camera3d::default(),
            Camera::default(),
            Transform::from_xyz(0.0, 8.0, 12.0),
        ))
        .id();

    // Hydrate Terrain collider child + Foliage clusters.
    app.world_mut().run_schedule(Update);
    app.world_mut().run_schedule(PostUpdate);

    assert_eq!(
        app.world_mut()
            .query_filtered::<Entity, With<TerrainColliderChild>>()
            .iter(app.world())
            .count(),
        1
    );
    let hydrated_foliage_count = app
        .world_mut()
        .query_filtered::<Entity, With<FoliageInstanceEntity>>()
        .iter(app.world())
        .count();
    assert_eq!(hydrated_foliage_count, scattered);
    assert!(
        app.world_mut()
            .query_filtered::<&Visibility, With<FoliageCluster>>()
            .iter(app.world())
            .any(|v| *v == Visibility::Inherited)
    );

    // Move camera 500m away and verify distance culling hides all clusters!
    app.world_mut().get_mut::<Transform>(cam).unwrap().translation = Vec3::new(0.0, 8.0, 500.0);
    app.world_mut().run_schedule(PostUpdate);
    assert!(
        app.world_mut()
            .query_filtered::<&Visibility, With<FoliageCluster>>()
            .iter(app.world())
            .all(|v| *v == Visibility::Hidden),
        "all clusters beyond cull_distance=30 should hide"
    );

    // Drop the ball onto the terrain plateau (y=2.0 -> resting center y=2.5).
    advance_fixed(&mut app, 90);
    let ball_y = app.world().get::<Transform>(ball).unwrap().translation.y;
    assert!(
        (ball_y - 2.5).abs() < 0.08,
        "ball should rest on terrain heightfield at y=2.5, got {ball_y}"
    );

    // Now move the ball horizontally past FloatingOrigin threshold (x=15.0 > 10.0) while resting on
    // the terrain, and verify WorldOrigin shifts both Terrain, Foliage, Collider, and Ball cleanly!
    app.world_mut().get_mut::<Transform>(ball).unwrap().translation.x = 15.0;
    advance_fixed(&mut app, 30);

    let origin = *app.world().resource::<WorldOrigin>();
    assert!(origin.shift_count >= 1, "FloatingOrigin should have shifted");
    assert!(
        origin.offset.x >= 10.0,
        "WorldOrigin offset should record +X shift, got {:?}",
        origin.offset
    );

    let terrain_x = app
        .world()
        .get::<Transform>(terrain_entity)
        .unwrap()
        .translation
        .x;
    let foliage_x = app
        .world()
        .get::<Transform>(foliage_entity)
        .unwrap()
        .translation
        .x;
    assert!(
        (terrain_x as f64 + origin.offset.x).abs() < 1e-3,
        "terrain root should stay aligned with world origin"
    );
    assert!(
        (foliage_x as f64 + origin.offset.x).abs() < 1e-3,
        "foliage root should stay aligned with world origin"
    );
    let post_shift_ball_y = app.world().get::<Transform>(ball).unwrap().translation.y;
    assert!(
        (post_shift_ball_y - 2.5).abs() < 0.1,
        "ball must remain supported by heightfield after Floating Origin shift, got y={post_shift_ball_y}"
    );

    // Verify scene serialization only saves authored Terrain & Foliage (zero chunks/clusters/instances)!
    let level_ron = save_level_to_string(
        app.world(),
        &LevelMetadata {
            name: "Terrain Test".into(),
            world_mode: WorldMode::Mode3D,
        },
    )
    .expect("scene should save cleanly");
    assert!(!level_ron.contains("TerrainChunk"));
    assert!(!level_ron.contains("FoliageCluster"));
    assert!(!level_ron.contains("TerrainColliderChild"));
    assert!(level_ron.contains("Terrain"));
    assert!(level_ron.contains("Foliage"));

    // Reload into a fresh world with Terrain disabled — components must still round-trip cleanly!
    let mut disabled_app = App::new();
    disabled_app.insert_resource(TerrainOptions {
        enabled: false,
        editor: false,
        max_foliage_instances: 1024,
    });
    disabled_app.add_plugins((
        EngineCorePlugin,
        EngineScenePlugin,
        EnginePhysicsPlugin,
        EngineTerrainPlugin,
        EngineWorldPlugin { enabled: false },
    ));
    load_level_from_str(disabled_app.world_mut(), &level_ron)
        .expect("scene with Terrain & Foliage should round-trip even when disabled");
    assert_eq!(
        disabled_app
            .world_mut()
            .query::<&Terrain>()
            .iter(disabled_app.world())
            .count(),
        1
    );
    assert_eq!(
        disabled_app
            .world_mut()
            .query::<&Foliage>()
            .iter(disabled_app.world())
            .count(),
        1
    );
    assert_eq!(
        disabled_app
            .world_mut()
            .query::<&TerrainChunk>()
            .iter(disabled_app.world())
            .count(),
        0
    );
    let _ = DVec3::ZERO;
}

#[test]
fn sandbox_3d_meadow_assets_and_scene_validate_and_load() {
    use std::path::PathBuf;
    let sample_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../samples/sandbox_3d");
    let terrain_path = sample_root.join("assets/terrain/meadow.terrain.ron");
    let foliage_path = sample_root.join("assets/terrain/meadow.foliage.ron");
    let scene_path = sample_root.join("scenes/terrain_foliage.level.ron");

    let terrain = engine_terrain::load_terrain_from_file(&terrain_path).unwrap();
    assert_eq!((terrain.rows, terrain.columns), (33, 33));
    assert_eq!(terrain.layers.len(), 4);

    let foliage = engine_terrain::load_foliage_from_file(&foliage_path).unwrap();
    assert_eq!(foliage.species.len(), 4);
    assert!(foliage.instances.len() >= 100);

    let (t_meta, t_dirty) = engine_assets::load_or_create_meta(&terrain_path).unwrap();
    assert!(!t_dirty, "meadow.terrain.ron.b9meta hash should match file");
    assert_eq!(
        t_meta.uuid,
        AssetUuid::parse_str("ed200000-0000-4000-8000-000000000001").unwrap()
    );
    assert_eq!(t_meta.kind, engine_protocol::AssetKind::Terrain);

    let (f_meta, f_dirty) = engine_assets::load_or_create_meta(&foliage_path).unwrap();
    assert!(!f_dirty, "meadow.foliage.ron.b9meta hash should match file");
    assert_eq!(
        f_meta.uuid,
        AssetUuid::parse_str("ed200000-0000-4000-8000-000000000002").unwrap()
    );
    assert_eq!(f_meta.kind, engine_protocol::AssetKind::Foliage);

    let mut app = App::new();
    app.insert_resource(TerrainOptions {
        enabled: true,
        editor: false,
        max_foliage_instances: 2048,
    });
    app.add_plugins((
        EngineCorePlugin,
        EngineScenePlugin,
        EnginePhysicsPlugin,
        EngineTerrainPlugin,
    ));
    let scene_ron = std::fs::read_to_string(&scene_path).unwrap();
    load_level_from_str(app.world_mut(), &scene_ron).unwrap();
    assert_eq!(app.world_mut().query::<&Terrain>().iter(app.world()).count(), 1);
    assert_eq!(app.world_mut().query::<&Foliage>().iter(app.world()).count(), 1);
}

#[test]
fn non_identity_terrain_transform_aligns_raycast_heightfield_collider_and_linked_foliage() {
    let mut app = App::new();
    app.insert_resource(WorldMode::Mode3D);
    app.insert_resource(TerrainOptions {
        enabled: true,
        editor: true,
        max_foliage_instances: 1024,
    });
    app.add_plugins((
        TimePlugin,
        TransformPlugin,
        EngineCorePlugin,
        EngineScenePlugin,
        EnginePhysicsPlugin,
        EngineTerrainPlugin,
    ));
    app.insert_resource(PhysicsOptions {
        simulate: true,
        debug: false,
    });

    // Flat plateau at local y = 2.0 on a translated, Y-rotated, non-uniformly scaled Terrain.
    let mut terrain_asset = TerrainAsset::flat(17, 17, [32.0, 32.0]);
    terrain_asset.heights.fill(2.0);
    let terrain_handle = app
        .world_mut()
        .resource_mut::<Assets<TerrainAsset>>()
        .add(terrain_asset.clone());

    let terrain_transform = Transform::from_xyz(35.0, 4.0, -22.0)
        .with_rotation(Quat::from_rotation_y(0.55))
        .with_scale(Vec3::new(1.5, 1.2, 0.8));
    // Expected plateau world Y = 4.0 + 2.0 * 1.2 = 6.4.
    let expected_world_y = 4.0 + 2.0 * 1.2;

    let terrain_guid = EntityGuid::new();
    let t_uuid = Some(AssetUuid::new());
    let terrain_entity = app
        .world_mut()
        .spawn((
            SceneEntity,
            terrain_guid,
            terrain_transform,
            Visibility::default(),
            Terrain {
                asset: t_uuid,
                generate_collider: true,
                cast_shadows: true,
            },
            TerrainLiveState {
                bound_uuid: t_uuid,
                handle: Some(terrain_handle.clone()),
                collider_enabled: true,
                cast_shadows: true,
                full_rebuild: true,
                material_dirty: true,
                collider_dirty: true,
                ..Default::default()
            },
        ))
        .id();

    // Deliberately place Foliage at a DIFFERENT transform to verify coordinate conversion!
    let foliage_transform = Transform::from_xyz(-12.0, 1.5, 9.0);
    let mut foliage_asset = FoliageAsset::default();
    foliage_asset.species[0].preferred_layer = None;
    let foliage_handle = app
        .world_mut()
        .resource_mut::<Assets<FoliageAsset>>()
        .add(foliage_asset);
    let f_uuid = Some(AssetUuid::new());
    let foliage_entity = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            foliage_transform,
            Visibility::default(),
            Foliage {
                asset: f_uuid,
                terrain_entity: Some(terrain_guid),
                density_scale: 1.0,
                wind_scale: 1.0,
            },
            FoliageLiveState {
                bound_uuid: f_uuid,
                handle: Some(foliage_handle.clone()),
                last_density_scale: 1.0,
                last_wind_scale: 1.0,
                needs_rebuild: true,
                ..Default::default()
            },
        ))
        .id();

    app.world_mut().run_schedule(Update);
    app.world_mut().run_schedule(PostUpdate);

    // 1. World-space raycast hits exact transformed surface point.
    let probe_local = Vec3::new(5.0, 2.0, -4.0);
    let probe_world = terrain_transform.transform_point(probe_local);
    let (local_hit, world_hit) = raycast_terrain_entity(
        app.world(),
        terrain_entity,
        Vec3::new(probe_world.x, probe_world.y + 20.0, probe_world.z),
        Vec3::NEG_Y,
        100.0,
    )
    .expect("raycast should hit rotated & scaled terrain");
    assert!((local_hit.position.x - probe_local.x).abs() < 1e-2);
    assert!((local_hit.position.z - probe_local.z).abs() < 1e-2);
    assert!((world_hit.y - expected_world_y).abs() < 1e-2);

    // 2. Scatter, paint, resnap, and erase foliage using `compute_foliage_from_terrain`.
    let foliage_from_terrain =
        compute_foliage_from_terrain(app.world(), foliage_entity, terrain_entity);
    {
        let mut f_assets = app.world_mut().resource_mut::<Assets<FoliageAsset>>();
        let f_asset = f_assets.get_mut_untracked(&foliage_handle).unwrap();
        let placed = scatter_foliage_on_terrain_with_transform(
            f_asset,
            &terrain_asset,
            &FoliageScatterParams {
                species_index: 0,
                target_count: 25,
                seed: 77,
                clear_existing_species: true,
                max_total_instances: 512,
            },
            foliage_from_terrain,
        )
        .unwrap();
        assert!(placed >= 10);
        // Every scattered instance transformed by Foliage's world transform must sit at world Y = expected_world_y!
        for inst in &f_asset.instances {
            let inst_world = foliage_transform.transform_point(Vec3::from_array(inst.position));
            assert!(
                (inst_world.y - expected_world_y).abs() < 1e-2,
                "scattered instance must sit on transformed terrain surface y={expected_world_y}, got {inst_world:?}"
            );
        }

        // Paint + erase inside a terrain-local disk around (0, 0).
        let painted = paint_foliage_brush_with_transform(
            f_asset,
            &terrain_asset,
            Vec2::ZERO,
            &FoliageBrushParams {
                mode: FoliageBrushMode::Paint,
                species_index: 0,
                radius: 4.0,
                density: 12,
                erase_all_species: false,
                seed: 5,
                max_total_instances: 512,
            },
            foliage_from_terrain,
        )
        .unwrap();
        assert!(painted.added > 0);
        let erased = paint_foliage_brush_with_transform(
            f_asset,
            &terrain_asset,
            Vec2::ZERO,
            &FoliageBrushParams {
                mode: FoliageBrushMode::Erase,
                species_index: 0,
                radius: 25.0,
                density: 1,
                erase_all_species: true,
                seed: 6,
                max_total_instances: 512,
            },
            foliage_from_terrain,
        )
        .unwrap();
        assert_eq!(erased.removed, placed + painted.added);
        assert!(f_asset.instances.is_empty());

        // Re-scatter, raise terrain to local y = 3.5, and verify resnap pulls every instance to 4.0 + 3.5 * 1.2 = 8.2!
        let placed2 = scatter_foliage_on_terrain_with_transform(
            f_asset,
            &terrain_asset,
            &FoliageScatterParams {
                species_index: 0,
                target_count: 15,
                seed: 88,
                clear_existing_species: true,
                max_total_instances: 512,
            },
            foliage_from_terrain,
        )
        .unwrap();
        assert!(placed2 >= 5);
        terrain_asset.heights.fill(3.5);
        let snapped = resnap_foliage_to_terrain_with_transform(
            f_asset,
            &terrain_asset,
            foliage_from_terrain,
        );
        assert_eq!(snapped, placed2);
        let raised_world_y = 4.0 + 3.5 * 1.2;
        for inst in &f_asset.instances {
            let inst_world = foliage_transform.transform_point(Vec3::from_array(inst.position));
            assert!(
                (inst_world.y - raised_world_y).abs() < 1e-2,
                "resnapped instance must sit on raised terrain surface y={raised_world_y}, got {inst_world:?}"
            );
        }
    }

    // 3. Dynamic physics ball dropped above `probe_world` lands on the transformed Rapier Heightfield!
    let ball = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::from_xyz(probe_world.x, expected_world_y + 3.0, probe_world.z),
            RigidBody3D {
                kind: BodyKind::Dynamic,
                ..Default::default()
            },
            Collider3D::Ball(0.5),
        ))
        .id();
    advance_fixed(&mut app, 100);
    let ball_y = app.world().get::<Transform>(ball).unwrap().translation.y;
    assert!(
        (ball_y - (expected_world_y + 0.5)).abs() < 0.08,
        "ball should land on transformed heightfield at y={}, got {ball_y}",
        expected_world_y + 0.5
    );

    // 4. Verify TerrainBrushTool carries local hit cleanly.
    let mut tool = TerrainBrushTool {
        target: EditorBrushTarget::Terrain,
        hover_hit_local: Some(local_hit.position),
        hover_hit_world: Some(world_hit),
        hover_terrain_entity: Some(terrain_entity),
        ..Default::default()
    };
    assert!(tool.is_active());
    tool.deactivate();
    assert!(tool.hover_hit_local.is_none());
}
