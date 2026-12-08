//! Editor-independent game bootstrap. All game content comes from `game.pak`.

pub mod cli;

use std::{path::Path, sync::Arc, time::Duration};

use anyhow::{ensure, Context};
use bevy::{
    app::{AppExit, ScheduleRunnerPlugin},
    asset::{
        io::{AssetSourceBuilder, AssetSourceId},
        AssetPlugin,
    },
    log::LogPlugin,
    prelude::{
        default, App, AssetApp, AssetServer, DefaultPlugins, Last, MessageWriter, MinimalPlugins,
        PluginGroup, TransformPlugin, Window, WindowPlugin,
    },
    state::app::StatesPlugin,
    window::{PresentMode, WindowResolution},
};
use engine_assets::{
    pak::{package_key, PakArchive, PakAssetReader},
    register_uuid_asset_source, EngineAssetsPlugin, SharedAssetRegistry,
};
use engine_audio::{AudioMixer, AudioOptions, EngineAudioPlugin};
use engine_core::{EngineCorePlugin, ProjectManifest};
use engine_input::{EngineInputPlugin, InputContexts, InputDomain, ProjectInputMapping};
use engine_physics::{CollisionLayers, DefaultCollisionLayers, EnginePhysicsPlugin};
use engine_scene::{load_level_from_str, EngineScenePlugin};
use engine_scripting::{EngineScriptingPlugin, ScriptExecutionOptions, ScriptHotReloadConfig};
use engine_vfx::{EngineVfxPlugin, VfxOptions};

/// Optional CLI network role/address overrides passed to standalone player launches.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetLaunchOverride {
    /// Override scene `NetSession::role` (`server`, `client`, `listen_server`, `offline`).
    pub role: Option<engine_net::NetRole>,
    /// Override UDP bind address for `server` / `listen_server`.
    pub bind_address: Option<String>,
    /// Override server UDP address for `client`.
    pub connect_address: Option<String>,
}

/// Loads a distribution directory and constructs its windowed or headless simulation.
pub fn build_game(dir: &Path, headless: bool, max_frames: Option<u32>) -> anyhow::Result<App> {
    build_game_with_plugins(dir, headless, max_frames, &[])
}

/// Loads a standalone package using the same game registrations as the project host.
pub fn build_game_with_plugins(
    dir: &Path,
    headless: bool,
    max_frames: Option<u32>,
    plugins: &[&dyn engine_sdk::EnginePlugin],
) -> anyhow::Result<App> {
    build_game_with_options(
        dir,
        headless,
        max_frames,
        plugins,
        &NetLaunchOverride::default(),
    )
}

/// Loads a standalone package with optional network role and socket address overrides.
pub fn build_game_with_options(
    dir: &Path,
    headless: bool,
    max_frames: Option<u32>,
    plugins: &[&dyn engine_sdk::EnginePlugin],
    net_override: &NetLaunchOverride,
) -> anyhow::Result<App> {
    let (manifest, _) = ProjectManifest::load_from_dir(dir)?;
    let archive = Arc::new(PakArchive::open(dir.join("game.pak")).context("opening game.pak")?);
    let scene_path = package_key(Path::new(&manifest.project.startup_scene))?;
    let scene = archive
        .read(&scene_path)
        .with_context(|| format!("reading startup scene '{scene_path}' from game.pak"))?;
    let prefix = package_key(Path::new(&manifest.project.assets_dir))?;
    let reader = PakAssetReader::new(archive.clone(), &prefix)?;
    if let Some(mapping) = &manifest.project.input_mapping {
        ensure!(
            archive
                .size(&package_key(&Path::new(&prefix).join(mapping))?)
                .is_some(),
            "input mapping missing from game.pak: {mapping}"
        );
    }
    let registry = SharedAssetRegistry::from_pak(archive, &prefix)?;
    let mut app = App::new();
    app.register_asset_source(
        AssetSourceId::Default,
        AssetSourceBuilder::new(move || Box::new(reader.clone())),
    );
    register_uuid_asset_source(&mut app, registry.clone());
    app.insert_resource(registry);
    let assets = AssetPlugin {
        watch_for_changes_override: Some(false),
        use_asset_processor_override: Some(false),
        ..default()
    };
    if headless {
        app.add_plugins(MinimalPlugins.set(ScheduleRunnerPlugin::run_loop(
            Duration::from_secs_f64(1.0 / 60.0),
        )))
        .add_plugins((LogPlugin::default(), assets, TransformPlugin, StatesPlugin));
    } else {
        let window = &manifest.window;
        app.add_plugins(DefaultPlugins.set(assets).set(WindowPlugin {
            primary_window: Some(Window {
                title: window.title.clone(),
                resolution: WindowResolution::new(window.width, window.height),
                resizable: window.resizable,
                present_mode: if window.vsync {
                    PresentMode::AutoVsync
                } else {
                    PresentMode::AutoNoVsync
                },
                ..default()
            }),
            ..default()
        }));
        app.add_plugins(engine_scene::render_quality::RenderQualityPlugin(manifest.defaults.render.profile));
    }
    app.insert_resource(manifest.project.default_mode)
        .insert_resource(AudioMixer::from(manifest.defaults.audio))
        .insert_resource(AudioOptions {
            backend: manifest.defaults.audio.backend,
            device: !headless,
            gameplay: true,
        })
        .insert_resource(DefaultCollisionLayers(CollisionLayers {
            memberships: manifest.defaults.physics.memberships,
            filter: manifest.defaults.physics.filter,
        }))
        .insert_resource(InputContexts {
            domain: InputDomain::Game,
            ..default()
        })
        .insert_resource(ScriptExecutionOptions::gameplay())
        .insert_resource(ScriptHotReloadConfig::disabled())
        .insert_resource(VfxOptions::from_settings(
            manifest.defaults.vfx,
            true,
            false,
            false,
        ))
        .insert_resource(manifest.clone())
        .add_plugins((
            EngineCorePlugin,
            EngineAssetsPlugin,
            EngineScenePlugin,
            EngineInputPlugin,
            EnginePhysicsPlugin,
            EngineAudioPlugin,
            EngineVfxPlugin,
        ));
    if manifest.defaults.navigation.enabled {
        app.add_plugins(engine_navigation::EngineNavigationPlugin { editor: false });
    }
    app.add_plugins(engine_world::EngineWorldPlugin {
        enabled: manifest.defaults.world_partition.enabled,
    });
    app.insert_resource(engine_terrain::TerrainOptions::from_settings(
        manifest.defaults.terrain,
        false,
    ));
    app.add_plugins(engine_terrain::EngineTerrainPlugin);
    let mut net_options =
        engine_net::NetOptions::from_settings(manifest.defaults.networking, true, false);
    net_options.role_override = net_override.role;
    net_options.bind_override = net_override.bind_address.clone();
    net_options.connect_override = net_override.connect_address.clone();
    app.insert_resource(net_options);
    app.add_plugins(engine_net::EngineNetPlugin);
    engine_sdk::install(&mut app, plugins, false)?;
    app.add_plugins(EngineScriptingPlugin);
    if !headless {
        app.add_plugins(bevy_settings::SettingsPlugin::new(&format!(
            "bevy9-{}",
            manifest.project.id
        )));
    }
    if let Some(mapping) = manifest.project.input_mapping {
        let handle = app
            .world()
            .resource::<AssetServer>()
            .load(package_key(Path::new(&mapping))?);
        app.insert_resource(ProjectInputMapping(handle));
    }
    load_level_from_str(app.world_mut(), std::str::from_utf8(&scene)?)
        .with_context(|| format!("loading scene '{scene_path}'"))?;
    if let Some(mut remaining) = max_frames {
        app.add_systems(Last, move |mut exit: MessageWriter<AppExit>| {
            remaining = remaining.saturating_sub(1);
            if remaining == 0 {
                exit.write(AppExit::Success);
            }
        });
    }
    Ok(app)
}
