//! Reachability checks for Stage 10.3 `.terrain.ron` and `.foliage.ron` assets,
//! including transitive layer albedo textures and custom glTF foliage meshes.

use std::{fs, path::Path};

use engine_assets::{compute_file_blake3, save_meta_file, AssetMetaFile, CURRENT_META_VERSION};
use engine_core::{AssetUuid, ProjectManifest, WorldMode};
use engine_protocol::{AssetImportSettings, AssetKind};

#[test]
fn terrain_foliage_scene_includes_terrain_foliage_and_sidecars_only_when_referenced() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/sandbox_3d");
    let scene = "scenes/terrain_foliage.level.ron";
    let terrain = "assets/terrain/meadow.terrain.ron";
    let foliage = "assets/terrain/meadow.foliage.ron";

    let plan = engine_build::plan(&project, &[scene.into()]).unwrap();
    assert!(plan.dependencies[scene].contains(terrain));
    assert!(plan.dependencies[scene].contains(foliage));
    assert!(plan.dependencies[terrain].contains(&format!("{terrain}.b9meta")));
    assert!(plan.dependencies[foliage].contains(&format!("{foliage}.b9meta")));

    // Main scene does not reference terrain/foliage so they must be pruned from default builds.
    let main_only = engine_build::plan(&project, &[]).unwrap();
    assert!(!main_only.dependencies.contains_key(terrain));
    assert!(!main_only.dependencies.contains_key(foliage));
}

#[test]
fn terrain_and_foliage_discover_transitive_albedo_texture_and_gltf_mesh() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("assets/terrain")).unwrap();
    fs::create_dir_all(root.join("scenes")).unwrap();

    let mut manifest = ProjectManifest::new("Terrain Reachability", WorldMode::Mode3D);
    manifest.project.startup_scene = "scenes/main.level.ron".into();
    manifest.defaults.terrain.enabled = true;
    manifest.save_to_file(root.join("project.toml")).unwrap();

    let tex_uuid = AssetUuid::new();
    let glb_uuid = AssetUuid::new();
    let unused_uuid = AssetUuid::new();
    let terrain_uuid = AssetUuid::new();
    let foliage_uuid = AssetUuid::new();

    // Minimal valid PNG/GLB/unused placeholders.
    let tex_path = root.join("assets/grass.png");
    fs::write(&tex_path, b"PNG_PLACEHOLDER").unwrap();
    let glb_path = root.join("assets/tree.gltf");
    fs::write(&glb_path, r#"{"asset":{"version":"2.0"}}"#).unwrap();
    let unused_path = root.join("assets/unused.png");
    fs::write(&unused_path, b"UNUSED").unwrap();

    let write_meta = |p: &Path, uuid: AssetUuid, kind: AssetKind| {
        let meta = AssetMetaFile {
            schema_version: CURRENT_META_VERSION,
            uuid,
            kind,
            source_hash: compute_file_blake3(p).unwrap(),
            tags: Vec::new(),
            dependencies: Vec::new(),
            import_settings: AssetImportSettings::default_for_kind(kind),
        };
        save_meta_file(p, &meta).unwrap();
    };
    write_meta(&tex_path, tex_uuid, AssetKind::Image);
    write_meta(&glb_path, glb_uuid, AssetKind::GltfModel);
    write_meta(&unused_path, unused_uuid, AssetKind::Image);

    let terrain_path = root.join("assets/terrain/ground.terrain.ron");
    fs::write(
        &terrain_path,
        format!(
            r#"(
                schema_version: 1, rows: 2, columns: 2, size: (16.0, 16.0), height_scale: 1.0, chunk_cells: 2,
                heights: [0.0, 0.0, 0.0, 0.0],
                layers: [(name: "Grass", albedo_texture: Some(("{tex_uuid}")), color: (1.0, 1.0, 1.0, 1.0), uv_scale: (4.0, 4.0), roughness: 0.85, metallic: 0.0)],
                splat_weights: [],
            )"#
        ),
    )
    .unwrap();
    write_meta(&terrain_path, terrain_uuid, AssetKind::Terrain);

    let foliage_path = root.join("assets/terrain/trees.foliage.ron");
    fs::write(
        &foliage_path,
        format!(
            r#"(
                schema_version: 1,
                species: [(
                    name: "Custom Tree",
                    mesh: GltfMesh(asset: ("{glb_uuid}"), mesh_label: None),
                    albedo_texture: None,
                    base_color: (1.0, 1.0, 1.0, 1.0),
                    variation_color: None,
                    roughness: 0.8,
                    wind_strength: 0.05,
                    wind_frequency: 1.0,
                    scale_range: (1.0, 1.0),
                    max_slope_degrees: 35.0,
                    height_range: None,
                    preferred_layer: None,
                    min_layer_weight: 0.0,
                    align_to_normal: 0.0,
                    min_spacing: 2.0,
                    cull_distance: 100.0,
                    cast_shadows: true,
                )],
                instances: [],
            )"#
        ),
    )
    .unwrap();
    write_meta(&foliage_path, foliage_uuid, AssetKind::Foliage);

    let terrain_entity_guid = engine_core::EntityGuid::new();
    let foliage_entity_guid = engine_core::EntityGuid::new();
    fs::write(
        root.join("scenes/main.level.ron"),
        format!(
            r#"(
                schema_version: 1, name: "Main", world_mode: "3d",
                world: (resources: {{}}, entities: {{
                    1: (components: {{
                        "engine_scene::components::SceneEntity": (),
                        "engine_core::guid::EntityGuid": ("{terrain_entity_guid}"),
                        "engine_terrain::components::Terrain": (asset: Some(("{terrain_uuid}")), generate_collider: true, cast_shadows: true),
                    }}),
                    2: (components: {{
                        "engine_scene::components::SceneEntity": (),
                        "engine_core::guid::EntityGuid": ("{foliage_entity_guid}"),
                        "engine_terrain::components::Foliage": (asset: Some(("{foliage_uuid}")), terrain_entity: Some(("{terrain_entity_guid}")), density_scale: 1.0, wind_scale: 1.0),
                    }}),
                }}),
            )"#
        ),
    )
    .unwrap();

    let plan = engine_build::plan(root, &[]).unwrap();
    assert!(plan.dependencies["assets/terrain/ground.terrain.ron"].contains("assets/grass.png"));
    assert!(plan.dependencies["assets/terrain/trees.foliage.ron"].contains("assets/tree.gltf"));
    assert!(plan.dependencies.contains_key("assets/grass.png.b9meta"));
    assert!(plan.dependencies.contains_key("assets/tree.gltf.b9meta"));
    assert!(!plan.dependencies.contains_key("assets/unused.png"));
}
