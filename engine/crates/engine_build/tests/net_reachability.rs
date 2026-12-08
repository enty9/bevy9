//! Build reachability tests verifying `.net.ron` profile assets and their `.b9meta` sidecars.

use std::{fs, path::Path};

use engine_core::AssetUuid;
use engine_net::{serialize_net_config_ron, NetConfigAsset};
use engine_protocol::{AssetImportSettings, AssetKind};
use tempfile::tempdir;

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let ty = entry.file_type().unwrap();
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target);
        } else if ty.is_file() {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn multiplayer_arena_reaches_net_config_and_script_while_excluding_unused_configs() {
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/sandbox_3d");
    let dir = tempdir().unwrap();
    copy_dir_recursive(&sample, dir.path());

    // Write an unreferenced `.net.ron` file that must NOT appear in the build plan.
    let unused_path = dir.path().join("assets/net/unused_profile.net.ron");
    let unused_cfg = NetConfigAsset::default();
    fs::write(&unused_path, serialize_net_config_ron(&unused_cfg).unwrap()).unwrap();
    let unused_meta = engine_assets::AssetMetaFile {
        schema_version: engine_assets::CURRENT_META_VERSION,
        uuid: AssetUuid::new(),
        kind: AssetKind::NetConfig,
        source_hash: engine_assets::compute_file_blake3(&unused_path).unwrap(),
        tags: vec![],
        dependencies: vec![],
        import_settings: AssetImportSettings::Generic,
    };
    engine_assets::save_meta_file(&unused_path, &unused_meta).unwrap();

    // Point startup_scene at multiplayer_arena.level.ron.
    let (mut manifest, _) = engine_core::ProjectManifest::load_from_dir(dir.path()).unwrap();
    manifest.project.startup_scene = "scenes/multiplayer_arena.level.ron".into();
    manifest.defaults.networking.enabled = true;
    manifest.save_to_file(dir.path().join("project.toml")).unwrap();

    let plan = engine_build::plan(dir.path(), &[]).expect("build plan must succeed");
    assert!(
        plan.dependencies.contains_key("assets/net/arena.net.ron"),
        "referenced arena.net.ron must be reachable"
    );
    // Verify committed `.b9meta` sidecars carry up-to-date BLAKE3 source hashes.
    for rel in ["assets/net/arena.net.ron", "assets/scripts/net_beacon.rhai"] {
        let abs = sample.join(rel);
        let expected_hash = engine_assets::compute_file_blake3(&abs).unwrap();
        let meta_raw = fs::read_to_string(engine_assets::meta_path_for(&abs)).unwrap();
        let meta: engine_assets::AssetMetaFile = ron::de::from_str(&meta_raw).unwrap();
        assert_eq!(meta.source_hash, expected_hash, "stale BLAKE3 source_hash for {rel}");
    }
    assert!(
        plan.dependencies
            .contains_key("assets/net/arena.net.ron.b9meta"),
        "arena.net.ron.b9meta sidecar must be reachable"
    );
    assert!(
        plan.dependencies
            .contains_key("assets/scripts/net_beacon.rhai"),
        "referenced net_beacon.rhai must be reachable"
    );
    assert!(
        !plan
            .dependencies
            .contains_key("assets/net/unused_profile.net.ron"),
        "unreferenced .net.ron must be excluded"
    );
}

#[test]
fn missing_net_config_uuid_fails_build_plan() {
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/sandbox_3d");
    let dir = tempdir().unwrap();
    copy_dir_recursive(&sample, dir.path());

    let (mut manifest, _) = engine_core::ProjectManifest::load_from_dir(dir.path()).unwrap();
    manifest.project.startup_scene = "scenes/multiplayer_arena.level.ron".into();
    manifest.defaults.networking.enabled = true;
    manifest.save_to_file(dir.path().join("project.toml")).unwrap();

    // Remove the referenced `.net.ron` and its sidecar -> build plan must reject missing UUID.
    fs::remove_file(dir.path().join("assets/net/arena.net.ron")).unwrap();
    fs::remove_file(dir.path().join("assets/net/arena.net.ron.b9meta")).unwrap();

    let err = engine_build::plan(dir.path(), &[])
        .expect_err("missing net_config UUID must fail build planning");
    let msg = format!("{err:#}");
    assert!(
        msg.contains("net_config") || msg.contains("ed400000-0000-4000-8000-000000000001"),
        "error should identify missing net_config UUID, got: {msg}"
    );
}

#[test]
fn missing_player_prefab_uuid_in_net_config_fails_build_plan() {
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/sandbox_3d");
    let dir = tempdir().unwrap();
    copy_dir_recursive(&sample, dir.path());

    let (mut manifest, _) = engine_core::ProjectManifest::load_from_dir(dir.path()).unwrap();
    manifest.project.startup_scene = "scenes/multiplayer_arena.level.ron".into();
    manifest.defaults.networking.enabled = true;
    manifest.save_to_file(dir.path().join("project.toml")).unwrap();

    // Point arena.net.ron's player_prefab at a nonexistent UUID -> build plan must fail!
    let cfg_path = dir.path().join("assets/net/arena.net.ron");
    let mut cfg = engine_net::load_net_config_from_file(&cfg_path).unwrap();
    let missing_prefab = AssetUuid::new();
    cfg.player_prefab = Some(missing_prefab);
    fs::write(&cfg_path, serialize_net_config_ron(&cfg).unwrap()).unwrap();

    let err = engine_build::plan(dir.path(), &[])
        .expect_err("missing player_prefab UUID inside .net.ron must fail build planning");
    let msg = format!("{err:#}");
    assert!(
        msg.contains("player_prefab") || msg.contains(&missing_prefab.to_string()),
        "error should identify missing player_prefab UUID, got: {msg}"
    );
}
