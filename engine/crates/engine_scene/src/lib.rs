//! Versioned `.level.ron` scene serialization, 2D/3D descriptors, hydration, and presets.

pub mod components;
pub mod hydration;
pub mod material_graph;
pub mod model_animation;
pub mod pie;
pub mod prefab;
pub mod presets;
pub mod render_quality;
pub mod serialization;
pub mod sprite_animation;

/// Commonly used scene types and functions.
pub mod prelude {
    pub use crate::{
        components::{
            ActiveScene, ColorMaterialDesc, MeshPrimitive2d, MeshPrimitive3d, SceneCamera2d,
            SceneCamera3d, SceneCameraActivationPolicy, SceneDirectionalLight, SceneEntity,
            SceneGltfModel, ScenePointLight, SceneTilemap, SpriteDesc, StandardMaterialDesc,
        },
        hydration::{HydratedGltfModelRoot, HydratedTilemapTile, HydrationCache},
        model_animation::{
            current_model_state, play_model_state, validate_model_state, BlendState, ClipInput,
            ModelAnimation, ModelAnimationEvent, ModelAnimationSystems, TimelineKey,
        },
        sprite_animation::{
            current_sprite_state, play_sprite_state, validate_sprite_state, SpriteAnimation,
            SpriteAnimationSystems, SpriteClip,
        },
        pie::{
            capture_pie_snapshot, clear_pie_scene_entities, restore_pie_snapshot, PieRuntimeEntity,
            PieSnapshot,
        },
        prefab::{
            apply_prefab_instance, ensure_prefab_extension, list_prefab_files,
            normalize_prefab_path, prefab_component_override_key, prefab_field_override_key,
            resolve_prefab_abs_path, resolve_prefab_instance_root, revert_prefab_instance,
            save_prefab_to_file, spawn_prefab_from_file, sync_prefab_instance_overrides,
            PrefabInstance, PrefabMember, PrefabTemplateCache, CURRENT_PREFAB_VERSION,
            PREFAB_COMPONENT_REMOVED,
        },
        presets::{default_preset_name, spawn_preset},
        serialization::{
            build_scene_tree, clear_scene_entities, collect_subtree_entities, despawn_subtree,
            load_level_from_file, load_level_from_str, read_reflected_component_json,
            remove_reflected_component, reset_to_new_scene, respawn_subtree_from_snapshot,
            save_level_to_file, save_level_to_string, snapshot_subtree,
            write_reflected_component_json, LevelMetadata, SceneError, SceneSerializationFilter,
            SubtreeSnapshot, CURRENT_LEVEL_VERSION,
        },
        EngineScenePlugin,
    };
}

use bevy_app::{App, Plugin, PostStartup, Update};
use bevy_camera::visibility::Visibility;
use bevy_color::{Color, LinearRgba};
use bevy_ecs::{
    hierarchy::ChildOf,
    name::Name,
    reflect::AppTypeRegistry,
    schedule::{IntoScheduleConfigs, SystemSet},
};
use bevy_transform::components::Transform;
use engine_audio::{AudioEmitter, AudioGraphEmitter, AudioListener, ReverbVolume};
use engine_vfx::{
    DirectionalLight2d, Lighting2dSettings, NormalMap2d, PointLight2d, ShadowCaster2d,
    SpotLight2d, VfxEmitter,
};
use engine_core::{schedule::EngineSet, AssetUuid, EntityGuid, WorldMode};
use engine_physics::{
    CharacterController2D, CharacterController3D, Collider2D, Collider3D, CollisionLayers,
    OneWayPlatform2D, PhysicsJoint2D, PhysicsJoint3D, PhysicsMaterial, RigidBody2D, RigidBody3D,
    TriggerVolume2D, TriggerVolume3D,
};

pub use prelude::*;

/// System set for scene descriptor hydration systems.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SceneHydrationSystems;

/// Plugin registering scene descriptor types, serialization filters, and hydration systems.
#[derive(Debug, Default, Clone, Copy)]
pub struct EngineScenePlugin;

impl Plugin for EngineScenePlugin {
    fn build(&self, app: &mut App) {
        material_graph::install(app);
        if !app.world().contains_resource::<AppTypeRegistry>() {
            app.init_resource::<AppTypeRegistry>();
        }

        app.register_type::<AssetUuid>()
            .register_type::<Option<AssetUuid>>()
            .register_type::<Option<usize>>()
            .register_type::<EntityGuid>()
            .register_type::<WorldMode>()
            .register_type::<Name>()
            .register_type::<Transform>()
            .register_type::<Visibility>()
            .register_type::<ChildOf>()
            .register_type::<Color>()
            .register_type::<LinearRgba>()
            .register_type::<SceneEntity>()
            .register_type::<MeshPrimitive3d>()
            .register_type::<StandardMaterialDesc>()
            .register_type::<MeshPrimitive2d>()
            .register_type::<ColorMaterialDesc>()
            .register_type::<SpriteDesc>()
            .register_type::<SceneGltfModel>()
            .register_type::<SceneTilemap>()
            .register_type::<engine_navigation::NavSurface>()
            .register_type::<engine_navigation::NavAgent>()
            .register_type::<engine_navigation::BehaviorTree>()
            .register_type::<SceneCamera3d>()
            .register_type::<SceneCamera2d>()
            .register_type::<SceneDirectionalLight>()
            .register_type::<ScenePointLight>()
            .register_type::<PrefabInstance>()
            .register_type::<PrefabMember>()
            .register_type::<PieRuntimeEntity>()
            .register_type::<ActiveScene>()
            .register_type::<SceneCameraActivationPolicy>();
        engine_physics::register_components(app);
        engine_audio::register_components(app);
        engine_vfx::register_components(app);
        sprite_animation::register(app);
        model_animation::register(app);

        if !app.world().contains_resource::<ActiveScene>() {
            let initial_mode = app
                .world()
                .get_resource::<WorldMode>()
                .copied()
                .unwrap_or_default();
            app.insert_resource(ActiveScene {
                world_mode: initial_mode,
                ..Default::default()
            });
        }

        if !app
            .world()
            .contains_resource::<SceneCameraActivationPolicy>()
        {
            app.init_resource::<SceneCameraActivationPolicy>();
        }
        app.init_resource::<HydrationCache>()
            .init_resource::<PrefabTemplateCache>();

        let mut filter = app
            .world_mut()
            .get_resource_or_init::<SceneSerializationFilter>()
            .clone();
        filter
            .allow::<EntityGuid>()
            .allow::<Name>()
            .allow::<Transform>()
            .allow::<Visibility>()
            .allow::<ChildOf>()
            .allow::<SceneEntity>()
            .allow::<MeshPrimitive3d>()
            .allow::<StandardMaterialDesc>()
            .allow::<MeshPrimitive2d>()
            .allow::<ColorMaterialDesc>()
            .allow::<SpriteDesc>()
            .allow::<SpriteAnimation>()
            .allow::<ModelAnimation>()
            .allow::<SceneGltfModel>()
            .allow::<SceneTilemap>()
            .allow::<engine_navigation::NavSurface>()
            .allow::<engine_navigation::NavAgent>()
            .allow::<engine_navigation::BehaviorTree>()
            .allow::<SceneCamera3d>()
            .allow::<SceneCamera2d>()
            .allow::<SceneDirectionalLight>()
            .allow::<ScenePointLight>()
            .allow::<PrefabInstance>()
            .allow::<PrefabMember>()
            .allow::<RigidBody2D>()
            .allow::<RigidBody3D>()
            .allow::<Collider2D>()
            .allow::<Collider3D>()
            .allow::<TriggerVolume2D>()
            .allow::<TriggerVolume3D>()
            .allow::<PhysicsJoint2D>()
            .allow::<PhysicsJoint3D>()
            .allow::<OneWayPlatform2D>()
            .allow::<CollisionLayers>()
            .allow::<PhysicsMaterial>()
            .allow::<CharacterController2D>()
            .allow::<CharacterController3D>()
            .allow::<AudioEmitter>()
            .allow::<AudioGraphEmitter>()
            .allow::<ReverbVolume>()
            .allow::<AudioListener>()
            .allow::<VfxEmitter>()
            .allow::<Lighting2dSettings>()
            .allow::<PointLight2d>()
            .allow::<SpotLight2d>()
            .allow::<DirectionalLight2d>()
            .allow::<ShadowCaster2d>()
            .allow::<NormalMap2d>();
        app.insert_resource(filter);

        app.add_systems(
            PostStartup,
            (
                hydration::flush_asset_rehydration_signals,
                (
                    hydration::hydrate_3d_meshes_and_materials,
                    hydration::hydrate_2d_meshes_and_materials,
                    hydration::hydrate_sprites,
                    hydration::hydrate_gltf_models,
                    hydration::tag_gltf_meshes_pickable,
                    hydration::hydrate_tilemaps,
                    hydration::hydrate_lights,
                    hydration::hydrate_cameras,
                ),
            )
                .chain()
                .in_set(SceneHydrationSystems),
        )
        .add_systems(
            Update,
            (
                hydration::flush_asset_rehydration_signals,
                (
                    hydration::hydrate_3d_meshes_and_materials,
                    hydration::hydrate_2d_meshes_and_materials,
                    hydration::hydrate_sprites,
                    hydration::hydrate_gltf_models,
                    hydration::tag_gltf_meshes_pickable,
                    hydration::hydrate_tilemaps,
                    hydration::hydrate_lights,
                    hydration::hydrate_cameras,
                ),
            )
                .chain()
                .in_set(SceneHydrationSystems)
                .in_set(EngineSet::Gameplay),
        );
    }
}
