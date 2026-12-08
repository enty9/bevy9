import {
  FOLIAGE_COMPONENT_TYPE,
  formatBrushBanner,
  isSameTerrainToolState,
  TERRAIN_BRUSH_MODES,
  TERRAIN_COMPONENT_TYPE,
  type BrushFalloff,
  type EditorBrushTarget,
  type FoliageBrushMode,
  type FoliageBrushParams,
  type TerrainBrushMode,
  type TerrainBrushParams,
  type TerrainToolStatePayload,
} from "./terrainFoliageMeta.ts";

export {
  FOLIAGE_COMPONENT_TYPE,
  formatBrushBanner,
  isSameTerrainToolState,
  TERRAIN_BRUSH_MODES,
  TERRAIN_COMPONENT_TYPE,
  type BrushFalloff,
  type EditorBrushTarget,
  type FoliageBrushMode,
  type FoliageBrushParams,
  type TerrainBrushMode,
  type TerrainBrushParams,
  type TerrainToolStatePayload,
};

export interface TerrainLayer {
  name: string;
  albedo_texture: string | null;
  color: [number, number, number, number];
  uv_scale: [number, number];
  roughness: number;
  metallic: number;
}

export interface TerrainInspectResult {
  enabled: boolean;
  loaded: boolean;
  entity_guid: string;
  asset_uuid: string | null;
  rows: number;
  columns: number;
  size: [number, number];
  height_scale: number;
  chunk_cells: number;
  chunk_count: number;
  generate_collider: boolean;
  has_collider: boolean;
  cast_shadows: boolean;
  height_min: number;
  height_max: number;
  layers: TerrainLayer[];
  unsaved_edits: boolean;
  can_undo: boolean;
  can_redo: boolean;
}

export type FoliageMeshKind =
  | "GrassClump"
  | "Bush"
  | "StylizedTree"
  | "Rock"
  | { GltfMesh: { asset: string; mesh_label: string | null } };

export interface FoliageSpecies {
  name: string;
  mesh: FoliageMeshKind;
  albedo_texture: string | null;
  base_color: [number, number, number, number];
  variation_color: [number, number, number, number] | null;
  roughness: number;
  wind_strength: number;
  wind_frequency: number;
  scale_range: [number, number];
  max_slope_degrees: number;
  height_range: [number, number] | null;
  preferred_layer: number | null;
  min_layer_weight: number;
  align_to_normal: number;
  min_spacing: number;
  cull_distance: number;
  cast_shadows: boolean;
}

export interface FoliageInspectResult {
  enabled: boolean;
  loaded: boolean;
  entity_guid: string;
  asset_uuid: string | null;
  terrain_entity: string | null;
  species: FoliageSpecies[];
  species_counts: number[];
  total_instances: number;
  hydrated_instances: number;
  cluster_count: number;
  max_foliage_instances: number;
  unsaved_edits: boolean;
  can_undo: boolean;
  can_redo: boolean;
}

export const BRUSH_FALLOFFS: Array<{ id: BrushFalloff; label: string }> = [
  { id: "smooth", label: "Smooth" },
  { id: "linear", label: "Linear" },
  { id: "spherical", label: "Spherical" },
  { id: "flat", label: "Flat" },
];

export const DEFAULT_TERRAIN_BRUSH: TerrainBrushParams = {
  mode: "raise",
  radius: 4.0,
  strength: 0.45,
  falloff: "smooth",
  layer_index: 0,
  target_height: null,
  noise_scale: 0.25,
  noise_seed: 1337,
};

export const DEFAULT_FOLIAGE_BRUSH: FoliageBrushParams = {
  mode: "paint",
  species_index: 0,
  radius: 4.0,
  density: 8,
  erase_all_species: false,
  seed: 1,
  max_total_instances: 32768,
};

export function createDefaultTerrainLayer(index: number): TerrainLayer {
  const palette: Array<{ name: string; color: [number, number, number, number] }> = [
    { name: "Grass", color: [0.27, 0.49, 0.22, 1.0] },
    { name: "Dirt", color: [0.46, 0.34, 0.22, 1.0] },
    { name: "Rock", color: [0.44, 0.45, 0.48, 1.0] },
    { name: "Snow", color: [0.9, 0.93, 0.96, 1.0] },
  ];
  const preset = palette[index % palette.length]!;
  return {
    name: preset.name,
    albedo_texture: null,
    color: [...preset.color],
    uv_scale: [10.0, 10.0],
    roughness: 0.86,
    metallic: 0.0,
  };
}

export function createDefaultFoliageSpecies(name = "New Vegetation"): FoliageSpecies {
  return {
    name,
    mesh: "GrassClump",
    albedo_texture: null,
    base_color: [0.28, 0.56, 0.22, 1.0],
    variation_color: [0.42, 0.64, 0.24, 1.0],
    roughness: 0.85,
    wind_strength: 0.07,
    wind_frequency: 1.6,
    scale_range: [0.8, 1.3],
    max_slope_degrees: 38.0,
    height_range: null,
    preferred_layer: null,
    min_layer_weight: 0.0,
    align_to_normal: 0.2,
    min_spacing: 0.8,
    cull_distance: 100.0,
    cast_shadows: true,
  };
}

export function rgbaToHex(rgba: [number, number, number, number]): string {
  const byte = (v: number) =>
    Math.round(Math.min(1, Math.max(0, Number.isFinite(v) ? v : 0)) * 255)
      .toString(16)
      .padStart(2, "0");
  return `#${byte(rgba[0])}${byte(rgba[1])}${byte(rgba[2])}`;
}

export function hexToRgba(hex: string, alpha = 1.0): [number, number, number, number] {
  const clean = hex.trim().replace(/^#/, "");
  if (!/^[0-9a-fA-F]{6}$/.test(clean)) {
    return [1, 1, 1, Math.min(1, Math.max(0, alpha))];
  }
  const r = parseInt(clean.slice(0, 2), 16) / 255;
  const g = parseInt(clean.slice(2, 4), 16) / 255;
  const b = parseInt(clean.slice(4, 6), 16) / 255;
  return [
    Number(r.toFixed(4)),
    Number(g.toFixed(4)),
    Number(b.toFixed(4)),
    Math.min(1, Math.max(0, alpha)),
  ];
}

export function foliageMeshKindTag(mesh: FoliageMeshKind): "GrassClump" | "Bush" | "StylizedTree" | "Rock" | "GltfMesh" {
  return typeof mesh === "string" ? mesh : "GltfMesh";
}

export function clampTerrainBrush(
  brush: TerrainBrushParams,
  layerCount: number,
): TerrainBrushParams {
  const maxLayer = Math.max(0, Math.min(3, layerCount - 1));
  const isBlendMode =
    brush.mode === "paint_layer" || brush.mode === "smooth" || brush.mode === "flatten";
  const maxStrength = isBlendMode ? 1.0 : 20.0;
  return {
    ...brush,
    radius: Math.min(256, Math.max(0.25, Number.isFinite(brush.radius) ? brush.radius : 4.0)),
    strength: Math.min(
      maxStrength,
      Math.max(0.01, Number.isFinite(brush.strength) ? brush.strength : 0.45),
    ),
    layer_index: Math.max(0, Math.min(maxLayer, Math.round(brush.layer_index))),
    noise_scale: Math.min(10, Math.max(0.01, Number.isFinite(brush.noise_scale) ? brush.noise_scale : 0.25)),
    noise_seed: Math.max(0, Math.round(Number.isFinite(brush.noise_seed) ? brush.noise_seed : 1337)),
  };
}

export function validateFoliageSpeciesDraft(species: FoliageSpecies[]): string | null {
  for (let i = 0; i < species.length; i += 1) {
    const sp = species[i]!;
    if (typeof sp.mesh === "object" && "GltfMesh" in sp.mesh) {
      if (!sp.mesh.GltfMesh.asset || !sp.mesh.GltfMesh.asset.trim()) {
        return `Species #${i} ("${sp.name}") uses Custom glTF Mesh — select a .glb/.gltf asset before applying.`;
      }
    }
  }
  return null;
}
