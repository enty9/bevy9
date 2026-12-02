//! Exercise the project crate through both production bootstrappers, without a display.

use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use bevy_app::App;
use bevy_remote::{RemoteMethodSystemId, RemoteMethods};
use clap::Parser;
use engine_assets::pak::{Compression, PakWriter};
use engine_runtime::{build_app_with_plugins, RuntimeCli, RuntimeOptions};
use engine_scene::{save_level_to_string, LevelMetadata};
use engine_scripting::{ScriptComponent, ScriptRuntime};
use plugin_demo::{Demo, GaugeReport};
use serde_json::{json, Value};

fn query(app: &mut App, method: &str, params: Option<Value>) -> Value {
    let Some(&RemoteMethodSystemId::Instant(id)) =
        app.world().resource::<RemoteMethods>().get(method)
    else {
        panic!("missing BRP method {method}");
    };
    app.world_mut()
        .run_system_with(id, params)
        .unwrap()
        .unwrap()
}

fn await_report(app: &mut App, expected: f32) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.update();
        if app.world().resource::<GaugeReport>().0 == [("Battery charge (%)".into(), expected)] {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "custom asset loader/system did not publish gauge"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn edit_in_project_host_and_load_in_packaged_player() {
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    for folder in ["scenes", "assets"] {
        fs::create_dir(root.join(folder)).unwrap();
    }
    for file in [
        "project.toml",
        "scenes/main.level.ron",
        "assets/battery.dial",
    ] {
        fs::copy(sample.join(file), root.join(file)).unwrap();
    }
    let cli = RuntimeCli {
        project: Some(root.into()),
        ..RuntimeCli::parse_from([
            "host",
            "--mode",
            "editor",
            "--ipc-port",
            "0",
            "--brp-port",
            "0",
        ])
    };
    let mut host = build_app_with_plugins(
        &cli,
        RuntimeOptions {
            enable_logging: false,
            headless_graphics: true,
        },
        &[&Demo],
    )
    .unwrap();
    await_report(&mut host, 75.);
    let ui = query(&mut host, "engine.extensions.list", None);
    assert_eq!(ui["tabs"]["game.gauges"]["title"], "Gauges");
    assert_eq!(
        ui["inspectors"]["plugin_demo::Gauge"]["percent"]["maximum"],
        100.
    );
    query(
        &mut host,
        "engine.component.set",
        Some(json!({
            "guid":"90000000-0000-4000-8000-000000000002", "type_path":"plugin_demo::Gauge",
            "value":{"percent": 40.0, "dial":"battery.dial"}
        })),
    );
    await_report(&mut host, 40.);
    assert_eq!(
        query(&mut host, "game.gauges", None),
        json!([{ "dial":"Battery charge (%)", "percent":40.0 }])
    );
    let saved = save_level_to_string(
        host.world(),
        &LevelMetadata {
            name: "Saved".into(),
            world_mode: Default::default(),
        },
    )
    .unwrap();
    drop(host);
    let dir = tempfile::tempdir().unwrap();
    fs::copy(root.join("project.toml"), dir.path().join("project.toml")).unwrap();
    let mut pak = PakWriter::new(fs::File::create(dir.path().join("game.pak")).unwrap()).unwrap();
    pak.add(
        "assets/battery.dial",
        &fs::read(root.join("assets/battery.dial")).unwrap(),
        Compression::Zlib,
    )
    .unwrap();
    pak.add("scenes/main.level.ron", saved.as_bytes(), Compression::Zlib)
        .unwrap();
    pak.finish().unwrap();
    drop(project);

    let mut player =
        engine_player::build_game_with_plugins(dir.path(), true, None, &[&Demo]).unwrap();
    assert!(!player.world().contains_resource::<RemoteMethods>());
    assert!(!player
        .world()
        .contains_resource::<engine_sdk::EditorExtensions>());
    let script = player
        .world_mut()
        .resource_mut::<ScriptRuntime>()
        .register_inline_script(
            "fraction",
            "fn on_start() { props.value = gauge_fraction(40.0); }",
        )
        .unwrap();
    let entity = player
        .world_mut()
        .spawn(ScriptComponent::from_uuid(script).with_property("value", 0.))
        .id();
    await_report(&mut player, 40.);
    let props = &player
        .world()
        .get::<ScriptComponent>(entity)
        .unwrap()
        .properties;
    assert_eq!(props.get("value").unwrap().as_float(), Some(0.4));
}
