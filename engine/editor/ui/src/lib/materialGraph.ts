export const MATERIAL_GRAPH = "engine_scene::material_graph::MaterialGraph";
export const MESH_PRIMITIVE_2D = "engine_scene::components::MeshPrimitive2d";
export const MESH_PRIMITIVE_3D = "engine_scene::components::MeshPrimitive3d";
export const SPRITE_DESC = "engine_scene::components::SpriteDesc";

export const materialOps = {
  Color: [], Scalar: [], Vector2: [], Uv: [], Time: [],
  Texture: ["UV (optional)"], Add: ["A", "B"], Multiply: ["A", "B"],
  Sin: ["Value"], Red: ["Vector"],
} as const;

export type MaterialOp = keyof typeof materialOps;
export type MaterialDomain = "Pbr" | "Unlit" | "Mask" | "Sprite";
export type OutputName = "base_color" | "roughness" | "metallic" | "normal" | "emissive";

export interface MaterialNode {
  id: number;
  op: MaterialOp;
  inputs: number[];
  value: [number, number, number, number];
  texture: string | null;
}

export interface MaterialGraph {
  domain: MaterialDomain;
  nodes: MaterialNode[];
  outputs: Record<OutputName, number | null>;
}

export function defaultMaterialGraph(domain: MaterialDomain): MaterialGraph {
  return {
    domain,
    nodes: [{ id: 1, op: "Color", inputs: [], value: [0.12, 0.48, 0.8, 1], texture: null }],
    outputs: { base_color: 1, roughness: null, metallic: null, normal: null, emissive: null },
  };
}
