//! Main-thread cost of floating-origin recentering across 4,096 root entities
//! (including 256 active 3D rigid bodies). Run with `cargo bench -p engine_world --bench origin_shift`.
use std::{hint::black_box, time::Instant};

use bevy_app::{App, FixedUpdate, PostUpdate};
use bevy_math::Vec3;
use bevy_time::TimePlugin;
use bevy_transform::{components::Transform, TransformPlugin};
use engine_core::{EngineCorePlugin, EntityGuid, WorldMode};
use engine_physics::{Collider3D, EnginePhysicsPlugin, RigidBody3D};
use engine_scene::{EngineScenePlugin, SceneEntity};
use engine_world::{EngineWorldPlugin, FloatingOrigin, WorldOrigin};

fn main() {
    let mut app = App::new();
    app.insert_resource(WorldMode::Mode3D).add_plugins((
        TimePlugin,
        TransformPlugin,
        EngineCorePlugin,
        EnginePhysicsPlugin,
        EngineScenePlugin,
        EngineWorldPlugin { enabled: true },
    ));

    let focus = app
        .world_mut()
        .spawn((
            SceneEntity,
            EntityGuid::new(),
            Transform::IDENTITY,
            FloatingOrigin { threshold: 100.0 },
        ))
        .id();

    for i in 0..4_095 {
        let pos = Vec3::new((i % 64) as f32 * 4.0, 2.0, (i / 64) as f32 * 4.0);
        if i < 256 {
            app.world_mut().spawn((
                SceneEntity,
                EntityGuid::new(),
                Transform::from_translation(pos),
                Collider3D::Ball(0.5),
                RigidBody3D {
                    gravity_scale: 0.0,
                    ..Default::default()
                },
            ));
        } else {
            app.world_mut()
                .spawn((SceneEntity, EntityGuid::new(), Transform::from_translation(pos)));
        }
    }

    // Warm physics registrations.
    app.world_mut().run_schedule(FixedUpdate);
    app.world_mut().run_schedule(PostUpdate);

    let start = Instant::now();
    for _ in 0..100 {
        app.world_mut()
            .get_mut::<Transform>(focus)
            .unwrap()
            .translation
            .x += black_box(128.0);
        app.world_mut().run_schedule(FixedUpdate);
    }
    let elapsed = start.elapsed();
    let origin = *app.world().resource::<WorldOrigin>();
    assert_eq!(origin.shift_count, 100);
    println!(
        "100 floating-origin shifts × 4096 roots (256 3D bodies): {:?} ({:?}/shift)",
        elapsed,
        elapsed / 100
    );
}
