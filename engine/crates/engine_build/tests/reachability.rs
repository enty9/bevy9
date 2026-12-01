//! Regression cases for export roots, indirect references and build-time diagnostics.

use std::{fs, path::Path};

use engine_build::plan;

#[test]
fn scene_reaches_editor_prefab_and_its_asset() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("project.toml"),
        "schema_version=1\n[project]\nname='Prop'\nstartup_scene='start.ron'",
    )
    .unwrap();
    fs::create_dir(root.join("prefabs")).unwrap();
    fs::create_dir(root.join("assets")).unwrap();
    fs::write(
        root.join("start.ron"),
        r#"(prefab_path: "prefabs/prop.prefab.ron")"#,
    )
    .unwrap();
    fs::write(
        root.join("prefabs/prop.prefab.ron"),
        r#"(texture: "prop.png")"#,
    )
    .unwrap();
    fs::write(root.join("prefabs/unused.prefab.ron"), "()").unwrap();
    fs::write(root.join("assets/prop.png"), []).unwrap();
    let p = plan(root, &[]).unwrap();
    assert_eq!(p.dependencies.len(), 3);
    assert!(p.dependencies["start.ron"].contains("prefabs/prop.prefab.ron"));
    assert!(p.dependencies["prefabs/prop.prefab.ron"].contains("assets/prop.png"));
}

#[test]
fn external_gltf_buffers_and_images_resolve_relative_to_model_within_asset_source() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("project.toml"),
        "schema_version=1\n[project]\nname='Model'\nstartup_scene='main.level.ron'",
    )
    .unwrap();
    fs::write(
        root.join("main.level.ron"),
        "(model: \"models/a.gltf#Scene0\")",
    )
    .unwrap();
    fs::create_dir_all(root.join("assets/models")).unwrap();
    fs::write(root.join("assets/data file.bin"), [0; 4]).unwrap();
    fs::write(root.join("assets/tex.png"), []).unwrap();
    let model = r#"{"asset":{"version":"2.0"},"buffers":[{"byteLength":4,"uri":"../data%20file.bin"}],"images":[{"uri":"../tex.png"}]}"#;
    fs::write(root.join("assets/models/a.gltf"), model).unwrap();
    let p = plan(root, &[]).unwrap();
    let deps = &p.dependencies["assets/models/a.gltf"];
    assert!(deps.contains("assets/data file.bin") && deps.contains("assets/tex.png"));
    fs::write(
        root.join("assets/models/a.gltf"),
        model.replace("../tex.png", "../../outside.png"),
    )
    .unwrap();
    assert!(format!("{:#}", plan(root, &[]).unwrap_err()).contains("outside asset source"));
}

#[test]
fn sample_graph_follows_scene_properties_and_input_but_skips_unused_assets() {
    for mode in ["2d", "3d"] {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../samples/sandbox_{mode}"));
        let p = plan(&dir, &[]).unwrap();
        for key in [
            "assets/audio/jump.wav",
            "assets/audio/pickup.wav",
            "assets/gameplay.input.ron",
            &format!("assets/scripts/player_{mode}.rhai"),
        ] {
            assert!(p.dependencies.contains_key(key), "{key}");
            assert!(p.dependencies.contains_key(&format!("{key}.b9meta")));
        }
        assert!(!p.dependencies.contains_key("assets/demo.tilemap.ron"));
        assert!(!p.dependencies.contains_key("assets/scripts/gay.glb"));
    }
}

#[test]
fn script_literals_and_declared_dependencies_are_transitive_and_cycles_terminate() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("content")).unwrap();
    fs::write(
        root.join("project.toml"),
        "schema_version=1\n[project]\nname='Test'\nstartup_scene='start.ron'\nassets_dir='content'",
    )
    .unwrap();
    fs::write(
        root.join("start.ron"),
        "(script: Some((\"11111111-2222-4333-8444-555555555211\")))",
    )
    .unwrap();
    let sidecar = include_str!("../../../samples/sandbox_2d/assets/scripts/player_2d.rhai.b9meta");
    fs::write(
        root.join("content/play.rhai.b9meta"),
        sidecar.replace(
            "dependencies: []",
            "dependencies: [(\"11111111-2222-4333-8444-555555555212\")]",
        ),
    )
    .unwrap();
    fs::write(
        root.join("content/data.ron.b9meta"),
        sidecar.replace("555555555211", "555555555212"),
    )
    .unwrap();
    fs::write(root.join("content/data.ron"), "(file: \"play.rhai\")").unwrap();
    fs::write(
        root.join("content/play.rhai"),
        "fn on_start() { audio.play(\"ping.wav\"); } // \"unused.wav\"",
    )
    .unwrap();
    fs::write(root.join("content/ping.wav"), "A").unwrap();
    fs::write(root.join("content/unused.wav"), "B").unwrap();
    let p = plan(root, &[]).unwrap();
    assert_eq!(p.dependencies.len(), 6);
    assert!(p.dependencies["content/play.rhai"].contains("content/ping.wav"));
    assert!(p.dependencies["content/play.rhai"].contains("content/data.ron"));
    fs::write(root.join("content/unused.rhai"), "fn broken( {").unwrap();
    assert!(format!("{:#}", plan(root, &[]).unwrap_err()).contains("unused.rhai"));
    fs::remove_file(root.join("content/unused.rhai")).unwrap();
    fs::remove_file(root.join("content/ping.wav")).unwrap();
    assert!(format!("{:#}", plan(root, &[]).unwrap_err()).contains("ping.wav"));
}
