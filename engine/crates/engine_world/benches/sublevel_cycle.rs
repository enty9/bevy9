//! Main-thread cost of repeatedly activating and unloading a 256-entity cell;
//! excludes asset I/O, rendering and physics. Run with `cargo bench -p engine_world`.
use std::{hint::black_box, time::Instant};

use bevy_app::App;
use bevy_ecs::hierarchy::ChildOf;
use bevy_transform::components::Transform;
use engine_core::{EngineCorePlugin, EntityGuid, WorldMode};
use engine_scene::{
    clear_scene_entities, save_level_to_string, serialization::spawn_sublevel, EngineScenePlugin,
    LevelMetadata, SceneEntity,
};

fn main() {
    let mut app = App::new();
    app.add_plugins((EngineCorePlugin, EngineScenePlugin));
    let world = app.world_mut();
    for x in 0..16 {
        let root = world
            .spawn((
                SceneEntity,
                EntityGuid::new(),
                Transform::from_xyz(x as f32, 0., 0.),
            ))
            .id();
        for z in 1..16 {
            world.spawn((
                SceneEntity,
                EntityGuid::new(),
                Transform::from_xyz(0., 0., z as f32),
                ChildOf(root),
            ));
        }
    }
    let payload = save_level_to_string(
        world,
        &LevelMetadata {
            name: "Chunk".into(),
            world_mode: WorldMode::Mode3D,
        },
    )
    .unwrap();
    clear_scene_entities(world);
    let start = Instant::now();
    for _ in 0..50 {
        for entity in spawn_sublevel(world, black_box(&payload)).unwrap() {
            // A parent despawn may already have removed this child.
            let _ = world.try_despawn(entity);
        }
    }
    println!(
        "50 load/unload cycles × 256 entities: {:?}",
        start.elapsed()
    );
}
