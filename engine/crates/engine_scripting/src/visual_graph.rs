//! Visual scripting node graph validation, Rhai transpilation, RON persistence, and line-to-node mapping.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

pub use engine_protocol::{
    VisualDiagnostic, VisualDiagnosticSeverity, VisualEdge, VisualLiteral, VisualNode,
    VisualNodeKind, VisualScriptGraph, VisualVarType, VisualVariable, VISUAL_SCRIPT_GRAPH_VERSION,
};
use rhai::Engine;
use ron::ser::PrettyConfig;

use crate::{
    backend::{ScriptBackend, ScriptError},
    diagnostics::{parse_error_details, ScriptDiagnostic, ScriptDiagnosticSeverity},
    rhai_backend::RhaiBackend,
};

const MAX_EMITTED_EXEC_STEPS: usize = 10_000;

/// Reserved Rhai keywords and built-in script handles that graph variables must not shadow.
const RESERVED_IDENTIFIERS: &[&str] = &[
    // Rhai keywords
    "as", "break", "catch", "const", "continue", "do", "else", "export", "false", "fn", "for",
    "if", "import", "in", "is", "let", "loop", "null", "private", "return", "switch", "this",
    "throw", "true", "try", "until", "while",
    // Built-in engine scope handles & hook parameters
    "transform", "entity", "input", "physics", "audio", "animation", "world", "events", "props",
    "dt", "other", "name",
];

/// Supported operator identifiers for [`VisualNodeKind::BinaryOp`].
const BINARY_OPS: &[(&str, &str)] = &[
    ("add", "+"),
    ("sub", "-"),
    ("mul", "*"),
    ("div", "/"),
    ("eq", "=="),
    ("ne", "!="),
    ("lt", "<"),
    ("le", "<="),
    ("gt", ">"),
    ("ge", ">="),
    ("and", "&&"),
    ("or", "||"),
];

/// Result of validating and transpiling a [`VisualScriptGraph`] to Rhai.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledVisualScript {
    /// `true` when graph validation and Rhai AST compilation succeeded with zero error diagnostics.
    pub ok: bool,
    /// Generated `.rhai` source code containing `// @node:<id>` annotations.
    pub rhai_source: String,
    /// Mapping from 1-based line numbers in `rhai_source` to originating [`VisualNode::id`].
    pub line_to_node: BTreeMap<usize, String>,
    /// Validation and compiler diagnostics.
    pub diagnostics: Vec<VisualDiagnostic>,
}

/// Pin category separating execution control flow wires from typed data wires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PinKind {
    Exec,
    Data,
}

/// Static pin signature for a [`VisualNodeKind`].
#[derive(Debug, Clone, Copy)]
struct NodePins {
    exec_in: &'static [&'static str],
    exec_out: &'static [&'static str],
    data_in: &'static [&'static str],
    data_out: &'static [&'static str],
}

impl NodePins {
    fn input_kind(self, pin: &str) -> Option<PinKind> {
        if self.exec_in.contains(&pin) {
            Some(PinKind::Exec)
        } else if self.data_in.contains(&pin) {
            Some(PinKind::Data)
        } else {
            None
        }
    }

    fn output_kind(self, pin: &str) -> Option<PinKind> {
        if self.exec_out.contains(&pin) {
            Some(PinKind::Exec)
        } else if self.data_out.contains(&pin) {
            Some(PinKind::Data)
        } else {
            None
        }
    }
}

/// Canonical event lifecycle kind for duplicate-event validation and deterministic ordering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum EventKind {
    Start,
    Update,
    FixedUpdate,
    Collision,
    TriggerEnter,
    TriggerExit,
    AnimationEvent,
}

impl EventKind {
    const fn from_node_kind(kind: &VisualNodeKind) -> Option<Self> {
        match kind {
            VisualNodeKind::OnStart => Some(Self::Start),
            VisualNodeKind::OnUpdate => Some(Self::Update),
            VisualNodeKind::OnFixedUpdate => Some(Self::FixedUpdate),
            VisualNodeKind::OnCollision => Some(Self::Collision),
            VisualNodeKind::OnTriggerEnter => Some(Self::TriggerEnter),
            VisualNodeKind::OnTriggerExit => Some(Self::TriggerExit),
            VisualNodeKind::OnAnimationEvent => Some(Self::AnimationEvent),
            _ => None,
        }
    }

    const fn signature(self) -> &'static str {
        match self {
            Self::Start => "fn on_start()",
            Self::Update => "fn on_update(dt)",
            Self::FixedUpdate => "fn on_fixed_update(dt)",
            Self::Collision => "fn on_collision(other)",
            Self::TriggerEnter => "fn on_trigger_enter(other)",
            Self::TriggerExit => "fn on_trigger_exit(other)",
            Self::AnimationEvent => "fn on_animation_event(name)",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Start => "on_start",
            Self::Update => "on_update",
            Self::FixedUpdate => "on_fixed_update",
            Self::Collision => "on_collision",
            Self::TriggerEnter => "on_trigger_enter",
            Self::TriggerExit => "on_trigger_exit",
            Self::AnimationEvent => "on_animation_event",
        }
    }
}

const fn pins_for_kind(kind: &VisualNodeKind) -> NodePins {
    match kind {
        VisualNodeKind::OnStart => NodePins {
            exec_in: &[],
            exec_out: &["exec"],
            data_in: &[],
            data_out: &[],
        },
        VisualNodeKind::OnUpdate | VisualNodeKind::OnFixedUpdate => NodePins {
            exec_in: &[],
            exec_out: &["exec"],
            data_in: &[],
            data_out: &["dt"],
        },
        VisualNodeKind::OnCollision
        | VisualNodeKind::OnTriggerEnter
        | VisualNodeKind::OnTriggerExit => NodePins {
            exec_in: &[],
            exec_out: &["exec"],
            data_in: &[],
            data_out: &["other"],
        },
        VisualNodeKind::OnAnimationEvent => NodePins {
            exec_in: &[],
            exec_out: &["exec"],
            data_in: &[],
            data_out: &["name"],
        },
        VisualNodeKind::Branch => NodePins {
            exec_in: &["exec"],
            exec_out: &["then", "else", "next"],
            data_in: &["condition"],
            data_out: &[],
        },
        VisualNodeKind::ForRange { .. } => NodePins {
            exec_in: &["exec"],
            exec_out: &["body", "completed"],
            data_in: &["start", "end"],
            data_out: &["index"],
        },
        VisualNodeKind::While => NodePins {
            exec_in: &["exec"],
            exec_out: &["body", "completed"],
            data_in: &["condition"],
            data_out: &[],
        },
        VisualNodeKind::Sequence => NodePins {
            exec_in: &["exec"],
            exec_out: &["then_0", "then_1", "then_2"],
            data_in: &[],
            data_out: &[],
        },
        VisualNodeKind::GetVar { .. }
        | VisualNodeKind::GetProp { .. }
        | VisualNodeKind::Literal { .. }
        | VisualNodeKind::GetField { .. }
        | VisualNodeKind::InputPressed { .. }
        | VisualNodeKind::InputJustPressed { .. }
        | VisualNodeKind::InputAxis1D { .. } => NodePins {
            exec_in: &[],
            exec_out: &[],
            data_in: &[],
            data_out: &["value"],
        },
        VisualNodeKind::SetVar { .. } | VisualNodeKind::SetField { .. } => NodePins {
            exec_in: &["exec"],
            exec_out: &["exec"],
            data_in: &["value"],
            data_out: &[],
        },
        VisualNodeKind::BinaryOp { .. } => NodePins {
            exec_in: &[],
            exec_out: &[],
            data_in: &["a", "b"],
            data_out: &["value"],
        },
        VisualNodeKind::Not { .. } => NodePins {
            exec_in: &[],
            exec_out: &[],
            data_in: &["value"],
            data_out: &["value"],
        },
        VisualNodeKind::MakeVec2 { .. } => NodePins {
            exec_in: &[],
            exec_out: &[],
            data_in: &["x", "y"],
            data_out: &["value"],
        },
        VisualNodeKind::MakeVec3 { .. } => NodePins {
            exec_in: &[],
            exec_out: &[],
            data_in: &["x", "y", "z"],
            data_out: &["value"],
        },
        VisualNodeKind::BreakVec3 => NodePins {
            exec_in: &[],
            exec_out: &[],
            data_in: &["vec"],
            data_out: &["x", "y", "z"],
        },
        VisualNodeKind::Translate { .. } => NodePins {
            exec_in: &["exec"],
            exec_out: &["exec"],
            data_in: &["delta", "x", "y", "z"],
            data_out: &[],
        },
        VisualNodeKind::SetPosition { .. } => NodePins {
            exec_in: &["exec"],
            exec_out: &["exec"],
            data_in: &["pos", "x", "y", "z"],
            data_out: &[],
        },
        VisualNodeKind::RotateY { .. } => NodePins {
            exec_in: &["exec"],
            exec_out: &["exec"],
            data_in: &["radians"],
            data_out: &[],
        },
        VisualNodeKind::InputAxis2D { .. } => NodePins {
            exec_in: &[],
            exec_out: &[],
            data_in: &[],
            data_out: &["x", "y", "vec"],
        },
        VisualNodeKind::ApplyImpulse2D { .. } | VisualNodeKind::MoveCharacter2D { .. } => {
            NodePins {
                exec_in: &["exec"],
                exec_out: &["exec"],
                data_in: &["x", "y"],
                data_out: &[],
            }
        }
        VisualNodeKind::ApplyImpulse3D { .. }
        | VisualNodeKind::MoveCharacter3D { .. }
        | VisualNodeKind::SpawnPrefab { .. } => NodePins {
            exec_in: &["exec"],
            exec_out: &["exec"],
            data_in: &["x", "y", "z"],
            data_out: &[],
        },
        VisualNodeKind::Raycast3D { .. } => NodePins {
            exec_in: &[],
            exec_out: &[],
            data_in: &[
                "origin",
                "direction",
                "ox",
                "oy",
                "oz",
                "dx",
                "dy",
                "dz",
                "max_distance",
            ],
            data_out: &["hit", "distance"],
        },
        VisualNodeKind::PlayAudio { .. } => NodePins {
            exec_in: &["exec"],
            exec_out: &["exec"],
            data_in: &["clip"],
            data_out: &[],
        },
        VisualNodeKind::PlayEmitter => NodePins {
            exec_in: &["exec"],
            exec_out: &["exec"],
            data_in: &[],
            data_out: &[],
        },
        VisualNodeKind::PlaySpriteAnimation { .. } | VisualNodeKind::PlayModelAnimation { .. } => {
            NodePins {
                exec_in: &["exec"],
                exec_out: &["exec"],
                data_in: &["state"],
                data_out: &[],
            }
        }
        VisualNodeKind::EmitEvent { .. } => NodePins {
            exec_in: &["exec"],
            exec_out: &["exec"],
            data_in: &["payload"],
            data_out: &[],
        },
        VisualNodeKind::DespawnSelf => NodePins {
            exec_in: &["exec"],
            exec_out: &[],
            data_in: &[],
            data_out: &[],
        },
        VisualNodeKind::Log { .. } => NodePins {
            exec_in: &["exec"],
            exec_out: &["exec"],
            data_in: &["message"],
            data_out: &[],
        },
    }
}

/// Checks whether `name` is a valid non-reserved Rhai identifier for graph variables.
#[must_use]
pub fn is_valid_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return false;
    }
    if name.starts_with("__vscript_") {
        return false;
    }
    !RESERVED_IDENTIFIERS.contains(&name)
}

pub(crate) fn is_valid_node_id(id: &str) -> bool {
    !id.is_empty()
        && !id
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | ';'))
}

fn literal_is_finite(lit: &VisualLiteral) -> bool {
    match lit {
        VisualLiteral::Bool(_) | VisualLiteral::Int(_) | VisualLiteral::String(_) => true,
        VisualLiteral::Float(v) => v.is_finite(),
        VisualLiteral::Vec2([x, y]) => x.is_finite() && y.is_finite(),
        VisualLiteral::Vec3([x, y, z]) => x.is_finite() && y.is_finite() && z.is_finite(),
    }
}

fn diag_error(node_id: Option<String>, message: impl Into<String>) -> VisualDiagnostic {
    VisualDiagnostic {
        node_id,
        line: None,
        column: None,
        severity: VisualDiagnosticSeverity::Error,
        message: message.into(),
        entity_name: None,
        script_path: None,
    }
}

/// Parses trailing `// @node:<id>` comments from a compiled `.rhai` source string into a
/// 1-based line-number -> `node_id` map.
#[must_use]
pub fn parse_node_map_from_rhai(source: &str) -> BTreeMap<usize, String> {
    const MARKER: &str = "// @node:";
    let mut map = BTreeMap::new();
    for (idx, line) in source.lines().enumerate() {
        if let Some(pos) = line.rfind(MARKER) {
            let candidate = line[pos + MARKER.len()..].trim();
            if is_valid_node_id(candidate) {
                map.insert(idx + 1, candidate.to_owned());
            }
        }
    }
    map
}

/// Converts a runtime or compile [`ScriptDiagnostic`] into a [`VisualDiagnostic`].
#[must_use]
pub fn script_diagnostic_to_visual(diag: &ScriptDiagnostic) -> VisualDiagnostic {
    VisualDiagnostic {
        node_id: diag.node_id.clone(),
        line: diag.line,
        column: diag.column,
        severity: match diag.severity {
            ScriptDiagnosticSeverity::Error => VisualDiagnosticSeverity::Error,
            ScriptDiagnosticSeverity::Warning => VisualDiagnosticSeverity::Warning,
        },
        message: diag.message.clone(),
        entity_name: diag.entity_name.clone(),
        script_path: Some(diag.file.clone()),
    }
}

/// Serializes `graph` into human-readable RON suitable for `.vscript.ron` companion files.
pub fn serialize_graph_ron(graph: &VisualScriptGraph) -> Result<String, String> {
    ron::ser::to_string_pretty(graph, PrettyConfig::default())
        .map_err(|err| format!("failed to serialize visual graph to RON: {err}"))
}

/// Deserializes a [`VisualScriptGraph`] from a `.vscript.ron` RON string.
pub fn deserialize_graph_ron(raw: &str) -> Result<VisualScriptGraph, String> {
    ron::de::from_str::<VisualScriptGraph>(raw)
        .map_err(|err| format!("failed to parse visual graph RON: {err}"))
}

/// Validates a [`VisualScriptGraph`] before code generation, returning all discovered
/// structural, identifier, type, pin, and cycle diagnostics.
#[must_use]
pub fn validate_visual_graph(graph: &VisualScriptGraph) -> Vec<VisualDiagnostic> {
    let mut diagnostics = Vec::new();

    if graph.version != VISUAL_SCRIPT_GRAPH_VERSION {
        diagnostics.push(diag_error(
            None,
            format!(
                "unsupported visual script version {} (expected {VISUAL_SCRIPT_GRAPH_VERSION})",
                graph.version
            ),
        ));
    }

    // 1. Validate declared variables.
    let mut declared_vars: HashMap<&str, VisualVarType> = HashMap::new();
    for var in &graph.variables {
        if !is_valid_identifier(&var.name) {
            diagnostics.push(diag_error(
                None,
                format!(
                    "variable '{}' is not a valid non-reserved Rhai identifier",
                    var.name
                ),
            ));
            continue;
        }
        if declared_vars.insert(var.name.as_str(), var.var_type).is_some() {
            diagnostics.push(diag_error(
                None,
                format!("duplicate variable declaration '{}'", var.name),
            ));
        }
        if var.initial.var_type() != var.var_type {
            diagnostics.push(diag_error(
                None,
                format!(
                    "variable '{}' expects {:?} initializer, found {:?}",
                    var.name,
                    var.var_type,
                    var.initial.var_type()
                ),
            ));
        }
        if !literal_is_finite(&var.initial) {
            diagnostics.push(diag_error(
                None,
                format!("variable '{}' has a non-finite floating-point value", var.name),
            ));
        }
    }

    // 2. Index nodes and check duplicate IDs + duplicate events.
    let mut nodes_by_id: HashMap<&str, &VisualNode> = HashMap::new();
    let mut seen_events: HashMap<EventKind, &str> = HashMap::new();

    for node in &graph.nodes {
        if !is_valid_node_id(&node.id) {
            diagnostics.push(diag_error(
                (!node.id.is_empty()).then(|| node.id.clone()),
                format!("node ID '{}' is invalid (must be non-empty without whitespace or quotes)", node.id),
            ));
            continue;
        }
        if nodes_by_id.insert(node.id.as_str(), node).is_some() {
            diagnostics.push(diag_error(
                Some(node.id.clone()),
                format!("duplicate node ID '{}'", node.id),
            ));
            continue;
        }
        if let Some(ev) = EventKind::from_node_kind(&node.kind)
            && let Some(first_id) = seen_events.insert(ev, node.id.as_str())
        {
            diagnostics.push(diag_error(
                Some(node.id.clone()),
                format!(
                    "duplicate event handler '{}' (already defined by node '{first_id}')",
                    ev.label()
                ),
            ));
        }
    }

    // 3. Validate edges, pin names, pin categories, fan-in/fan-out rules, and collect adjacency.
    let mut exec_out_seen: HashMap<(&str, &str), &str> = HashMap::new();
    let mut data_in_seen: HashMap<(&str, &str), &str> = HashMap::new();
    let mut exec_adj: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut data_deps: HashMap<&str, Vec<&str>> = HashMap::new();

    for edge in &graph.edges {
        let from_node = nodes_by_id.get(edge.from_node.as_str()).copied();
        let to_node = nodes_by_id.get(edge.to_node.as_str()).copied();

        let (Some(src), Some(dst)) = (from_node, to_node) else {
            if from_node.is_none() {
                diagnostics.push(diag_error(
                    to_node.map(|n| n.id.clone()),
                    format!(
                        "edge '{}' references unknown source node '{}'",
                        edge.id, edge.from_node
                    ),
                ));
            }
            if to_node.is_none() {
                diagnostics.push(diag_error(
                    from_node.map(|n| n.id.clone()),
                    format!(
                        "edge '{}' references unknown target node '{}'",
                        edge.id, edge.to_node
                    ),
                ));
            }
            continue;
        };

        if src.id == dst.id {
            diagnostics.push(diag_error(
                Some(src.id.clone()),
                format!("self-loop edge '{}' on node '{}'", edge.id, src.id),
            ));
            continue;
        }

        let src_pins = pins_for_kind(&src.kind);
        let dst_pins = pins_for_kind(&dst.kind);

        let Some(src_kind) = src_pins.output_kind(&edge.from_pin) else {
            diagnostics.push(diag_error(
                Some(src.id.clone()),
                format!(
                    "edge '{}' references unknown output pin '{}' on node '{}'",
                    edge.id, edge.from_pin, src.id
                ),
            ));
            continue;
        };
        let Some(dst_kind) = dst_pins.input_kind(&edge.to_pin) else {
            diagnostics.push(diag_error(
                Some(dst.id.clone()),
                format!(
                    "edge '{}' references unknown input pin '{}' on node '{}'",
                    edge.id, edge.to_pin, dst.id
                ),
            ));
            continue;
        };

        if src_kind != dst_kind {
            diagnostics.push(diag_error(
                Some(dst.id.clone()),
                format!(
                    "edge '{}' cannot connect {:?} pin '{}.{}' to {:?} pin '{}.{}'",
                    edge.id, src_kind, src.id, edge.from_pin, dst_kind, dst.id, edge.to_pin
                ),
            ));
            continue;
        }

        match src_kind {
            PinKind::Exec => {
                if let Some(prev) =
                    exec_out_seen.insert((src.id.as_str(), edge.from_pin.as_str()), edge.id.as_str())
                {
                    diagnostics.push(diag_error(
                        Some(src.id.clone()),
                        format!(
                            "exec output '{}.{}' already connected by edge '{prev}' (duplicate edge '{}')",
                            src.id, edge.from_pin, edge.id
                        ),
                    ));
                } else {
                    exec_adj
                        .entry(src.id.as_str())
                        .or_default()
                        .push(dst.id.as_str());
                }
            }
            PinKind::Data => {
                if let Some(prev) =
                    data_in_seen.insert((dst.id.as_str(), edge.to_pin.as_str()), edge.id.as_str())
                {
                    diagnostics.push(diag_error(
                        Some(dst.id.clone()),
                        format!(
                            "data input '{}.{}' already connected by edge '{prev}' (duplicate edge '{}')",
                            dst.id, edge.to_pin, edge.id
                        ),
                    ));
                } else {
                    data_deps
                        .entry(dst.id.as_str())
                        .or_default()
                        .push(src.id.as_str());
                }
            }
        }
    }

    // 4. Validate node-level fields (accounting for wired optional inputs).
    for node in &graph.nodes {
        if !nodes_by_id.contains_key(node.id.as_str()) {
            continue;
        }
        let has_data_in = |pin: &str| data_in_seen.contains_key(&(node.id.as_str(), pin));
        validate_node_fields(node, &declared_vars, has_data_in, &mut diagnostics);
    }

    // 5. Detect exec cycles and data cycles with 3-color DFS.
    detect_cycles(&graph.nodes, &exec_adj, "execution", &mut diagnostics);
    detect_cycles(&graph.nodes, &data_deps, "data", &mut diagnostics);

    diagnostics
}

fn validate_node_fields(
    node: &VisualNode,
    declared_vars: &HashMap<&str, VisualVarType>,
    has_data_in: impl Fn(&str) -> bool,
    diagnostics: &mut Vec<VisualDiagnostic>,
) {
    let nid = || Some(node.id.clone());
    match &node.kind {
        VisualNodeKind::GetVar { name } => {
            if !is_valid_identifier(name) {
                diagnostics.push(diag_error(
                    nid(),
                    format!("GetVar node '{}' has invalid variable identifier '{name}'", node.id),
                ));
            } else if !declared_vars.contains_key(name.as_str()) {
                diagnostics.push(diag_error(
                    nid(),
                    format!("GetVar node '{}' references undeclared variable '{name}'", node.id),
                ));
            }
        }
        VisualNodeKind::SetVar { name, value } => {
            if !is_valid_identifier(name) {
                diagnostics.push(diag_error(
                    nid(),
                    format!("SetVar node '{}' has invalid variable identifier '{name}'", node.id),
                ));
            } else if !declared_vars.contains_key(name.as_str()) {
                diagnostics.push(diag_error(
                    nid(),
                    format!("SetVar node '{}' references undeclared variable '{name}'", node.id),
                ));
            }
            if !literal_is_finite(value) {
                diagnostics.push(diag_error(
                    nid(),
                    format!("SetVar node '{}' has a non-finite default literal", node.id),
                ));
            }
        }
        VisualNodeKind::GetProp {
            name,
            default_value,
        } => {
            if name.trim().is_empty() {
                diagnostics.push(diag_error(
                    nid(),
                    format!("GetProp node '{}' requires a non-empty property name", node.id),
                ));
            }
            if !literal_is_finite(default_value) {
                diagnostics.push(diag_error(
                    nid(),
                    format!("GetProp node '{}' has a non-finite default value", node.id),
                ));
            }
        }
        VisualNodeKind::Literal { value } => {
            if !literal_is_finite(value) {
                diagnostics.push(diag_error(
                    nid(),
                    format!("Literal node '{}' has a non-finite floating-point value", node.id),
                ));
            }
        }
        VisualNodeKind::BinaryOp { op, a, b } => {
            if binary_op_symbol(op).is_none() {
                diagnostics.push(diag_error(
                    nid(),
                    format!("BinaryOp node '{}' has unsupported operator '{op}'", node.id),
                ));
            }
            if !literal_is_finite(a) || !literal_is_finite(b) {
                diagnostics.push(diag_error(
                    nid(),
                    format!("BinaryOp node '{}' has a non-finite operand literal", node.id),
                ));
            }
        }
        VisualNodeKind::MakeVec2 { x, y }
        | VisualNodeKind::ApplyImpulse2D { x, y }
        | VisualNodeKind::MoveCharacter2D { x, y } => {
            if !x.is_finite() || !y.is_finite() {
                diagnostics.push(diag_error(
                    nid(),
                    format!("node '{}' contains non-finite vector components", node.id),
                ));
            }
        }
        VisualNodeKind::MakeVec3 { x, y, z }
        | VisualNodeKind::Translate { x, y, z }
        | VisualNodeKind::SetPosition { x, y, z }
        | VisualNodeKind::ApplyImpulse3D { x, y, z }
        | VisualNodeKind::MoveCharacter3D { x, y, z } => {
            if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                diagnostics.push(diag_error(
                    nid(),
                    format!("node '{}' contains non-finite vector components", node.id),
                ));
            }
        }
        VisualNodeKind::RotateY { radians } => {
            if !radians.is_finite() {
                diagnostics.push(diag_error(
                    nid(),
                    format!("RotateY node '{}' has non-finite radians", node.id),
                ));
            }
        }
        VisualNodeKind::GetField { component, field } => {
            if component.trim().is_empty() || field.trim().is_empty() {
                diagnostics.push(diag_error(
                    nid(),
                    format!(
                        "GetField node '{}' requires non-empty component and field names",
                        node.id
                    ),
                ));
            }
        }
        VisualNodeKind::SetField {
            component,
            field,
            value,
        } => {
            if component.trim().is_empty() || field.trim().is_empty() {
                diagnostics.push(diag_error(
                    nid(),
                    format!(
                        "SetField node '{}' requires non-empty component and field names",
                        node.id
                    ),
                ));
            }
            if !literal_is_finite(value) {
                diagnostics.push(diag_error(
                    nid(),
                    format!("SetField node '{}' has a non-finite default value", node.id),
                ));
            }
        }
        VisualNodeKind::InputPressed { action }
        | VisualNodeKind::InputJustPressed { action }
        | VisualNodeKind::InputAxis1D { action }
        | VisualNodeKind::InputAxis2D { action } => {
            if action.trim().is_empty() {
                diagnostics.push(diag_error(
                    nid(),
                    format!("input node '{}' requires a non-empty action name", node.id),
                ));
            }
        }
        VisualNodeKind::Raycast3D {
            ox,
            oy,
            oz,
            dx,
            dy,
            dz,
            max_distance,
        } => {
            if ![ox, oy, oz, dx, dy, dz, max_distance]
                .into_iter()
                .all(|v| v.is_finite())
            {
                diagnostics.push(diag_error(
                    nid(),
                    format!("Raycast3D node '{}' contains non-finite parameters", node.id),
                ));
            }
        }
        VisualNodeKind::PlayAudio { clip } => {
            if clip.trim().is_empty() && !has_data_in("clip") {
                diagnostics.push(diag_error(
                    nid(),
                    format!(
                        "PlayAudio node '{}' requires a clip path/UUID or wired 'clip' input",
                        node.id
                    ),
                ));
            }
        }
        VisualNodeKind::PlaySpriteAnimation { state }
        | VisualNodeKind::PlayModelAnimation { state } => {
            if state.trim().is_empty() && !has_data_in("state") {
                diagnostics.push(diag_error(
                    nid(),
                    format!(
                        "animation node '{}' requires a state name or wired 'state' input",
                        node.id
                    ),
                ));
            }
        }
        VisualNodeKind::EmitEvent { name, .. } => {
            if name.trim().is_empty() {
                diagnostics.push(diag_error(
                    nid(),
                    format!("EmitEvent node '{}' requires a non-empty event name", node.id),
                ));
            }
        }
        VisualNodeKind::SpawnPrefab { path, x, y, z } => {
            if path.trim().is_empty() {
                diagnostics.push(diag_error(
                    nid(),
                    format!("SpawnPrefab node '{}' requires a non-empty prefab path", node.id),
                ));
            }
            if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                diagnostics.push(diag_error(
                    nid(),
                    format!("SpawnPrefab node '{}' has non-finite position coordinates", node.id),
                ));
            }
        }
        VisualNodeKind::OnStart
        | VisualNodeKind::OnUpdate
        | VisualNodeKind::OnFixedUpdate
        | VisualNodeKind::OnCollision
        | VisualNodeKind::OnTriggerEnter
        | VisualNodeKind::OnTriggerExit
        | VisualNodeKind::OnAnimationEvent
        | VisualNodeKind::Branch
        | VisualNodeKind::ForRange { .. }
        | VisualNodeKind::While
        | VisualNodeKind::Sequence
        | VisualNodeKind::Not { .. }
        | VisualNodeKind::BreakVec3
        | VisualNodeKind::PlayEmitter
        | VisualNodeKind::DespawnSelf
        | VisualNodeKind::Log { .. } => {}
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VisitColor {
    Visiting,
    Visited,
}

fn detect_cycles(
    nodes: &[VisualNode],
    adj: &HashMap<&str, Vec<&str>>,
    label: &str,
    diagnostics: &mut Vec<VisualDiagnostic>,
) {
    let mut colors: HashMap<&str, VisitColor> = HashMap::new();
    let mut reported: HashSet<&str> = HashSet::new();

    for node in nodes {
        let id = node.id.as_str();
        if colors.contains_key(id) {
            continue;
        }
        dfs_cycle(id, adj, &mut colors, &mut reported, label, diagnostics);
    }
}

fn dfs_cycle<'a>(
    node: &'a str,
    adj: &HashMap<&'a str, Vec<&'a str>>,
    colors: &mut HashMap<&'a str, VisitColor>,
    reported: &mut HashSet<&'a str>,
    label: &str,
    diagnostics: &mut Vec<VisualDiagnostic>,
) {
    colors.insert(node, VisitColor::Visiting);
    if let Some(neighbors) = adj.get(node) {
        for &next in neighbors {
            match colors.get(next).copied() {
                Some(VisitColor::Visiting) => {
                    if reported.insert(next) {
                        diagnostics.push(diag_error(
                            Some(next.to_owned()),
                            format!("{label} cycle detected involving node '{next}'"),
                        ));
                    }
                }
                Some(VisitColor::Visited) => {}
                None => dfs_cycle(next, adj, colors, reported, label, diagnostics),
            }
        }
    }
    colors.insert(node, VisitColor::Visited);
}

fn binary_op_symbol(op: &str) -> Option<&'static str> {
    BINARY_OPS
        .iter()
        .find_map(|&(name, sym)| (name == op).then_some(sym))
}

fn format_f64_rhai(v: f64) -> String {
    let mut s = format!("{v}");
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        s.push_str(".0");
    }
    s
}

fn format_f32_rhai(v: f32) -> String {
    format_f64_rhai(f64::from(v))
}

fn format_rhai_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn format_literal_rhai(lit: &VisualLiteral) -> String {
    match lit {
        VisualLiteral::Bool(b) => {
            if *b {
                "true".to_owned()
            } else {
                "false".to_owned()
            }
        }
        VisualLiteral::Int(i) => i.to_string(),
        VisualLiteral::Float(f) => format_f64_rhai(*f),
        VisualLiteral::String(s) => format_rhai_string(s),
        VisualLiteral::Vec2([x, y]) => {
            format!("vec2({}, {})", format_f32_rhai(*x), format_f32_rhai(*y))
        }
        VisualLiteral::Vec3([x, y, z]) => format!(
            "vec3({}, {}, {})",
            format_f32_rhai(*x),
            format_f32_rhai(*y),
            format_f32_rhai(*z)
        ),
    }
}

/// Validates and compiles `graph` into Rhai source using the default sandboxed [`RhaiBackend`].
#[must_use]
pub fn compile_visual_graph(graph: &VisualScriptGraph) -> CompiledVisualScript {
    let backend = RhaiBackend::default();
    compile_visual_graph_with_engine(graph, backend.engine())
}

/// Validates and compiles `graph` into Rhai source and checks the generated AST with `engine`.
#[must_use]
pub fn compile_visual_graph_with_engine(
    graph: &VisualScriptGraph,
    engine: &Engine,
) -> CompiledVisualScript {
    compile_visual_graph_inner(graph, |source, line_to_node| {
        engine.compile(source).map(|_| ()).map_err(|parse_err| {
            let (line, column, message) = parse_error_details(&parse_err);
            let node_id = line.and_then(|l| line_to_node.get(&(l as usize)).cloned());
            VisualDiagnostic {
                node_id,
                line,
                column,
                severity: VisualDiagnosticSeverity::Error,
                message: format!("generated Rhai syntax error: {message}"),
                entity_name: None,
                script_path: None,
            }
        })
    })
}

/// Validates and compiles `graph` into Rhai source and checks the generated AST using `backend`.
#[must_use]
pub fn compile_visual_graph_with_backend(
    graph: &VisualScriptGraph,
    backend: &dyn ScriptBackend,
) -> CompiledVisualScript {
    compile_visual_graph_inner(graph, |source, line_to_node| {
        backend
            .check_syntax("<visual_script>", source)
            .map_err(|err| match err {
                ScriptError::Compile {
                    line,
                    column,
                    node_id,
                    message,
                    ..
                } => VisualDiagnostic {
                    node_id: node_id
                        .or_else(|| line.and_then(|l| line_to_node.get(&(l as usize)).cloned())),
                    line,
                    column,
                    severity: VisualDiagnosticSeverity::Error,
                    message: format!("generated Rhai syntax error: {message}"),
                    entity_name: None,
                    script_path: None,
                },
                other => diag_error(None, other.to_string()),
            })
    })
}

fn compile_visual_graph_inner(
    graph: &VisualScriptGraph,
    check_ast: impl FnOnce(&str, &BTreeMap<usize, String>) -> Result<(), VisualDiagnostic>,
) -> CompiledVisualScript {
    let mut diagnostics = validate_visual_graph(graph);
    if diagnostics
        .iter()
        .any(|d| d.severity == VisualDiagnosticSeverity::Error)
    {
        return CompiledVisualScript {
            ok: false,
            rhai_source: String::new(),
            line_to_node: BTreeMap::new(),
            diagnostics,
        };
    }

    let mut emitter = Emitter::new(graph);
    emitter.emit_graph();
    diagnostics.extend(emitter.diagnostics);

    let rhai_source = emitter.output;
    let line_to_node = parse_node_map_from_rhai(&rhai_source);

    if diagnostics
        .iter()
        .any(|d| d.severity == VisualDiagnosticSeverity::Error)
    {
        return CompiledVisualScript {
            ok: false,
            rhai_source,
            line_to_node,
            diagnostics,
        };
    }

    if let Err(diag) = check_ast(&rhai_source, &line_to_node) {
        diagnostics.push(diag);
        return CompiledVisualScript {
            ok: false,
            rhai_source,
            line_to_node,
            diagnostics,
        };
    }

    CompiledVisualScript {
        ok: true,
        rhai_source,
        line_to_node,
        diagnostics,
    }
}

struct Emitter<'a> {
    graph: &'a VisualScriptGraph,
    nodes: HashMap<&'a str, &'a VisualNode>,
    exec_next: HashMap<(&'a str, &'a str), &'a str>,
    data_in: HashMap<(&'a str, &'a str), (&'a str, &'a str)>,
    output: String,
    diagnostics: Vec<VisualDiagnostic>,
    temp_counter: usize,
    exec_steps: usize,
    current_event_node: Option<&'a str>,
    active_loops: HashMap<&'a str, String>,
}

impl<'a> Emitter<'a> {
    fn new(graph: &'a VisualScriptGraph) -> Self {
        let mut nodes = HashMap::new();
        for node in &graph.nodes {
            nodes.insert(node.id.as_str(), node);
        }
        let mut exec_next = HashMap::new();
        let mut data_in = HashMap::new();
        for edge in &graph.edges {
            let Some(src) = nodes.get(edge.from_node.as_str()).copied() else {
                continue;
            };
            let pins = pins_for_kind(&src.kind);
            match pins.output_kind(&edge.from_pin) {
                Some(PinKind::Exec) => {
                    exec_next.insert(
                        (edge.from_node.as_str(), edge.from_pin.as_str()),
                        edge.to_node.as_str(),
                    );
                }
                Some(PinKind::Data) => {
                    data_in.insert(
                        (edge.to_node.as_str(), edge.to_pin.as_str()),
                        (edge.from_node.as_str(), edge.from_pin.as_str()),
                    );
                }
                None => {}
            }
        }
        Self {
            graph,
            nodes,
            exec_next,
            data_in,
            output: String::new(),
            diagnostics: Vec::new(),
            temp_counter: 0,
            exec_steps: 0,
            current_event_node: None,
            active_loops: HashMap::new(),
        }
    }

    fn next_temp(&mut self, prefix: &str) -> String {
        self.temp_counter += 1;
        format!("__vscript_{prefix}_{}", self.temp_counter)
    }

    fn push_line(&mut self, indent: usize, content: &str, node_id: Option<&str>) {
        for _ in 0..indent {
            self.output.push_str("    ");
        }
        self.output.push_str(content);
        if let Some(id) = node_id {
            self.output.push_str(" // @node:");
            self.output.push_str(id);
        }
        self.output.push('\n');
    }

    fn emit_graph(&mut self) {
        self.output
            .push_str("// Generated by Bevy9 Visual Script Editor\n");

        if !self.graph.variables.is_empty() {
            for var in &self.graph.variables {
                let init = format_literal_rhai(&var.initial);
                let _ = writeln!(self.output, "let {} = {init};", var.name);
            }
            self.output.push('\n');
        }

        let mut events: Vec<(EventKind, &'a VisualNode)> = self
            .graph
            .nodes
            .iter()
            .filter_map(|node| EventKind::from_node_kind(&node.kind).map(|ev| (ev, node)))
            .collect();
        events.sort_by_key(|(ev, _)| *ev);

        for (idx, (ev, node)) in events.into_iter().enumerate() {
            if idx > 0 {
                self.output.push('\n');
            }
            self.current_event_node = Some(node.id.as_str());
            self.active_loops.clear();
            let header = format!("{} {{", ev.signature());
            self.push_line(0, &header, Some(node.id.as_str()));
            if let Some(&first_exec) = self.exec_next.get(&(node.id.as_str(), "exec")) {
                self.emit_exec_chain(first_exec, 1);
            }
            self.push_line(0, "}", None);
            self.current_event_node = None;
        }
    }

    fn emit_exec_chain(&mut self, start_node_id: &'a str, indent: usize) {
        let mut current = Some(start_node_id);
        while let Some(node_id) = current {
            self.exec_steps += 1;
            if self.exec_steps > MAX_EMITTED_EXEC_STEPS {
                self.diagnostics.push(diag_error(
                    Some(node_id.to_owned()),
                    "visual graph exceeds maximum emitted execution step limit",
                ));
                return;
            }
            let Some(node) = self.nodes.get(node_id).copied() else {
                return;
            };
            current = self.emit_exec_node(node, indent);
        }
    }

    fn emit_exec_node(&mut self, node: &'a VisualNode, indent: usize) -> Option<&'a str> {
        let id = node.id.as_str();
        let mut memo = HashMap::new();

        match &node.kind {
            VisualNodeKind::Branch => {
                let cond = self.eval_data_pin(id, "condition", "false", indent, &mut memo);
                self.push_line(indent, &format!("if ({cond}) {{"), Some(id));
                if let Some(&then_node) = self.exec_next.get(&(id, "then")) {
                    self.emit_exec_chain(then_node, indent + 1);
                }
                if let Some(&else_node) = self.exec_next.get(&(id, "else")) {
                    self.push_line(indent, "} else {", Some(id));
                    self.emit_exec_chain(else_node, indent + 1);
                }
                self.push_line(indent, "}", None);
                self.exec_next.get(&(id, "next")).copied()
            }
            VisualNodeKind::ForRange { start, end } => {
                let start_default = start.to_string();
                let end_default = end.to_string();
                let start_expr = self.eval_data_pin(id, "start", &start_default, indent, &mut memo);
                let end_expr = self.eval_data_pin(id, "end", &end_default, indent, &mut memo);
                let idx_var = self.next_temp("idx");
                self.push_line(
                    indent,
                    &format!("for {idx_var} in ({start_expr})..({end_expr}) {{"),
                    Some(id),
                );
                self.active_loops.insert(id, idx_var);
                if let Some(&body_node) = self.exec_next.get(&(id, "body")) {
                    self.emit_exec_chain(body_node, indent + 1);
                }
                self.active_loops.remove(id);
                self.push_line(indent, "}", None);
                self.exec_next.get(&(id, "completed")).copied()
            }
            VisualNodeKind::While => {
                self.push_line(indent, "loop {", Some(id));
                let mut cond_memo = HashMap::new();
                let cond = self.eval_data_pin(id, "condition", "false", indent + 1, &mut cond_memo);
                self.push_line(
                    indent + 1,
                    &format!("if !({cond}) {{ break; }}"),
                    Some(id),
                );
                if let Some(&body_node) = self.exec_next.get(&(id, "body")) {
                    self.emit_exec_chain(body_node, indent + 1);
                }
                self.push_line(indent, "}", None);
                self.exec_next.get(&(id, "completed")).copied()
            }
            VisualNodeKind::Sequence => {
                self.push_line(indent, "// sequence", Some(id));
                for pin in ["then_0", "then_1", "then_2"] {
                    if let Some(&branch) = self.exec_next.get(&(id, pin)) {
                        self.emit_exec_chain(branch, indent);
                    }
                }
                None
            }
            VisualNodeKind::SetVar { name, value } => {
                let default_expr = format_literal_rhai(value);
                let val_expr = self.eval_data_pin(id, "value", &default_expr, indent, &mut memo);
                self.push_line(indent, &format!("{name} = {val_expr};"), Some(id));
                self.exec_next.get(&(id, "exec")).copied()
            }
            VisualNodeKind::Translate { x, y, z } => {
                if self.data_in.contains_key(&(id, "delta")) {
                    let delta =
                        self.eval_data_pin(id, "delta", "vec3(0.0, 0.0, 0.0)", indent, &mut memo);
                    self.push_line(indent, &format!("transform.translate({delta});"), Some(id));
                } else {
                    let (dx, dy, dz) = (format_f32_rhai(*x), format_f32_rhai(*y), format_f32_rhai(*z));
                    let vx = self.eval_data_pin(id, "x", &dx, indent, &mut memo);
                    let vy = self.eval_data_pin(id, "y", &dy, indent, &mut memo);
                    let vz = self.eval_data_pin(id, "z", &dz, indent, &mut memo);
                    self.push_line(
                        indent,
                        &format!("transform.translate({vx}, {vy}, {vz});"),
                        Some(id),
                    );
                }
                self.exec_next.get(&(id, "exec")).copied()
            }
            VisualNodeKind::SetPosition { x, y, z } => {
                if self.data_in.contains_key(&(id, "pos")) {
                    let pos =
                        self.eval_data_pin(id, "pos", "vec3(0.0, 0.0, 0.0)", indent, &mut memo);
                    self.push_line(
                        indent,
                        &format!("transform.set_translation({pos});"),
                        Some(id),
                    );
                } else {
                    let (px, py, pz) = (format_f32_rhai(*x), format_f32_rhai(*y), format_f32_rhai(*z));
                    let vx = self.eval_data_pin(id, "x", &px, indent, &mut memo);
                    let vy = self.eval_data_pin(id, "y", &py, indent, &mut memo);
                    let vz = self.eval_data_pin(id, "z", &pz, indent, &mut memo);
                    self.push_line(
                        indent,
                        &format!("transform.set_translation({vx}, {vy}, {vz});"),
                        Some(id),
                    );
                }
                self.exec_next.get(&(id, "exec")).copied()
            }
            VisualNodeKind::RotateY { radians } => {
                let default_rad = format_f32_rhai(*radians);
                let rad = self.eval_data_pin(id, "radians", &default_rad, indent, &mut memo);
                self.push_line(indent, &format!("transform.rotate_y({rad});"), Some(id));
                self.exec_next.get(&(id, "exec")).copied()
            }
            VisualNodeKind::SetField {
                component,
                field,
                value,
            } => {
                let default_expr = format_literal_rhai(value);
                let val_expr = self.eval_data_pin(id, "value", &default_expr, indent, &mut memo);
                let comp = format_rhai_string(component);
                let fld = format_rhai_string(field);
                self.push_line(
                    indent,
                    &format!("entity.set_field({comp}, {fld}, {val_expr});"),
                    Some(id),
                );
                self.exec_next.get(&(id, "exec")).copied()
            }
            VisualNodeKind::ApplyImpulse2D { x, y } => {
                let (dx, dy) = (format_f32_rhai(*x), format_f32_rhai(*y));
                let vx = self.eval_data_pin(id, "x", &dx, indent, &mut memo);
                let vy = self.eval_data_pin(id, "y", &dy, indent, &mut memo);
                self.push_line(
                    indent,
                    &format!("physics.apply_impulse_2d({vx}, {vy});"),
                    Some(id),
                );
                self.exec_next.get(&(id, "exec")).copied()
            }
            VisualNodeKind::ApplyImpulse3D { x, y, z } => {
                let (dx, dy, dz) = (format_f32_rhai(*x), format_f32_rhai(*y), format_f32_rhai(*z));
                let vx = self.eval_data_pin(id, "x", &dx, indent, &mut memo);
                let vy = self.eval_data_pin(id, "y", &dy, indent, &mut memo);
                let vz = self.eval_data_pin(id, "z", &dz, indent, &mut memo);
                self.push_line(
                    indent,
                    &format!("physics.apply_impulse_3d({vx}, {vy}, {vz});"),
                    Some(id),
                );
                self.exec_next.get(&(id, "exec")).copied()
            }
            VisualNodeKind::MoveCharacter2D { x, y } => {
                let (dx, dy) = (format_f32_rhai(*x), format_f32_rhai(*y));
                let vx = self.eval_data_pin(id, "x", &dx, indent, &mut memo);
                let vy = self.eval_data_pin(id, "y", &dy, indent, &mut memo);
                self.push_line(
                    indent,
                    &format!("physics.move_character_2d({vx}, {vy});"),
                    Some(id),
                );
                self.exec_next.get(&(id, "exec")).copied()
            }
            VisualNodeKind::MoveCharacter3D { x, y, z } => {
                let (dx, dy, dz) = (format_f32_rhai(*x), format_f32_rhai(*y), format_f32_rhai(*z));
                let vx = self.eval_data_pin(id, "x", &dx, indent, &mut memo);
                let vy = self.eval_data_pin(id, "y", &dy, indent, &mut memo);
                let vz = self.eval_data_pin(id, "z", &dz, indent, &mut memo);
                self.push_line(
                    indent,
                    &format!("physics.move_character_3d({vx}, {vy}, {vz});"),
                    Some(id),
                );
                self.exec_next.get(&(id, "exec")).copied()
            }
            VisualNodeKind::PlayAudio { clip } => {
                let default_clip = format_rhai_string(clip);
                let clip_expr = self.eval_data_pin(id, "clip", &default_clip, indent, &mut memo);
                self.push_line(indent, &format!("audio.play({clip_expr});"), Some(id));
                self.exec_next.get(&(id, "exec")).copied()
            }
            VisualNodeKind::PlayEmitter => {
                self.push_line(indent, "audio.play_emitter();", Some(id));
                self.exec_next.get(&(id, "exec")).copied()
            }
            VisualNodeKind::PlaySpriteAnimation { state } => {
                let default_state = format_rhai_string(state);
                let state_expr =
                    self.eval_data_pin(id, "state", &default_state, indent, &mut memo);
                self.push_line(
                    indent,
                    &format!("animation.play_sprite({state_expr});"),
                    Some(id),
                );
                self.exec_next.get(&(id, "exec")).copied()
            }
            VisualNodeKind::PlayModelAnimation { state } => {
                let default_state = format_rhai_string(state);
                let state_expr =
                    self.eval_data_pin(id, "state", &default_state, indent, &mut memo);
                self.push_line(
                    indent,
                    &format!("animation.play_model({state_expr});"),
                    Some(id),
                );
                self.exec_next.get(&(id, "exec")).copied()
            }
            VisualNodeKind::EmitEvent { name, payload } => {
                let ev_name = format_rhai_string(name);
                let default_payload = format_rhai_string(payload);
                let payload_expr =
                    self.eval_data_pin(id, "payload", &default_payload, indent, &mut memo);
                self.push_line(
                    indent,
                    &format!("events.emit({ev_name}, {payload_expr});"),
                    Some(id),
                );
                self.exec_next.get(&(id, "exec")).copied()
            }
            VisualNodeKind::SpawnPrefab { path, x, y, z } => {
                let path_str = format_rhai_string(path);
                let (px, py, pz) = (format_f32_rhai(*x), format_f32_rhai(*y), format_f32_rhai(*z));
                let vx = self.eval_data_pin(id, "x", &px, indent, &mut memo);
                let vy = self.eval_data_pin(id, "y", &py, indent, &mut memo);
                let vz = self.eval_data_pin(id, "z", &pz, indent, &mut memo);
                self.push_line(
                    indent,
                    &format!("world.spawn_prefab({path_str}, {vx}, {vy}, {vz});"),
                    Some(id),
                );
                self.exec_next.get(&(id, "exec")).copied()
            }
            VisualNodeKind::DespawnSelf => {
                self.push_line(indent, "world.despawn_self();", Some(id));
                None
            }
            VisualNodeKind::Log { message } => {
                let default_msg = format_rhai_string(message);
                let msg_expr = self.eval_data_pin(id, "message", &default_msg, indent, &mut memo);
                self.push_line(indent, &format!("events.log({msg_expr});"), Some(id));
                self.exec_next.get(&(id, "exec")).copied()
            }
            // Non-exec nodes cannot be reached by valid exec edges after validation.
            _ => None,
        }
    }

    fn eval_data_pin(
        &mut self,
        consumer_id: &'a str,
        pin: &str,
        fallback: &str,
        indent: usize,
        memo: &mut HashMap<&'a str, String>,
    ) -> String {
        let Some(&(src_id, src_pin)) = self.data_in.get(&(consumer_id, pin)) else {
            return fallback.to_owned();
        };
        self.eval_data_output(consumer_id, src_id, src_pin, indent, memo)
    }

    fn eval_data_output(
        &mut self,
        consumer_id: &'a str,
        src_id: &'a str,
        src_pin: &'a str,
        indent: usize,
        memo: &mut HashMap<&'a str, String>,
    ) -> String {
        let Some(src_node) = self.nodes.get(src_id).copied() else {
            return "()".to_owned();
        };

        // Event parameters and loop indices are bound in lexical scope rather than recomputed.
        match &src_node.kind {
            VisualNodeKind::OnUpdate | VisualNodeKind::OnFixedUpdate => {
                if self.current_event_node != Some(src_id) {
                    self.diagnostics.push(diag_error(
                        Some(consumer_id.to_owned()),
                        format!(
                            "node '{consumer_id}' reads '{src_pin}' from event node '{src_id}' outside its event handler"
                        ),
                    ));
                    return "0.0".to_owned();
                }
                return "dt".to_owned();
            }
            VisualNodeKind::OnCollision
            | VisualNodeKind::OnTriggerEnter
            | VisualNodeKind::OnTriggerExit => {
                if self.current_event_node != Some(src_id) {
                    self.diagnostics.push(diag_error(
                        Some(consumer_id.to_owned()),
                        format!(
                            "node '{consumer_id}' reads '{src_pin}' from event node '{src_id}' outside its event handler"
                        ),
                    ));
                    return "#{}".to_owned();
                }
                return "other".to_owned();
            }
            VisualNodeKind::OnAnimationEvent => {
                if self.current_event_node != Some(src_id) {
                    self.diagnostics.push(diag_error(
                        Some(consumer_id.to_owned()),
                        format!(
                            "node '{consumer_id}' reads '{src_pin}' from event node '{src_id}' outside its event handler"
                        ),
                    ));
                    return "\"\"".to_owned();
                }
                return "name".to_owned();
            }
            VisualNodeKind::ForRange { .. } => {
                if let Some(loop_var) = self.active_loops.get(src_id) {
                    return loop_var.clone();
                }
                self.diagnostics.push(diag_error(
                    Some(consumer_id.to_owned()),
                    format!(
                        "node '{consumer_id}' reads 'index' from ForRange node '{src_id}' outside its 'body' flow"
                    ),
                ));
                return "0".to_owned();
            }
            _ => {}
        }

        let base_var = if let Some(existing) = memo.get(src_id) {
            existing.clone()
        } else {
            let expr = self.build_pure_node_expr(src_node, indent, memo);
            let tmp = self.next_temp("v");
            self.push_line(indent, &format!("let {tmp} = {expr};"), Some(src_id));
            memo.insert(src_id, tmp.clone());
            tmp
        };

        match (&src_node.kind, src_pin) {
            (VisualNodeKind::BreakVec3, "x") => format!("{base_var}.x"),
            (VisualNodeKind::BreakVec3, "y") => format!("{base_var}.y"),
            (VisualNodeKind::BreakVec3, "z") => format!("{base_var}.z"),
            (VisualNodeKind::InputAxis2D { .. }, "x") => format!("{base_var}.x"),
            (VisualNodeKind::InputAxis2D { .. }, "y") => format!("{base_var}.y"),
            (VisualNodeKind::InputAxis2D { .. }, "vec") => base_var,
            (VisualNodeKind::Raycast3D { .. }, "hit") => format!("({base_var} != ())"),
            (VisualNodeKind::Raycast3D { .. }, "distance") => {
                format!("(if {base_var} != () {{ {base_var}.distance }} else {{ 0.0 }})")
            }
            _ => base_var,
        }
    }

    fn build_pure_node_expr(
        &mut self,
        node: &'a VisualNode,
        indent: usize,
        memo: &mut HashMap<&'a str, String>,
    ) -> String {
        let id = node.id.as_str();
        match &node.kind {
            VisualNodeKind::GetVar { name } => name.clone(),
            VisualNodeKind::GetProp {
                name,
                default_value,
            } => {
                let key = format_rhai_string(name);
                let fallback = format_literal_rhai(default_value);
                format!("if ({key} in props) {{ props[{key}] }} else {{ {fallback} }}")
            }
            VisualNodeKind::Literal { value } => format_literal_rhai(value),
            VisualNodeKind::BinaryOp { op, a, b } => {
                let sym = binary_op_symbol(op).unwrap_or("+");
                let def_a = format_literal_rhai(a);
                let def_b = format_literal_rhai(b);
                let lhs = self.eval_data_pin(id, "a", &def_a, indent, memo);
                let rhs = self.eval_data_pin(id, "b", &def_b, indent, memo);
                format!("({lhs} {sym} {rhs})")
            }
            VisualNodeKind::Not { value } => {
                let def = if *value { "true" } else { "false" };
                let inner = self.eval_data_pin(id, "value", def, indent, memo);
                format!("!({inner})")
            }
            VisualNodeKind::MakeVec2 { x, y } => {
                let (dx, dy) = (format_f32_rhai(*x), format_f32_rhai(*y));
                let vx = self.eval_data_pin(id, "x", &dx, indent, memo);
                let vy = self.eval_data_pin(id, "y", &dy, indent, memo);
                format!("vec2({vx}, {vy})")
            }
            VisualNodeKind::MakeVec3 { x, y, z } => {
                let (dx, dy, dz) = (format_f32_rhai(*x), format_f32_rhai(*y), format_f32_rhai(*z));
                let vx = self.eval_data_pin(id, "x", &dx, indent, memo);
                let vy = self.eval_data_pin(id, "y", &dy, indent, memo);
                let vz = self.eval_data_pin(id, "z", &dz, indent, memo);
                format!("vec3({vx}, {vy}, {vz})")
            }
            VisualNodeKind::BreakVec3 => {
                self.eval_data_pin(id, "vec", "vec3(0.0, 0.0, 0.0)", indent, memo)
            }
            VisualNodeKind::GetField { component, field } => {
                let comp = format_rhai_string(component);
                let fld = format_rhai_string(field);
                format!("entity.get_field({comp}, {fld})")
            }
            VisualNodeKind::InputPressed { action } => {
                let act = format_rhai_string(action);
                format!("input.action_pressed({act})")
            }
            VisualNodeKind::InputJustPressed { action } => {
                let act = format_rhai_string(action);
                format!("input.action_just_pressed({act})")
            }
            VisualNodeKind::InputAxis1D { action } => {
                let act = format_rhai_string(action);
                format!("input.axis_1d({act})")
            }
            VisualNodeKind::InputAxis2D { action } => {
                let act = format_rhai_string(action);
                format!("input.axis_2d({act})")
            }
            VisualNodeKind::Raycast3D {
                ox,
                oy,
                oz,
                dx,
                dy,
                dz,
                max_distance,
            } => {
                let md_def = format_f32_rhai(*max_distance);
                let md = self.eval_data_pin(id, "max_distance", &md_def, indent, memo);
                if self.data_in.contains_key(&(id, "origin"))
                    || self.data_in.contains_key(&(id, "direction"))
                {
                    let orig_def = format!(
                        "vec3({}, {}, {})",
                        format_f32_rhai(*ox),
                        format_f32_rhai(*oy),
                        format_f32_rhai(*oz)
                    );
                    let dir_def = format!(
                        "vec3({}, {}, {})",
                        format_f32_rhai(*dx),
                        format_f32_rhai(*dy),
                        format_f32_rhai(*dz)
                    );
                    let origin = self.eval_data_pin(id, "origin", &orig_def, indent, memo);
                    let direction = self.eval_data_pin(id, "direction", &dir_def, indent, memo);
                    format!("physics.raycast_3d({origin}, {direction}, {md})")
                } else {
                    let (sox, soy, soz) =
                        (format_f32_rhai(*ox), format_f32_rhai(*oy), format_f32_rhai(*oz));
                    let (sdx, sdy, sdz) =
                        (format_f32_rhai(*dx), format_f32_rhai(*dy), format_f32_rhai(*dz));
                    let vox = self.eval_data_pin(id, "ox", &sox, indent, memo);
                    let voy = self.eval_data_pin(id, "oy", &soy, indent, memo);
                    let voz = self.eval_data_pin(id, "oz", &soz, indent, memo);
                    let vdx = self.eval_data_pin(id, "dx", &sdx, indent, memo);
                    let vdy = self.eval_data_pin(id, "dy", &sdy, indent, memo);
                    let vdz = self.eval_data_pin(id, "dz", &sdz, indent, memo);
                    format!("physics.raycast_3d({vox}, {voy}, {voz}, {vdx}, {vdy}, {vdz}, {md})")
                }
            }
            _ => "()".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, kind: VisualNodeKind) -> VisualNode {
        VisualNode {
            id: id.to_owned(),
            x: 0.0,
            y: 0.0,
            kind,
        }
    }

    fn edge(id: &str, from_node: &str, from_pin: &str, to_node: &str, to_pin: &str) -> VisualEdge {
        VisualEdge {
            id: id.to_owned(),
            from_node: from_node.to_owned(),
            from_pin: from_pin.to_owned(),
            to_node: to_node.to_owned(),
            to_pin: to_pin.to_owned(),
        }
    }

    #[test]
    fn ron_and_json_roundtrip_all_node_kinds_and_literals() {
        let graph = VisualScriptGraph {
            version: VISUAL_SCRIPT_GRAPH_VERSION,
            variables: vec![
                VisualVariable {
                    name: "v_bool".into(),
                    var_type: VisualVarType::Bool,
                    initial: VisualLiteral::Bool(true),
                },
                VisualVariable {
                    name: "v_int".into(),
                    var_type: VisualVarType::Int,
                    initial: VisualLiteral::Int(-7),
                },
                VisualVariable {
                    name: "v_float".into(),
                    var_type: VisualVarType::Float,
                    initial: VisualLiteral::Float(2.5),
                },
                VisualVariable {
                    name: "v_str".into(),
                    var_type: VisualVarType::String,
                    initial: VisualLiteral::String("hello \"world\"".into()),
                },
                VisualVariable {
                    name: "v_vec2".into(),
                    var_type: VisualVarType::Vec2,
                    initial: VisualLiteral::Vec2([1.0, -2.0]),
                },
                VisualVariable {
                    name: "v_vec3".into(),
                    var_type: VisualVarType::Vec3,
                    initial: VisualLiteral::Vec3([1.0, 2.0, 3.0]),
                },
            ],
            nodes: vec![
                node("n1", VisualNodeKind::OnStart),
                node("n2", VisualNodeKind::OnUpdate),
                node("n3", VisualNodeKind::OnFixedUpdate),
                node("n4", VisualNodeKind::OnCollision),
                node("n5", VisualNodeKind::OnTriggerEnter),
                node("n6", VisualNodeKind::OnTriggerExit),
                node("n7", VisualNodeKind::OnAnimationEvent),
                node("n8", VisualNodeKind::Branch),
                node("n9", VisualNodeKind::ForRange { start: 0, end: 3 }),
                node("n10", VisualNodeKind::While),
                node("n11", VisualNodeKind::Sequence),
                node("n12", VisualNodeKind::GetVar { name: "v_int".into() }),
                node(
                    "n13",
                    VisualNodeKind::SetVar {
                        name: "v_int".into(),
                        value: VisualLiteral::Int(4),
                    },
                ),
                node(
                    "n14",
                    VisualNodeKind::GetProp {
                        name: "speed".into(),
                        default_value: VisualLiteral::Float(1.0),
                    },
                ),
                node(
                    "n15",
                    VisualNodeKind::Literal {
                        value: VisualLiteral::Vec3([1.0, 0.0, 0.0]),
                    },
                ),
                node(
                    "n16",
                    VisualNodeKind::BinaryOp {
                        op: "mul".into(),
                        a: VisualLiteral::Float(2.0),
                        b: VisualLiteral::Float(3.0),
                    },
                ),
                node("n17", VisualNodeKind::Not { value: false }),
                node("n18", VisualNodeKind::MakeVec2 { x: 1.0, y: 2.0 }),
                node(
                    "n19",
                    VisualNodeKind::MakeVec3 {
                        x: 1.0,
                        y: 2.0,
                        z: 3.0,
                    },
                ),
                node("n20", VisualNodeKind::BreakVec3),
                node(
                    "n21",
                    VisualNodeKind::Translate {
                        x: 1.0,
                        y: 0.0,
                        z: 0.0,
                    },
                ),
                node(
                    "n22",
                    VisualNodeKind::SetPosition {
                        x: 0.0,
                        y: 1.0,
                        z: 0.0,
                    },
                ),
                node("n23", VisualNodeKind::RotateY { radians: 0.5 }),
                node(
                    "n24",
                    VisualNodeKind::GetField {
                        component: "Transform".into(),
                        field: "translation.x".into(),
                    },
                ),
                node(
                    "n25",
                    VisualNodeKind::SetField {
                        component: "Transform".into(),
                        field: "translation.x".into(),
                        value: VisualLiteral::Float(5.0),
                    },
                ),
                node(
                    "n26",
                    VisualNodeKind::InputPressed {
                        action: "jump".into(),
                    },
                ),
                node(
                    "n27",
                    VisualNodeKind::InputJustPressed {
                        action: "jump".into(),
                    },
                ),
                node(
                    "n28",
                    VisualNodeKind::InputAxis1D {
                        action: "move_x".into(),
                    },
                ),
                node(
                    "n29",
                    VisualNodeKind::InputAxis2D {
                        action: "move".into(),
                    },
                ),
                node("n30", VisualNodeKind::ApplyImpulse2D { x: 1.0, y: 2.0 }),
                node(
                    "n31",
                    VisualNodeKind::ApplyImpulse3D {
                        x: 1.0,
                        y: 2.0,
                        z: 3.0,
                    },
                ),
                node("n32", VisualNodeKind::MoveCharacter2D { x: 1.0, y: 0.0 }),
                node(
                    "n33",
                    VisualNodeKind::MoveCharacter3D {
                        x: 1.0,
                        y: 0.0,
                        z: 0.0,
                    },
                ),
                node(
                    "n34",
                    VisualNodeKind::Raycast3D {
                        ox: 0.0,
                        oy: 1.0,
                        oz: 0.0,
                        dx: 0.0,
                        dy: -1.0,
                        dz: 0.0,
                        max_distance: 5.0,
                    },
                ),
                node(
                    "n35",
                    VisualNodeKind::PlayAudio {
                        clip: "audio/hit.wav".into(),
                    },
                ),
                node("n36", VisualNodeKind::PlayEmitter),
                node(
                    "n37",
                    VisualNodeKind::PlaySpriteAnimation {
                        state: "run".into(),
                    },
                ),
                node(
                    "n38",
                    VisualNodeKind::PlayModelAnimation {
                        state: "Walk".into(),
                    },
                ),
                node(
                    "n39",
                    VisualNodeKind::EmitEvent {
                        name: "ping".into(),
                        payload: "ok".into(),
                    },
                ),
                node(
                    "n40",
                    VisualNodeKind::SpawnPrefab {
                        path: "prefabs/box.prefab.ron".into(),
                        x: 1.0,
                        y: 2.0,
                        z: 3.0,
                    },
                ),
                node("n41", VisualNodeKind::DespawnSelf),
                node(
                    "n42",
                    VisualNodeKind::Log {
                        message: "done".into(),
                    },
                ),
            ],
            edges: vec![edge("e1", "n1", "exec", "n42", "exec")],
        };

        let ron_text = serialize_graph_ron(&graph).expect("serialize to RON");
        let from_ron = deserialize_graph_ron(&ron_text).expect("deserialize from RON");
        assert_eq!(from_ron, graph);

        let json_text = serde_json::to_string(&graph).expect("serialize to JSON");
        let from_json: VisualScriptGraph =
            serde_json::from_str(&json_text).expect("deserialize from JSON");
        assert_eq!(from_json, graph);
    }

    #[test]
    fn validates_cycles_duplicates_and_missing_refs() {
        // Exec cycle
        let exec_cycle = VisualScriptGraph {
            version: 1,
            variables: vec![],
            nodes: vec![
                node("n_start", VisualNodeKind::OnStart),
                node(
                    "n_a",
                    VisualNodeKind::Log {
                        message: "a".into(),
                    },
                ),
                node(
                    "n_b",
                    VisualNodeKind::Log {
                        message: "b".into(),
                    },
                ),
            ],
            edges: vec![
                edge("e1", "n_start", "exec", "n_a", "exec"),
                edge("e2", "n_a", "exec", "n_b", "exec"),
                edge("e3", "n_b", "exec", "n_a", "exec"),
            ],
        };
        let diags = validate_visual_graph(&exec_cycle);
        assert!(
            diags
                .iter()
                .any(|d| d.message.contains("execution cycle") && d.node_id.is_some()),
            "expected execution cycle diagnostic, got {diags:?}"
        );

        // Data cycle
        let data_cycle = VisualScriptGraph {
            version: 1,
            variables: vec![],
            nodes: vec![
                node(
                    "op_a",
                    VisualNodeKind::BinaryOp {
                        op: "add".into(),
                        a: VisualLiteral::Int(1),
                        b: VisualLiteral::Int(1),
                    },
                ),
                node(
                    "op_b",
                    VisualNodeKind::BinaryOp {
                        op: "add".into(),
                        a: VisualLiteral::Int(1),
                        b: VisualLiteral::Int(1),
                    },
                ),
            ],
            edges: vec![
                edge("e1", "op_a", "value", "op_b", "a"),
                edge("e2", "op_b", "value", "op_a", "a"),
            ],
        };
        let diags = validate_visual_graph(&data_cycle);
        assert!(
            diags
                .iter()
                .any(|d| d.message.contains("data cycle") && d.node_id.is_some()),
            "expected data cycle diagnostic, got {diags:?}"
        );

        // Duplicate events, missing refs, invalid variable
        let broken = VisualScriptGraph {
            version: 1,
            variables: vec![VisualVariable {
                name: "fn".into(),
                var_type: VisualVarType::Int,
                initial: VisualLiteral::Int(0),
            }],
            nodes: vec![
                node("ev1", VisualNodeKind::OnStart),
                node("ev2", VisualNodeKind::OnStart),
                node("gv", VisualNodeKind::GetVar { name: "missing".into() }),
            ],
            edges: vec![edge("bad", "ev1", "exec", "does_not_exist", "exec")],
        };
        let diags = validate_visual_graph(&broken);
        assert!(diags.iter().any(|d| d.message.contains("reserved Rhai")));
        assert!(diags
            .iter()
            .any(|d| d.node_id.as_deref() == Some("ev2") && d.message.contains("duplicate event")));
        assert!(diags
            .iter()
            .any(|d| d.node_id.as_deref() == Some("gv") && d.message.contains("undeclared")));
        assert!(diags
            .iter()
            .any(|d| d.node_id.as_deref() == Some("ev1") && d.message.contains("unknown target")));
    }

    #[test]
    fn compiles_control_flow_and_maps_lines_to_nodes() {
        let graph = VisualScriptGraph {
            version: 1,
            variables: vec![VisualVariable {
                name: "counter".into(),
                var_type: VisualVarType::Int,
                initial: VisualLiteral::Int(0),
            }],
            nodes: vec![
                node("ev_start", VisualNodeKind::OnStart),
                node("for_1", VisualNodeKind::ForRange { start: 0, end: 3 }),
                node("get_c", VisualNodeKind::GetVar { name: "counter".into() }),
                node(
                    "add_1",
                    VisualNodeKind::BinaryOp {
                        op: "add".into(),
                        a: VisualLiteral::Int(0),
                        b: VisualLiteral::Int(1),
                    },
                ),
                node(
                    "set_c",
                    VisualNodeKind::SetVar {
                        name: "counter".into(),
                        value: VisualLiteral::Int(0),
                    },
                ),
                node(
                    "log_done",
                    VisualNodeKind::Log {
                        message: "finished".into(),
                    },
                ),
            ],
            edges: vec![
                edge("e1", "ev_start", "exec", "for_1", "exec"),
                edge("e2", "for_1", "body", "set_c", "exec"),
                edge("e3", "get_c", "value", "add_1", "a"),
                edge("e4", "for_1", "index", "add_1", "b"),
                edge("e5", "add_1", "value", "set_c", "value"),
                edge("e6", "for_1", "completed", "log_done", "exec"),
            ],
        };

        let compiled = compile_visual_graph(&graph);
        assert!(compiled.ok, "unexpected diagnostics: {:?}", compiled.diagnostics);
        assert!(compiled.rhai_source.contains("let counter = 0;"));
        assert!(compiled.rhai_source.contains("fn on_start()"));
        assert!(compiled.line_to_node.values().any(|id| id == "ev_start"));
        assert!(compiled.line_to_node.values().any(|id| id == "for_1"));
        assert!(compiled.line_to_node.values().any(|id| id == "get_c"));
        assert!(compiled.line_to_node.values().any(|id| id == "add_1"));
        assert!(compiled.line_to_node.values().any(|id| id == "set_c"));
        assert!(compiled.line_to_node.values().any(|id| id == "log_done"));
    }
}
