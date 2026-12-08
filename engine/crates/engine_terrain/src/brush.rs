//! Sculpting and splat-layer painting brushes for [`TerrainAsset`].

use std::collections::BTreeSet;

use bevy_math::Vec2;
use serde::{Deserialize, Serialize};

use crate::terrain_asset::{normalize_splat_u8, TerrainAsset, TerrainAssetError, MAX_TERRAIN_LAYERS};

/// Sculpting or material-layer painting operation performed by a terrain brush.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerrainBrushMode {
    /// Elevates terrain vertices upward inside the brush footprint.
    #[default]
    Raise,
    /// Depresses terrain vertices downward inside the brush footprint.
    Lower,
    /// Relaxes vertices toward their local neighborhood average.
    Smooth,
    /// Blends vertices toward a target elevation (`target_height`, or center height if omitted).
    Flatten,
    /// Applies deterministic multi-octave noise displacement.
    Noise,
    /// Paints the active splat layer (`layer_index`) while preserving normalized weights.
    PaintLayer,
}

/// Radial weight attenuation curve across a brush footprint (`0` at center, `1` at edge).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrushFalloff {
    /// Smooth cubic Hermite falloff (`1 - 3t^2 + 2t^3`).
    #[default]
    Smooth,
    /// Linear cone falloff (`1 - t`).
    Linear,
    /// Dome-like spherical falloff (`sqrt(1 - t^2)`).
    Spherical,
    /// Constant strength across the full brush disk.
    Flat,
}

impl BrushFalloff {
    /// Evaluates the radial attenuation factor for normalized distance `t` in `0.0..=1.0`.
    #[must_use]
    pub fn evaluate(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Smooth => 1.0 - t * t * (3.0 - 2.0 * t),
            Self::Linear => 1.0 - t,
            Self::Spherical => (1.0 - t * t).max(0.0).sqrt(),
            Self::Flat => 1.0,
        }
    }
}

/// Parameters controlling a single terrain brush dab/stroke.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TerrainBrushParams {
    /// Brush operation mode.
    pub mode: TerrainBrushMode,
    /// Brush radius in terrain local XZ units (`> 0.0`).
    pub radius: f32,
    /// Brush strength (`> 0.0`). For `Raise`/`Lower`/`Noise` this is scaled height delta per stroke;
    /// for `Smooth`/`Flatten`/`PaintLayer` this is blend factor in `0.0..=1.0`.
    pub strength: f32,
    /// Radial attenuation curve.
    #[serde(default)]
    pub falloff: BrushFalloff,
    /// Target splat layer index (`0..4`) when `mode == TerrainBrushMode::PaintLayer`.
    #[serde(default)]
    pub layer_index: u8,
    /// Optional target height (in scaled local Y units) for `TerrainBrushMode::Flatten`.
    #[serde(default)]
    pub target_height: Option<f32>,
    /// Noise frequency multiplier for `TerrainBrushMode::Noise`.
    #[serde(default = "default_noise_scale")]
    pub noise_scale: f32,
    /// Deterministic noise seed for `TerrainBrushMode::Noise`.
    #[serde(default = "default_noise_seed")]
    pub noise_seed: u32,
}

const fn default_noise_scale() -> f32 {
    0.25
}

const fn default_noise_seed() -> u32 {
    1337
}

impl Default for TerrainBrushParams {
    fn default() -> Self {
        Self {
            mode: TerrainBrushMode::Raise,
            radius: 4.0,
            strength: 0.45,
            falloff: BrushFalloff::Smooth,
            layer_index: 0,
            target_height: None,
            noise_scale: default_noise_scale(),
            noise_seed: default_noise_seed(),
        }
    }
}

impl TerrainBrushParams {
    /// Validates brush parameters against `layer_count`.
    pub fn validate(&self, layer_count: usize) -> Result<(), TerrainAssetError> {
        if !self.radius.is_finite() || self.radius <= 0.0 {
            return Err(TerrainAssetError::Validation(format!(
                "brush radius {} must be finite and positive",
                self.radius
            )));
        }
        if !self.strength.is_finite() || self.strength < 0.0 {
            return Err(TerrainAssetError::Validation(format!(
                "brush strength {} must be finite and non-negative",
                self.strength
            )));
        }
        if self.mode == TerrainBrushMode::PaintLayer {
            let max_layers = layer_count.min(MAX_TERRAIN_LAYERS);
            if usize::from(self.layer_index) >= max_layers {
                return Err(TerrainAssetError::Validation(format!(
                    "paint layer index {} out of range for terrain with {max_layers} layers",
                    self.layer_index
                )));
            }
        }
        if let Some(target) = self.target_height
            && !target.is_finite()
        {
            return Err(TerrainAssetError::Validation(
                "flatten target_height must be finite".into(),
            ));
        }
        if !self.noise_scale.is_finite() || self.noise_scale <= 0.0 {
            return Err(TerrainAssetError::Validation(format!(
                "noise_scale {} must be finite and positive",
                self.noise_scale
            )));
        }
        Ok(())
    }
}

/// Summary of vertices and mesh chunks affected by a brush application.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BrushStrokeResult {
    /// Total height/splat samples modified.
    pub modified_vertices: usize,
    /// Whether heights changed (requiring mesh + heightfield collider refresh).
    pub heights_changed: bool,
    /// Whether splat weights changed (requiring splatmap texture upload).
    pub splat_changed: bool,
    /// `[chunk_row, chunk_col]` coordinates whose mesh normals or heights changed.
    pub dirty_chunks: Vec<[u32; 2]>,
    /// Inclusive grid sample bounds `[min_row, max_row, min_col, max_col]`.
    pub modified_bounds: Option<[u32; 4]>,
}

/// Applies one brush dab centered at terrain-local `center_xz` onto `terrain`.
///
/// `dt_scale` scales continuous drag applications (`1.0` for single discrete dabs/BRP strokes).
pub fn apply_terrain_brush(
    terrain: &mut TerrainAsset,
    center_xz: Vec2,
    params: &TerrainBrushParams,
    dt_scale: f32,
) -> Result<BrushStrokeResult, TerrainAssetError> {
    terrain.validate()?;
    params.validate(terrain.layers.len())?;
    if !center_xz.is_finite() || !dt_scale.is_finite() || dt_scale <= 0.0 {
        return Err(TerrainAssetError::Validation(
            "brush center and dt_scale must be finite and positive".into(),
        ));
    }
    terrain.ensure_splat_weights();

    let half_x = terrain.size[0] * 0.5;
    let half_z = terrain.size[1] * 0.5;
    let spacing = terrain.cell_spacing();

    let min_col = (((center_xz.x - params.radius + half_x) / spacing.x).floor() as i32)
        .clamp(0, (terrain.columns - 1) as i32) as u32;
    let max_col = (((center_xz.x + params.radius + half_x) / spacing.x).ceil() as i32)
        .clamp(0, (terrain.columns - 1) as i32) as u32;
    let min_row = (((center_xz.y - params.radius + half_z) / spacing.y).floor() as i32)
        .clamp(0, (terrain.rows - 1) as i32) as u32;
    let max_row = (((center_xz.y + params.radius + half_z) / spacing.y).ceil() as i32)
        .clamp(0, (terrain.rows - 1) as i32) as u32;

    if min_col > max_col || min_row > max_row {
        return Ok(BrushStrokeResult::default());
    }

    // Snapshot original heights for neighborhood-dependent brushes (`Smooth`).
    let snapshot_heights = (params.mode == TerrainBrushMode::Smooth).then(|| terrain.heights.clone());

    let flatten_target_raw = if params.mode == TerrainBrushMode::Flatten {
        let scaled_target = params.target_height.unwrap_or_else(|| {
            terrain
                .sample_height_local(center_xz.x, center_xz.y)
                .unwrap_or(0.0)
        });
        scaled_target / terrain.height_scale
    } else {
        0.0
    };

    let active_layers = terrain.layers.len().clamp(1, MAX_TERRAIN_LAYERS);
    let mut modified_vertices = 0usize;
    let mut heights_changed = false;
    let mut splat_changed = false;
    let mut dirty_min_r = u32::MAX;
    let mut dirty_max_r = 0u32;
    let mut dirty_min_c = u32::MAX;
    let mut dirty_max_c = 0u32;

    for r in min_row..=max_row {
        let vz = terrain.sample_z(r);
        for c in min_col..=max_col {
            let vx = terrain.sample_x(c);
            let dist = Vec2::new(vx - center_xz.x, vz - center_xz.y).length();
            if dist > params.radius {
                continue;
            }
            let w = params.falloff.evaluate(dist / params.radius);
            if w <= 1e-6 {
                continue;
            }
            let idx = terrain.sample_index(r, c);
            let mut changed = false;

            match params.mode {
                TerrainBrushMode::Raise => {
                    let delta = (params.strength * dt_scale * w) / terrain.height_scale;
                    if delta.abs() > 0.0 {
                        terrain.heights[idx] += delta;
                        changed = true;
                        heights_changed = true;
                    }
                }
                TerrainBrushMode::Lower => {
                    let delta = (params.strength * dt_scale * w) / terrain.height_scale;
                    if delta.abs() > 0.0 {
                        terrain.heights[idx] -= delta;
                        changed = true;
                        heights_changed = true;
                    }
                }
                TerrainBrushMode::Smooth => {
                    let src = snapshot_heights.as_ref().expect("snapshot created for Smooth");
                    let mut acc = 0.0_f32;
                    let mut weight_sum = 0.0_f32;
                    for dr in -1_i32..=1 {
                        let nr = (r as i32 + dr).clamp(0, (terrain.rows - 1) as i32) as u32;
                        for dc in -1_i32..=1 {
                            let nc = (c as i32 + dc).clamp(0, (terrain.columns - 1) as i32) as u32;
                            let kernel = if dr == 0 && dc == 0 {
                                4.0
                            } else if dr == 0 || dc == 0 {
                                2.0
                            } else {
                                1.0
                            };
                            acc += src[terrain.sample_index(nr, nc)] * kernel;
                            weight_sum += kernel;
                        }
                    }
                    let avg = acc / weight_sum;
                    let alpha = (params.strength * dt_scale * w).clamp(0.0, 1.0);
                    let next = terrain.heights[idx] + (avg - terrain.heights[idx]) * alpha;
                    if (next - terrain.heights[idx]).abs() > 1e-7 {
                        terrain.heights[idx] = next;
                        changed = true;
                        heights_changed = true;
                    }
                }
                TerrainBrushMode::Flatten => {
                    let alpha = (params.strength * dt_scale * w).clamp(0.0, 1.0);
                    let next =
                        terrain.heights[idx] + (flatten_target_raw - terrain.heights[idx]) * alpha;
                    if (next - terrain.heights[idx]).abs() > 1e-7 {
                        terrain.heights[idx] = next;
                        changed = true;
                        heights_changed = true;
                    }
                }
                TerrainBrushMode::Noise => {
                    let n = fbm_2d(
                        vx * params.noise_scale,
                        vz * params.noise_scale,
                        params.noise_seed,
                    );
                    let delta = (n * params.strength * dt_scale * w) / terrain.height_scale;
                    if delta.abs() > 1e-7 {
                        terrain.heights[idx] += delta;
                        changed = true;
                        heights_changed = true;
                    }
                }
                TerrainBrushMode::PaintLayer => {
                    let target = usize::from(params.layer_index);
                    let cur = terrain.splat_weights[idx];
                    let mut weights = [
                        f32::from(cur[0]) / 255.0,
                        f32::from(cur[1]) / 255.0,
                        f32::from(cur[2]) / 255.0,
                        f32::from(cur[3]) / 255.0,
                    ];
                    let add = (params.strength * dt_scale * w).clamp(0.0, 1.0);
                    let next_target = (weights[target] + add).clamp(0.0, 1.0);
                    let remain = 1.0 - next_target;
                    let other_sum: f32 = weights
                        .iter()
                        .enumerate()
                        .filter(|&(i, _)| i != target && i < active_layers)
                        .map(|(_, &val)| val)
                        .sum();
                    weights[target] = next_target;
                    if other_sum > 1e-6 {
                        for (i, slot) in weights.iter_mut().enumerate().take(active_layers) {
                            if i != target {
                                *slot = (*slot / other_sum) * remain;
                            }
                        }
                    } else if remain > 1e-6 && active_layers > 1 {
                        let fallback = usize::from(target == 0);
                        weights[fallback] = remain;
                    }
                    for slot in weights.iter_mut().skip(active_layers) {
                        *slot = 0.0;
                    }
                    let encoded = normalize_splat_u8(weights);
                    if encoded != cur {
                        terrain.splat_weights[idx] = encoded;
                        changed = true;
                        splat_changed = true;
                    }
                }
            }

            if changed {
                modified_vertices += 1;
                dirty_min_r = dirty_min_r.min(r);
                dirty_max_r = dirty_max_r.max(r);
                dirty_min_c = dirty_min_c.min(c);
                dirty_max_c = dirty_max_c.max(c);
            }
        }
    }

    if modified_vertices == 0 {
        return Ok(BrushStrokeResult::default());
    }

    let dirty_chunks = if heights_changed {
        // Expand by 1 vertex on every side so central-difference chunk seam normals rebuild too!
        let exp_min_r = dirty_min_r.saturating_sub(1);
        let exp_max_r = (dirty_max_r + 1).min(terrain.rows - 1);
        let exp_min_c = dirty_min_c.saturating_sub(1);
        let exp_max_c = (dirty_max_c + 1).min(terrain.columns - 1);
        collect_chunks_for_vertex_range(terrain, exp_min_r, exp_max_r, exp_min_c, exp_max_c)
    } else {
        Vec::new()
    };

    Ok(BrushStrokeResult {
        modified_vertices,
        heights_changed,
        splat_changed,
        dirty_chunks,
        modified_bounds: Some([dirty_min_r, dirty_max_r, dirty_min_c, dirty_max_c]),
    })
}

fn collect_chunks_for_vertex_range(
    terrain: &TerrainAsset,
    min_r: u32,
    max_r: u32,
    min_c: u32,
    max_c: u32,
) -> Vec<[u32; 2]> {
    let [chunks_z, chunks_x] = terrain.chunk_grid();
    let step = terrain.chunk_cells.max(2);
    let mut set = BTreeSet::new();

    for cr in 0..chunks_z {
        let r_start = cr * step;
        let r_end = (r_start + step).min(terrain.rows - 1);
        if r_end < min_r || r_start > max_r {
            continue;
        }
        for cc in 0..chunks_x {
            let c_start = cc * step;
            let c_end = (c_start + step).min(terrain.columns - 1);
            if c_end < min_c || c_start > max_c {
                continue;
            }
            set.insert([cr, cc]);
        }
    }
    set.into_iter().collect()
}

fn hash_2d(ix: i32, iz: i32, seed: u32) -> f32 {
    let mut n = (ix as u32).wrapping_mul(374_761_393)
        ^ (iz as u32).wrapping_mul(668_265_263)
        ^ seed.wrapping_mul(2_246_822_519);
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    n ^= n >> 16;
    (n as f32 / u32::MAX as f32) * 2.0 - 1.0
}

fn value_noise_2d(x: f32, z: f32, seed: u32) -> f32 {
    let ix = x.floor() as i32;
    let iz = z.floor() as i32;
    let fx = x - ix as f32;
    let fz = z - iz as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uz = fz * fz * (3.0 - 2.0 * fz);

    let a = hash_2d(ix, iz, seed);
    let b = hash_2d(ix + 1, iz, seed);
    let c = hash_2d(ix, iz + 1, seed);
    let d = hash_2d(ix + 1, iz + 1, seed);

    let top = a + (b - a) * ux;
    let bot = c + (d - c) * ux;
    top + (bot - top) * uz
}

fn fbm_2d(x: f32, z: f32, seed: u32) -> f32 {
    let mut sum = 0.0_f32;
    let mut amp = 0.6_f32;
    let mut freq = 1.0_f32;
    for octave in 0..3_u32 {
        sum += value_noise_2d(x * freq, z * freq, seed.wrapping_add(octave * 1013)) * amp;
        freq *= 2.05;
        amp *= 0.5;
    }
    sum
}
