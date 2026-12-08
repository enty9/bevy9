export const TERRAIN_COMPONENT_TYPE = "engine_terrain::components::Terrain";
export const FOLIAGE_COMPONENT_TYPE = "engine_terrain::components::Foliage";

export type TerrainBrushMode =
  | "raise"
  | "lower"
  | "smooth"
  | "flatten"
  | "noise"
  | "paint_layer";

export type BrushFalloff = "smooth" | "linear" | "spherical" | "flat";

export type FoliageBrushMode = "paint" | "erase";

export type EditorBrushTarget = "off" | "terrain" | "foliage";

export interface TerrainBrushParams {
  mode: TerrainBrushMode;
  radius: number;
  strength: number;
  falloff: BrushFalloff;
  layer_index: number;
  target_height: number | null;
  noise_scale: number;
  noise_seed: number;
}

export interface FoliageBrushParams {
  mode: FoliageBrushMode;
  species_index: number;
  radius: number;
  density: number;
  erase_all_species: boolean;
  seed: number;
  max_total_instances: number;
}

export interface TerrainToolStatePayload {
  target: EditorBrushTarget;
  target_entity: string | null;
  terrain_brush: TerrainBrushParams;
  foliage_brush: FoliageBrushParams;
  auto_resnap_foliage: boolean;
  active: boolean;
}

export const TERRAIN_BRUSH_MODES: Array<{ id: TerrainBrushMode; label: string }> = [
  { id: "raise", label: "Raise" },
  { id: "lower", label: "Lower" },
  { id: "smooth", label: "Smooth" },
  { id: "flatten", label: "Flatten" },
  { id: "noise", label: "Noise" },
  { id: "paint_layer", label: "Paint Layer" },
];

/** Formats the active viewport brush banner for terrain or foliage painting. */
export function formatBrushBanner(tool: TerrainToolStatePayload | null): string | null {
  if (!tool || !tool.active || tool.target === "off") {
    return null;
  }
  if (tool.target === "terrain") {
    const modeLabel =
      TERRAIN_BRUSH_MODES.find((m) => m.id === tool.terrain_brush.mode)?.label ??
      tool.terrain_brush.mode;
    const extra =
      tool.terrain_brush.mode === "paint_layer"
        ? ` (Layer ${tool.terrain_brush.layer_index})`
        : "";
    return `Terrain Brush: ${modeLabel}${extra} · r=${tool.terrain_brush.radius.toFixed(1)} · LMB paint · Esc exit`;
  }
  const modeLabel = tool.foliage_brush.mode === "erase" ? "Erase" : "Paint";
  return `Foliage Brush: ${modeLabel} (Species #${tool.foliage_brush.species_index}) · r=${tool.foliage_brush.radius.toFixed(1)} · LMB paint · Esc exit`;
}

/** Shallow structural equality check to avoid redundant React state updates during brush polling. */
export function isSameTerrainToolState(
  a: TerrainToolStatePayload | null,
  b: TerrainToolStatePayload | null,
): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  return (
    a.active === b.active &&
    a.target === b.target &&
    a.target_entity === b.target_entity &&
    a.auto_resnap_foliage === b.auto_resnap_foliage &&
    a.terrain_brush.mode === b.terrain_brush.mode &&
    a.terrain_brush.radius === b.terrain_brush.radius &&
    a.terrain_brush.strength === b.terrain_brush.strength &&
    a.terrain_brush.falloff === b.terrain_brush.falloff &&
    a.terrain_brush.layer_index === b.terrain_brush.layer_index &&
    a.terrain_brush.target_height === b.terrain_brush.target_height &&
    a.terrain_brush.noise_scale === b.terrain_brush.noise_scale &&
    a.terrain_brush.noise_seed === b.terrain_brush.noise_seed &&
    a.foliage_brush.mode === b.foliage_brush.mode &&
    a.foliage_brush.species_index === b.foliage_brush.species_index &&
    a.foliage_brush.radius === b.foliage_brush.radius &&
    a.foliage_brush.density === b.foliage_brush.density &&
    a.foliage_brush.erase_all_species === b.foliage_brush.erase_all_species &&
    a.foliage_brush.seed === b.foliage_brush.seed &&
    a.foliage_brush.max_total_instances === b.foliage_brush.max_total_instances
  );
}
