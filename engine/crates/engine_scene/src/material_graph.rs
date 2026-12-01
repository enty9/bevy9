//! Serializable material DAG and deterministic WESL generation.

use std::{collections::BTreeMap, fmt::Write};

use bevy_ecs::{component::Component, reflect::ReflectComponent};
use bevy_reflect::{prelude::ReflectDefault, Reflect, ReflectDeserialize, ReflectSerialize};
use engine_core::AssetUuid;
use serde::{Deserialize, Serialize};

mod render;
pub(crate) use render::install;

const MAX_NODES: usize = 64;
const MAX_TEXTURES: usize = 4;
const TEXTURE_BINDING: usize = 100;

/// Rendering model selected by the material's output node.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect, Serialize, Deserialize)]
pub enum MaterialDomain {
    /// Opaque forward-lit 3D surface.
    #[default]
    Pbr,
    /// Unlit 2D surface with alpha blending.
    Unlit,
    /// Unlit 2D surface with a 0.5 alpha cutoff.
    Mask,
    /// Modulates the native 2D sprite color, retaining the current atlas frame and tint.
    Sprite,
}

/// Operation computed by a graph node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect, Serialize, Deserialize)]
pub enum MaterialOp {
    /// Scalar literal (`value[0]`).
    Scalar,
    /// Two-component literal (`value.xy`).
    Vector2,
    /// Linear RGBA literal.
    Color,
    /// Mesh UV0.
    Uv,
    /// Bevy global time in seconds.
    Time,
    /// Add two values of the same type, with scalar broadcasting.
    Add,
    /// Multiply two values of the same type, with scalar broadcasting.
    Multiply,
    /// Component-wise sine.
    Sin,
    /// Sample an image by UUID. The optional input overrides UV0.
    Texture,
    /// Extract the first channel of a vector.
    Red,
}

/// A node and its connections, identified by stable IDs within the graph.
#[derive(Debug, Clone, PartialEq, Reflect, Serialize, Deserialize)]
pub struct MaterialNode {
    /// Unique ID local to the graph.
    pub id: u32,
    /// Operation selected for the node.
    pub op: MaterialOp,
    /// Input node IDs in socket order.
    pub inputs: Vec<u32>,
    /// Values for literal nodes.
    pub value: [f32; 4],
    /// Image asset for a texture node.
    pub texture: Option<AssetUuid>,
}

/// Surface output sockets. Disconnected sockets use their shader defaults.
#[derive(Debug, Default, Clone, PartialEq, Reflect, Serialize, Deserialize)]
pub struct MaterialOutputs {
    /// Linear RGBA. Alpha is used by the unlit and mask domains.
    pub base_color: Option<u32>,
    /// Perceptual roughness, clamped to 0–1 (PBR only).
    pub roughness: Option<u32>,
    /// Metallic factor, clamped to 0–1 (PBR only).
    pub metallic: Option<u32>,
    /// Tangent-space normal encoded as RGB in 0–1 (PBR only).
    pub normal: Option<u32>,
    /// Linear emissive RGBA (PBR only).
    pub emissive: Option<u32>,
}

/// Per-entity material graph persisted with scenes and prefabs.
#[derive(Component, Debug, Clone, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
pub struct MaterialGraph {
    /// Output domain.
    pub domain: MaterialDomain,
    /// Editable nodes; order has no impact on the generated shader.
    pub nodes: Vec<MaterialNode>,
    /// Connections to the surface output node.
    pub outputs: MaterialOutputs,
}

impl Default for MaterialGraph {
    fn default() -> Self {
        Self {
            domain: MaterialDomain::Pbr,
            nodes: vec![MaterialNode {
                id: 1,
                op: MaterialOp::Color,
                inputs: vec![],
                value: [0.12, 0.48, 0.8, 1.0],
                texture: None,
            }],
            outputs: MaterialOutputs {
                base_color: Some(1),
                ..Default::default()
            },
        }
    }
}

/// A graph validation error suitable for display in the inspector.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct MaterialGraphError(String);

/// Generated fragment shader and its image bindings in slot order.
#[derive(Debug, PartialEq, Eq)]
pub struct CompiledMaterial {
    /// Standalone WESL module with imports from Bevy.
    pub wesl: String,
    /// Image UUIDs, deduplicated and assigned consecutive slots.
    pub textures: Vec<AssetUuid>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ValueType {
    Scalar,
    Vec2,
    Vec4,
}

impl ValueType {
    fn wesl(self) -> &'static str {
        match self {
            Self::Scalar => "f32",
            Self::Vec2 => "vec2<f32>",
            Self::Vec4 => "vec4<f32>",
        }
    }
}

fn error(message: impl Into<String>) -> MaterialGraphError {
    MaterialGraphError(message.into())
}

impl MaterialGraph {
    /// Validate node types, sockets and cycles, then emit the reachable fragment code.
    pub fn compile(&self) -> Result<CompiledMaterial, MaterialGraphError> {
        if self.nodes.len() > MAX_NODES {
            return Err(error(format!(
                "A graph can contain at most {MAX_NODES} nodes"
            )));
        }
        let mut nodes = BTreeMap::new();
        for node in &self.nodes {
            if nodes.insert(node.id, node).is_some() {
                return Err(error(format!("Duplicate node #{}", node.id)));
            }
            if !node
                .value
                .iter()
                .all(|v| v.is_finite() && v.abs() <= 65_504.0)
            {
                return Err(error(format!(
                    "Node #{}: literal must be finite and within ±65504",
                    node.id
                )));
            }
            if (node.op == MaterialOp::Texture) != node.texture.is_some() {
                return Err(error(format!(
                    "Node #{}: only texture nodes can have an image, and must select one",
                    node.id
                )));
            }
        }

        let mut compiler = Compiler {
            nodes,
            types: BTreeMap::new(),
        };
        let pbr = self.domain == MaterialDomain::Pbr;
        let outputs = &self.outputs;
        let sockets = [
            ("Base Color", outputs.base_color, ValueType::Vec4),
            ("Roughness", outputs.roughness, ValueType::Scalar),
            ("Metallic", outputs.metallic, ValueType::Scalar),
            ("Normal", outputs.normal, ValueType::Vec4),
            ("Emissive", outputs.emissive, ValueType::Vec4),
        ];
        let mut order = Vec::new();
        for (index, (name, id, expected)) in sockets.into_iter().enumerate() {
            if let Some(id) = id {
                if index > 0 && !pbr {
                    return Err(error(format!("{name} output is only available in PBR")));
                }
                let ty = compiler.visit(id, &mut order)?;
                if ty != expected {
                    return Err(error(format!(
                        "{name} output needs {}, but node #{id} produces {}",
                        expected.wesl(),
                        ty.wesl()
                    )));
                }
            }
        }
        // Validate disconnected work as well, but do not emit its code or bind its images.
        let mut unused_order = Vec::new();
        for id in compiler.nodes.keys().copied().collect::<Vec<_>>() {
            compiler.visit(id, &mut unused_order)?;
        }

        let mut textures = Vec::new();
        let mut bindings = String::new();
        let mut body = String::new();
        for id in order {
            let node = compiler.nodes[&id];
            let ty = compiler.ty(id);
            let input = |index: usize| format!("n{}", node.inputs[index]);
            let expr = match node.op {
                MaterialOp::Scalar => format!("{:?}", node.value[0]),
                MaterialOp::Vector2 => {
                    format!("vec2<f32>({:?}, {:?})", node.value[0], node.value[1])
                }
                MaterialOp::Color => {
                    let [r, g, b, a] = node.value;
                    format!("vec4<f32>({r:?}, {g:?}, {b:?}, {a:?})")
                }
                MaterialOp::Uv => "graph_uv".into(),
                MaterialOp::Time => "globals.time".into(),
                MaterialOp::Add | MaterialOp::Multiply => {
                    let operand = |index| {
                        let input = input(index);
                        if compiler.ty(node.inputs[index]) != ty {
                            format!("{}({input})", ty.wesl())
                        } else {
                            input
                        }
                    };
                    let op = if node.op == MaterialOp::Add { '+' } else { '*' };
                    format!("{} {op} {}", operand(0), operand(1))
                }
                MaterialOp::Sin => format!("sin({})", input(0)),
                MaterialOp::Red => format!("{}.x", input(0)),
                MaterialOp::Texture => {
                    let uuid = node.texture.expect("validated texture node");
                    let slot = if let Some(slot) = textures.iter().position(|&id| id == uuid) {
                        slot
                    } else {
                        let slot = textures.len();
                        if slot == MAX_TEXTURES {
                            return Err(error(format!(
                                "A material can sample at most {MAX_TEXTURES} distinct images"
                            )));
                        }
                        textures.push(uuid);
                        let binding = TEXTURE_BINDING + slot * 2;
                        writeln!(bindings, "@group(constants::MATERIAL_BIND_GROUP) @binding({binding}) var graph_texture_{slot}: texture_2d<f32>;").unwrap();
                        writeln!(bindings, "@group(constants::MATERIAL_BIND_GROUP) @binding({}) var graph_sampler_{slot}: sampler;", binding + 1).unwrap();
                        slot
                    };
                    let uv = if node.inputs.is_empty() {
                        "graph_uv".into()
                    } else {
                        input(0)
                    };
                    format!("textureSample(graph_texture_{slot}, graph_sampler_{slot}, {uv})")
                }
            };
            writeln!(body, "    let n{id}: {} = {expr};", ty.wesl()).unwrap();
        }

        let template = if pbr {
            include_str!("material_graph/pbr.wesl")
        } else {
            include_str!("material_graph/unlit.wesl")
        };
        let mut writes = String::new();
        if pbr {
            for (id, field, clamp) in [
                (outputs.base_color, "base_color", false),
                (outputs.roughness, "perceptual_roughness", true),
                (outputs.metallic, "metallic", true),
                (outputs.emissive, "emissive", false),
            ] {
                if let Some(id) = id {
                    let value = if clamp {
                        format!("clamp(n{id}, 0.0, 1.0)")
                    } else {
                        format!("n{id}")
                    };
                    writeln!(writes, "    surface.material.{field} = {value};").unwrap();
                }
            }
            if let Some(id) = outputs.normal {
                writeln!(writes, "    @if(VERTEX_TANGENTS) {{\n        let graph_normal = n{id}.xyz * 2.0 - 1.0;\n        if dot(graph_normal, graph_normal) > 0.000001 {{\n            surface.N = normalize(calculate_tbn_mikktspace(in.world_normal, in.world_tangent) * graph_normal);\n        }}\n    }}").unwrap();
            }
        } else {
            let color = outputs
                .base_color
                .map_or_else(|| "vec4<f32>(1.0)".into(), |id| format!("n{id}"));
            writeln!(writes, "    var color = {color};").unwrap();
            match self.domain {
                MaterialDomain::Mask => {
                    writes.push_str("    if color.a < 0.5 { discard; }\n    color.a = 1.0;\n");
                }
                MaterialDomain::Sprite => {
                    writes.push_str(
                        "    color *= sample_final_color(graph_uv, in.instance_index);\n",
                    );
                }
                _ => {}
            }
        }
        let imports = if self.domain == MaterialDomain::Sprite {
            "import bevy_sprite_render::sprite_mesh::functions::sample_final_color;"
        } else {
            ""
        };
        let wesl = template
            .replace("// GRAPH_IMPORTS", imports)
            .replace("// GRAPH_BINDINGS", &bindings)
            .replace("    // GRAPH_NODES", &body)
            .replace("    // GRAPH_OUTPUTS", &writes);
        Ok(CompiledMaterial { wesl, textures })
    }
}

struct Compiler<'a> {
    nodes: BTreeMap<u32, &'a MaterialNode>,
    // Missing = not visited; None = on the DFS stack; Some = validated.
    types: BTreeMap<u32, Option<ValueType>>,
}

impl Compiler<'_> {
    fn ty(&self, id: u32) -> ValueType {
        self.types[&id].expect("visited node")
    }

    fn visit(&mut self, id: u32, order: &mut Vec<u32>) -> Result<ValueType, MaterialGraphError> {
        use MaterialOp::*;
        use ValueType::{Scalar as Float, Vec2, Vec4};
        if let Some(cached) = self.types.get(&id) {
            return cached.ok_or_else(|| error(format!("Cycle through node #{id}")));
        }
        let node = *self
            .nodes
            .get(&id)
            .ok_or_else(|| error(format!("Missing node #{id}")))?;
        let expected = match node.op {
            Add | Multiply => 2..=2,
            Sin | Red => 1..=1,
            Texture => 0..=1,
            _ => 0..=0,
        };
        if !expected.contains(&node.inputs.len()) {
            return Err(error(format!(
                "Node #{id} ({:?}): expected {expected:?} inputs",
                node.op
            )));
        }
        self.types.insert(id, None);
        let args = node
            .inputs
            .iter()
            .map(|&input| self.visit(input, order))
            .collect::<Result<Vec<_>, _>>()?;
        let ty = match (node.op, args.as_slice()) {
            (Scalar | Time, []) => Float,
            (Vector2 | Uv, []) => Vec2,
            (Color, []) | (Texture, [] | [Vec2]) => Vec4,
            (Sin, [t]) | (Add | Multiply, [Float, t] | [t, Float]) => *t,
            (Add | Multiply, [a, b]) if a == b => *a,
            (Red, [Vec2 | Vec4]) => Float,
            _ => {
                return Err(error(format!(
                    "Node #{id} ({:?}): incompatible input types {args:?}",
                    node.op
                )))
            }
        };
        self.types.insert(id, Some(ty));
        order.push(id);
        Ok(ty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: u32, op: MaterialOp, inputs: &[u32]) -> MaterialNode {
        MaterialNode {
            id,
            op,
            inputs: inputs.into(),
            value: [0.25; 4],
            texture: None,
        }
    }

    #[test]
    fn material_graph_orders_and_types_expressions_and_elides_unused_nodes() {
        let mut graph = MaterialGraph::default();
        let uuid = AssetUuid::new();
        graph.nodes.extend([
            node(7, MaterialOp::Multiply, &[5, 6]),
            node(6, MaterialOp::Sin, &[4]),
            MaterialNode {
                texture: Some(uuid),
                ..node(5, MaterialOp::Texture, &[3])
            },
            node(4, MaterialOp::Time, &[]),
            node(3, MaterialOp::Uv, &[]),
            MaterialNode {
                texture: Some(AssetUuid::new()),
                ..node(9, MaterialOp::Texture, &[])
            },
        ]);
        graph.outputs.base_color = Some(7);
        graph.outputs.emissive = Some(5);
        let compiled = graph.compile().unwrap();
        assert_eq!(compiled.textures, [uuid]);
        assert!(compiled
            .wesl
            .contains("let n7: vec4<f32> = n5 * vec4<f32>(n6);"));
        assert!(compiled.wesl.contains("surface.material.emissive = n5;"));
        assert!(!compiled.wesl.contains("let n9"));
        graph.nodes.reverse();
        assert_eq!(graph.compile().unwrap(), compiled);
        graph.outputs.emissive = None;
        graph.domain = MaterialDomain::Mask;
        assert!(graph
            .compile()
            .unwrap()
            .wesl
            .contains("if color.a < 0.5 { discard; }"));
    }

    #[test]
    fn material_graph_rejects_bad_connections_even_off_the_output_path() {
        let mut graph = MaterialGraph::default();
        graph.nodes.push(node(2, MaterialOp::Sin, &[2]));
        assert!(graph.compile().unwrap_err().to_string().contains("Cycle"));
        graph.nodes[1].inputs = vec![3];
        assert!(graph
            .compile()
            .unwrap_err()
            .to_string()
            .contains("Missing node #3"));
        graph.nodes[1] = node(2, MaterialOp::Scalar, &[]);
        graph.outputs.base_color = Some(2);
        assert!(graph
            .compile()
            .unwrap_err()
            .to_string()
            .contains("Base Color output needs"));
        graph.outputs.base_color = Some(1);
        graph.nodes[1].id = 1;
        assert!(graph
            .compile()
            .unwrap_err()
            .to_string()
            .contains("Duplicate node #1"));
    }
}
