//! Boot a real package without loose assets, a source checkout, or an editor host at runtime.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

use bevy::asset::Assets;
use engine_assets::{
    pak::{package_key, Compression, PakWriter},
    AssetRegistry, AssetWatcherResource,
};
use engine_input::{InputMappingAsset, ProjectInputMapping};
use engine_scene::ActiveScene;
use engine_scripting::{ScriptFileTracker, ScriptHotReloadWatcher, ScriptSourceKey};

fn package(sample: &str) -> tempfile::TempDir {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../samples")
        .join(sample);
    let package = tempfile::tempdir().unwrap();
    fs::copy(
        source.join("project.toml"),
        package.path().join("project.toml"),
    )
    .unwrap();
    let mut entries = BTreeMap::new();
    for folder in ["assets", "scenes"] {
        for entry in walkdir::WalkDir::new(source.join(folder)) {
            let entry = entry.unwrap();
            if entry.file_type().is_file() {
                entries.insert(
                    package_key(entry.path().strip_prefix(&source).unwrap()).unwrap(),
                    entry.into_path(),
                );
            }
        }
    }
    let mut writer =
        PakWriter::new(fs::File::create(package.path().join("game.pak")).unwrap()).unwrap();
    for (key, path) in entries {
        writer
            .add(&key, &fs::read(path).unwrap(), Compression::Zlib)
            .unwrap();
    }
    writer.finish().unwrap();
    package
}

#[test]
fn player_loads_mapping_and_compiles_rhai_from_packed_2d_game() {
    let dir = package("sandbox_2d");
    let mut app = engine_player::build_game(dir.path(), true, None).unwrap();
    assert_eq!(app.world().resource::<ActiveScene>().name, "Sandbox 2D");
    assert!(!app.world().contains_resource::<AssetWatcherResource>());
    assert!(!app.world().contains_resource::<ScriptHotReloadWatcher>());
    let world = app.world();
    let registry = world.resource::<AssetRegistry>();
    let hero = registry.get_by_path("scripts/player_2d.rhai").unwrap();
    let mapping = world.resource::<ProjectInputMapping>().0.clone();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.update();
        let world = app.world();
        if world
            .resource::<Assets<InputMappingAsset>>()
            .get(&mapping)
            .is_some()
            && world
                .resource::<ScriptFileTracker>()
                .get(&ScriptSourceKey::Asset(hero.uuid))
                .is_some_and(|s| s.last_hash.is_some() && !s.has_compile_error)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "packaged input mapping or script was not loaded"
        );
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn standalone_binary_finds_sibling_package_from_an_unrelated_working_directory() {
    let dir = package("sandbox_3d");
    let cwd = tempfile::tempdir().unwrap();
    let built = PathBuf::from(env!("CARGO_BIN_EXE_engine_player"));
    let exe = dir.path().join(built.file_name().unwrap());
    fs::hard_link(&built, &exe)
        .or_else(|_| fs::copy(&built, &exe).map(|_| ()))
        .unwrap();
    let run = || {
        Command::new(&exe)
            .current_dir(cwd.path())
            .args(["--headless", "--max-frames", "5"])
            .output()
            .unwrap()
    };
    let output = run();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
    assert_eq!(fs::read_dir(cwd.path()).unwrap().count(), 0);
    fs::remove_file(dir.path().join("game.pak")).unwrap();
    let missing = run();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("game.pak"));
}
