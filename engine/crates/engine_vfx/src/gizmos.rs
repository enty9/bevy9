//! Editor viewport gizmo visualizers for VFX emitters, collision planes, 2D lights, and 2D shadow casters.

use bevy_camera::visibility::InheritedVisibility;
use bevy_color::{Alpha, Color};
use bevy_ecs::system::{Query, Res};
use bevy_gizmos::gizmos::Gizmos;
use bevy_math::{ops, EulerRot, Isometry2d, Isometry3d, Quat, Vec2, Vec3};
use bevy_transform::components::GlobalTransform;
use engine_protocol::{VfxModuleSpec, VfxSpawnShape};

use crate::{
    components::{
        DirectionalLight2d, PointLight2d, ShadowCaster2d, ShadowCaster2dShape, SpotLight2d,
        VfxEmitter,
    },
    ResolvedVfxEffect, VfxOptions,
};

/// Draws non-serialized editor gizmos for `VfxEmitter` volumes, 2D light radii/cones, and `ShadowCaster2d` shapes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_vfx_and_lighting_2d_gizmos(
    mut gizmos: Gizmos,
    options: Option<Res<VfxOptions>>,
    emitters: Query<(
        &VfxEmitter,
        &GlobalTransform,
        Option<&ResolvedVfxEffect>,
        Option<&InheritedVisibility>,
    )>,
    point_lights: Query<(&PointLight2d, &GlobalTransform, Option<&InheritedVisibility>)>,
    spot_lights: Query<(&SpotLight2d, &GlobalTransform, Option<&InheritedVisibility>)>,
    dir_lights: Query<(&DirectionalLight2d, &GlobalTransform, Option<&InheritedVisibility>)>,
    casters: Query<(&ShadowCaster2d, &GlobalTransform, Option<&InheritedVisibility>)>,
) {
    let draw = options.as_deref().is_some_and(|o| o.draw_gizmos);
    if !draw {
        return;
    }

    // 1. VFX Emitters (spawn shape + collision planes)
    let emitter_color = Color::srgba(1.0, 0.62, 0.22, 0.75);
    let plane_color = Color::srgba(0.35, 0.85, 1.0, 0.45);
    for (emitter, tf, resolved, vis) in &emitters {
        if !emitter.playing || vis.is_some_and(|v| !v.get()) {
            continue;
        }
        let (scale, rot, pos) = tf.to_scale_rotation_translation();
        let abs_scale = scale.abs().max(Vec3::splat(0.001));
        if let Some(resolved) = resolved {
            for em in &resolved.spec.emitters {
                if !em.enabled {
                    continue;
                }
                match em.shape {
                    VfxSpawnShape::Point => {
                        gizmos.cross(Isometry3d::new(pos, rot), 0.25, emitter_color);
                    }
                    VfxSpawnShape::Sphere { radius, .. } => {
                        let r = (radius * abs_scale.max_element()).max(0.05);
                        gizmos.sphere(Isometry3d::new(pos, rot), r, emitter_color);
                    }
                    VfxSpawnShape::Box { half_extents } => {
                        let he = (Vec3::from_array(half_extents) * abs_scale).max(Vec3::splat(0.05));
                        gizmos.cube(
                            bevy_transform::components::Transform {
                                translation: pos,
                                rotation: rot,
                                scale: he * 2.0,
                            },
                            emitter_color,
                        );
                    }
                    VfxSpawnShape::Cone { angle_deg, radius } => {
                        let local_dir = Vec3::from_array(em.initial_direction)
                            .try_normalize()
                            .unwrap_or(Vec3::Y);
                        let dir = (rot * local_dir).try_normalize().unwrap_or(Vec3::Y);
                        let cone_len = 1.2f32;
                        let base_r = radius * abs_scale.max_element();
                        let tip_r =
                            base_r + cone_len * ops::tan(angle_deg.clamp(1.0, 80.0).to_radians());
                        let circle_rot = Quat::from_rotation_arc(Vec3::Z, dir);
                        gizmos.circle(
                            Isometry3d::new(pos, circle_rot),
                            base_r.max(0.05),
                            emitter_color,
                        );
                        gizmos.circle(
                            Isometry3d::new(pos + dir * cone_len, circle_rot),
                            tip_r.max(0.1),
                            emitter_color,
                        );
                        gizmos.arrow(pos, pos + dir * cone_len, emitter_color);
                    }
                    VfxSpawnShape::Circle2D { radius, .. } => {
                        let r = (radius * abs_scale.x.max(abs_scale.y)).max(4.0);
                        gizmos.circle_2d(
                            Isometry2d::from_translation(pos.truncate()),
                            r,
                            emitter_color,
                        );
                    }
                }

                for module in &em.modules {
                    if let VfxModuleSpec::Collision { planes, .. } = module {
                        for plane in planes {
                            let origin = Vec3::from_array(plane.origin);
                            let normal = Vec3::from_array(plane.normal)
                                .try_normalize()
                                .unwrap_or(Vec3::Y);
                            let plane_rot = Quat::from_rotation_arc(Vec3::Z, normal);
                            gizmos.rect(
                                Isometry3d::new(origin, plane_rot),
                                Vec2::splat(2.0),
                                plane_color,
                            );
                            gizmos.arrow(origin, origin + normal * 0.6, plane_color);
                        }
                    }
                }
            }
        }
    }

    // 2. 2D Point Lights
    for (light, tf, vis) in &point_lights {
        if !light.enabled || vis.is_some_and(|v| !v.get()) {
            continue;
        }
        let p = tf.translation().truncate();
        let c = light.color;
        gizmos.circle_2d(Isometry2d::from_translation(p), light.radius.max(4.0), c);
        if light.cast_shadows && light.shadow_softness > 0.5 {
            gizmos.circle_2d(
                Isometry2d::from_translation(p),
                light.shadow_softness,
                Color::srgba(1.0, 0.95, 0.6, 0.8),
            );
        }
    }

    // 3. 2D Spot Lights
    for (light, tf, vis) in &spot_lights {
        if !light.enabled || vis.is_some_and(|v| !v.get()) {
            continue;
        }
        let (_, rot, pos) = tf.to_scale_rotation_translation();
        let (_, _, z_rot) = rot.to_euler(EulerRot::XYZ);
        let center_angle = z_rot + light.direction_deg.to_radians();
        let outer = light.outer_cone_deg.clamp(1.0, 179.0).to_radians();
        let r = light.radius.max(4.0);
        let p = pos.truncate();
        let left = p
            + Vec2::new(ops::cos(center_angle + outer), ops::sin(center_angle + outer)) * r;
        let right = p
            + Vec2::new(ops::cos(center_angle - outer), ops::sin(center_angle - outer)) * r;
        gizmos.line_2d(p, left, light.color);
        gizmos.line_2d(p, right, light.color);
        gizmos.line_2d(left, right, light.color.with_alpha(0.45));
    }

    // 4. 2D Directional Lights
    for (light, tf, vis) in &dir_lights {
        if !light.enabled || vis.is_some_and(|v| !v.get()) {
            continue;
        }
        let p = tf.translation().truncate();
        let dir = light
            .direction
            .try_normalize()
            .unwrap_or(Vec2::new(0.6, -0.8));
        gizmos.arrow_2d(p, p + dir * 64.0, light.color);
    }

    // 5. 2D Shadow Casters
    let caster_color = Color::srgba(0.62, 0.42, 1.0, 0.85);
    for (caster, tf, vis) in &casters {
        if !caster.enabled || vis.is_some_and(|v| !v.get()) {
            continue;
        }
        let (scale, rot, pos) = tf.to_scale_rotation_translation();
        let (_, _, z_rot) = rot.to_euler(EulerRot::XYZ);
        let c = ops::cos(z_rot);
        let s = ops::sin(z_rot);
        let rot2 = |v: Vec2| Vec2::new(v.x * c - v.y * s, v.x * s + v.y * c);
        let scale2 = Vec2::new(scale.x.abs().max(0.001), scale.y.abs().max(0.001));
        let center = pos.truncate() + rot2(caster.offset * scale2);
        match caster.shape {
            ShadowCaster2dShape::Circle { radius } => {
                gizmos.circle_2d(
                    Isometry2d::from_translation(center),
                    radius.max(0.5) * scale2.x.max(scale2.y),
                    caster_color,
                );
            }
            ShadowCaster2dShape::Box { half_extents } => {
                let size = (half_extents * scale2 * 2.0).max(Vec2::splat(1.0));
                gizmos.rect_2d(Isometry2d::new(center, bevy_math::Rot2::radians(z_rot)), size, caster_color);
            }
            ShadowCaster2dShape::Segment { start, end } => {
                let ws = center + rot2(start * scale2);
                let we = center + rot2(end * scale2);
                gizmos.line_2d(ws, we, caster_color);
            }
        }
    }
}
