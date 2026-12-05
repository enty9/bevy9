//! End-to-end integration tests for Stage 10.1 VFX & 2D lighting in `engine_editor_bridge`:
//! - BRP `engine.vfx.*` load/validate/save/preview/stats/burst
//! - Outliner preset spawning (`vfx_emitter`, `point_light2d`, `spot_light2d`, `directional_light2d`, `shadow_caster2d`)
//! - Viewport drop spawning of `.vfx.ron` assets
//! - `.level.ron` scene serialization roundtrip of all VFX & 2D lighting components
//! - PIE Play/Pause/Stop snapshot & restore with VFX reset generation

use std::fs;

use bevy_app::App;
use bevy_ecs::prelude::*;
use bevy_remote::RemoteMethods;
use bevy_transform::components::Transform;
use engine_assets::{AssetRegistry, EngineAssetsPlugin};
use engine_core::{EngineCorePlugin, EntityGuid, EntityGuidMap, WorldMode};
use engine_editor_bridge::{brp::build_remote_plugin, PieController, PieSessionState};
use engine_project_settings::VfxSettings;
use engine_protocol::{
    EntityPresetKind, VfxEffectSpec, METHOD_ASSET_SPAWN_IN_VIEWPORT, METHOD_ENTITY_SPAWN_PRESET,
    METHOD_VFX_BURST, METHOD_VFX_LOAD, METHOD_VFX_PREVIEW, METHOD_VFX_SAVE, METHOD_VFX_STATS,
    METHOD_VFX_VALIDATE,
};
use engine_scene::{
    load_level_from_str, save_level_to_string, EngineScenePlugin, LevelMetadata, SceneEntity,
};
use engine_vfx::{
    DirectionalLight2d, EngineVfxPlugin, Lighting2dSettings, NormalMap2d, PointLight2d,
    ShadowCaster2d, SpotLight2d, VfxEmitter, VfxOptions,
};
use serde_json::{json, Value};

fn build_test_app(assets_dir: std::path::PathBuf) -> App {
    let mut app = App::new();
    app.insert_resource(WorldMode::Mode2D)
        .insert_resource(AssetRegistry::new(assets_dir, None))
        .insert_resource(VfxOptions::from_settings(
            VfxSettings {
                enabled: true,
                lighting_2d: true,
                max_particles_per_emitter: 8192,
                shadow_ray_steps: 48,
            },
            false,
            true,
            true,
        ))
        .add_plugins((
            bevy_app::TaskPoolPlugin::default(),
            bevy_asset::AssetPlugin::default(),
            EngineCorePlugin,
            EngineAssetsPlugin,
            EngineScenePlugin,
            EngineVfxPlugin,
            build_remote_plugin(),
        ));
    app.init_resource::<PieSessionState>();
    app
}

fn call_brp(app: &mut App, method: &str, params: Option<Value>) -> Value {
    let sys_id = match app
        .world()
        .resource::<RemoteMethods>()
        .get(method)
        .unwrap_or_else(|| panic!("BRP method '{method}' not registered"))
    {
        bevy_remote::RemoteMethodSystemId::Instant(id) => *id,
        bevy_remote::RemoteMethodSystemId::Watching(_) => panic!("unexpected watching method"),
    };
    app.world_mut()
        .run_system_with(sys_id, params)
        .expect("system should run")
        .unwrap_or_else(|err| panic!("BRP '{method}' returned error: {err:?}"))
}

#[test]
fn vfx_presets_viewport_spawn_level_roundtrip_and_pie_restore() {
    let tmp = tempfile::tempdir().unwrap();
    let assets_dir = tmp.path().join("assets");
    fs::create_dir_all(&assets_dir).unwrap();

    let mut app = build_test_app(assets_dir);
    app.update();

    // 1. Create & save a .vfx.ron effect via BRP
    let path = "vfx/sparks.vfx.ron";
    let loaded = call_brp(&mut app, METHOD_VFX_LOAD, Some(json!({ "path": path })));
    assert_eq!(loaded["exists"], false);
    let effect_json = loaded["effect"].clone();

    let val = call_brp(
        &mut app,
        METHOD_VFX_VALIDATE,
        Some(json!({ "effect": effect_json })),
    );
    assert_eq!(val["ok"], true);

    let saved = call_brp(
        &mut app,
        METHOD_VFX_SAVE,
        Some(json!({ "path": path, "effect": effect_json })),
    );
    assert_eq!(saved["saved"], true);

    let preview = call_brp(
        &mut app,
        METHOD_VFX_PREVIEW,
        Some(json!({ "effect": effect_json, "duration_secs": 0.5 })),
    );
    assert_eq!(preview["ok"], true);
    assert!(preview["alive_count"].as_u64().unwrap() > 0);

    // 2. Drop the .vfx.ron asset into Viewport -> spawns VfxEmitter with effect_uuid
    let asset_uuid = app
        .world()
        .resource::<AssetRegistry>()
        .get_by_path(path)
        .expect(".vfx.ron should be indexed")
        .uuid;
    let dropped = call_brp(
        &mut app,
        METHOD_ASSET_SPAWN_IN_VIEWPORT,
        Some(json!({ "uuid": asset_uuid, "x": 100.0, "y": 100.0 })),
    );
    let dropped_guid: EntityGuid = serde_json::from_value(dropped["guid"].clone()).unwrap();
    let dropped_entity = app
        .world()
        .resource::<EntityGuidMap>()
        .get_entity(dropped_guid)
        .unwrap();
    let emitter_comp = app.world().get::<VfxEmitter>(dropped_entity).unwrap();
    assert_eq!(emitter_comp.effect_uuid, Some(asset_uuid));
    assert!(emitter_comp.effect_path.is_empty(), "UUID-bound effects must survive renames without a stale export dependency");

    // 3. Spawn all 5 Stage 10.1 presets via BRP
    for preset in [
        EntityPresetKind::VfxEmitter,
        EntityPresetKind::PointLight2d,
        EntityPresetKind::SpotLight2d,
        EntityPresetKind::DirectionalLight2d,
        EntityPresetKind::ShadowCaster2d,
    ] {
        let res = call_brp(
            &mut app,
            METHOD_ENTITY_SPAWN_PRESET,
            Some(json!({ "preset": preset })),
        );
        assert!(res["guid"].is_string());
    }

    // Add Lighting2dSettings + NormalMap2d entity too
    app.world_mut().spawn((
        SceneEntity,
        EntityGuid::new(),
        Name::new("Lit Surface"),
        Transform::default(),
        Lighting2dSettings::default(),
        NormalMap2d::default(),
    ));

    app.update();

    // 4. Stats & Burst via BRP
    let stats = call_brp(&mut app, METHOD_VFX_STATS, None);
    assert_eq!(stats["vfx_enabled"], true);
    assert_eq!(stats["lighting_2d_enabled"], true);
    assert_eq!(stats["emitter_entity_count"], 2);
    assert_eq!(stats["light_2d_count"], 3);
    assert_eq!(stats["shadow_caster_2d_count"], 1);
    assert_eq!(stats["normal_map_2d_count"], 1);

    let burst = call_brp(
        &mut app,
        METHOD_VFX_BURST,
        Some(json!({ "guid": dropped_guid, "count": 32 })),
    );
    assert_eq!(burst["triggered"], 1);

    // 5. .level.ron serialization roundtrip preserves all 7 Stage 10.1 components!
    let ron_scene = save_level_to_string(
        app.world(),
        &LevelMetadata {
            name: "VFX Smoke".to_owned(),
            world_mode: WorldMode::Mode2D,
        },
    )
    .expect("scene should serialize");
    let mut fresh_app = build_test_app(tmp.path().join("assets"));
    load_level_from_str(fresh_app.world_mut(), &ron_scene).expect("scene should deserialize");
    fresh_app.update();

    assert_eq!(
        fresh_app
            .world_mut()
            .query::<&VfxEmitter>()
            .iter(fresh_app.world())
            .count(),
        2
    );
    assert_eq!(
        fresh_app
            .world_mut()
            .query::<&PointLight2d>()
            .iter(fresh_app.world())
            .count(),
        1
    );
    assert_eq!(
        fresh_app
            .world_mut()
            .query::<&SpotLight2d>()
            .iter(fresh_app.world())
            .count(),
        1
    );
    assert_eq!(
        fresh_app
            .world_mut()
            .query::<&DirectionalLight2d>()
            .iter(fresh_app.world())
            .count(),
        1
    );
    assert_eq!(
        fresh_app
            .world_mut()
            .query::<&ShadowCaster2d>()
            .iter(fresh_app.world())
            .count(),
        1
    );
    assert_eq!(
        fresh_app
            .world_mut()
            .query::<&NormalMap2d>()
            .iter(fresh_app.world())
            .count(),
        1
    );
    assert_eq!(
        fresh_app
            .world_mut()
            .query::<&Lighting2dSettings>()
            .iter(fresh_app.world())
            .count(),
        1
    );

    // 6. PIE Play -> Pause -> Stop resets VFX generation, hides editor gizmos during PIE, and restores
    let gen_before = app.world().resource::<VfxOptions>().reset_generation;
    assert!(app.world().resource::<VfxOptions>().draw_gizmos);
    PieController::play(app.world_mut()).expect("PIE play should succeed");
    assert!(app.world().resource::<VfxOptions>().simulate);
    assert!(!app.world().resource::<VfxOptions>().draw_gizmos);
    assert!(app.world().resource::<VfxOptions>().reset_generation > gen_before);

    PieController::pause(app.world_mut()).expect("PIE pause should succeed");
    assert!(!app.world().resource::<VfxOptions>().simulate);
    assert!(!app.world().resource::<VfxOptions>().draw_gizmos);

    PieController::stop(app.world_mut()).expect("PIE stop should succeed");
    assert!(!app.world().resource::<VfxOptions>().simulate);
    assert!(app.world().resource::<VfxOptions>().draw_gizmos);
    assert_eq!(
        app.world_mut()
            .query::<&VfxEmitter>()
            .iter(app.world())
            .count(),
        2
    );

    let _ = VfxEffectSpec::starter_fire_3d();
}
