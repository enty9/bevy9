//! Procedural infinite 2D and 3D editor viewport reference grids.

use bevy_camera::Projection;
use bevy_color::{Color, Srgba};
use bevy_ecs::{
    query::With,
    system::{Query, Res},
};
use bevy_gizmos::{config::GizmoConfigGroup, gizmos::Gizmos};
use bevy_math::{Vec2, Vec3};
use bevy_reflect::{std_traits::ReflectDefault, Reflect};
use bevy_transform::components::Transform;
use engine_protocol::ViewportCameraMode;

use crate::{
    camera::{EditorCamera2d, EditorCamera3d, EditorCameraState},
    viewport::ViewportConfig,
};

/// Gizmo configuration group used for the infinite 2D/3D editor viewport reference grid.
#[derive(Default, Reflect, GizmoConfigGroup)]
#[reflect(Default)]
pub struct EditorGridGizmoGroup;

const MINOR_COLOR_RGB: [f32; 3] = [0.34, 0.39, 0.48];
const MAJOR_COLOR_RGB: [f32; 3] = [0.44, 0.50, 0.62];
const MINOR_ALPHA_3D: f32 = 0.28;
const MAJOR_ALPHA_3D: f32 = 0.52;
const MINOR_ALPHA_2D: f32 = 0.22;
const MAJOR_ALPHA_2D: f32 = 0.44;
const AXIS_X_RGBA: [f32; 4] = [0.84, 0.30, 0.30, 0.78];
const AXIS_Y_RGBA: [f32; 4] = [0.32, 0.80, 0.44, 0.78];
const AXIS_Z_RGBA: [f32; 4] = [0.30, 0.54, 0.88, 0.78];

const CHORD_SAMPLE_TS: [f32; 7] = [-1.0, -0.78, -0.46, 0.0, 0.46, 0.78, 1.0];
const MAX_LINES_PER_AXIS_3D: i64 = 160;
const MAX_LINES_PER_AXIS_2D: i64 = 256;

/// Single subdivision tier of the infinite 3D reference grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InfiniteGrid3dTier {
    /// World-space spacing between consecutive grid lines at this tier.
    pub step: f32,
    /// Circular horizon fade radius around the camera XZ position.
    pub radius: f32,
    /// Base RGBA color before radial horizon falloff is applied.
    pub color: Srgba,
    /// When `Some(n)`, indices divisible by `n` are skipped because a coarser tier draws them.
    pub skip_every: Option<i64>,
}

/// Three continuous base-10 LOD tiers for the infinite 3D viewport grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InfiniteGrid3dLod {
    /// Ordered from finest (`[0]`) to coarsest (`[2]`).
    pub tiers: [InfiniteGrid3dTier; 3],
    /// Outer horizon fade radius for the X and Z world origin axes.
    pub axis_radius: f32,
}

/// Single subdivision tier of the infinite 2D reference grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InfiniteGrid2dTier {
    /// World-space spacing between consecutive 2D grid lines.
    pub step: f32,
    /// Base RGBA color for this tier.
    pub color: Srgba,
    /// When `Some(n)`, indices divisible by `n` are skipped because a coarser tier draws them.
    pub skip_every: Option<i64>,
}

/// Three continuous base-4 LOD tiers for the infinite 2D viewport grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InfiniteGrid2dLod {
    /// Ordered from finest (`[0]`) to coarsest (`[2]`).
    pub tiers: [InfiniteGrid2dTier; 3],
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn lerp_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
    ]
}

/// Smooth radial falloff in `[0.0, 1.0]` that preserves crisp grid lines near the camera
/// and fades cleanly to `0.0` at `dist >= radius` with no hard cutoff edge.
#[must_use]
pub fn radial_grid_fade(dist: f32, radius: f32) -> f32 {
    if !dist.is_finite() || !radius.is_finite() || radius <= 0.0 {
        return 0.0;
    }
    let normalized = (dist.abs() / radius).clamp(0.0, 1.0);
    let edge = ((normalized - 0.35) / 0.65).clamp(0.0, 1.0);
    let smooth = edge * edge * (3.0 - 2.0 * edge);
    1.0 - smooth
}

/// Computes continuous base-10 LOD tiers for the infinite 3D ground grid based on the
/// camera's vertical reference scale above the `Y = 0` plane.
#[must_use]
pub fn compute_grid_3d_lod(ref_scale: f32) -> InfiniteGrid3dLod {
    let clamped_scale = if ref_scale.is_finite() {
        ref_scale.abs().clamp(0.25, 100_000.0)
    } else {
        4.0
    };
    let raw_exp = bevy_math::ops::log10((clamped_scale / 4.0).max(0.05));
    let exp = raw_exp.floor();
    let fade_t = (raw_exp - exp).clamp(0.0, 1.0);

    let step0 = bevy_math::ops::powf(10.0_f32, exp);
    let step1 = step0 * 10.0;
    let step2 = step1 * 10.0;

    let radius0 = 32.0 * step0;
    let radius1 = lerp(24.0, 32.0, fade_t) * step1;
    let radius2 = lerp(24.0 * step1, 24.0 * step2, fade_t);

    let alpha0 = MINOR_ALPHA_3D * (1.0 - fade_t);
    let alpha1 = lerp(MAJOR_ALPHA_3D, MINOR_ALPHA_3D, fade_t);
    let alpha2 = MAJOR_ALPHA_3D;

    let rgb1 = lerp_rgb(MAJOR_COLOR_RGB, MINOR_COLOR_RGB, fade_t);

    InfiniteGrid3dLod {
        tiers: [
            InfiniteGrid3dTier {
                step: step0,
                radius: radius0,
                color: Srgba::new(MINOR_COLOR_RGB[0], MINOR_COLOR_RGB[1], MINOR_COLOR_RGB[2], alpha0),
                skip_every: Some(10),
            },
            InfiniteGrid3dTier {
                step: step1,
                radius: radius1,
                color: Srgba::new(rgb1[0], rgb1[1], rgb1[2], alpha1),
                skip_every: Some(10),
            },
            InfiniteGrid3dTier {
                step: step2,
                radius: radius2,
                color: Srgba::new(MAJOR_COLOR_RGB[0], MAJOR_COLOR_RGB[1], MAJOR_COLOR_RGB[2], alpha2),
                skip_every: None,
            },
        ],
        axis_radius: radius2,
    }
}

/// Computes continuous base-4 LOD tiers for the infinite 2D grid based on orthographic zoom.
#[must_use]
pub fn compute_grid_2d_lod(zoom_2d: f32) -> InfiniteGrid2dLod {
    let zoom = if zoom_2d.is_finite() {
        zoom_2d.clamp(1e-4, 1e6)
    } else {
        1.0
    };
    let world_target = 48.0 * zoom;
    let raw_exp = bevy_math::ops::log2(world_target) * 0.5;
    let exp = raw_exp.floor();
    let fade_t = (raw_exp - exp).clamp(0.0, 1.0);

    let step0 = bevy_math::ops::powf(4.0_f32, exp);
    let step1 = step0 * 4.0;
    let step2 = step1 * 4.0;

    let alpha0 = MINOR_ALPHA_2D * (1.0 - fade_t);
    let alpha1 = lerp(MAJOR_ALPHA_2D, MINOR_ALPHA_2D, fade_t);
    let alpha2 = MAJOR_ALPHA_2D;

    let rgb1 = lerp_rgb(MAJOR_COLOR_RGB, MINOR_COLOR_RGB, fade_t);

    InfiniteGrid2dLod {
        tiers: [
            InfiniteGrid2dTier {
                step: step0,
                color: Srgba::new(MINOR_COLOR_RGB[0], MINOR_COLOR_RGB[1], MINOR_COLOR_RGB[2], alpha0),
                skip_every: Some(4),
            },
            InfiniteGrid2dTier {
                step: step1,
                color: Srgba::new(rgb1[0], rgb1[1], rgb1[2], alpha1),
                skip_every: Some(4),
            },
            InfiniteGrid2dTier {
                step: step2,
                color: Srgba::new(MAJOR_COLOR_RGB[0], MAJOR_COLOR_RGB[1], MAJOR_COLOR_RGB[2], alpha2),
                skip_every: None,
            },
        ],
    }
}

/// Computes the inclusive integer grid-line index range `[min_i, max_i]` covering `[min_coord, max_coord]`
/// at `step`, clamped around the center to at most `max_lines` entries.
#[must_use]
pub fn grid_line_index_range(
    min_coord: f64,
    max_coord: f64,
    step: f64,
    max_lines: i64,
) -> Option<(i64, i64)> {
    if !min_coord.is_finite()
        || !max_coord.is_finite()
        || !step.is_finite()
        || step <= 0.0
        || max_coord < min_coord
        || max_lines <= 0
    {
        return None;
    }
    let mut start = (min_coord / step).ceil() as i64;
    let mut end = (max_coord / step).floor() as i64;
    if start > end {
        return None;
    }
    let span = end.saturating_sub(start);
    if span >= max_lines {
        let mid = start.saturating_add(span / 2);
        let half = max_lines / 2;
        start = mid.saturating_sub(half);
        end = start.saturating_add(max_lines - 1);
    }
    Some((start, end))
}

fn draw_faded_chord_3d(
    gizmos: &mut Gizmos<EditorGridGizmoGroup>,
    along_z: bool,
    fixed_coord: f32,
    cam_x: f32,
    cam_z: f32,
    radius: f32,
    base_color: Srgba,
) {
    if base_color.alpha <= 0.004 || radius <= 0.0 {
        return;
    }
    let perp_dist = if along_z {
        fixed_coord - cam_x
    } else {
        fixed_coord - cam_z
    };
    let rem_sq = radius * radius - perp_dist * perp_dist;
    if rem_sq <= 1e-4 {
        return;
    }
    let half_len = rem_sq.sqrt();
    let points = CHORD_SAMPLE_TS.into_iter().map(|t| {
        let offset = t * half_len;
        let dist = bevy_math::ops::hypot(perp_dist, offset);
        let fade = radial_grid_fade(dist, radius);
        let pos = if along_z {
            Vec3::new(fixed_coord, 0.0, cam_z + offset)
        } else {
            Vec3::new(cam_x + offset, 0.0, fixed_coord)
        };
        let color = Color::Srgba(Srgba::new(
            base_color.red,
            base_color.green,
            base_color.blue,
            base_color.alpha * fade,
        ));
        (pos, color)
    });
    gizmos.linestrip_gradient(points);
}

fn draw_infinite_grid_3d(
    gizmos: &mut Gizmos<EditorGridGizmoGroup>,
    cam_pos: Vec3,
    orbit_distance: f32,
) {
    if !cam_pos.is_finite() {
        return;
    }
    let ref_scale = cam_pos.y.abs().max(orbit_distance.abs() * 0.25).max(1.0);
    let lod = compute_grid_3d_lod(ref_scale);
    let cam_x = f64::from(cam_pos.x);
    let cam_z = f64::from(cam_pos.z);

    for tier in lod.tiers {
        if tier.color.alpha <= 0.004 {
            continue;
        }
        let step_f64 = f64::from(tier.step);
        let radius_f64 = f64::from(tier.radius);

        if let Some((min_x, max_x)) = grid_line_index_range(
            cam_x - radius_f64,
            cam_x + radius_f64,
            step_f64,
            MAX_LINES_PER_AXIS_3D,
        ) {
            for ix in min_x..=max_x {
                if ix == 0 || tier.skip_every.is_some_and(|n| ix % n == 0) {
                    continue;
                }
                let x = (ix as f64 * step_f64) as f32;
                draw_faded_chord_3d(gizmos, true, x, cam_pos.x, cam_pos.z, tier.radius, tier.color);
            }
        }

        if let Some((min_z, max_z)) = grid_line_index_range(
            cam_z - radius_f64,
            cam_z + radius_f64,
            step_f64,
            MAX_LINES_PER_AXIS_3D,
        ) {
            for iz in min_z..=max_z {
                if iz == 0 || tier.skip_every.is_some_and(|n| iz % n == 0) {
                    continue;
                }
                let z = (iz as f64 * step_f64) as f32;
                draw_faded_chord_3d(
                    gizmos,
                    false,
                    z,
                    cam_pos.x,
                    cam_pos.z,
                    tier.radius,
                    tier.color,
                );
            }
        }
    }

    // World origin X (red, z=0) and Z (blue, x=0) axes extending smoothly across the grid horizon.
    let axis_x = Srgba::new(AXIS_X_RGBA[0], AXIS_X_RGBA[1], AXIS_X_RGBA[2], AXIS_X_RGBA[3]);
    let axis_z = Srgba::new(AXIS_Z_RGBA[0], AXIS_Z_RGBA[1], AXIS_Z_RGBA[2], AXIS_Z_RGBA[3]);
    draw_faded_chord_3d(gizmos, false, 0.0, cam_pos.x, cam_pos.z, lod.axis_radius, axis_x);
    draw_faded_chord_3d(gizmos, true, 0.0, cam_pos.x, cam_pos.z, lod.axis_radius, axis_z);
}

fn draw_infinite_grid_2d(
    gizmos: &mut Gizmos<EditorGridGizmoGroup>,
    center: Vec2,
    zoom_2d: f32,
    viewport_width: u32,
    viewport_height: u32,
) {
    if !center.is_finite() || !zoom_2d.is_finite() {
        return;
    }
    let zoom = zoom_2d.clamp(1e-4, 1e6);
    let half_w = 0.5 * f64::from(viewport_width.max(1)) * f64::from(zoom);
    let half_h = 0.5 * f64::from(viewport_height.max(1)) * f64::from(zoom);
    let min_x = f64::from(center.x) - half_w;
    let max_x = f64::from(center.x) + half_w;
    let min_y = f64::from(center.y) - half_h;
    let max_y = f64::from(center.y) + half_h;

    let min_x_f32 = min_x as f32;
    let max_x_f32 = max_x as f32;
    let min_y_f32 = min_y as f32;
    let max_y_f32 = max_y as f32;

    let lod = compute_grid_2d_lod(zoom);
    for tier in lod.tiers {
        if tier.color.alpha <= 0.004 {
            continue;
        }
        let step_f64 = f64::from(tier.step);
        let color = Color::Srgba(tier.color);

        if let Some((ix_min, ix_max)) =
            grid_line_index_range(min_x, max_x, step_f64, MAX_LINES_PER_AXIS_2D)
        {
            for ix in ix_min..=ix_max {
                if ix == 0 || tier.skip_every.is_some_and(|n| ix % n == 0) {
                    continue;
                }
                let x = (ix as f64 * step_f64) as f32;
                gizmos.line_2d(Vec2::new(x, min_y_f32), Vec2::new(x, max_y_f32), color);
            }
        }

        if let Some((iy_min, iy_max)) =
            grid_line_index_range(min_y, max_y, step_f64, MAX_LINES_PER_AXIS_2D)
        {
            for iy in iy_min..=iy_max {
                if iy == 0 || tier.skip_every.is_some_and(|n| iy % n == 0) {
                    continue;
                }
                let y = (iy as f64 * step_f64) as f32;
                gizmos.line_2d(Vec2::new(min_x_f32, y), Vec2::new(max_x_f32, y), color);
            }
        }
    }

    // World origin X (red, y=0) and Y (green, x=0) axes spanning the visible viewport.
    if min_y <= 0.0 && max_y >= 0.0 {
        gizmos.line_2d(
            Vec2::new(min_x_f32, 0.0),
            Vec2::new(max_x_f32, 0.0),
            Color::srgba(AXIS_X_RGBA[0], AXIS_X_RGBA[1], AXIS_X_RGBA[2], AXIS_X_RGBA[3]),
        );
    }
    if min_x <= 0.0 && max_x >= 0.0 {
        gizmos.line_2d(
            Vec2::new(0.0, min_y_f32),
            Vec2::new(0.0, max_y_f32),
            Color::srgba(AXIS_Y_RGBA[0], AXIS_Y_RGBA[1], AXIS_Y_RGBA[2], AXIS_Y_RGBA[3]),
        );
    }
}

pub(crate) fn draw_editor_grid(
    config: Res<ViewportConfig>,
    camera_state: Res<EditorCameraState>,
    cam3d_query: Query<&Transform, With<EditorCamera3d>>,
    cam2d_query: Query<(&Transform, &Projection), With<EditorCamera2d>>,
    mut gizmos: Gizmos<EditorGridGizmoGroup>,
) {
    if !config.show_grid {
        return;
    }

    match config.camera_mode {
        ViewportCameraMode::Mode3D => {
            let cam_pos = cam3d_query
                .iter()
                .next()
                .map_or_else(|| camera_state.compute_3d_transform().translation, |t| t.translation);
            draw_infinite_grid_3d(&mut gizmos, cam_pos, camera_state.distance);
        }
        ViewportCameraMode::Mode2D => {
            let (center, zoom) = cam2d_query.iter().next().map_or(
                (camera_state.center_2d, camera_state.zoom_2d),
                |(t, proj)| {
                    let scale = match proj {
                        Projection::Orthographic(ortho) => ortho.scale,
                        _ => camera_state.zoom_2d,
                    };
                    (t.translation.truncate(), scale)
                },
            );
            draw_infinite_grid_2d(&mut gizmos, center, zoom, config.width, config.height);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_3d_lod_is_continuous_across_octave_transitions() {
        // Just below and just above ref_scale = 40.0 (where log10(scale/4) crosses 1.0).
        let below = compute_grid_3d_lod(39.999);
        let above = compute_grid_3d_lod(40.001);

        // Old finest tier faded completely out.
        assert!(below.tiers[0].color.alpha < 1e-3);
        // Old tier[1] seamlessly becomes new tier[0] in step, radius, and alpha.
        assert!((below.tiers[1].step - above.tiers[0].step).abs() < 1e-3);
        assert!((below.tiers[1].radius - above.tiers[0].radius).abs() < 0.25);
        assert!((below.tiers[1].color.alpha - above.tiers[0].color.alpha).abs() < 1e-3);
        // Old tier[2] seamlessly becomes new tier[1] in step, radius, and alpha.
        assert!((below.tiers[2].step - above.tiers[1].step).abs() < 1e-2);
        assert!((below.tiers[2].radius - above.tiers[1].radius).abs() < 2.0);
        assert!((below.tiers[2].color.alpha - above.tiers[1].color.alpha).abs() < 1e-3);
        // Axis horizon radius stays continuous too.
        assert!((below.axis_radius - above.axis_radius).abs() < 2.0);
    }

    #[test]
    fn grid_2d_lod_is_continuous_across_zoom_octaves() {
        // world_target = 48 * zoom crosses 64 at zoom = 64/48 = 4/3.
        let zoom_boundary = 64.0_f32 / 48.0_f32;
        let below = compute_grid_2d_lod(zoom_boundary - 1e-4);
        let above = compute_grid_2d_lod(zoom_boundary + 1e-4);

        assert!(below.tiers[0].color.alpha < 1e-3);
        assert!((below.tiers[1].step - above.tiers[0].step).abs() < 1e-3);
        assert!((below.tiers[1].color.alpha - above.tiers[0].color.alpha).abs() < 1e-3);
        assert!((below.tiers[2].step - above.tiers[1].step).abs() < 1e-2);
        assert!((below.tiers[2].color.alpha - above.tiers[1].color.alpha).abs() < 1e-3);
    }

    #[test]
    fn infinite_grid_index_range_tracks_far_camera_coordinates_and_bounds_line_count() {
        // Camera at x = 100_000m still gets centered world-locked grid lines around 100_000m.
        let (start, end) =
            grid_line_index_range(100_000.0 - 32.0, 100_000.0 + 32.0, 1.0, MAX_LINES_PER_AXIS_3D)
                .expect("valid range far from origin");
        assert_eq!(start, 99_968);
        assert_eq!(end, 100_032);

        // Pathologically wide span still clamps line count to max_lines.
        let (clamped_start, clamped_end) =
            grid_line_index_range(-1_000_000.0, 1_000_000.0, 1.0, 100)
                .expect("clamped range must remain valid");
        assert_eq!(clamped_end - clamped_start + 1, 100);

        // Non-finite or invalid step returns None safely.
        assert!(grid_line_index_range(f64::NAN, 10.0, 1.0, 100).is_none());
        assert!(grid_line_index_range(0.0, 10.0, 0.0, 100).is_none());
    }

    #[test]
    fn radial_fade_reaches_zero_at_horizon_and_one_near_camera() {
        assert!((radial_grid_fade(0.0, 100.0) - 1.0).abs() < 1e-6);
        assert!((radial_grid_fade(30.0, 100.0) - 1.0).abs() < 1e-6);
        let mid = radial_grid_fade(70.0, 100.0);
        assert!(mid > 0.0 && mid < 1.0);
        assert!((radial_grid_fade(100.0, 100.0)).abs() < 1e-6);
        assert_eq!(radial_grid_fade(150.0, 100.0), 0.0);
        assert_eq!(radial_grid_fade(f32::NAN, 100.0), 0.0);
    }
}
