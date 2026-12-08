//! Offscreen GPU rendering smoke test verifying `terrain.wesl`, `foliage.wesl`, and
//! `foliage_prepass.wesl` compile cleanly under `wgpu`/`naga` and produce non-empty lit pixels.
//!
//! Run with:
//! `cargo test --offline --manifest-path engine/Cargo.toml -p engine_terrain --test terrain_gpu -- --ignored --test-threads=1`

use std::{fs, thread, time::Duration};

use bevy_app::{App, TaskPoolPlugin, Update};
use bevy_asset::{AssetPlugin, Assets, RenderAssetUsages};
use bevy_camera::{Camera, Camera3d, CameraPlugin, ClearColorConfig, RenderTarget};
use bevy_color::Color;
use bevy_core_pipeline::{
    prepass::{DeferredPrepass, DepthPrepass, MotionVectorPrepass, NormalPrepass},
    tonemapping::Tonemapping,
    CorePipelinePlugin,
};
use bevy_diagnostic::{DiagnosticsPlugin, FrameCountPlugin};
use bevy_ecs::{observer::On, resource::Resource, system::ResMut};
use bevy_gltf::GltfPlugin;
use bevy_image::{Image, ImagePlugin};
use bevy_input::InputPlugin;
use bevy_light::{DirectionalLight, LightPlugin};
use bevy_log::LogPlugin;
use bevy_math::{Quat, Vec3};
use bevy_mesh::{Mesh, MeshPlugin};
use bevy_pbr::{DefaultOpaqueRendererMethod, PbrPlugin};
use bevy_picking::DefaultPickingPlugins;
use bevy_render::{
    gpu_readback::{Readback, ReadbackComplete},
    render_resource::{
        CachedPipelineState, Extent3d, PipelineCache, TextureDimension, TextureFormat,
        TextureUsages,
    },
    RenderApp, RenderPlugin,
};
use bevy_time::TimePlugin;
use bevy_transform::{components::Transform, TransformPlugin};
use bevy_window::{ExitCondition, WindowPlugin};
use bevy_world_serialization::WorldSerializationPlugin;
use engine_assets::{
    configure_asset_plugin_for_project, register_uuid_asset_source, AssetRegistry,
    EngineAssetsPlugin, SharedAssetRegistry,
};
use engine_core::{AssetUuid, EngineCorePlugin, EntityGuid, ProjectPaths};
use engine_physics::EnginePhysicsPlugin;
use engine_scene::SceneEntity;
use engine_terrain::{
    scatter_foliage_on_terrain, EditorBrushTarget, EngineTerrainPlugin, Foliage, FoliageAsset,
    FoliageLiveState, FoliageMeshKind, FoliageScatterParams, FoliageSpecies, Terrain, TerrainAsset,
    TerrainBrushTool, TerrainLiveState, TerrainOptions,
};

#[derive(Resource, Default)]
struct CapturedFrame {
    rgba: Option<Vec<u8>>,
}

#[test]
#[ignore = "Requires a Vulkan/Metal/DX12 GPU adapter"]
fn terrain_and_foliage_shaders_compile_and_render_lit_frame() {
    let mut app = App::new();
    app.insert_resource(TerrainOptions {
        enabled: true,
        editor: false,
        max_foliage_instances: 2048,
    });
    app.add_plugins((
        TaskPoolPlugin::default(),
        FrameCountPlugin,
        TimePlugin,
        TransformPlugin,
        DiagnosticsPlugin,
        InputPlugin,
        WindowPlugin {
            primary_window: None,
            exit_condition: ExitCondition::DontExit,
            ..Default::default()
        },
        AssetPlugin {
            watch_for_changes_override: Some(false),
            ..Default::default()
        },
        LogPlugin::default(),
        RenderPlugin {
            synchronous_pipeline_compilation: true,
            ..Default::default()
        },
        ImagePlugin::default(),
    ));
    app.add_plugins((
        CorePipelinePlugin,
        MeshPlugin,
        CameraPlugin,
        LightPlugin,
        PbrPlugin::default(),
        DefaultPickingPlugins,
        EngineCorePlugin,
        EnginePhysicsPlugin,
        EngineTerrainPlugin,
    ));
    app.init_resource::<CapturedFrame>();

    let mut target = Image::new_fill(
        Extent3d {
            width: 128,
            height: 128,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    target.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT;
    let target_handle = app.world_mut().resource_mut::<Assets<Image>>().add(target);

    app.world_mut()
        .spawn(Readback::texture(target_handle.clone()))
        .observe(|ev: On<ReadbackComplete>, mut cap: ResMut<CapturedFrame>| {
            cap.rgba = Some(ev.event().data.clone());
        });

    let terrain_asset = TerrainAsset::rolling_hills(33, 33, [32.0, 32.0], 3.5);
    let terrain_handle = app
        .world_mut()
        .resource_mut::<Assets<TerrainAsset>>()
        .add(terrain_asset.clone());

    let mut foliage_asset = FoliageAsset::default();
    for sp_idx in 0..foliage_asset.species.len() as u16 {
        foliage_asset.species[usize::from(sp_idx)].preferred_layer = None;
        let _ = scatter_foliage_on_terrain(
            &mut foliage_asset,
            &terrain_asset,
            &FoliageScatterParams {
                species_index: sp_idx,
                target_count: 30,
                seed: 100 + u64::from(sp_idx),
                clear_existing_species: true,
                max_total_instances: 2048,
            },
        );
    }
    let foliage_handle = app
        .world_mut()
        .resource_mut::<Assets<FoliageAsset>>()
        .add(foliage_asset);

    let t_uuid = Some(AssetUuid::new());
    let terrain_guid = EntityGuid::new();
    app.world_mut().spawn((
        SceneEntity,
        terrain_guid,
        Transform::IDENTITY,
        Terrain {
            asset: t_uuid,
            generate_collider: true,
            cast_shadows: true,
        },
        TerrainLiveState {
            bound_uuid: t_uuid,
            handle: Some(terrain_handle),
            collider_enabled: true,
            cast_shadows: true,
            full_rebuild: true,
            material_dirty: true,
            collider_dirty: true,
            ..Default::default()
        },
    ));

    let f_uuid = Some(AssetUuid::new());
    app.world_mut().spawn((
        SceneEntity,
        EntityGuid::new(),
        Transform::IDENTITY,
        Foliage {
            asset: f_uuid,
            terrain_entity: Some(terrain_guid),
            density_scale: 1.0,
            wind_scale: 1.0,
        },
        FoliageLiveState {
            bound_uuid: f_uuid,
            handle: Some(foliage_handle),
            last_density_scale: 1.0,
            last_wind_scale: 1.0,
            needs_rebuild: true,
            ..Default::default()
        },
    ));

    app.world_mut().spawn((
        DirectionalLight {
            illuminance: 20_000.0,
            shadow_maps_enabled: true,
            ..Default::default()
        },
        Transform::from_xyz(12.0, 20.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    app.world_mut().spawn((
        Camera3d::default(),
        Camera {
            clear_color: ClearColorConfig::Custom(Color::srgb(0.02, 0.03, 0.05)),
            ..Default::default()
        },
        RenderTarget::Image(target_handle.into()),
        Tonemapping::None,
        Transform::from_xyz(0.0, 12.0, 18.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    app.finish();
    app.cleanup();

    let mut non_bg_pixels = 0usize;
    for _ in 0..80 {
        app.update();
        if let Some(render_app) = app.get_sub_app(RenderApp)
            && let Some(cache) = render_app.world().get_resource::<PipelineCache>()
        {
            for pipeline in cache.pipelines() {
                if let CachedPipelineState::Err(err) = &pipeline.state
                    && !format!("{err:?}").contains("ShaderNotLoaded")
                {
                    panic!("terrain/foliage pipeline compile failed: {err:?}");
                }
            }
        }
        if let Some(rgba) = app.world().resource::<CapturedFrame>().rgba.as_ref() {
            non_bg_pixels = rgba
                .chunks_exact(4)
                .filter(|px| px[0] > 18 || px[1] > 22 || px[2] > 28)
                .count();
            if non_bg_pixels > 500 {
                break;
            }
        }
        thread::sleep(Duration::from_millis(15));
    }

    assert!(
        non_bg_pixels > 500,
        "expected lit terrain & foliage pixels (> 500), got {non_bg_pixels}"
    );
    let _ = Update;
}

/// Builds a minimal valid binary glTF 2.0 (`.glb`) containing an indexed octahedron mesh
/// with ONLY `POSITION` + indices (no normals, UVs, tangents, or vertex colors) to exercise
/// custom `FoliageMeshKind::GltfMesh` pipeline permutations cleanly.
fn build_minimal_octahedron_glb() -> Vec<u8> {
    let positions: [[f32; 3]; 6] = [
        [0.0, 1.4, 0.0],
        [0.8, 0.4, 0.0],
        [0.0, 0.4, 0.8],
        [-0.8, 0.4, 0.0],
        [0.0, 0.4, -0.8],
        [0.0, 0.0, 0.0],
    ];
    let indices: [u16; 24] = [
        0, 1, 2, 0, 2, 3, 0, 3, 4, 0, 4, 1, 5, 2, 1, 5, 3, 2, 5, 4, 3, 5, 1, 4,
    ];

    let mut bin = Vec::new();
    for v in positions {
        for f in v {
            bin.extend_from_slice(&f.to_le_bytes());
        }
    }
    let pos_byte_len = bin.len();
    for idx in indices {
        bin.extend_from_slice(&idx.to_le_bytes());
    }
    let idx_byte_len = bin.len() - pos_byte_len;
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }

    let json = format!(
        r#"{{"asset":{{"version":"2.0","generator":"bevy9-terrain-gpu"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0,"name":"CrystalTree"}}],"meshes":[{{"name":"Octahedron","primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":{},"target":34962}},{{"buffer":0,"byteOffset":{},"byteLength":{},"target":34963}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":6,"type":"VEC3","max":[0.8,1.4,0.8],"min":[-0.8,0.0,-0.8]}},{{"bufferView":1,"componentType":5123,"count":24,"type":"SCALAR"}}]}}"#,
        bin.len(),
        pos_byte_len,
        pos_byte_len,
        idx_byte_len,
    );
    let mut json_bytes = json.into_bytes();
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }

    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total_len);
    glb.extend_from_slice(&0x4654_6C67u32.to_le_bytes());
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total_len as u32).to_le_bytes());
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    glb.extend_from_slice(&json_bytes);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    glb.extend_from_slice(&bin);
    glb
}

#[test]
#[ignore = "Requires a Vulkan/Metal/DX12 GPU adapter"]
fn terrain_and_foliage_deferred_prepass_tiled_albedo_and_real_glb_mesh() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let assets_dir = root.join("assets");
    let scenes_dir = root.join("scenes");
    let scripts_dir = root.join("scripts");
    fs::create_dir_all(&assets_dir).unwrap();
    fs::create_dir_all(&scenes_dir).unwrap();
    fs::create_dir_all(&scripts_dir).unwrap();

    // Write a real 4x4 high-contrast checkerboard PNG (loaded via `load_image_by_uuid`, which uses ClampToEdge!).
    let mut checker = image::RgbaImage::new(4, 4);
    for y in 0..4_u32 {
        for x in 0..4_u32 {
            let bright = (x / 2 + y / 2).is_multiple_of(2);
            let px = if bright {
                image::Rgba([230, 240, 220, 255])
            } else {
                image::Rgba([35, 65, 30, 255])
            };
            checker.put_pixel(x, y, px);
        }
    }
    checker.save(assets_dir.join("checker.png")).unwrap();
    fs::write(assets_dir.join("foliage_octa.glb"), build_minimal_octahedron_glb()).unwrap();

    let paths = ProjectPaths {
        manifest_path: root.join("project.toml"),
        root_dir: root,
        assets_dir: assets_dir.clone(),
        scenes_dir: scenes_dir.clone(),
        scripts_dir,
    };
    let shared = SharedAssetRegistry::new(assets_dir, Some(scenes_dir));
    let (asset_plugin, _) = configure_asset_plugin_for_project(&paths, false);

    let mut app = App::new();
    app.insert_resource(paths)
        .insert_resource(shared.clone())
        .insert_resource(DefaultOpaqueRendererMethod::deferred())
        .insert_resource(TerrainOptions {
            enabled: true,
            editor: true,
            max_foliage_instances: 1024,
        });
    register_uuid_asset_source(&mut app, shared);
    app.add_plugins((
        TaskPoolPlugin::default(),
        FrameCountPlugin,
        TimePlugin,
        TransformPlugin,
        DiagnosticsPlugin,
        InputPlugin,
        WindowPlugin {
            primary_window: None,
            exit_condition: ExitCondition::DontExit,
            ..Default::default()
        },
        asset_plugin,
        LogPlugin::default(),
        RenderPlugin {
            synchronous_pipeline_compilation: true,
            ..Default::default()
        },
        ImagePlugin::default(),
    ));
    app.add_plugins((
        CorePipelinePlugin,
        MeshPlugin,
        CameraPlugin,
        LightPlugin,
        PbrPlugin::default(),
        WorldSerializationPlugin,
        GltfPlugin::default(),
        DefaultPickingPlugins,
        EngineCorePlugin,
        EngineAssetsPlugin,
        EnginePhysicsPlugin,
        EngineTerrainPlugin,
    ));
    app.init_resource::<CapturedFrame>();

    app.world_mut()
        .resource_mut::<AssetRegistry>()
        .scan_all()
        .unwrap();
    let checker_uuid = app
        .world()
        .resource::<AssetRegistry>()
        .get_by_path("checker.png")
        .unwrap()
        .uuid;
    let glb_uuid = app
        .world()
        .resource::<AssetRegistry>()
        .get_by_path("foliage_octa.glb")
        .unwrap()
        .uuid;

    let mut target = Image::new_fill(
        Extent3d {
            width: 128,
            height: 128,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    target.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT;
    let target_handle = app.world_mut().resource_mut::<Assets<Image>>().add(target);

    app.world_mut()
        .spawn(Readback::texture(target_handle.clone()))
        .observe(|ev: On<ReadbackComplete>, mut cap: ResMut<CapturedFrame>| {
            cap.rgba = Some(ev.event().data.clone());
        });

    let mut terrain_asset = TerrainAsset::flat(17, 17, [32.0, 32.0]);
    terrain_asset.layers[0].albedo_texture = Some(checker_uuid);
    terrain_asset.layers[0].color = [1.0, 1.0, 1.0, 1.0];
    terrain_asset.layers[0].uv_scale = [8.0, 8.0];
    let terrain_handle = app
        .world_mut()
        .resource_mut::<Assets<TerrainAsset>>()
        .add(terrain_asset.clone());

    let mut foliage_asset = FoliageAsset {
        schema_version: engine_terrain::CURRENT_FOLIAGE_VERSION,
        species: vec![FoliageSpecies {
            name: "Custom GLB".into(),
            mesh: FoliageMeshKind::GltfMesh {
                asset: glb_uuid,
                mesh_label: None,
            },
            base_color: [0.95, 0.35, 0.25, 1.0],
            variation_color: Some([0.30, 0.55, 0.95, 1.0]),
            wind_strength: 0.08,
            preferred_layer: None,
            min_spacing: 2.0,
            ..Default::default()
        }],
        instances: Vec::new(),
    };
    let placed = scatter_foliage_on_terrain(
        &mut foliage_asset,
        &terrain_asset,
        &FoliageScatterParams {
            species_index: 0,
            target_count: 25,
            seed: 42,
            clear_existing_species: true,
            max_total_instances: 256,
        },
    )
    .unwrap();
    assert!(placed >= 10);
    let foliage_handle = app
        .world_mut()
        .resource_mut::<Assets<FoliageAsset>>()
        .add(foliage_asset);

    let t_uuid = Some(AssetUuid::new());
    let terrain_guid = EntityGuid::new();
    let terrain_transform = Transform::from_xyz(0.0, 0.0, 0.0)
        .with_rotation(Quat::from_rotation_y(0.4))
        .with_scale(Vec3::new(1.2, 1.0, 0.9));
    let terrain_entity = app
        .world_mut()
        .spawn((
            SceneEntity,
            terrain_guid,
            terrain_transform,
            Terrain {
                asset: t_uuid,
                generate_collider: false,
                cast_shadows: true,
            },
            TerrainLiveState {
                bound_uuid: t_uuid,
                handle: Some(terrain_handle),
                collider_enabled: false,
                cast_shadows: true,
                full_rebuild: true,
                material_dirty: true,
                collider_dirty: false,
                ..Default::default()
            },
        ))
        .id();

    let f_uuid = Some(AssetUuid::new());
    let foliage_entity = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            terrain_transform,
            Foliage {
                asset: f_uuid,
                terrain_entity: Some(terrain_guid),
                density_scale: 1.0,
                wind_scale: 1.0,
            },
            FoliageLiveState {
                bound_uuid: f_uuid,
                handle: Some(foliage_handle),
                last_density_scale: 1.0,
                last_wind_scale: 1.0,
                needs_rebuild: true,
                ..Default::default()
            },
        ))
        .id();

    // Arm brush ring in local space on the rotated/scaled terrain to exercise brush overlay in Deferred.
    {
        let mut tool = app.world_mut().resource_mut::<TerrainBrushTool>();
        tool.target = EditorBrushTarget::Terrain;
        tool.hover_terrain_entity = Some(terrain_entity);
        tool.hover_hit_local = Some(Vec3::ZERO);
        tool.hover_hit_world = Some(terrain_transform.transform_point(Vec3::ZERO));
        tool.terrain_brush.radius = 5.0;
    }

    app.world_mut().spawn((
        DirectionalLight {
            illuminance: 20_000.0,
            shadow_maps_enabled: true,
            ..Default::default()
        },
        Transform::from_xyz(10.0, 22.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    app.world_mut().spawn((
        Camera3d::default(),
        Camera {
            clear_color: ClearColorConfig::Custom(Color::srgb(0.02, 0.03, 0.05)),
            ..Default::default()
        },
        DeferredPrepass,
        DepthPrepass,
        NormalPrepass,
        MotionVectorPrepass,
        RenderTarget::Image(target_handle.into()),
        Tonemapping::None,
        Transform::from_xyz(0.0, 14.0, 16.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    app.finish();
    app.cleanup();

    let mut non_bg_pixels = 0usize;
    let mut bright_pixels = 0usize;
    let mut dark_lit_pixels = 0usize;
    let mut glb_mesh_loaded = false;
    for _ in 0..100 {
        app.update();
        if let Some(render_app) = app.get_sub_app(RenderApp)
            && let Some(cache) = render_app.world().get_resource::<PipelineCache>()
        {
            for pipeline in cache.pipelines() {
                if let CachedPipelineState::Err(err) = &pipeline.state
                    && !format!("{err:?}").contains("ShaderNotLoaded")
                {
                    panic!("Deferred terrain/foliage/glb pipeline compile failed: {err:?}");
                }
            }
        }
        if let Some(live) = app.world().get::<FoliageLiveState>(foliage_entity)
            && let Some(mesh_h) = live.species_meshes.first()
            && app.world().resource::<Assets<Mesh>>().get(mesh_h).is_some()
        {
            glb_mesh_loaded = true;
        }
        if let Some(rgba) = app.world().resource::<CapturedFrame>().rgba.as_ref() {
            non_bg_pixels = rgba
                .chunks_exact(4)
                .filter(|px| px[0] > 18 || px[1] > 22 || px[2] > 28)
                .count();
            bright_pixels = rgba
                .chunks_exact(4)
                .filter(|px| px[1] > 140)
                .count();
            dark_lit_pixels = rgba
                .chunks_exact(4)
                .filter(|px| px[1] > 24 && px[1] < 100)
                .count();
            if glb_mesh_loaded && non_bg_pixels > 500 && bright_pixels > 40 && dark_lit_pixels > 40 {
                break;
            }
        }
        thread::sleep(Duration::from_millis(15));
    }

    assert!(
        glb_mesh_loaded,
        "custom FoliageMeshKind::GltfMesh failed to load real .glb primitive"
    );
    assert!(
        non_bg_pixels > 500,
        "expected lit Deferred terrain & glTF foliage pixels (> 500), got {non_bg_pixels}"
    );
    assert!(
        bright_pixels > 40 && dark_lit_pixels > 40,
        "expected tiled checkerboard contrast across terrain (bright={bright_pixels}, dark_lit={dark_lit_pixels})"
    );
}
