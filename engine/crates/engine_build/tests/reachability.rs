//! Regression cases for export roots, indirect references and build-time diagnostics.

use std::{fs, path::Path};

use engine_build::plan;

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
