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
    meta::compute_file_blake3,
    pak::{package_key, Compression, PakWriter},
    AssetRegistry, AssetWatcherResource,
};
use engine_core::{AssetUuid, EntityGuid, WorldMode};
use engine_input::{InputMappingAsset, ProjectInputMapping};
use engine_scene::{save_level_to_string, ActiveScene, EngineScenePlugin, LevelMetadata, SceneEntity};
use engine_scripting::{ScriptFileTracker, ScriptHotReloadWatcher, ScriptSourceKey};
use engine_vfx::{
    PointLight2d, ShadowCaster2d, VfxEffectAsset, VfxEmitter, VfxOptions, VfxRuntimeStats,
};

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

#[test]
fn partition_streams_across_a_boundary_and_back_from_pak() {
    use bevy::prelude::{ButtonInput, ChildOf, KeyCode};
    use engine_core::EntityGuidMap;

    let dir = package("sandbox_3d");
    let (mut manifest, _) = engine_core::ProjectManifest::load_from_dir(dir.path()).unwrap();
    manifest.project.startup_scene = "scenes/streaming.level.ron".into();
    manifest.defaults.world_partition.enabled = true;
    manifest.save_to_file(dir.path().join("project.toml")).unwrap();
    let mut app = engine_player::build_game(dir.path(), true, None).unwrap();
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(1.0 / 60.0)));
    let guid = |id| EntityGuid::parse_str(&format!("ed000000-0000-4000-8000-{id:012}")).unwrap();
    let probe = app.world().resource::<EntityGuidMap>().get_entity(guid(1)).unwrap();
    let mut previous_west = None;
    for (key, expected) in [(None, 10), (Some(KeyCode::KeyD), 20), (Some(KeyCode::KeyA), 10)] {
        let mut keys = ButtonInput::default();
        if let Some(key) = key { keys.press(key); }
        app.insert_resource(keys);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            app.update();
            let guids = app.world().resource::<EntityGuidMap>();
            if let Some(entity) = guids.get_entity(guid(expected)) {
                assert_eq!(guids.get_entity(guid(1)), Some(probe));
                assert_eq!(app.world().resource::<ActiveScene>().name, "World Partition");
                if expected == 10 {
                    assert!(!guids.contains_guid(guid(20)));
                    let cube = guids.get_entity(guid(11)).unwrap();
                    assert_eq!(app.world().get::<ChildOf>(cube).unwrap().parent(), entity);
                    assert_ne!(previous_west, Some(entity));
                    previous_west = Some(entity);
                } else {
                    assert!(!guids.contains_guid(guid(10)) && !guids.contains_guid(guid(11)));
                }
                break;
            }
            assert!(Instant::now() < deadline, "cell {expected} did not stream with input {key:?}");
            thread::sleep(Duration::from_millis(2));
        }
    }
}

#[test]
fn floating_origin_shifts_and_streams_far_beacon_from_pak() {
    use bevy::prelude::{ButtonInput, KeyCode, Transform};
    use engine_core::EntityGuidMap;
    use engine_world::{FloatingOriginState, WorldOrigin};

    let dir = package("sandbox_3d");
    let (mut manifest, _) = engine_core::ProjectManifest::load_from_dir(dir.path()).unwrap();
    manifest.project.startup_scene = "scenes/floating_origin.level.ron".into();
    manifest.defaults.world_partition.enabled = true;
    manifest.save_to_file(dir.path().join("project.toml")).unwrap();
    let mut app = engine_player::build_game(dir.path(), true, None).unwrap();
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_secs_f64(1.0 / 60.0),
    ));

    let guid = |id| EntityGuid::parse_str(&format!("ed000000-0000-4000-8000-{id:012}")).unwrap();
    let traveler = app
        .world()
        .resource::<EntityGuidMap>()
        .get_entity(guid(21))
        .unwrap();
    let pinned = app
        .world()
        .resource::<EntityGuidMap>()
        .get_entity(guid(23))
        .unwrap();
    let pinned_start = app.world().get::<Transform>(pinned).unwrap().translation;

    // Starting cell (0, 0) streams east.level.ron (guid 20).
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.update();
        if app.world().resource::<EntityGuidMap>().contains_guid(guid(20)) {
            break;
        }
        assert!(Instant::now() < deadline, "starting east sphere did not stream");
        thread::sleep(Duration::from_millis(2));
    }

    // Hold D until the traveler crosses world X >= 1000 and streams far_beacon.level.ron (guid 30).
    let mut keys = ButtonInput::default();
    keys.press(KeyCode::KeyD);
    app.insert_resource(keys);

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.update();
        let local_x = app.world().get::<Transform>(traveler).unwrap().translation.x;
        assert!(
            local_x.abs() <= 12.0,
            "FloatingOrigin must keep local X bounded near 0, got {local_x}"
        );
        // Pinned horizon marker must never shift.
        assert_eq!(
            app.world().get::<Transform>(pinned).unwrap().translation,
            pinned_start
        );

        let guids = app.world().resource::<EntityGuidMap>();
        if let Some(beacon) = guids.get_entity(guid(30)) {
            assert!(!guids.contains_guid(guid(20)), "starting cell should have unloaded");
            let origin = *app.world().resource::<WorldOrigin>();
            assert!(
                origin.shift_count >= 100,
                "expected >= 100 floating-origin shifts across 1000 units, got {}",
                origin.shift_count
            );
            assert!(origin.offset.x >= 992.0 && origin.offset.x <= 1016.0);
            let beacon_local = app.world().get::<Transform>(beacon).unwrap().translation;
            let beacon_world = origin.to_world(beacon_local);
            assert!(
                (beacon_world.x - 1002.0).abs() < 1e-4 && (beacon_world.y - 1.5).abs() < 1e-4,
                "far beacon must stream at exact world (1002.0, 1.5, 0.0), got {beacon_world:?}"
            );
            let state = *app.world().get::<FloatingOriginState>(traveler).unwrap();
            assert!(state.active);
            assert_eq!(state.shift_count, origin.shift_count);
            assert!(state.world_position.x >= 1000.0);
            break;
        }
        assert!(Instant::now() < deadline, "far beacon cell at X=1000 did not stream from pak");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn packed_navigation_bakes_tile_layer_and_floor_geometry_by_uuid() {
    use bevy::math::Vec3;
    use engine_navigation::{BehaviorTrace, NavMesh, NavSurface, TreeStatus};
    for (sample, scene, start, end) in [
        ("sandbox_2d", "tilemap_and_clips", Vec3::new(-80., 16., 0.), Vec3::new(80.,16.,0.)),
        ("sandbox_3d", "patrol", Vec3::new(-5.,0.1,3.), Vec3::new(5.,0.1,-3.)),
    ] {
        let dir = package(sample);
        let (mut manifest, _) = engine_core::ProjectManifest::load_from_dir(dir.path()).unwrap();
        manifest.project.startup_scene = format!("scenes/{scene}.level.ron");
        manifest.defaults.navigation.enabled = true;
        manifest.save_to_file(dir.path().join("project.toml")).unwrap();
        let mut app = engine_player::build_game(dir.path(), true, None).unwrap();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        let mut surfaces = app.world_mut().query::<&NavSurface>();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            app.update();
            let world = app.world();
            let surface = surfaces.single(world).unwrap();
            if let Some(mesh) = surface.mesh(world.resource::<Assets<NavMesh>>()) {
                assert!(mesh.find_path(start, end, 0.01).unwrap().len() >= 3);
                break;
            }
            assert!(Instant::now() < deadline, "timed out baking navigation from {sample} package");
            thread::sleep(Duration::from_millis(5));
        }
        let mut traces = app.world_mut().query::<&BehaviorTrace>();
        // Asset readiness is asynchronous. Once running, verify behavior using a
        // bounded number of exact fixed ticks, independent of host speed.
        while traces.single(app.world()).unwrap().status == TreeStatus::WaitingForAsset {
            app.update();
            app.world_mut().run_schedule(bevy::app::FixedUpdate);
            assert!(Instant::now() < deadline, "tree failed to load from {sample}");
            thread::sleep(Duration::from_millis(1));
        }
        let mut saw_wait = false;
        let mut saw_fallback = false;
        for _ in 0..2048 {
            app.world_mut().run_schedule(bevy::app::FixedUpdate);
            let trace = traces.single(app.world()).unwrap();
            saw_wait |= trace.active_node.ends_with("Wait");
            saw_fallback |= trace.active_node.contains("Selector[1]");
            if trace.status == TreeStatus::Success { break; }
        }
        assert_eq!(traces.single(app.world()).unwrap().status, TreeStatus::Success, "{sample}");
        assert!(saw_wait);
        if sample == "sandbox_2d" { assert!(saw_fallback, "blocked tile must select the alternative target"); }
    }
}

#[test]
fn player_loads_vfx_asset_and_2d_lighting_from_game_pak() {
    let dir = tempfile::tempdir().unwrap();
    let vfx_src = include_str!("../../../samples/sandbox_2d/assets/vfx/fireflies_2d.vfx.ron");
    let vfx_tmp = dir.path().join("fireflies_2d.vfx.ron.tmp");
    fs::write(&vfx_tmp, vfx_src).unwrap();
    let hash = compute_file_blake3(&vfx_tmp).unwrap();
    fs::remove_file(&vfx_tmp).unwrap();

    let vfx_uuid = AssetUuid::parse_str("a0101000-0000-4000-8000-000000000002").unwrap();
    let vfx_meta = format!(
        "(\n    schema_version: 1,\n    uuid: (\"{vfx_uuid}\"),\n    kind: vfx,\n    source_hash: \"{hash}\",\n    tags: [],\n    dependencies: [],\n    import_settings: (\n        kind: \"generic\",\n    ),\n)\n"
    );

    // Author a minimal scene containing VfxEmitter (referencing the packaged .vfx.ron by UUID),
    // PointLight2d, and ShadowCaster2d.
    let mut author_app = bevy::prelude::App::new();
    author_app
        .insert_resource(WorldMode::Mode2D)
        .add_plugins((engine_core::EngineCorePlugin, EngineScenePlugin));
    author_app.world_mut().spawn((
        SceneEntity,
        EntityGuid::new(),
        bevy::prelude::Name::new("Fireflies"),
        bevy::prelude::Transform::default(),
        VfxEmitter {
            effect_uuid: Some(vfx_uuid),
            effect_path: String::new(),
            ..Default::default()
        },
    ));
    author_app.world_mut().spawn((
        SceneEntity,
        EntityGuid::new(),
        bevy::prelude::Name::new("Torch"),
        bevy::prelude::Transform::default(),
        PointLight2d::default(),
    ));
    author_app.world_mut().spawn((
        SceneEntity,
        EntityGuid::new(),
        bevy::prelude::Name::new("Pillar"),
        bevy::prelude::Transform::default(),
        ShadowCaster2d::default(),
    ));
    let scene_ron = save_level_to_string(
        author_app.world(),
        &LevelMetadata {
            name: "VFX Pack".to_owned(),
            world_mode: WorldMode::Mode2D,
        },
    )
    .unwrap();

    let manifest_toml = r#"schema_version = 1

[project]
name = "VFX Packaged"
default_mode = "2d"
startup_scene = "scenes/main.level.ron"

[vfx]
enabled = true
lighting_2d = true
max_particles_per_emitter = 4096
shadow_ray_steps = 32
"#;
    fs::write(dir.path().join("project.toml"), manifest_toml).unwrap();

    let mut writer =
        PakWriter::new(fs::File::create(dir.path().join("game.pak")).unwrap()).unwrap();
    writer
        .add(
            "assets/vfx/fireflies_2d.vfx.ron",
            vfx_src.as_bytes(),
            Compression::Zlib,
        )
        .unwrap();
    writer
        .add(
            "assets/vfx/fireflies_2d.vfx.ron.b9meta",
            vfx_meta.as_bytes(),
            Compression::Zlib,
        )
        .unwrap();
    writer
        .add("scenes/main.level.ron", scene_ron.as_bytes(), Compression::Zlib)
        .unwrap();
    writer.finish().unwrap();

    let mut app = engine_player::build_game(dir.path(), true, None).unwrap();
    let opts = *app.world().resource::<VfxOptions>();
    assert!(opts.enabled && opts.lighting_2d);
    assert_eq!(opts.max_particles_per_emitter, 4096);
    assert_eq!(opts.shadow_ray_steps, 32);

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.update();
        let world = app.world();
        let stats = world.resource::<VfxRuntimeStats>().snapshot;
        let loaded_vfx = world
            .resource::<Assets<VfxEffectAsset>>()
            .iter()
            .any(|(_, asset)| asset.spec.name == "Fireflies 2D");
        // fireflies_2d.vfx.ron has capacity 2048; default starter has 2048 too, so also verify
        // the VfxEffectAsset loaded from game.pak AND stats reflect the resolved emitter + 2D lights.
        if loaded_vfx && stats.allocated_gpu_particles == 2048 {
            assert_eq!(stats.emitter_entity_count, 1);
            assert_eq!(stats.gpu_emitter_count, 1);
            assert_eq!(stats.light_2d_count, 1);
            assert_eq!(stats.shadow_caster_2d_count, 1);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "packaged .vfx.ron was not loaded from game.pak (stats={stats:?})"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn terrain_heightfield_and_foliage_load_and_collide_from_pak() {
    use bevy::prelude::{Transform, With};
    use engine_core::EntityGuidMap;
    use engine_terrain::{FoliageInstanceEntity, TerrainAsset, TerrainColliderChild};

    let dir = package("sandbox_3d");
    let (mut manifest, _) = engine_core::ProjectManifest::load_from_dir(dir.path()).unwrap();
    manifest.project.startup_scene = "scenes/terrain_foliage.level.ron".into();
    manifest.defaults.terrain.enabled = true;
    manifest.save_to_file(dir.path().join("project.toml")).unwrap();

    let mut app = engine_player::build_game(dir.path(), true, None).unwrap();
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_secs_f64(1.0 / 60.0),
    ));

    let ball_guid = EntityGuid::parse_str("ed200000-0000-4000-8000-000000000103").unwrap();
    let ball = app
        .world()
        .resource::<EntityGuidMap>()
        .get_entity(ball_guid)
        .unwrap();

    // Wait for `.terrain.ron` and `.foliage.ron` to stream asynchronously from `game.pak`.
    let deadline = Instant::now() + Duration::from_secs(10);
    let expected_surface_y;
    loop {
        app.update();
        let has_collider = app
            .world_mut()
            .query_filtered::<bevy::prelude::Entity, With<TerrainColliderChild>>()
            .iter(app.world())
            .count()
            == 1;
        let foliage_count = app
            .world_mut()
            .query_filtered::<bevy::prelude::Entity, With<FoliageInstanceEntity>>()
            .iter(app.world())
            .count();
        if has_collider && foliage_count >= 100 {
            let terrain_asset = app
                .world()
                .resource::<Assets<TerrainAsset>>()
                .iter()
                .next()
                .map(|(_, a)| a.clone())
                .unwrap();
            expected_surface_y = terrain_asset.sample_height_local(2.0, 1.0);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "packaged terrain/foliage did not hydrate from game.pak (collider={has_collider}, foliage={foliage_count})"
        );
        thread::sleep(Duration::from_millis(2));
    }

    let surface_y = expected_surface_y.expect("ball XZ inside terrain bounds");

    // Step simulation so the dynamic ball falls from y = 8.0 and collides with the heightfield.
    for _ in 0..160 {
        app.update();
    }
    let final_pos = app.world().get::<Transform>(ball).unwrap().translation;
    let ground_here = app
        .world()
        .resource::<Assets<TerrainAsset>>()
        .iter()
        .next()
        .and_then(|(_, t)| t.sample_height_local(final_pos.x, final_pos.z))
        .unwrap_or(surface_y);
    assert!(
        final_pos.y > ground_here + 0.35 && final_pos.y < 7.5,
        "rolling ball must fall and stay supported by packaged terrain heightfield (ball={final_pos:?}, ground={ground_here})"
    );
}

#[test]
fn network_server_and_client_replicate_from_pak() {
    use bevy::prelude::Transform;
    use engine_core::EntityGuidMap;
    use engine_net::{
        NetConfigAsset, NetRole, NetRuntime, NetValue, ReplicatedState, TransportAddr,
    };
    use engine_player::NetLaunchOverride;

    let dir = package("sandbox_3d");
    let (mut manifest, _) = engine_core::ProjectManifest::load_from_dir(dir.path()).unwrap();
    manifest.project.startup_scene = "scenes/multiplayer_arena.level.ron".into();
    manifest.defaults.networking.enabled = true;
    manifest.save_to_file(dir.path().join("project.toml")).unwrap();

    // 1. Boot authoritative Server from game.pak on an ephemeral UDP port.
    let mut server = engine_player::build_game_with_options(
        dir.path(),
        true,
        None,
        &[],
        &NetLaunchOverride {
            role: Some(NetRole::Server),
            bind_address: Some("127.0.0.1:0".to_owned()),
            connect_address: None,
        },
    )
    .expect("build server app from game.pak");
    server.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_secs_f64(1.0 / 60.0),
    ));

    // Wait for `.net.ron` asset to stream from `game.pak` and bind UDP listener.
    let deadline = Instant::now() + Duration::from_secs(10);
    let server_socket_addr = loop {
        server.update();
        let loaded_cfg = server
            .world()
            .resource::<Assets<NetConfigAsset>>()
            .iter()
            .any(|(_, a)| a.name == "Multiplayer Arena Profile");
        if loaded_cfg
            && let Some(TransportAddr::Udp(addr)) =
                server.world().resource::<NetRuntime>().local_addr()
        {
            break addr;
        }
        assert!(
            Instant::now() < deadline,
            "server did not load arena.net.ron from game.pak and bind UDP"
        );
        thread::sleep(Duration::from_millis(2));
    };

    // 2. Boot standalone Client from the exact same game.pak pointing at server's UDP address.
    let mut client = engine_player::build_game_with_options(
        dir.path(),
        true,
        None,
        &[],
        &NetLaunchOverride {
            role: Some(NetRole::Client),
            bind_address: None,
            connect_address: Some(server_socket_addr.to_string()),
        },
    )
    .expect("build client app from game.pak");
    client.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_secs_f64(1.0 / 60.0),
    ));

    let beacon_guid = EntityGuid::parse_str("ed400000-0000-4000-8000-000000000104").unwrap();
    let client_beacon = client
        .world()
        .resource::<EntityGuidMap>()
        .get_entity(beacon_guid)
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut replicated_ok = false;
    while Instant::now() < deadline {
        server.update();
        client.update();
        let connected = client.world().resource::<NetRuntime>().is_connected();
        let status_online = client
            .world()
            .get::<ReplicatedState>(client_beacon)
            .and_then(|s| s.get("status"))
            == Some(&NetValue::String("online".into()));
        let moved = client
            .world()
            .get::<Transform>(client_beacon)
            .is_some_and(|t| t.translation.x.abs() > 0.05);
        if connected && status_online && moved {
            replicated_ok = true;
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }

    assert!(
        replicated_ok,
        "client packaged from game.pak must connect over UDP and receive Server Beacon transform + ReplicatedState"
    );

    server.world_mut().resource_mut::<NetRuntime>().shutdown();
    client.world_mut().resource_mut::<NetRuntime>().shutdown();
}
