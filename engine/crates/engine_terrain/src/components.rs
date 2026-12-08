//! Serializable scene components (`Terrain`, `Foliage`), runtime hydration markers, and editor tool state.

use std::collections::{BTreeMap, HashMap};

use bevy_asset::Handle;
use bevy_camera::visibility::Visibility;
use bevy_ecs::{
    component::Component,
    entity::Entity,
    reflect::ReflectComponent,
    resource::Resource,
};
use bevy_image::Image;
use bevy_math::Vec3;
use bevy_mesh::Mesh;
use bevy_reflect::{std_traits::ReflectDefault, Reflect};
use bevy_transform::components::Transform;
use engine_core::{AssetUuid, EntityGuid};
use engine_project_settings::TerrainSettings;
use serde::{Deserialize, Serialize};

use crate::{
    brush::TerrainBrushParams,
    foliage_asset::{FoliageAsset, FoliageBrushParams},
    materials::{FoliagePbrMaterial, TerrainPbrMaterial},
    terrain_asset::TerrainAsset,
};

/// Runtime configuration resource for [`crate::EngineTerrainPlugin`], populated from `[terrain]`
/// in `project.toml`.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerrainOptions {
    /// Enables `.terrain.ron` heightfield meshing/physics and `.foliage.ron` GPU instancing.
    pub enabled: bool,
    /// `true` when running inside the Editor Host (`engine_runtime --mode editor`).
    pub editor: bool,
    /// Upper cap on active instances hydrated per [`Foliage`] component.
    pub max_foliage_instances: u32,
}

impl Default for TerrainOptions {
    fn default() -> Self {
        Self::from_settings(TerrainSettings::default(), false)
    }
}

impl TerrainOptions {
    /// Builds [`TerrainOptions`] from persisted [`TerrainSettings`] in `project.toml`.
    #[must_use]
    pub const fn from_settings(settings: TerrainSettings, editor: bool) -> Self {
        Self {
            enabled: settings.enabled,
            editor,
            max_foliage_instances: settings.max_foliage_instances,
        }
    }
}

/// Authored heightfield terrain component serialized in `.level.ron` and `.prefab.ron`.
///
/// Hydrates chunked PBR splatmap meshes and an optional `rapier3d` `Collider3D::Heightfield`
/// child when `[terrain] enabled = true` in `project.toml`.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component, Default)]
#[require(Transform, Visibility)]
pub struct Terrain {
    /// UUID of the `.terrain.ron` asset.
    pub asset: Option<AssetUuid>,
    /// Synchronize a static `rapier3d` `Collider3D::Heightfield` child matching this heightfield.
    pub generate_collider: bool,
    /// Whether terrain chunks cast directional/point shadows.
    pub cast_shadows: bool,
}

impl Default for Terrain {
    fn default() -> Self {
        Self {
            asset: None,
            generate_collider: true,
            cast_shadows: true,
        }
    }
}

/// Authored GPU-instanced foliage component serialized in `.level.ron` and `.prefab.ron`.
///
/// Hydrates spatial clusters of hardware-instanced vegetation sharing one `Mesh` and one
/// `FoliagePbrMaterial` per species.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component, Default)]
#[require(Transform, Visibility)]
pub struct Foliage {
    /// UUID of the `.foliage.ron` asset.
    pub asset: Option<AssetUuid>,
    /// Optional scene entity GUID of a [`Terrain`] used for height snapping and layer-aware scattering.
    pub terrain_entity: Option<EntityGuid>,
    /// Fraction of authored instances to hydrate (`0.0..=1.0`, default `1.0`).
    pub density_scale: f32,
    /// Wind sway intensity multiplier (`0.0..=4.0`, default `1.0`).
    pub wind_scale: f32,
}

impl Default for Foliage {
    fn default() -> Self {
        Self {
            asset: None,
            terrain_entity: None,
            density_scale: 1.0,
            wind_scale: 1.0,
        }
    }
}

/// Runtime non-serialized marker on each chunk mesh entity spawned as a child of [`Terrain`].
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerrainChunk {
    /// `[chunk_row, chunk_col]` coordinates inside the terrain's chunk grid.
    pub coord: [u32; 2],
}

/// Runtime non-serialized marker on the static `Collider3D::Heightfield` child entity of [`Terrain`].
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TerrainColliderChild;

/// Runtime non-serialized marker on each spatial culling cluster spawned under [`Foliage`].
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct FoliageCluster {
    /// Species index represented by this cluster.
    pub species: u16,
    /// Bounding sphere center in the owning [`Foliage`] entity's local space.
    pub center_local: Vec3,
    /// Bounding sphere radius in local units.
    pub radius: f32,
    /// Camera distance beyond which the cluster hides (`0.0` = never distance-culled).
    pub cull_distance: f32,
    /// Number of hydrated instances parented under this cluster.
    pub instance_count: usize,
}

/// Runtime non-serialized marker on each GPU-instanced vegetation entity under a [`FoliageCluster`].
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoliageInstanceEntity {
    /// Species index into [`FoliageAsset::species`].
    pub species: u16,
}

/// Runtime non-serialized hydration & undo cache attached to live [`Terrain`] entities.
#[derive(Component, Default)]
pub struct TerrainLiveState {
    /// Currently bound asset UUID.
    pub bound_uuid: Option<AssetUuid>,
    /// Loaded asset handle.
    pub handle: Option<Handle<TerrainAsset>>,
    /// Shared GPU splatmap texture handle (updated in-place while painting).
    pub splat_image: Option<Handle<Image>>,
    /// Shared multi-layer PBR terrain material handle.
    pub material: Option<Handle<TerrainPbrMaterial>>,
    /// Chunk coordinate -> `(chunk_entity, mesh_handle)`.
    pub chunks: BTreeMap<[u32; 2], (Entity, Handle<Mesh>)>,
    /// Spawned child entity holding `RigidBody3D::Static` + `Collider3D::Heightfield`.
    pub collider_entity: Option<Entity>,
    /// Cached collider enable toggle so changes re-sync cleanly.
    pub collider_enabled: bool,
    /// Cached shadow cast flag so changes re-sync cleanly.
    pub cast_shadows: bool,
    /// Dimensions `[rows, columns, chunk_cells]` last hydrated.
    pub hydrated_grid: Option<[u32; 3]>,
    /// Set `true` when heights changed and the Rapier heightfield collider needs refresh.
    pub collider_dirty: bool,
    /// Set `true` when in-memory edits differ from the saved `.terrain.ron` file on disk.
    pub unsaved_edits: bool,
    /// Pending dirty chunk coordinates awaiting incremental mesh rebuild.
    pub dirty_chunks: Vec<[u32; 2]>,
    /// Set `true` when splat weights or layer properties changed and need material/image upload.
    pub material_dirty: bool,
    /// Set `true` to force full chunk rebuild (e.g. resolution change or asset reload).
    pub full_rebuild: bool,
    /// Undo stack of previous [`TerrainAsset`] snapshots (bounded to 24 strokes).
    pub undo_stack: Vec<TerrainAsset>,
    /// Redo stack of undone [`TerrainAsset`] snapshots.
    pub redo_stack: Vec<TerrainAsset>,
}

/// Maximum number of stroke snapshots retained per terrain or foliage entity.
pub const MAX_BRUSH_UNDO_STEPS: usize = 24;

impl TerrainLiveState {
    /// Pushes `before` onto the undo stack and clears the redo stack.
    pub fn push_undo(&mut self, before: TerrainAsset) {
        self.redo_stack.clear();
        if self.undo_stack.len() >= MAX_BRUSH_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(before);
    }
}

/// Runtime non-serialized hydration & undo cache attached to live [`Foliage`] entities.
#[derive(Component, Default)]
pub struct FoliageLiveState {
    /// Currently bound asset UUID.
    pub bound_uuid: Option<AssetUuid>,
    /// Loaded asset handle.
    pub handle: Option<Handle<FoliageAsset>>,
    /// Per-species shared mesh handles (same handle across all instances enables hardware instancing).
    pub species_meshes: Vec<Handle<Mesh>>,
    /// Per-species shared PBR material handles (same handle enables 1 draw call per species).
    pub species_materials: Vec<Handle<FoliagePbrMaterial>>,
    /// Active cluster child entities (`(cell_x, cell_z, species) -> cluster_entity`).
    pub clusters: HashMap<(i32, i32, u16), Entity>,
    /// Total hydrated instances across all clusters.
    pub hydrated_instances: usize,
    /// Last applied `density_scale`.
    pub last_density_scale: f32,
    /// Last applied `wind_scale`.
    pub last_wind_scale: f32,
    /// Set `true` to force re-hydration from the live [`FoliageAsset`].
    pub needs_rebuild: bool,
    /// Set `true` when in-memory edits differ from the saved `.foliage.ron` file on disk.
    pub unsaved_edits: bool,
    /// Undo stack of previous [`FoliageAsset`] snapshots.
    pub undo_stack: Vec<FoliageAsset>,
    /// Redo stack of undone [`FoliageAsset`] snapshots.
    pub redo_stack: Vec<FoliageAsset>,
}

impl FoliageLiveState {
    /// Pushes `before` onto the undo stack and clears the redo stack.
    pub fn push_undo(&mut self, before: FoliageAsset) {
        self.redo_stack.clear();
        if self.undo_stack.len() >= MAX_BRUSH_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(before);
    }
}

/// Active interactive viewport brush mode in the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditorBrushTarget {
    /// Normal entity selection and transform gizmos.
    #[default]
    Off,
    /// Interactive heightfield sculpting / splat-layer painting on a [`Terrain`].
    Terrain,
    /// Interactive vegetation painting / erasing on a [`Foliage`] entity.
    Foliage,
}

/// Editor viewport tool resource coordinating interactive Terrain & Foliage brush sculpting.
#[derive(Resource, Debug, Clone)]
pub struct TerrainBrushTool {
    /// Active brush target (`Off`, `Terrain`, `Foliage`).
    pub target: EditorBrushTarget,
    /// Scene entity GUID targeted by the active brush tool.
    pub target_entity: Option<EntityGuid>,
    /// Current terrain sculpt/paint brush configuration.
    pub terrain_brush: TerrainBrushParams,
    /// Current foliage paint/erase brush configuration.
    pub foliage_brush: FoliageBrushParams,
    /// Automatically resnap linked foliage when sculpting a terrain.
    pub auto_resnap_foliage: bool,
    /// Latest terrain surface hit position in world space (for live brush ring visualization).
    pub hover_hit_world: Option<Vec3>,
    /// Latest terrain surface hit position in terrain-local space (for shader brush projection).
    pub hover_hit_local: Option<Vec3>,
    /// Latest terrain entity currently hovered by the brush ray.
    pub hover_terrain_entity: Option<Entity>,
    /// Whether a continuous mouse drag stroke is currently in progress.
    pub stroke_active: bool,
    /// Monotonic counter incremented per drag dab to seed foliage brush randomness.
    pub stroke_dab_counter: u64,
}

impl Default for TerrainBrushTool {
    fn default() -> Self {
        Self {
            target: EditorBrushTarget::Off,
            target_entity: None,
            terrain_brush: TerrainBrushParams::default(),
            foliage_brush: FoliageBrushParams {
                mode: crate::foliage_asset::FoliageBrushMode::Paint,
                species_index: 0,
                radius: 4.0,
                density: 8,
                erase_all_species: false,
                seed: 1,
                max_total_instances: 32_768,
            },
            auto_resnap_foliage: true,
            hover_hit_world: None,
            hover_hit_local: None,
            hover_terrain_entity: None,
            stroke_active: false,
            stroke_dab_counter: 0,
        }
    }
}

impl TerrainBrushTool {
    /// Returns `true` when an interactive Terrain or Foliage brush is currently armed.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        !matches!(self.target, EditorBrushTarget::Off)
    }

    /// Disarms the viewport brush tool and clears transient hover/drag state (used on PIE enter/scene reset).
    pub fn deactivate(&mut self) {
        self.target = EditorBrushTarget::Off;
        self.hover_hit_world = None;
        self.hover_hit_local = None;
        self.hover_terrain_entity = None;
        self.stroke_active = false;
    }
}
