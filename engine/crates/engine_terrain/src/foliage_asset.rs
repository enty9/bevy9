//! Versioned `.foliage.ron` vegetation species, instance scatter, and brush editing.

use std::{collections::HashMap, fs, io, path::Path};

use bevy_asset::{io::Reader, Asset, AssetLoader, LoadContext};
use bevy_math::{ops, Affine3A, Quat, Vec2, Vec3};
use bevy_reflect::TypePath;
use engine_core::AssetUuid;
use ron::ser::PrettyConfig;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::terrain_asset::TerrainAsset;

/// Current schema version for `.foliage.ron` files.
pub const CURRENT_FOLIAGE_VERSION: u32 = 1;
/// Maximum number of species definitions inside one [`FoliageAsset`].
pub const MAX_FOLIAGE_SPECIES: usize = 16;
/// Hard safety limit on stored instances per [`FoliageAsset`].
pub const MAX_FOLIAGE_INSTANCES: usize = 200_000;

/// Validation, serialization, or I/O errors for `.foliage.ron` assets.
#[derive(Debug, Error)]
pub enum FoliageAssetError {
    /// Filesystem read/write failure.
    #[error("foliage I/O error: {0}")]
    Io(#[from] io::Error),
    /// RON syntax or deserialization error.
    #[error("foliage RON parse error: {0}")]
    RonParse(#[from] ron::error::SpannedError),
    /// RON serialization error.
    #[error("foliage RON serialize error: {0}")]
    RonSerialize(#[from] ron::Error),
    /// Semantic validation failure.
    #[error("invalid foliage asset: {0}")]
    Validation(String),
}

/// Geometry source for a [`FoliageSpecies`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FoliageMeshKind {
    /// Procedural crossed grass blades with upward-biased normals.
    #[default]
    GrassClump,
    /// Procedural multi-lobed low-poly shrub/bush.
    Bush,
    /// Procedural layered conifer/stylized tree with trunk and canopy.
    StylizedTree,
    /// Procedural faceted boulder/rock.
    Rock,
    /// Custom mesh primitive loaded from an imported `.glb`/`.gltf` asset.
    GltfMesh {
        /// Asset UUID of the `.glb`/`.gltf` file.
        asset: AssetUuid,
        /// Optional mesh sub-asset label (defaults to `"Mesh0/Primitive0"`).
        #[serde(default)]
        mesh_label: Option<String>,
    },
}

const fn default_true() -> bool {
    true
}

const fn default_roughness() -> f32 {
    0.85
}

const fn default_wind_frequency() -> f32 {
    1.6
}

const fn default_max_slope() -> f32 {
    40.0
}

const fn default_min_spacing() -> f32 {
    0.6
}

const fn default_cull_distance() -> f32 {
    120.0
}

/// Authored definition of one instanced vegetation species.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FoliageSpecies {
    /// Display name shown in the Foliage Editor.
    pub name: String,
    /// Shared mesh geometry instanced for all placements of this species.
    #[serde(default)]
    pub mesh: FoliageMeshKind,
    /// Optional albedo texture [`AssetUuid`].
    #[serde(default)]
    pub albedo_texture: Option<AssetUuid>,
    /// Primary sRGB RGBA tint (`0.0..=1.0`).
    pub base_color: [f32; 4],
    /// Optional secondary RGBA tint blended per instance using [`FoliageInstance::color_tint`].
    #[serde(default)]
    pub variation_color: Option<[f32; 4]>,
    /// Perceptual roughness (`0.0..=1.0`).
    #[serde(default = "default_roughness")]
    pub roughness: f32,
    /// Vertex wind sway amplitude in local units (`0.0` disables wind).
    #[serde(default)]
    pub wind_strength: f32,
    /// Vertex wind sway frequency in Hz (`>= 0.0`).
    #[serde(default = "default_wind_frequency")]
    pub wind_frequency: f32,
    /// Min/max uniform scale sampled when scattering or painting (`[min, max]`, both `> 0`).
    pub scale_range: [f32; 2],
    /// Maximum terrain slope in degrees (`0.0..=90.0`) accepted by scatter/brush placement.
    #[serde(default = "default_max_slope")]
    pub max_slope_degrees: f32,
    /// Optional local Y height filter `[min_y, max_y]`.
    #[serde(default)]
    pub height_range: Option<[f32; 2]>,
    /// Optional terrain splat layer index (`0..4`) required for placement.
    #[serde(default)]
    pub preferred_layer: Option<u8>,
    /// Minimum weight (`0.0..=1.0`) of [`Self::preferred_layer`] required at placement point.
    #[serde(default)]
    pub min_layer_weight: f32,
    /// Surface normal alignment blend (`0.0` = vertical Y, `1.0` = full terrain normal).
    #[serde(default)]
    pub align_to_normal: f32,
    /// Minimum horizontal spacing between instances of this species (`>= 0.0`).
    #[serde(default = "default_min_spacing")]
    pub min_spacing: f32,
    /// Camera distance beyond which spatial clusters hide (`0.0` = never distance-culled).
    #[serde(default = "default_cull_distance")]
    pub cull_distance: f32,
    /// Whether instances cast directional/point shadows.
    #[serde(default = "default_true")]
    pub cast_shadows: bool,
}

impl Default for FoliageSpecies {
    fn default() -> Self {
        Self {
            name: "Meadow Grass".to_owned(),
            mesh: FoliageMeshKind::GrassClump,
            albedo_texture: None,
            base_color: [0.28, 0.58, 0.22, 1.0],
            variation_color: Some([0.46, 0.66, 0.24, 1.0]),
            roughness: 0.85,
            wind_strength: 0.08,
            wind_frequency: 1.8,
            scale_range: [0.75, 1.35],
            max_slope_degrees: 40.0,
            height_range: None,
            preferred_layer: Some(0),
            min_layer_weight: 0.35,
            align_to_normal: 0.25,
            min_spacing: 0.55,
            cull_distance: 85.0,
            cast_shadows: false,
        }
    }
}

/// Default 4-species starter palette (Grass, Bush, Pine Tree, Rock).
#[must_use]
pub fn default_foliage_species() -> Vec<FoliageSpecies> {
    vec![
        FoliageSpecies::default(),
        FoliageSpecies {
            name: "Forest Bush".to_owned(),
            mesh: FoliageMeshKind::Bush,
            albedo_texture: None,
            base_color: [0.20, 0.45, 0.19, 1.0],
            variation_color: Some([0.31, 0.54, 0.23, 1.0]),
            roughness: 0.88,
            wind_strength: 0.04,
            wind_frequency: 1.2,
            scale_range: [0.7, 1.25],
            max_slope_degrees: 35.0,
            height_range: None,
            preferred_layer: Some(0),
            min_layer_weight: 0.4,
            align_to_normal: 0.15,
            min_spacing: 1.8,
            cull_distance: 110.0,
            cast_shadows: true,
        },
        FoliageSpecies {
            name: "Alpine Tree".to_owned(),
            mesh: FoliageMeshKind::StylizedTree,
            albedo_texture: None,
            base_color: [0.95, 0.98, 0.95, 1.0],
            variation_color: Some([0.82, 0.92, 0.78, 1.0]),
            roughness: 0.86,
            wind_strength: 0.06,
            wind_frequency: 0.9,
            scale_range: [0.85, 1.55],
            max_slope_degrees: 28.0,
            height_range: None,
            preferred_layer: Some(0),
            min_layer_weight: 0.3,
            align_to_normal: 0.05,
            min_spacing: 3.4,
            cull_distance: 220.0,
            cast_shadows: true,
        },
        FoliageSpecies {
            name: "Field Rock".to_owned(),
            mesh: FoliageMeshKind::Rock,
            albedo_texture: None,
            base_color: [0.52, 0.53, 0.56, 1.0],
            variation_color: Some([0.40, 0.39, 0.38, 1.0]),
            roughness: 0.84,
            wind_strength: 0.0,
            wind_frequency: 0.0,
            scale_range: [0.45, 1.3],
            max_slope_degrees: 65.0,
            height_range: None,
            preferred_layer: None,
            min_layer_weight: 0.0,
            align_to_normal: 0.45,
            min_spacing: 2.2,
            cull_distance: 160.0,
            cast_shadows: true,
        },
    ]
}

/// One placed foliage instance in the owning [`crate::Foliage`] entity's local space.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FoliageInstance {
    /// Index into [`FoliageAsset::species`].
    pub species: u16,
    /// Local position `[x, y, z]`.
    pub position: [f32; 3],
    /// Unit rotation quaternion `[x, y, z, w]`.
    pub rotation: [f32; 4],
    /// Uniform scale (`> 0.0`).
    pub scale: f32,
    /// Color tint interpolation factor (`0.0..=1.0`) between `base_color` and `variation_color`.
    #[serde(default)]
    pub color_tint: f32,
}

/// Authored foliage species & placements document (`.foliage.ron`).
#[derive(Asset, TypePath, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FoliageAsset {
    /// Format schema version ([`CURRENT_FOLIAGE_VERSION`]).
    pub schema_version: u32,
    /// Vegetation species catalog.
    pub species: Vec<FoliageSpecies>,
    /// Placed foliage instances.
    #[serde(default)]
    pub instances: Vec<FoliageInstance>,
}

impl Default for FoliageAsset {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_FOLIAGE_VERSION,
            species: default_foliage_species(),
            instances: Vec::new(),
        }
    }
}

impl FoliageAsset {
    /// Validates schema version, species parameters, and every stored instance.
    pub fn validate(&self) -> Result<(), FoliageAssetError> {
        if self.schema_version != CURRENT_FOLIAGE_VERSION {
            return Err(FoliageAssetError::Validation(format!(
                "unsupported foliage schema_version {} (expected {CURRENT_FOLIAGE_VERSION})",
                self.schema_version
            )));
        }
        if self.species.len() > MAX_FOLIAGE_SPECIES {
            return Err(FoliageAssetError::Validation(format!(
                "foliage species count {} exceeds limit {MAX_FOLIAGE_SPECIES}",
                self.species.len()
            )));
        }
        if self.instances.len() > MAX_FOLIAGE_INSTANCES {
            return Err(FoliageAssetError::Validation(format!(
                "foliage instance count {} exceeds limit {MAX_FOLIAGE_INSTANCES}",
                self.instances.len()
            )));
        }
        for (i, sp) in self.species.iter().enumerate() {
            if !sp
                .base_color
                .iter()
                .all(|c| c.is_finite() && (0.0..=1.0).contains(c))
            {
                return Err(FoliageAssetError::Validation(format!(
                    "species {i} ('{}') base_color must be finite in 0..=1",
                    sp.name
                )));
            }
            if let Some(var) = sp.variation_color
                && !var.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c))
            {
                return Err(FoliageAssetError::Validation(format!(
                    "species {i} ('{}') variation_color must be finite in 0..=1",
                    sp.name
                )));
            }
            if !sp.roughness.is_finite() || !(0.0..=1.0).contains(&sp.roughness) {
                return Err(FoliageAssetError::Validation(format!(
                    "species {i} roughness must be in 0..=1"
                )));
            }
            if !sp.wind_strength.is_finite() || sp.wind_strength < 0.0 {
                return Err(FoliageAssetError::Validation(format!(
                    "species {i} wind_strength must be finite and non-negative"
                )));
            }
            if !sp.wind_frequency.is_finite() || sp.wind_frequency < 0.0 {
                return Err(FoliageAssetError::Validation(format!(
                    "species {i} wind_frequency must be finite and non-negative"
                )));
            }
            if !sp.scale_range[0].is_finite()
                || !sp.scale_range[1].is_finite()
                || sp.scale_range[0] <= 0.0
                || sp.scale_range[1] < sp.scale_range[0]
            {
                return Err(FoliageAssetError::Validation(format!(
                    "species {i} scale_range {:?} must satisfy 0 < min <= max",
                    sp.scale_range
                )));
            }
            if !sp.max_slope_degrees.is_finite() || !(0.0..=90.0).contains(&sp.max_slope_degrees) {
                return Err(FoliageAssetError::Validation(format!(
                    "species {i} max_slope_degrees must be in 0..=90"
                )));
            }
            if let Some([lo, hi]) = sp.height_range
                && (!lo.is_finite() || !hi.is_finite() || hi < lo)
            {
                return Err(FoliageAssetError::Validation(format!(
                    "species {i} height_range must be finite with min <= max"
                )));
            }
            if let Some(layer) = sp.preferred_layer
                && usize::from(layer) >= crate::terrain_asset::MAX_TERRAIN_LAYERS
            {
                return Err(FoliageAssetError::Validation(format!(
                    "species {i} preferred_layer {layer} out of range 0..4"
                )));
            }
            if !sp.min_layer_weight.is_finite() || !(0.0..=1.0).contains(&sp.min_layer_weight) {
                return Err(FoliageAssetError::Validation(format!(
                    "species {i} min_layer_weight must be in 0..=1"
                )));
            }
            if !sp.align_to_normal.is_finite() || !(0.0..=1.0).contains(&sp.align_to_normal) {
                return Err(FoliageAssetError::Validation(format!(
                    "species {i} align_to_normal must be in 0..=1"
                )));
            }
            if !sp.min_spacing.is_finite() || sp.min_spacing < 0.0 {
                return Err(FoliageAssetError::Validation(format!(
                    "species {i} min_spacing must be finite and non-negative"
                )));
            }
            if !sp.cull_distance.is_finite() || sp.cull_distance < 0.0 {
                return Err(FoliageAssetError::Validation(format!(
                    "species {i} cull_distance must be finite and non-negative"
                )));
            }
        }
        for (idx, inst) in self.instances.iter().enumerate() {
            if usize::from(inst.species) >= self.species.len() {
                return Err(FoliageAssetError::Validation(format!(
                    "instance {idx} references missing species {}",
                    inst.species
                )));
            }
            if !inst.position.iter().all(|v| v.is_finite()) {
                return Err(FoliageAssetError::Validation(format!(
                    "instance {idx} has non-finite position"
                )));
            }
            let q = Quat::from_array(inst.rotation);
            if !q.is_finite() || q.length_squared() <= 1e-6 {
                return Err(FoliageAssetError::Validation(format!(
                    "instance {idx} has invalid rotation quaternion"
                )));
            }
            if !inst.scale.is_finite() || inst.scale <= 0.0 {
                return Err(FoliageAssetError::Validation(format!(
                    "instance {idx} scale {} must be finite and positive",
                    inst.scale
                )));
            }
            if !inst.color_tint.is_finite() || !(0.0..=1.0).contains(&inst.color_tint) {
                return Err(FoliageAssetError::Validation(format!(
                    "instance {idx} color_tint must be in 0..=1"
                )));
            }
        }
        Ok(())
    }
}

/// Parameters for deterministic procedural foliage scattering over a [`TerrainAsset`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FoliageScatterParams {
    /// Target species index inside [`FoliageAsset::species`].
    pub species_index: u16,
    /// Maximum candidate placements to attempt.
    pub target_count: u32,
    /// Deterministic PRNG seed.
    pub seed: u64,
    /// When `true`, removes existing instances of `species_index` before scattering.
    #[serde(default)]
    pub clear_existing_species: bool,
    /// Hard total instance budget across the entire [`FoliageAsset`].
    #[serde(default = "default_scatter_budget")]
    pub max_total_instances: usize,
}

const fn default_scatter_budget() -> usize {
    32_768
}

/// Foliage brush action performed in the editor viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoliageBrushMode {
    /// Places new instances of the active species inside the brush disk.
    #[default]
    Paint,
    /// Erases existing instances inside the brush disk.
    Erase,
}

/// Parameters for a single foliage brush dab centered on a terrain hit point.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FoliageBrushParams {
    /// Paint or erase mode.
    pub mode: FoliageBrushMode,
    /// Species index to paint (or erase when `erase_all_species == false`).
    pub species_index: u16,
    /// Brush radius in local XZ units (`> 0.0`).
    pub radius: f32,
    /// Number of candidate placements attempted per paint dab (scales with area).
    pub density: u32,
    /// When `true` in `Erase` mode, erases all species within `radius`.
    #[serde(default)]
    pub erase_all_species: bool,
    /// Deterministic PRNG seed for this dab.
    pub seed: u64,
    /// Hard total instance budget across the entire [`FoliageAsset`].
    #[serde(default = "default_scatter_budget")]
    pub max_total_instances: usize,
}

/// Result of a foliage brush stroke.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FoliageBrushResult {
    /// Number of instances added.
    pub added: usize,
    /// Number of instances removed.
    pub removed: usize,
}

/// Deterministically scatters instances of `params.species_index` across `terrain`, honoring
/// slope, height range, splat layer preference, and `min_spacing` via an O(1) spatial hash grid.
pub fn scatter_foliage_on_terrain(
    foliage: &mut FoliageAsset,
    terrain: &TerrainAsset,
    params: &FoliageScatterParams,
) -> Result<usize, FoliageAssetError> {
    scatter_foliage_on_terrain_with_transform(foliage, terrain, params, Affine3A::IDENTITY)
}

/// Same as [`scatter_foliage_on_terrain`], mapping terrain-local placements into the owning
/// `Foliage` entity's local space through `foliage_from_terrain` (`foliage_global^-1 * terrain_global`).
pub fn scatter_foliage_on_terrain_with_transform(
    foliage: &mut FoliageAsset,
    terrain: &TerrainAsset,
    params: &FoliageScatterParams,
    foliage_from_terrain: Affine3A,
) -> Result<usize, FoliageAssetError> {
    foliage.validate()?;
    let sp_idx = usize::from(params.species_index);
    let Some(species) = foliage.species.get(sp_idx).cloned() else {
        return Err(FoliageAssetError::Validation(format!(
            "species index {} out of range ({})",
            params.species_index,
            foliage.species.len()
        )));
    };

    if params.clear_existing_species {
        foliage
            .instances
            .retain(|inst| inst.species != params.species_index);
    }

    let cap = params.max_total_instances.min(MAX_FOLIAGE_INSTANCES);
    if foliage.instances.len() >= cap || params.target_count == 0 {
        return Ok(0);
    }

    let terrain_from_foliage = safe_inverse(foliage_from_terrain);
    let mut grid = SpatialHash2d::new(species.min_spacing);
    if species.min_spacing > 0.0 {
        for inst in &foliage.instances {
            if inst.species == params.species_index {
                let p_t = terrain_from_foliage.transform_point3(Vec3::from_array(inst.position));
                grid.insert(Vec2::new(p_t.x, p_t.z));
            }
        }
    }

    let half_x = terrain.size[0] * 0.5;
    let half_z = terrain.size[1] * 0.5;
    let mut rng = SplitMix64::new(params.seed ^ ((u64::from(params.species_index) + 1) << 32));
    let mut added = 0usize;
    let attempts = (params.target_count as usize).saturating_mul(4).max(16);

    for _ in 0..attempts {
        if added >= params.target_count as usize || foliage.instances.len() >= cap {
            break;
        }
        let x = (rng.next_f32() * 2.0 - 1.0) * half_x;
        let z = (rng.next_f32() * 2.0 - 1.0) * half_z;
        if let Some(inst) = try_place_instance(
            terrain,
            &species,
            params.species_index,
            x,
            z,
            foliage_from_terrain,
            &mut grid,
            &mut rng,
        ) {
            foliage.instances.push(inst);
            added += 1;
        }
    }

    Ok(added)
}

/// Applies one foliage paint or erase brush dab centered at terrain-local `center_xz`.
pub fn paint_foliage_brush(
    foliage: &mut FoliageAsset,
    terrain: &TerrainAsset,
    center_xz: Vec2,
    params: &FoliageBrushParams,
) -> Result<FoliageBrushResult, FoliageAssetError> {
    paint_foliage_brush_with_transform(foliage, terrain, center_xz, params, Affine3A::IDENTITY)
}

/// Same as [`paint_foliage_brush`], converting between terrain-local `center_xz` and the owning
/// `Foliage` entity's local space through `foliage_from_terrain`.
pub fn paint_foliage_brush_with_transform(
    foliage: &mut FoliageAsset,
    terrain: &TerrainAsset,
    center_xz: Vec2,
    params: &FoliageBrushParams,
    foliage_from_terrain: Affine3A,
) -> Result<FoliageBrushResult, FoliageAssetError> {
    foliage.validate()?;
    if !center_xz.is_finite() || !params.radius.is_finite() || params.radius <= 0.0 {
        return Err(FoliageAssetError::Validation(
            "foliage brush center must be finite and radius must be positive".into(),
        ));
    }
    let terrain_from_foliage = safe_inverse(foliage_from_terrain);

    match params.mode {
        FoliageBrushMode::Erase => {
            let r_sq = params.radius * params.radius;
            let before = foliage.instances.len();
            foliage.instances.retain(|inst| {
                let species_match = params.erase_all_species || inst.species == params.species_index;
                if !species_match {
                    return true;
                }
                let p_t = terrain_from_foliage.transform_point3(Vec3::from_array(inst.position));
                let dx = p_t.x - center_xz.x;
                let dz = p_t.z - center_xz.y;
                dx * dx + dz * dz > r_sq
            });
            Ok(FoliageBrushResult {
                added: 0,
                removed: before - foliage.instances.len(),
            })
        }
        FoliageBrushMode::Paint => {
            let sp_idx = usize::from(params.species_index);
            let Some(species) = foliage.species.get(sp_idx).cloned() else {
                return Err(FoliageAssetError::Validation(format!(
                    "species index {} out of range ({})",
                    params.species_index,
                    foliage.species.len()
                )));
            };
            let cap = params.max_total_instances.min(MAX_FOLIAGE_INSTANCES);
            if foliage.instances.len() >= cap || params.density == 0 {
                return Ok(FoliageBrushResult::default());
            }

            let mut grid = SpatialHash2d::new(species.min_spacing);
            if species.min_spacing > 0.0 {
                let search_r = params.radius + species.min_spacing;
                let search_r_sq = search_r * search_r;
                for inst in &foliage.instances {
                    if inst.species == params.species_index {
                        let p_t = terrain_from_foliage.transform_point3(Vec3::from_array(inst.position));
                        let p = Vec2::new(p_t.x, p_t.z);
                        if p.distance_squared(center_xz) <= search_r_sq {
                            grid.insert(p);
                        }
                    }
                }
            }

            let mut rng = SplitMix64::new(params.seed);
            let mut added = 0usize;
            let attempts = (params.density as usize).saturating_mul(3).max(4);
            for _ in 0..attempts {
                if added >= params.density as usize || foliage.instances.len() >= cap {
                    break;
                }
                // Uniform sampling inside brush disk.
                let angle = rng.next_f32() * core::f32::consts::TAU;
                let dist = rng.next_f32().sqrt() * params.radius;
                let x = center_xz.x + ops::cos(angle) * dist;
                let z = center_xz.y + ops::sin(angle) * dist;
                if let Some(inst) = try_place_instance(
                    terrain,
                    &species,
                    params.species_index,
                    x,
                    z,
                    foliage_from_terrain,
                    &mut grid,
                    &mut rng,
                ) {
                    foliage.instances.push(inst);
                    added += 1;
                }
            }
            Ok(FoliageBrushResult { added, removed: 0 })
        }
    }
}

/// Resnaps all stored foliage instances onto `terrain`'s current heightfield elevation and
/// surface normal alignment (useful after sculpting underneath existing vegetation).
///
/// Returns the number of instances whose height or tilt updated.
pub fn resnap_foliage_to_terrain(foliage: &mut FoliageAsset, terrain: &TerrainAsset) -> usize {
    resnap_foliage_to_terrain_with_transform(foliage, terrain, Affine3A::IDENTITY)
}

/// Same as [`resnap_foliage_to_terrain`], mapping instances between `Foliage` local space and
/// `Terrain` local space via `foliage_from_terrain`.
pub fn resnap_foliage_to_terrain_with_transform(
    foliage: &mut FoliageAsset,
    terrain: &TerrainAsset,
    foliage_from_terrain: Affine3A,
) -> usize {
    let terrain_from_foliage = safe_inverse(foliage_from_terrain);
    let mut updated = 0usize;
    for inst in &mut foliage.instances {
        let Some(species) = foliage.species.get(usize::from(inst.species)) else {
            continue;
        };
        let prev_pos = Vec3::from_array(inst.position);
        let p_t = terrain_from_foliage.transform_point3(prev_pos);
        let Some(y_t) = terrain.sample_height_local(p_t.x, p_t.z) else {
            continue;
        };
        let n_t = terrain.sample_normal_local(p_t.x, p_t.z).unwrap_or(Vec3::Y);
        let next_pos = foliage_from_terrain.transform_point3(Vec3::new(p_t.x, y_t, p_t.z));
        let n_f = transform_normal_affine(foliage_from_terrain, n_t);

        let prev_rot = Quat::from_array(inst.rotation).normalize();
        // Preserve existing yaw around Y while updating surface tilt.
        let forward = prev_rot * Vec3::Z;
        let yaw = ops::atan2(forward.x, forward.z);
        let next_rot = compute_instance_rotation(yaw, n_f, species.align_to_normal);

        if prev_pos.distance(next_pos) > 1e-4 || prev_rot.angle_between(next_rot) > 1e-3 {
            inst.position = next_pos.to_array();
            inst.rotation = next_rot.to_array();
            updated += 1;
        }
    }
    updated
}

#[expect(clippy::too_many_arguments, reason = "Internal foliage instance placement helper")]
fn try_place_instance(
    terrain: &TerrainAsset,
    species: &FoliageSpecies,
    species_index: u16,
    x: f32,
    z: f32,
    foliage_from_terrain: Affine3A,
    grid: &mut SpatialHash2d,
    rng: &mut SplitMix64,
) -> Option<FoliageInstance> {
    let y = terrain.sample_height_local(x, z)?;
    let normal_t = terrain.sample_normal_local(x, z)?;

    let slope_deg = ops::acos(normal_t.y.clamp(-1.0, 1.0)).to_degrees();
    if slope_deg > species.max_slope_degrees {
        return None;
    }
    if let Some([min_y, max_y]) = species.height_range
        && (y < min_y || y > max_y)
    {
        return None;
    }
    if let Some(layer) = species.preferred_layer {
        let weights = terrain.sample_splat_local(x, z)?;
        if weights[usize::from(layer)] < species.min_layer_weight {
            return None;
        }
    }

    let pt = Vec2::new(x, z);
    if !grid.can_place(pt) {
        return None;
    }
    grid.insert(pt);

    let pos_f = foliage_from_terrain.transform_point3(Vec3::new(x, y, z));
    let normal_f = transform_normal_affine(foliage_from_terrain, normal_t);
    let yaw = rng.next_f32() * core::f32::consts::TAU;
    let rot = compute_instance_rotation(yaw, normal_f, species.align_to_normal);
    let scale = species.scale_range[0]
        + rng.next_f32() * (species.scale_range[1] - species.scale_range[0]);
    let color_tint = rng.next_f32();

    Some(FoliageInstance {
        species: species_index,
        position: pos_f.to_array(),
        rotation: rot.to_array(),
        scale,
        color_tint,
    })
}

fn safe_inverse(affine: Affine3A) -> Affine3A {
    if affine.matrix3.determinant().abs() > 1e-10 {
        affine.inverse()
    } else {
        Affine3A::IDENTITY
    }
}

fn transform_normal_affine(affine: Affine3A, normal: Vec3) -> Vec3 {
    if affine.matrix3.determinant().abs() <= 1e-10 {
        return normal.normalize_or(Vec3::Y);
    }
    let inv_t = affine.matrix3.inverse().transpose();
    (inv_t * normal).normalize_or(Vec3::Y)
}

fn compute_instance_rotation(yaw: f32, normal: Vec3, align_to_normal: f32) -> Quat {
    let up = Vec3::Y
        .lerp(normal.normalize_or(Vec3::Y), align_to_normal.clamp(0.0, 1.0))
        .normalize_or(Vec3::Y);
    let tilt = Quat::from_rotation_arc(Vec3::Y, up);
    (tilt * Quat::from_rotation_y(yaw)).normalize()
}

/// Fast O(1) 2D spatial hash grid for enforcing `min_spacing` during scatter/brush placement.
struct SpatialHash2d {
    min_spacing: f32,
    min_spacing_sq: f32,
    inv_cell: f32,
    cells: HashMap<(i32, i32), Vec<Vec2>>,
}

impl SpatialHash2d {
    fn new(min_spacing: f32) -> Self {
        let spacing = min_spacing.max(0.0);
        Self {
            min_spacing: spacing,
            min_spacing_sq: spacing * spacing,
            inv_cell: if spacing > 1e-4 { 1.0 / spacing } else { 0.0 },
            cells: HashMap::new(),
        }
    }

    fn cell_key(&self, p: Vec2) -> (i32, i32) {
        (
            (p.x * self.inv_cell).floor() as i32,
            (p.y * self.inv_cell).floor() as i32,
        )
    }

    fn can_place(&self, p: Vec2) -> bool {
        if self.min_spacing <= 1e-4 {
            return true;
        }
        let (cx, cz) = self.cell_key(p);
        for dx in -1..=1 {
            for dz in -1..=1 {
                if let Some(bucket) = self.cells.get(&(cx + dx, cz + dz))
                    && bucket
                        .iter()
                        .any(|&other| other.distance_squared(p) < self.min_spacing_sq)
                {
                    return false;
                }
            }
        }
        true
    }

    fn insert(&mut self, p: Vec2) {
        if self.min_spacing <= 1e-4 {
            return;
        }
        let key = self.cell_key(p);
        self.cells.entry(key).or_default().push(p);
    }
}

/// Deterministic `SplitMix64` PRNG for reproducible foliage placement across platforms.
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    const fn new(seed: u64) -> Self {
        Self {
            state: seed.wrapping_add(0x9E37_79B9_7F4A_7C15),
        }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / ((1_u32 << 24) as f32)
    }
}

/// Serializes a validated [`FoliageAsset`] into RON.
pub fn serialize_foliage_ron(asset: &FoliageAsset) -> Result<String, FoliageAssetError> {
    asset.validate()?;
    Ok(ron::ser::to_string_pretty(asset, PrettyConfig::default())?)
}

/// Parses and validates a [`FoliageAsset`] from RON text.
pub fn deserialize_foliage_ron(input: &str) -> Result<FoliageAsset, FoliageAssetError> {
    let asset: FoliageAsset = ron::de::from_str(input)?;
    asset.validate()?;
    Ok(asset)
}

/// Loads and validates a `.foliage.ron` file from disk.
pub fn load_foliage_from_file(path: &Path) -> Result<FoliageAsset, FoliageAssetError> {
    let text = fs::read_to_string(path)?;
    deserialize_foliage_ron(&text)
}

/// Validates and writes a `.foliage.ron` file to disk.
pub fn save_foliage_to_file(path: &Path, asset: &FoliageAsset) -> Result<(), FoliageAssetError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let text = serialize_foliage_ron(asset)?;
    fs::write(path, text)?;
    Ok(())
}

/// Bevy [`AssetLoader`] for `.foliage.ron` assets.
#[derive(Default, TypePath)]
pub struct FoliageAssetLoader;

impl AssetLoader for FoliageAssetLoader {
    type Asset = FoliageAsset;
    type Settings = ();
    type Error = FoliageAssetError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> Result<FoliageAsset, FoliageAssetError> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let text = String::from_utf8(bytes)
            .map_err(|err| FoliageAssetError::Io(io::Error::other(err)))?;
        deserialize_foliage_ron(&text)
    }

    fn extensions(&self) -> &[&str] {
        &["foliage.ron"]
    }
}
