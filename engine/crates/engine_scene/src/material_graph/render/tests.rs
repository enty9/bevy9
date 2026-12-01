use std::{thread, time::Duration};

use bevy_app::TaskPoolPlugin;
use bevy_asset::AssetPlugin;
use bevy_camera::{Camera, Camera2d, Camera3d, CameraPlugin, ClearColorConfig, RenderTarget};
use bevy_color::Color;
use bevy_core_pipeline::{tonemapping::Tonemapping, CorePipelinePlugin};
use bevy_diagnostic::{DiagnosticsPlugin, FrameCountPlugin};
use bevy_ecs::{observer::On, resource::Resource, system::ResMut};
use bevy_image::ImagePlugin;
use bevy_input::InputPlugin;
use bevy_light::LightPlugin;
use bevy_log::LogPlugin;
use bevy_math::Vec2;
use bevy_mesh::MeshPlugin;
use bevy_pbr::PbrPlugin;
use bevy_picking::DefaultPickingPlugins;
use bevy_render::{
    gpu_readback::{Readback, ReadbackComplete},
    render_resource::{
        CachedPipelineState, PipelineCache, PipelineDescriptor, TextureFormat, TextureUsages,
    },
    RenderPlugin,
};
use bevy_sprite::SpritePlugin;
use bevy_sprite_render::SpriteRenderPlugin;
use bevy_time::TimePlugin;
use bevy_transform::{components::Transform, TransformPlugin};
use bevy_window::{ExitCondition, WindowPlugin};
use engine_core::{EngineCorePlugin, EntityGuid};

use super::*;
use crate::{
    load_level_from_str, read_reflected_component_json, save_level_to_string,
    write_reflected_component_json, EngineScenePlugin, LevelMetadata, SceneEntity,
};

#[test]
fn material_graph_scene_and_reflected_edits_round_trip() {
    let mut app = App::new();
    app.add_plugins((EngineCorePlugin, EngineScenePlugin));
    let entity = app
        .world_mut()
        .spawn((SceneEntity, EntityGuid::new(), MeshPrimitive3d::default()))
        .id();
    let mut graph = MaterialGraph::default();
    let type_path = MaterialGraph::type_path();
    let original = serde_json::to_value(&graph).unwrap();
    write_reflected_component_json(app.world_mut(), entity, type_path, &original).unwrap();
    assert_eq!(
        read_reflected_component_json(app.world(), entity, type_path).unwrap(),
        Some(original.clone())
    );

    graph.outputs.base_color = Some(999);
    let invalid = serde_json::to_value(&graph).unwrap();
    assert!(write_reflected_component_json(app.world_mut(), entity, type_path, &invalid).is_err());
    assert_eq!(
        read_reflected_component_json(app.world(), entity, type_path).unwrap(),
        Some(original)
    );

    let ron = save_level_to_string(
        app.world(),
        &LevelMetadata {
            name: "Material test".into(),
            world_mode: engine_core::WorldMode::Mode3D,
        },
    )
    .unwrap();
    load_level_from_str(app.world_mut(), &ron).unwrap();
    let restored = app
        .world_mut()
        .query::<&MaterialGraph>()
        .single(app.world())
        .unwrap();
    assert_eq!(restored, &MaterialGraph::default());
}

#[derive(Resource, Default)]
struct CenterPixels([[u8; 4]; 3]);

#[test]
#[ignore = "requires a GPU render adapter (no display or window needed)"]
fn material_graph_offscreen_live_preview() {
    let mut app = App::new();
    app.add_plugins((
        LogPlugin::default(),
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
        RenderPlugin {
            synchronous_pipeline_compilation: true,
            ..Default::default()
        },
    ));
    app.add_plugins((
        ImagePlugin::default(),
        MeshPlugin,
        CameraPlugin,
        LightPlugin,
        CorePipelinePlugin,
        SpritePlugin,
        SpriteRenderPlugin,
        PbrPlugin::default(),
    ));
    app.add_plugins(DefaultPickingPlugins);
    app.add_plugins((EngineCorePlugin, EngineScenePlugin))
        .init_resource::<CenterPixels>();
    let mut entities = Vec::new();
    for (i, domain) in [
        MaterialDomain::Pbr,
        MaterialDomain::Mask,
        MaterialDomain::Sprite,
    ]
    .into_iter()
    .enumerate()
    {
        let is_pbr = domain == MaterialDomain::Pbr;
        let mut target = Image::new_target_texture(64, 64, TextureFormat::Rgba8UnormSrgb, None);
        target.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let image = app.world_mut().resource_mut::<Assets<Image>>().add(target);
        let camera_target = RenderTarget::Image(image.clone().into());
        let camera = Camera {
            clear_color: ClearColorConfig::Custom(Color::BLACK),
            ..Default::default()
        };
        if is_pbr {
            app.world_mut().spawn((
                Camera3d::default(),
                camera,
                camera_target,
                Tonemapping::None,
                Transform::from_xyz(0.0, 0.0, 3.0),
            ));
        } else {
            let x = if domain == MaterialDomain::Sprite {
                100.0
            } else {
                0.0
            };
            app.world_mut().spawn((
                Camera2d,
                camera,
                camera_target,
                Transform::from_xyz(x, 0.0, 0.0),
            ));
        }
        app.world_mut().spawn(Readback::texture(image)).observe(
            move |event: On<ReadbackComplete>, mut pixels: ResMut<CenterPixels>| {
                let offset = (32 * 64 + 32) * 4;
                pixels.0[i].copy_from_slice(&event.data[offset..offset + 4]);
            },
        );
        let mut graph = MaterialGraph {
            domain,
            ..Default::default()
        };
        graph.nodes[0].value = [1.0, 0.0, 0.0, 1.0];
        if is_pbr {
            graph.outputs.emissive = Some(1);
            graph.nodes.push(super::super::MaterialNode {
                id: 2,
                op: super::super::MaterialOp::Color,
                inputs: vec![],
                texture: None,
                value: [0.5, 0.5, 1.0, 1.0],
            });
            graph.outputs.normal = Some(2);
            entities.push(
                app.world_mut()
                    .spawn((
                        MeshPrimitive3d::default(),
                        StandardMaterialDesc::default(),
                        graph,
                    ))
                    .id(),
            );
        } else if domain == MaterialDomain::Sprite {
            entities.push(
                app.world_mut()
                    .spawn((
                        SpriteDesc {
                            custom_size: Some(Vec2::splat(32.0)),
                            ..Default::default()
                        },
                        Transform::from_xyz(100.0, 0.0, 0.0),
                        graph,
                    ))
                    .id(),
            );
        } else {
            entities.push(
                app.world_mut()
                    .spawn((
                        MeshPrimitive2d::Rectangle {
                            size: Vec2::splat(32.0),
                        },
                        ColorMaterialDesc::default(),
                        graph,
                    ))
                    .id(),
            );
        }
    }
    app.finish();
    app.cleanup();

    wait_for_pixels(&mut app, &entities, |pixels| {
        pixels[0][0] > 40
            && pixels[0][1] < 20
            && pixels[1..]
                .iter()
                .all(|pixel| pixel[0] > 200 && pixel[1] < 20)
    });
    let shader_ids: Vec<_> = entities
        .iter()
        .map(|&entity| app.world().get::<AppliedGraph>(entity).unwrap().shader)
        .collect();
    app.world_mut()
        .get_mut::<MaterialGraph>(entities[0])
        .unwrap()
        .nodes[0]
        .value = [0.0, 1.0, 0.0, 1.0];
    app.world_mut()
        .get_mut::<MaterialGraph>(entities[1])
        .unwrap()
        .nodes[0]
        .value = [0.0, 1.0, 0.0, 0.25];
    app.world_mut()
        .get_mut::<MaterialGraph>(entities[2])
        .unwrap()
        .nodes[0]
        .value = [0.0, 0.0, 1.0, 1.0];
    wait_for_pixels(&mut app, &entities, |pixels| {
        pixels[0][1] > 40
            && pixels[0][0] < 20
            && pixels[1][..3] == [0, 0, 0]
            && pixels[2][2] > 40
            && pixels[2][0] < 20
    });
    for (&entity, id) in entities.iter().zip(shader_ids) {
        assert_eq!(app.world().get::<AppliedGraph>(entity).unwrap().shader, id);
        app.world_mut().entity_mut(entity).remove::<MaterialGraph>();
        app.update();
        assert!(!app
            .world()
            .resource::<Assets<Shader>>()
            .contains(id.as_uuid()));
    }
    assert!(app
        .world()
        .get::<MeshMaterial3d<StandardMaterial>>(entities[0])
        .is_some());
    assert!(app
        .world()
        .get::<MeshMaterial2d<ColorMaterial>>(entities[1])
        .is_some());
}

fn wait_for_pixels(app: &mut App, entities: &[Entity], accept: impl Fn(&[[u8; 4]; 3]) -> bool) {
    for _ in 0..50 {
        app.update();
        let cache = app.sub_app(RenderApp).world().resource::<PipelineCache>();
        for &entity in entities {
            if let Some(graph) = app.world().get::<AppliedGraph>(entity) {
                for pipeline in cache.pipelines().filter(|p| {
                    matches!(&p.descriptor, PipelineDescriptor::RenderPipelineDescriptor(desc)
                        if desc.fragment.as_ref().is_some_and(|fragment| fragment.shader == GraphShaderKey(graph.shader).handle()))
                }) {
                    if let CachedPipelineState::Err(err) = &pipeline.state {
                        panic!("Graph shader pipeline failed: {err}");
                    }
                }
            }
        }
        if accept(&app.world().resource::<CenterPixels>().0) {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!(
        "Unexpected viewport colors: {:?}",
        app.world().resource::<CenterPixels>().0
    );
}
