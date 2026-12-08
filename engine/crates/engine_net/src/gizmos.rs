//! Editor debug gizmo visualization for `Replicated` ownership, relevancy radii, and reconciliation errors.

use bevy_color::{Alpha, Color};
use bevy_ecs::{
    resource::Resource,
    system::{Query, Res},
};
use bevy_gizmos::gizmos::Gizmos;
use bevy_math::{Isometry2d, Isometry3d, Vec3};
use bevy_transform::components::GlobalTransform;
use engine_core::WorldMode;

use crate::{
    components::{PredictionSmoothing, Replicated},
    session::NetOptions,
    types::NetOwner,
};

/// Controls editor viewport debug overlays for networked entities.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetDebugOptions {
    /// Draw ownership wireframes on all [`Replicated`] entities.
    pub draw_gizmos: bool,
    /// Draw spatial interest-management relevancy spheres/circles when `relevancy_radius > 0`.
    pub draw_relevancy: bool,
    /// Draw recent prediction reconciliation correction arrows during PIE.
    pub draw_reconciliation: bool,
}

impl Default for NetDebugOptions {
    fn default() -> Self {
        Self {
            draw_gizmos: true,
            draw_relevancy: true,
            draw_reconciliation: true,
        }
    }
}

/// Draws ownership-colored wireframes, spatial relevancy bounds, and reconciliation vectors.
pub fn draw_net_gizmos(
    options: Res<NetOptions>,
    debug: Res<NetDebugOptions>,
    mode: Option<Res<WorldMode>>,
    mut gizmos: Gizmos,
    entities: Query<(&GlobalTransform, &Replicated, Option<&PredictionSmoothing>)>,
) {
    if !options.enabled || !debug.draw_gizmos {
        return;
    }
    let world_mode = mode.map_or(WorldMode::Mode3D, |m| *m);

    for (global, replicated, smoothing) in &entities {
        let pos = global.translation();
        let color = match replicated.owner {
            NetOwner::Server => Color::srgba(0.20, 0.78, 0.96, 0.85),
            NetOwner::LocalHost => Color::srgba(0.32, 0.92, 0.52, 0.90),
            NetOwner::Client(_) => Color::srgba(0.98, 0.72, 0.24, 0.90),
        };

        if world_mode == WorldMode::Mode2D {
            let p2 = pos.truncate();
            gizmos.rect_2d(Isometry2d::from_translation(p2), bevy_math::Vec2::splat(28.0), color);
            if debug.draw_relevancy && replicated.relevancy_radius > 0.0 {
                gizmos.circle_2d(
                    Isometry2d::from_translation(p2),
                    replicated.relevancy_radius,
                    color.with_alpha(0.35),
                );
            }
        } else {
            gizmos.sphere(Isometry3d::from_translation(pos), 0.35, color);
            if debug.draw_relevancy && replicated.relevancy_radius > 0.0 {
                gizmos.circle(
                    Isometry3d::new(
                        pos + Vec3::Y * 0.05,
                        bevy_math::Quat::from_rotation_x(core::f32::consts::FRAC_PI_2),
                    ),
                    replicated.relevancy_radius,
                    color.with_alpha(0.35),
                );
            }
        }

        if debug.draw_reconciliation
            && let Some(smooth) = smoothing
            && smooth.last_correction.length_squared() > 1e-5
        {
            let err_color = Color::srgba(1.0, 0.30, 0.30, 0.95);
            gizmos.arrow(pos + smooth.last_correction, pos, err_color);
        }
    }
}
