//! Versioned `.terrain.ron` heightfield & multi-layer PBR splatmap asset format.

use std::{fs, io, path::Path};

use bevy_asset::{io::Reader, Asset, AssetLoader, LoadContext};
use bevy_math::{ops, Vec2, Vec3};
use bevy_reflect::TypePath;
use engine_core::AssetUuid;
use ron::ser::PrettyConfig;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Current schema version for `.terrain.ron` files.
pub const CURRENT_TERRAIN_VERSION: u32 = 1;
/// Minimum grid resolution along either axis (matching `rapier3d` heightfields).
pub const MIN_TERRAIN_GRID: u32 = 2;
/// Maximum grid resolution along either axis (`513 x 513` samples).
pub const MAX_TERRAIN_GRID: u32 = 513;
/// Maximum number of PBR splat layers packed into an RGBA splatmap.
pub const MAX_TERRAIN_LAYERS: usize = 4;
/// Minimum number of grid cells per terrain mesh chunk.
pub const MIN_CHUNK_CELLS: u32 = 2;
/// Maximum number of grid cells per terrain mesh chunk.
pub const MAX_CHUNK_CELLS: u32 = 128;

/// Validation, serialization, or I/O errors for `.terrain.ron` assets.
#[derive(Debug, Error)]
pub enum TerrainAssetError {
    /// Filesystem read/write failure.
    #[error("terrain I/O error: {0}")]
    Io(#[from] io::Error),
    /// RON syntax or deserialization error.
    #[error("terrain RON parse error: {0}")]
    RonParse(#[from] ron::error::SpannedError),
    /// RON serialization error.
    #[error("terrain RON serialize error: {0}")]
    RonSerialize(#[from] ron::Error),
    /// Semantic validation failure (bounds, NaNs, mismatched dimensions).
    #[error("invalid terrain asset: {0}")]
    Validation(String),
}

/// One PBR surface material layer blended across a [`TerrainAsset`] via RGBA splat weights.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerrainLayer {
    /// Human-readable layer display name.
    pub name: String,
    /// Optional albedo texture [`AssetUuid`]. When `None`, uses solid [`Self::color`].
    #[serde(default)]
    pub albedo_texture: Option<AssetUuid>,
    /// Linear-ish sRGB RGBA color tint / fallback (`[r, g, b, a]` in `0.0..=1.0`).
    pub color: [f32; 4],
    /// UV tiling repeat factors across the full terrain footprint (`[u_repeat, v_repeat]`).
    pub uv_scale: [f32; 2],
    /// Perceptual roughness in `0.0..=1.0`.
    pub roughness: f32,
    /// Metallic factor in `0.0..=1.0`.
    pub metallic: f32,
}

impl Default for TerrainLayer {
    fn default() -> Self {
        Self {
            name: "Grass".to_owned(),
            albedo_texture: None,
            color: [0.30, 0.52, 0.24, 1.0],
            uv_scale: [8.0, 8.0],
            roughness: 0.88,
            metallic: 0.0,
        }
    }
}

/// Default 4-layer biome palette (Grass, Dirt, Rock, Snow) used for new terrains.
#[must_use]
pub fn default_terrain_layers() -> Vec<TerrainLayer> {
    vec![
        TerrainLayer {
            name: "Grass".to_owned(),
            albedo_texture: None,
            color: [0.27, 0.49, 0.22, 1.0],
            uv_scale: [12.0, 12.0],
            roughness: 0.88,
            metallic: 0.0,
        },
        TerrainLayer {
            name: "Dirt".to_owned(),
            albedo_texture: None,
            color: [0.46, 0.34, 0.22, 1.0],
            uv_scale: [12.0, 12.0],
            roughness: 0.92,
            metallic: 0.0,
        },
        TerrainLayer {
            name: "Rock".to_owned(),
            albedo_texture: None,
            color: [0.44, 0.45, 0.48, 1.0],
            uv_scale: [10.0, 10.0],
            roughness: 0.82,
            metallic: 0.05,
        },
        TerrainLayer {
            name: "Snow".to_owned(),
            albedo_texture: None,
            color: [0.90, 0.93, 0.96, 1.0],
            uv_scale: [10.0, 10.0],
            roughness: 0.70,
            metallic: 0.0,
        },
    ]
}

/// Result of a CPU local-space ray intersection against a [`TerrainAsset`] heightfield.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainRayHit {
    /// Hit point in the terrain entity's local space.
    pub position: Vec3,
    /// Unit surface normal in the terrain entity's local space.
    pub normal: Vec3,
    /// Distance along the normalized ray direction.
    pub distance: f32,
    /// Normalized `[u, v]` terrain coordinates in `0.0..=1.0`.
    pub uv: Vec2,
}

/// Authored heightfield terrain and splatmap document (`.terrain.ron`).
#[derive(Asset, TypePath, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerrainAsset {
    /// Format schema version ([`CURRENT_TERRAIN_VERSION`]).
    pub schema_version: u32,
    /// Number of height samples along Z (`rows >= 2`).
    pub rows: u32,
    /// Number of height samples along X (`columns >= 2`).
    pub columns: u32,
    /// Physical terrain extent `[width_x, depth_z]` in local units (centered at origin).
    pub size: [f32; 2],
    /// Vertical scale multiplier applied to [`Self::heights`] (`> 0.0`).
    #[serde(default = "default_height_scale")]
    pub height_scale: f32,
    /// Number of grid cells per mesh chunk along each axis (for culling & partial rebuilds).
    #[serde(default = "default_chunk_cells")]
    pub chunk_cells: u32,
    /// Row-major height samples (`len == rows * columns`), indexed as `row * columns + col`.
    pub heights: Vec<f32>,
    /// Up to 4 PBR splat layers (`1..=4`).
    pub layers: Vec<TerrainLayer>,
    /// Row-major normalized 8-bit splat weights (`len == rows * columns` or empty for 100% layer 0).
    #[serde(default)]
    pub splat_weights: Vec<[u8; 4]>,
}

const fn default_height_scale() -> f32 {
    1.0
}

const fn default_chunk_cells() -> u32 {
    32
}

impl Default for TerrainAsset {
    fn default() -> Self {
        Self::flat(33, 33, [32.0, 32.0])
    }
}

impl TerrainAsset {
    /// Creates a flat terrain of `(rows, columns)` samples spanning `size = [width_x, depth_z]`.
    #[must_use]
    pub fn flat(rows: u32, columns: u32, size: [f32; 2]) -> Self {
        let rows = rows.clamp(MIN_TERRAIN_GRID, MAX_TERRAIN_GRID);
        let columns = columns.clamp(MIN_TERRAIN_GRID, MAX_TERRAIN_GRID);
        let count = (rows as usize) * (columns as usize);
        Self {
            schema_version: CURRENT_TERRAIN_VERSION,
            rows,
            columns,
            size: [size[0].max(0.1), size[1].max(0.1)],
            height_scale: 1.0,
            chunk_cells: 32,
            heights: vec![0.0; count],
            layers: default_terrain_layers(),
            splat_weights: vec![[255, 0, 0, 0]; count],
        }
    }

    /// Generates a deterministic rolling-hills terrain with altitude/slope-painted splat layers.
    #[must_use]
    pub fn rolling_hills(rows: u32, columns: u32, size: [f32; 2], amplitude: f32) -> Self {
        let mut terrain = Self::flat(rows, columns, size);
        let amp = if amplitude.is_finite() && amplitude > 0.0 {
            amplitude
        } else {
            4.0
        };
        for r in 0..terrain.rows {
            let v = r as f32 / (terrain.rows - 1) as f32;
            for c in 0..terrain.columns {
                let u = c as f32 / (terrain.columns - 1) as f32;
                let nx = (u - 0.5) * 2.0;
                let nz = (v - 0.5) * 2.0;
                let h = ops::sin(nx * 2.4) * ops::cos(nz * 2.1) * 0.55
                    + (ops::cos(nx * 4.7 + 0.8) * ops::sin(nz * 4.1 - 0.4)) * 0.25
                    + ((nx * nx + nz * nz) * 0.45).min(1.0) * 0.35;
                let idx = terrain.sample_index(r, c);
                terrain.heights[idx] = h * amp;
            }
        }
        terrain.auto_paint_by_height_and_slope();
        terrain
    }

    /// Automatically assigns splat weights across layers (Grass, Dirt, Rock, Snow) based on
    /// local slope and relative elevation.
    pub fn auto_paint_by_height_and_slope(&mut self) {
        self.ensure_splat_weights();
        let (min_y, max_y) = self.height_bounds();
        let span = (max_y - min_y).max(1e-4);
        let layer_count = self.layers.len().clamp(1, MAX_TERRAIN_LAYERS);

        for r in 0..self.rows {
            for c in 0..self.columns {
                let idx = self.sample_index(r, c);
                let y = self.heights[idx] * self.height_scale;
                let elev = ((y - min_y) / span).clamp(0.0, 1.0);
                let normal = self.vertex_normal(r, c);
                let slope = (1.0 - normal.y.clamp(0.0, 1.0)).clamp(0.0, 1.0);

                let mut w = [0.0_f32; 4];
                if layer_count == 1 {
                    w[0] = 1.0;
                } else {
                    let snow = if layer_count >= 4 {
                        smoothstep(0.74, 0.90, elev) * (1.0 - smoothstep(0.28, 0.50, slope))
                    } else {
                        0.0
                    };
                    let rock = if layer_count >= 3 {
                        smoothstep(0.16, 0.38, slope)
                    } else {
                        0.0
                    };
                    let dirt = (smoothstep(0.08, 0.22, slope) * (1.0 - rock))
                        .max((1.0 - smoothstep(0.0, 0.20, elev)) * 0.45);
                    let grass = (1.0 - snow - rock - dirt).max(0.0);
                    w = [grass, dirt, rock, snow];
                    for slot in w.iter_mut().skip(layer_count) {
                        *slot = 0.0;
                    }
                }
                self.splat_weights[idx] = normalize_splat_u8(w);
            }
        }
    }

    /// Validates dimensions, finite values, layer parameters, and splat array length.
    pub fn validate(&self) -> Result<(), TerrainAssetError> {
        if self.schema_version != CURRENT_TERRAIN_VERSION {
            return Err(TerrainAssetError::Validation(format!(
                "unsupported terrain schema_version {} (expected {CURRENT_TERRAIN_VERSION})",
                self.schema_version
            )));
        }
        if !(MIN_TERRAIN_GRID..=MAX_TERRAIN_GRID).contains(&self.rows)
            || !(MIN_TERRAIN_GRID..=MAX_TERRAIN_GRID).contains(&self.columns)
        {
            return Err(TerrainAssetError::Validation(format!(
                "terrain grid {}x{} outside allowed range {MIN_TERRAIN_GRID}..={MAX_TERRAIN_GRID}",
                self.rows, self.columns
            )));
        }
        if !self.size[0].is_finite()
            || !self.size[1].is_finite()
            || self.size[0] <= 0.0
            || self.size[1] <= 0.0
        {
            return Err(TerrainAssetError::Validation(format!(
                "terrain size {:?} must be finite and positive",
                self.size
            )));
        }
        if !self.height_scale.is_finite() || self.height_scale <= 0.0 {
            return Err(TerrainAssetError::Validation(format!(
                "terrain height_scale {} must be finite and positive",
                self.height_scale
            )));
        }
        if !(MIN_CHUNK_CELLS..=MAX_CHUNK_CELLS).contains(&self.chunk_cells) {
            return Err(TerrainAssetError::Validation(format!(
                "terrain chunk_cells {} outside {MIN_CHUNK_CELLS}..={MAX_CHUNK_CELLS}",
                self.chunk_cells
            )));
        }
        let expected = (self.rows as usize)
            .checked_mul(self.columns as usize)
            .ok_or_else(|| TerrainAssetError::Validation("terrain sample count overflow".into()))?;
        if self.heights.len() != expected {
            return Err(TerrainAssetError::Validation(format!(
                "expected {expected} height samples ({}x{}), found {}",
                self.rows,
                self.columns,
                self.heights.len()
            )));
        }
        if let Some((idx, val)) = self
            .heights
            .iter()
            .enumerate()
            .find(|(_, v)| !v.is_finite())
        {
            return Err(TerrainAssetError::Validation(format!(
                "non-finite height sample {val} at index {idx}"
            )));
        }
        if self.layers.is_empty() || self.layers.len() > MAX_TERRAIN_LAYERS {
            return Err(TerrainAssetError::Validation(format!(
                "terrain must define 1..={MAX_TERRAIN_LAYERS} layers (found {})",
                self.layers.len()
            )));
        }
        for (i, layer) in self.layers.iter().enumerate() {
            if !layer.color.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c)) {
                return Err(TerrainAssetError::Validation(format!(
                    "layer {i} ('{}') color {:?} must be finite in 0..=1",
                    layer.name, layer.color
                )));
            }
            if !layer.uv_scale[0].is_finite()
                || !layer.uv_scale[1].is_finite()
                || layer.uv_scale[0] <= 0.0
                || layer.uv_scale[1] <= 0.0
            {
                return Err(TerrainAssetError::Validation(format!(
                    "layer {i} ('{}') uv_scale {:?} must be finite and positive",
                    layer.name, layer.uv_scale
                )));
            }
            if !layer.roughness.is_finite() || !(0.0..=1.0).contains(&layer.roughness) {
                return Err(TerrainAssetError::Validation(format!(
                    "layer {i} ('{}') roughness {} must be in 0..=1",
                    layer.name, layer.roughness
                )));
            }
            if !layer.metallic.is_finite() || !(0.0..=1.0).contains(&layer.metallic) {
                return Err(TerrainAssetError::Validation(format!(
                    "layer {i} ('{}') metallic {} must be in 0..=1",
                    layer.name, layer.metallic
                )));
            }
        }
        if !self.splat_weights.is_empty() && self.splat_weights.len() != expected {
            return Err(TerrainAssetError::Validation(format!(
                "expected 0 or {expected} splat_weights, found {}",
                self.splat_weights.len()
            )));
        }
        Ok(())
    }

    /// Populates or normalizes [`Self::splat_weights`] so every sample sums to `255`.
    pub fn ensure_splat_weights(&mut self) {
        let expected = (self.rows as usize) * (self.columns as usize);
        if self.splat_weights.len() != expected {
            self.splat_weights = vec![[255, 0, 0, 0]; expected];
            return;
        }
        let active = self.layers.len().clamp(1, MAX_TERRAIN_LAYERS);
        for w in &mut self.splat_weights {
            let mut floats = [
                f32::from(w[0]),
                f32::from(w[1]),
                f32::from(w[2]),
                f32::from(w[3]),
            ];
            for slot in floats.iter_mut().skip(active) {
                *slot = 0.0;
            }
            *w = normalize_splat_u8(floats);
        }
    }

    /// Row-major sample index for `(row, col)`.
    #[inline]
    #[must_use]
    pub const fn sample_index(&self, row: u32, col: u32) -> usize {
        (row as usize) * (self.columns as usize) + (col as usize)
    }

    /// Local X coordinate of grid column `col` (`0..columns`), centered around `0.0`.
    #[inline]
    #[must_use]
    pub fn sample_x(&self, col: u32) -> f32 {
        (col as f32 / (self.columns - 1) as f32 - 0.5) * self.size[0]
    }

    /// Local Z coordinate of grid row `row` (`0..rows`), centered around `0.0`.
    #[inline]
    #[must_use]
    pub fn sample_z(&self, row: u32) -> f32 {
        (row as f32 / (self.rows - 1) as f32 - 0.5) * self.size[1]
    }

    /// Local Y elevation at grid sample `(row, col)`.
    #[inline]
    #[must_use]
    pub fn sample_y(&self, row: u32, col: u32) -> f32 {
        self.heights[self.sample_index(row, col)] * self.height_scale
    }

    /// Local 3D position of vertex `(row, col)`.
    #[inline]
    #[must_use]
    pub fn vertex_position(&self, row: u32, col: u32) -> Vec3 {
        Vec3::new(
            self.sample_x(col),
            self.sample_y(row, col),
            self.sample_z(row),
        )
    }

    /// Grid cell spacing `[dx, dz]` in local units.
    #[inline]
    #[must_use]
    pub fn cell_spacing(&self) -> Vec2 {
        Vec2::new(
            self.size[0] / (self.columns - 1) as f32,
            self.size[1] / (self.rows - 1) as f32,
        )
    }

    /// Number of mesh chunks `[chunks_z, chunks_x]` covering this terrain.
    #[must_use]
    pub const fn chunk_grid(&self) -> [u32; 2] {
        let cells_z = if self.rows > 1 { self.rows - 1 } else { 1 };
        let cells_x = if self.columns > 1 { self.columns - 1 } else { 1 };
        let step = if self.chunk_cells < MIN_CHUNK_CELLS {
            MIN_CHUNK_CELLS
        } else {
            self.chunk_cells
        };
        [cells_z.div_ceil(step), cells_x.div_ceil(step)]
    }

    /// Minimum and maximum scaled local Y across all samples.
    #[must_use]
    pub fn height_bounds(&self) -> (f32, f32) {
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for &h in &self.heights {
            let y = h * self.height_scale;
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
        if !min_y.is_finite() || !max_y.is_finite() {
            (0.0, 0.0)
        } else {
            (min_y, max_y)
        }
    }

    /// Computes a smooth central-difference vertex normal at `(row, col)` using full heightfield
    /// neighbors so adjacent chunks share identical seam normals.
    #[must_use]
    pub fn vertex_normal(&self, row: u32, col: u32) -> Vec3 {
        let spacing = self.cell_spacing();
        let c_prev = col.saturating_sub(1);
        let c_next = (col + 1).min(self.columns - 1);
        let r_prev = row.saturating_sub(1);
        let r_next = (row + 1).min(self.rows - 1);

        let dx = ((c_next - c_prev).max(1) as f32) * spacing.x;
        let dz = ((r_next - r_prev).max(1) as f32) * spacing.y;

        let dh_dx = (self.sample_y(row, c_next) - self.sample_y(row, c_prev)) / dx;
        let dh_dz = (self.sample_y(r_next, col) - self.sample_y(r_prev, col)) / dz;

        Vec3::new(-dh_dx, 1.0, -dh_dz).normalize_or(Vec3::Y)
    }

    /// Evaluates the exact triangulated height at local `(x, z)`, returning `None` outside the
    /// terrain footprint.
    ///
    /// Uses the same cell diagonal (`(r, c + 1) -> (r + 1, c)`) as [`crate::mesh::build_chunk_mesh`]
    /// and `rapier3d` heightfields so visual mesh, CPU queries, and physics match identically.
    #[must_use]
    pub fn sample_height_local(&self, x: f32, z: f32) -> Option<f32> {
        let (r0, c0, fx, fz) = self.locate_cell(x, z)?;
        let h00 = self.sample_y(r0, c0);
        let h10 = self.sample_y(r0, c0 + 1);
        let h01 = self.sample_y(r0 + 1, c0);
        let h11 = self.sample_y(r0 + 1, c0 + 1);

        // Diagonal from (r0, c0 + 1) to (r0 + 1, c0), matching parry3d/rapier3d HeightField:
        //   Triangle 1 (fx + fz <= 1): (0,0), (0,1), (1,0) -> h00 + fx*(h10 - h00) + fz*(h01 - h00)
        //   Triangle 2 (fx + fz >  1): (1,0), (0,1), (1,1) -> h11 + (1-fx)*(h01 - h11) + (1-fz)*(h10 - h11)
        let y = if fx + fz <= 1.0 {
            h00 + fx * (h10 - h00) + fz * (h01 - h00)
        } else {
            h11 + (1.0 - fx) * (h01 - h11) + (1.0 - fz) * (h10 - h11)
        };
        Some(y)
    }

    /// Evaluates the exact triangle surface normal at local `(x, z)`, returning `None` outside the
    /// terrain footprint.
    #[must_use]
    pub fn sample_normal_local(&self, x: f32, z: f32) -> Option<Vec3> {
        let (r0, c0, fx, fz) = self.locate_cell(x, z)?;
        let p00 = self.vertex_position(r0, c0);
        let p10 = self.vertex_position(r0, c0 + 1);
        let p01 = self.vertex_position(r0 + 1, c0);
        let p11 = self.vertex_position(r0 + 1, c0 + 1);

        // CCW winding viewed from +Y matching parry3d/rapier3d HeightField diagonal (p10 -> p01):
        // Triangle 1: (p00, p01, p10) -> (p01 - p00) x (p10 - p00) points +Y
        // Triangle 2: (p10, p01, p11) -> (p01 - p10) x (p11 - p10) points +Y
        let n = if fx + fz <= 1.0 {
            (p01 - p00).cross(p10 - p00)
        } else {
            (p01 - p10).cross(p11 - p10)
        };
        Some(n.normalize_or(Vec3::Y))
    }

    /// Bilinearly samples the 4 normalized splat weights (`0.0..=1.0`) at local `(x, z)`.
    #[must_use]
    pub fn sample_splat_local(&self, x: f32, z: f32) -> Option<[f32; 4]> {
        let (r0, c0, fx, fz) = self.locate_cell(x, z)?;
        let read = |r: u32, c: u32| -> [f32; 4] {
            if self.splat_weights.is_empty() {
                [1.0, 0.0, 0.0, 0.0]
            } else {
                let w = self.splat_weights[self.sample_index(r, c)];
                [
                    f32::from(w[0]) / 255.0,
                    f32::from(w[1]) / 255.0,
                    f32::from(w[2]) / 255.0,
                    f32::from(w[3]) / 255.0,
                ]
            }
        };
        let w00 = read(r0, c0);
        let w10 = read(r0, c0 + 1);
        let w01 = read(r0 + 1, c0);
        let w11 = read(r0 + 1, c0 + 1);
        let mut out = [0.0; 4];
        for i in 0..4 {
            let top = w00[i] + fx * (w10[i] - w00[i]);
            let bot = w01[i] + fx * (w11[i] - w01[i]);
            out[i] = top + fz * (bot - top);
        }
        let sum = out[0] + out[1] + out[2] + out[3];
        if sum > 1e-6 {
            for v in &mut out {
                *v /= sum;
            }
        } else {
            out = [1.0, 0.0, 0.0, 0.0];
        }
        Some(out)
    }

    /// Casts a local-space ray against the terrain heightfield, returning the closest intersection.
    #[must_use]
    pub fn raycast_local(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<TerrainRayHit> {
        if !origin.is_finite() || !max_distance.is_finite() || max_distance <= 0.0 {
            return None;
        }
        let dir = dir.try_normalize()?;
        let half_x = self.size[0] * 0.5;
        let half_z = self.size[1] * 0.5;
        let (min_y, max_y) = self.height_bounds();
        let aabb_min = Vec3::new(-half_x, min_y - 1e-3, -half_z);
        let aabb_max = Vec3::new(half_x, max_y + 1e-3, half_z);

        let (t_enter, t_exit) = intersect_aabb(origin, dir, aabb_min, aabb_max)?;
        let t_start = t_enter.max(0.0);
        let t_end = t_exit.min(max_distance);
        if t_start > t_end {
            return None;
        }

        let spacing = self.cell_spacing();
        let cols_cells = (self.columns - 1) as i32;
        let rows_cells = (self.rows - 1) as i32;

        // 2D grid DDA traversal in XZ, testing both triangles of every visited cell.
        let start_pt = origin + dir * t_start;
        let end_pt = origin + dir * t_end;
        let to_col = |x: f32| (((x + half_x) / spacing.x).floor() as i32).clamp(0, cols_cells - 1);
        let to_row = |z: f32| (((z + half_z) / spacing.y).floor() as i32).clamp(0, rows_cells - 1);

        let mut col = to_col(start_pt.x);
        let mut row = to_row(start_pt.z);
        let end_col = to_col(end_pt.x);
        let end_row = to_row(end_pt.z);

        let step_c = if dir.x > 0.0 {
            1
        } else if dir.x < 0.0 {
            -1
        } else {
            0
        };
        let step_r = if dir.z > 0.0 {
            1
        } else if dir.z < 0.0 {
            -1
        } else {
            0
        };

        let mut t_max_x = if step_c > 0 {
            let next_x = -half_x + (col + 1) as f32 * spacing.x;
            (next_x - origin.x) / dir.x
        } else if step_c < 0 {
            let next_x = -half_x + col as f32 * spacing.x;
            (next_x - origin.x) / dir.x
        } else {
            f32::INFINITY
        };
        let mut t_max_z = if step_r > 0 {
            let next_z = -half_z + (row + 1) as f32 * spacing.y;
            (next_z - origin.z) / dir.z
        } else if step_r < 0 {
            let next_z = -half_z + row as f32 * spacing.y;
            (next_z - origin.z) / dir.z
        } else {
            f32::INFINITY
        };

        let t_delta_x = if step_c != 0 {
            (spacing.x / dir.x).abs()
        } else {
            f32::INFINITY
        };
        let t_delta_z = if step_r != 0 {
            (spacing.y / dir.z).abs()
        } else {
            f32::INFINITY
        };

        let max_steps = (cols_cells + rows_cells + 4) as usize;
        let mut best: Option<TerrainRayHit> = None;

        for _ in 0..max_steps {
            if col >= 0 && col < cols_cells && row >= 0 && row < rows_cells {
                let r = row as u32;
                let c = col as u32;
                let p00 = self.vertex_position(r, c);
                let p10 = self.vertex_position(r, c + 1);
                let p01 = self.vertex_position(r + 1, c);
                let p11 = self.vertex_position(r + 1, c + 1);

                for (a, b, d) in [(p00, p01, p10), (p10, p01, p11)] {
                    if let Some((t, normal)) = ray_triangle(origin, dir, a, b, d)
                        && t >= 0.0
                        && t <= max_distance
                        && best.is_none_or(|hit| t < hit.distance)
                    {
                        let pos = origin + dir * t;
                        let uv = Vec2::new(
                            ((pos.x + half_x) / self.size[0]).clamp(0.0, 1.0),
                            ((pos.z + half_z) / self.size[1]).clamp(0.0, 1.0),
                        );
                        best = Some(TerrainRayHit {
                            position: pos,
                            normal,
                            distance: t,
                            uv,
                        });
                    }
                }
                if let Some(hit) = best
                    && hit.distance <= t_max_x.min(t_max_z) + 1e-4
                {
                    return Some(hit);
                }
            }

            if col == end_col && row == end_row {
                break;
            }
            if t_max_x < t_max_z {
                if t_max_x > t_end + 1e-4 {
                    break;
                }
                col += step_c;
                t_max_x += t_delta_x;
            } else {
                if t_max_z > t_end + 1e-4 {
                    break;
                }
                row += step_r;
                t_max_z += t_delta_z;
            }
        }

        best
    }

    fn locate_cell(&self, x: f32, z: f32) -> Option<(u32, u32, f32, f32)> {
        if !x.is_finite() || !z.is_finite() {
            return None;
        }
        let half_x = self.size[0] * 0.5;
        let half_z = self.size[1] * 0.5;
        let eps = 1e-4;
        if x < -half_x - eps || x > half_x + eps || z < -half_z - eps || z > half_z + eps {
            return None;
        }
        let u = ((x + half_x) / self.size[0]).clamp(0.0, 1.0);
        let v = ((z + half_z) / self.size[1]).clamp(0.0, 1.0);
        let gx = u * (self.columns - 1) as f32;
        let gz = v * (self.rows - 1) as f32;
        let c0 = (gx.floor() as u32).min(self.columns - 2);
        let r0 = (gz.floor() as u32).min(self.rows - 2);
        let fx = (gx - c0 as f32).clamp(0.0, 1.0);
        let fz = (gz - r0 as f32).clamp(0.0, 1.0);
        Some((r0, c0, fx, fz))
    }
}

/// Normalizes 4 non-negative float weights into `[u8; 4]` summing to exactly `255`.
#[must_use]
pub fn normalize_splat_u8(weights: [f32; 4]) -> [u8; 4] {
    let clamped = [
        if weights[0].is_finite() { weights[0].max(0.0) } else { 0.0 },
        if weights[1].is_finite() { weights[1].max(0.0) } else { 0.0 },
        if weights[2].is_finite() { weights[2].max(0.0) } else { 0.0 },
        if weights[3].is_finite() { weights[3].max(0.0) } else { 0.0 },
    ];
    let sum = clamped[0] + clamped[1] + clamped[2] + clamped[3];
    if sum <= 1e-6 {
        return [255, 0, 0, 0];
    }
    let scaled = [
        clamped[0] / sum * 255.0,
        clamped[1] / sum * 255.0,
        clamped[2] / sum * 255.0,
        clamped[3] / sum * 255.0,
    ];
    let mut out = [
        scaled[0].floor() as u8,
        scaled[1].floor() as u8,
        scaled[2].floor() as u8,
        scaled[3].floor() as u8,
    ];
    let mut rem = 255_u16.saturating_sub(
        u16::from(out[0]) + u16::from(out[1]) + u16::from(out[2]) + u16::from(out[3]),
    );
    let mut fracs = [
        (0usize, scaled[0] - f32::from(out[0])),
        (1usize, scaled[1] - f32::from(out[1])),
        (2usize, scaled[2] - f32::from(out[2])),
        (3usize, scaled[3] - f32::from(out[3])),
    ];
    fracs.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (idx, _) in fracs {
        if rem == 0 {
            break;
        }
        out[idx] = out[idx].saturating_add(1);
        rem -= 1;
    }
    out
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn intersect_aabb(origin: Vec3, dir: Vec3, min: Vec3, max: Vec3) -> Option<(f32, f32)> {
    let mut tmin = f32::NEG_INFINITY;
    let mut tmax = f32::INFINITY;
    for axis in 0..3 {
        let o = origin[axis];
        let d = dir[axis];
        if d.abs() <= 1e-8 {
            if o < min[axis] || o > max[axis] {
                return None;
            }
        } else {
            let inv = 1.0 / d;
            let mut t1 = (min[axis] - o) * inv;
            let mut t2 = (max[axis] - o) * inv;
            if t1 > t2 {
                core::mem::swap(&mut t1, &mut t2);
            }
            tmin = tmin.max(t1);
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
    }
    Some((tmin, tmax))
}

fn ray_triangle(origin: Vec3, dir: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<(f32, Vec3)> {
    let e1 = b - a;
    let e2 = c - a;
    let pvec = dir.cross(e2);
    let det = e1.dot(pvec);
    if det.abs() < 1e-8 {
        return None;
    }
    let inv_det = 1.0 / det;
    let tvec = origin - a;
    let u = tvec.dot(pvec) * inv_det;
    if !(-1e-5..=1.0 + 1e-5).contains(&u) {
        return None;
    }
    let qvec = tvec.cross(e1);
    let v = dir.dot(qvec) * inv_det;
    if v < -1e-5 || u + v > 1.0 + 1e-5 {
        return None;
    }
    let t = e2.dot(qvec) * inv_det;
    if t < 0.0 || !t.is_finite() {
        return None;
    }
    let normal = e1.cross(e2).normalize_or(Vec3::Y);
    Some((t, normal))
}

/// Serializes a validated [`TerrainAsset`] into RON.
pub fn serialize_terrain_ron(asset: &TerrainAsset) -> Result<String, TerrainAssetError> {
    asset.validate()?;
    Ok(ron::ser::to_string_pretty(asset, PrettyConfig::default())?)
}

/// Parses, validates, and normalizes a [`TerrainAsset`] from RON text.
pub fn deserialize_terrain_ron(input: &str) -> Result<TerrainAsset, TerrainAssetError> {
    let mut asset: TerrainAsset = ron::de::from_str(input)?;
    asset.validate()?;
    asset.ensure_splat_weights();
    Ok(asset)
}

/// Loads and validates a `.terrain.ron` file from disk.
pub fn load_terrain_from_file(path: &Path) -> Result<TerrainAsset, TerrainAssetError> {
    let text = fs::read_to_string(path)?;
    deserialize_terrain_ron(&text)
}

/// Validates and writes a `.terrain.ron` file to disk.
pub fn save_terrain_to_file(path: &Path, asset: &TerrainAsset) -> Result<(), TerrainAssetError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let text = serialize_terrain_ron(asset)?;
    fs::write(path, text)?;
    Ok(())
}

/// Bevy [`AssetLoader`] for `.terrain.ron` assets.
#[derive(Default, TypePath)]
pub struct TerrainAssetLoader;

impl AssetLoader for TerrainAssetLoader {
    type Asset = TerrainAsset;
    type Settings = ();
    type Error = TerrainAssetError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> Result<TerrainAsset, TerrainAssetError> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let text = String::from_utf8(bytes)
            .map_err(|err| TerrainAssetError::Io(io::Error::other(err)))?;
        deserialize_terrain_ron(&text)
    }

    fn extensions(&self) -> &[&str] {
        &["terrain.ron"]
    }
}
