//! Exercise the public CLI, real cooking and the exported binary independently of the source tree.

use engine_assets::pak::PakArchive;
use engine_build::{export, BuildOptions, BuildProfile};
use std::{fs, path::Path, process::Command};

#[test]
fn exports_and_runs_both_sandboxes_and_starter_templates() {
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for mode in ["2d", "3d"] {
        for sandbox in [true, false] {
            let temp = tempfile::tempdir().unwrap();
            let out = temp.path().join("Game Export");
            let project = engine.join(if sandbox {
                format!("samples/sandbox_{mode}")
            } else {
                format!("templates/template_{mode}")
            });
            let build = Command::new(env!("CARGO_BIN_EXE_engine_build"))
                .arg("--project")
                .arg(&project)
                .arg("--output")
                .arg(&out)
                .output()
                .unwrap();
            assert!(
                build.status.success(),
                "{}",
                String::from_utf8_lossy(&build.stderr)
            );
            let pak = PakArchive::open(out.join("game.pak")).unwrap();
            assert!(pak.size("scenes/main.level.ron").is_some());
            if sandbox {
                for key in [
                    "assets/audio/jump.wav",
                    "assets/audio/pickup.wav",
                    "assets/gameplay.input.ron",
                    &format!("assets/scripts/player_{mode}.rhai"),
                ] {
                    assert!(
                        pak.size(key).is_some() && pak.size(&format!("{key}.b9meta")).is_some(),
                        "missing {key}"
                    );
                }
                assert!(pak.size("assets/tiles_2x2.png").is_none());
                assert!(pak.size("assets/scripts/gay.glb").is_none());
            } else {
                assert_eq!(pak.paths().count(), 1);
            }
            let exe = out.join(format!("engine_player{}", std::env::consts::EXE_SUFFIX));
            let run = Command::new(exe)
                .current_dir(temp.path())
                .args(["--headless", "--max-frames", "5"])
                .output()
                .unwrap();
            assert!(
                run.status.success(),
                "{}",
                String::from_utf8_lossy(&run.stderr)
            );
            assert_eq!(fs::read_dir(out).unwrap().count(), 3);
        }
    }
}

#[test]
fn publishes_cooked_png_and_leaves_existing_output_intact_on_failure() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    let assets = root.join("assets");
    fs::create_dir_all(&assets).unwrap();
    fs::write(
        root.join("project.toml"),
        "schema_version=1\n[project]\nname='Cook test'\nstartup_scene='main.level.ron'",
    )
    .unwrap();
    fs::write(root.join("main.level.ron"), "(texture: \"atlas.png\")").unwrap();
    fs::write(
        assets.join("atlas.png"),
        include_bytes!("../../../samples/sandbox_2d/assets/tiles_2x2.png"),
    )
    .unwrap();
    let prebuilt = temp.path().join("prebuilt-player");
    fs::write(&prebuilt, "test player").unwrap();
    let mut options = BuildOptions {
        project: root,
        output: temp.path().join("success"),
        player: Some(prebuilt),
        profile: BuildProfile::Debug,
        target: None,
        include: Vec::new(),
    };
    let report = export(&options, |_| ()).unwrap();
    assert_eq!(
        fs::read_to_string(report.executable).unwrap(),
        "test player"
    );
    let pak = PakArchive::open(options.output.join("game.pak")).unwrap();
    assert_eq!(report.packed_files, 3);
    let meta = String::from_utf8(pak.read("assets/atlas.png.meta").unwrap()).unwrap();
    assert!(
        meta.contains("processed_info: Some") && meta.contains("ImageLoader"),
        "{meta}"
    );
    assert!(!assets.join("atlas.png.meta").exists());
    assert!(export(&options, |_| ())
        .unwrap_err()
        .to_string()
        .contains("not empty"));
    options.output = temp.path().join("failure");
    fs::create_dir(&options.output).unwrap();
    fs::write(assets.join("atlas.png"), "not an image").unwrap();
    let error = export(&options, |_| ()).unwrap_err();
    assert!(format!("{error:#}").contains("atlas.png"));
    assert_eq!(fs::read_dir(&options.output).unwrap().count(), 0);
}
