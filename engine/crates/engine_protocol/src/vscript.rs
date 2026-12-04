//! Visual scripting graph data model, diagnostics, and BRP request/response payloads.
//!
//! These wire types are shared verbatim across `engine_scripting`, `engine_editor_bridge`,
//! and the React/TypeScript Visual Script Editor UI.

use std::collections::BTreeMap;

use engine_core::AssetUuid;
use serde::{Deserialize, Serialize};

/// Current schema version for [`VisualScriptGraph`].
pub const VISUAL_SCRIPT_GRAPH_VERSION: u32 = 1;

/// BRP method name for loading a visual script graph and its compiled Rhai preview.
pub const METHOD_VSCRIPT_LOAD: &str = "engine.vscript.load";

/// BRP method name for validating and compiling a [`VisualScriptGraph`] to Rhai without saving.
pub const METHOD_VSCRIPT_COMPILE: &str = "engine.vscript.compile";

/// BRP method name for parsing Rhai source code into a [`VisualScriptGraph`] without saving.
pub const METHOD_VSCRIPT_DECOMPILE: &str = "engine.vscript.decompile";

/// BRP method name for validating, compiling, and atomically saving `.vscript.ron` and `.rhai`.
pub const METHOD_VSCRIPT_SAVE: &str = "engine.vscript.save";

/// BRP method name for querying active visual script diagnostics mapped to graph node IDs.
pub const METHOD_VSCRIPT_DIAGNOSTICS: &str = "engine.vscript.diagnostics";

const fn default_graph_version() -> u32 {
    VISUAL_SCRIPT_GRAPH_VERSION
}

/// Typed variable kind supported by [`VisualVariable`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualVarType {
    /// Boolean value (`bool`).
    Bool,
    /// Signed 64-bit integer (`i64`).
    Int,
    /// Double-precision floating-point number (`f64`).
    Float,
    /// UTF-8 string value.
    String,
    /// Two-component vector (`[f32; 2]`).
    Vec2,
    /// Three-component vector (`[f32; 3]`).
    Vec3,
}

/// Typed literal value used for variable initializers, literal nodes, and inline input defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum VisualLiteral {
    /// Boolean literal.
    Bool(bool),
    /// Signed 64-bit integer literal.
    Int(i64),
    /// Double-precision floating-point literal.
    Float(f64),
    /// String literal.
    String(String),
    /// Two-component vector literal `[x, y]`.
    Vec2([f32; 2]),
    /// Three-component vector literal `[x, y, z]`.
    Vec3([f32; 3]),
}

impl VisualLiteral {
    /// Returns the matching [`VisualVarType`] for this literal value.
    #[must_use]
    pub const fn var_type(&self) -> VisualVarType {
        match self {
            Self::Bool(_) => VisualVarType::Bool,
            Self::Int(_) => VisualVarType::Int,
            Self::Float(_) => VisualVarType::Float,
            Self::String(_) => VisualVarType::String,
            Self::Vec2(_) => VisualVarType::Vec2,
            Self::Vec3(_) => VisualVarType::Vec3,
        }
    }
}

/// Script-scoped persistent variable declared at the top level of a [`VisualScriptGraph`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisualVariable {
    /// Rhai variable identifier.
    pub name: String,
    /// Declared variable type.
    pub var_type: VisualVarType,
    /// Initial value evaluated once per entity instance.
    pub initial: VisualLiteral,
}

/// Node operation kind and inline parameters for a [`VisualNode`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VisualNodeKind {
    // --- Events ---
    /// Lifecycle event invoked once when the script starts (`fn on_start()`).
    OnStart,
    /// Lifecycle event invoked every variable-timestep frame (`fn on_update(dt)`).
    OnUpdate,
    /// Lifecycle event invoked every fixed physics step (`fn on_fixed_update(dt)`).
    OnFixedUpdate,
    /// Physics collision start callback (`fn on_collision(other)`).
    OnCollision,
    /// Physics trigger enter callback (`fn on_trigger_enter(other)`).
    OnTriggerEnter,
    /// Physics trigger exit callback (`fn on_trigger_exit(other)`).
    OnTriggerExit,
    /// Model animation marker callback (`fn on_animation_event(name)`).
    OnAnimationEvent,

    // --- Control Flow ---
    /// Conditional branch (`if (condition) { then } else { else }`, followed by optional `next`).
    Branch,
    /// Exclusive integer range loop (`for index in start..end { body }`, then `completed`).
    ForRange {
        /// Inclusive start bound when the `start` data pin is unwired.
        start: i64,
        /// Exclusive end bound when the `end` data pin is unwired.
        end: i64,
    },
    /// Condition-controlled loop (`while condition { body }`, then `completed`).
    While,
    /// Executes `then_0`, `then_1`, and `then_2` sequentially.
    Sequence,

    // --- Variables & Properties ---
    /// Reads a declared graph variable.
    GetVar {
        /// Name of the variable declared in `VisualScriptGraph::variables`.
        name: String,
    },
    /// Assigns a value to a declared graph variable.
    SetVar {
        /// Name of the variable declared in `VisualScriptGraph::variables`.
        name: String,
        /// Fallback literal when the `value` data pin is unwired.
        value: VisualLiteral,
    },
    /// Reads an inspector-editable `props` entry with a fallback default.
    GetProp {
        /// Property key inside `ScriptProperties` (`props`).
        name: String,
        /// Fallback value used when `props` does not define `name`.
        default_value: VisualLiteral,
    },

    // --- Literals & Math / Logic ---
    /// Constant literal value.
    Literal {
        /// Literal value emitted on data output `value`.
        value: VisualLiteral,
    },
    /// Binary arithmetic, comparison, or logical operator.
    BinaryOp {
        /// Operator tag: `add`, `sub`, `mul`, `div`, `eq`, `ne`, `lt`, `le`, `gt`, `ge`, `and`, `or`.
        op: String,
        /// Fallback left operand when data pin `a` is unwired.
        a: VisualLiteral,
        /// Fallback right operand when data pin `b` is unwired.
        b: VisualLiteral,
    },
    /// Logical negation (`!value`).
    Not {
        /// Fallback boolean when data pin `value` is unwired.
        value: bool,
    },
    /// Constructs a `Vec2` from `x` and `y` scalars.
    MakeVec2 {
        /// Fallback X component.
        x: f32,
        /// Fallback Y component.
        y: f32,
    },
    /// Constructs a `Vec3` from `x`, `y`, and `z` scalars.
    MakeVec3 {
        /// Fallback X component.
        x: f32,
        /// Fallback Y component.
        y: f32,
        /// Fallback Z component.
        z: f32,
    },
    /// Splits a `Vec3` into `x`, `y`, and `z` scalar outputs.
    BreakVec3,

    // --- Transform / Entity ---
    /// Translates the owning entity by `delta` (`Vec3`) or `(x, y, z)`.
    Translate {
        /// Fallback delta X.
        x: f32,
        /// Fallback delta Y.
        y: f32,
        /// Fallback delta Z.
        z: f32,
    },
    /// Sets the owning entity's translation to `pos` (`Vec3`) or `(x, y, z)`.
    SetPosition {
        /// Fallback position X.
        x: f32,
        /// Fallback position Y.
        y: f32,
        /// Fallback position Z.
        z: f32,
    },
    /// Rotates the owning entity around the Y axis by `radians`.
    RotateY {
        /// Fallback rotation angle in radians.
        radians: f32,
    },
    /// Reads a reflected component field from the owning entity.
    GetField {
        /// Component short or full type path.
        component: String,
        /// Dot-separated reflected field path.
        field: String,
    },
    /// Writes a reflected component field on the owning entity.
    SetField {
        /// Component short or full type path.
        component: String,
        /// Dot-separated reflected field path.
        field: String,
        /// Fallback value when data pin `value` is unwired.
        value: VisualLiteral,
    },

    // --- Input ---
    /// Checks whether an input action is currently held (`input.action_pressed`).
    InputPressed {
        /// Action name in the project input mapping.
        action: String,
    },
    /// Checks whether an input action was pressed this frame (`input.action_just_pressed`).
    InputJustPressed {
        /// Action name in the project input mapping.
        action: String,
    },
    /// Reads a 1D input axis (`input.axis_1d`).
    #[serde(rename = "input_axis_1d")]
    InputAxis1D {
        /// Action name in the project input mapping.
        action: String,
    },
    /// Reads a 2D input axis (`input.axis_2d`), exposing `x`, `y`, and `vec`.
    #[serde(rename = "input_axis_2d")]
    InputAxis2D {
        /// Action name in the project input mapping.
        action: String,
    },

    // --- Physics ---
    /// Applies a 2D physics impulse (`physics.apply_impulse_2d`).
    #[serde(rename = "apply_impulse_2d")]
    ApplyImpulse2D {
        /// Fallback impulse X.
        x: f32,
        /// Fallback impulse Y.
        y: f32,
    },
    /// Applies a 3D physics impulse (`physics.apply_impulse_3d`).
    #[serde(rename = "apply_impulse_3d")]
    ApplyImpulse3D {
        /// Fallback impulse X.
        x: f32,
        /// Fallback impulse Y.
        y: f32,
        /// Fallback impulse Z.
        z: f32,
    },
    /// Sets velocity on a 2D character controller (`physics.move_character_2d`).
    #[serde(rename = "move_character_2d")]
    MoveCharacter2D {
        /// Fallback velocity X.
        x: f32,
        /// Fallback velocity Y.
        y: f32,
    },
    /// Sets velocity on a 3D character controller (`physics.move_character_3d`).
    #[serde(rename = "move_character_3d")]
    MoveCharacter3D {
        /// Fallback velocity X.
        x: f32,
        /// Fallback velocity Y.
        y: f32,
        /// Fallback velocity Z.
        z: f32,
    },
    /// Casts a 3D physics ray (`physics.raycast_3d`), exposing `hit` and `distance`.
    #[serde(rename = "raycast_3d")]
    Raycast3D {
        /// Fallback ray origin X.
        ox: f32,
        /// Fallback ray origin Y.
        oy: f32,
        /// Fallback ray origin Z.
        oz: f32,
        /// Fallback ray direction X.
        dx: f32,
        /// Fallback ray direction Y.
        dy: f32,
        /// Fallback ray direction Z.
        dz: f32,
        /// Fallback maximum raycast distance.
        max_distance: f32,
    },

    // --- Audio ---
    /// Plays an audio clip by UUID or path (`audio.play`).
    PlayAudio {
        /// Fallback clip path or asset UUID when data pin `clip` is unwired.
        clip: String,
    },
    /// Triggers the `AudioEmitter` component on the owning entity (`audio.play_emitter`).
    PlayEmitter,

    // --- Animation ---
    /// Switches the 2D `SpriteAnimation` clip state by name (`animation.play_sprite`).
    PlaySpriteAnimation {
        /// Fallback state name when data pin `state` is unwired.
        state: String,
    },
    /// Switches the 3D `ModelAnimation` blend state by name (`animation.play_model`).
    PlayModelAnimation {
        /// Fallback state name when data pin `state` is unwired.
        state: String,
    },

    // --- World / Events / Debug ---
    /// Emits a custom gameplay event (`events.emit`).
    EmitEvent {
        /// Event name string.
        name: String,
        /// Fallback string payload when data pin `payload` is unwired.
        payload: String,
    },
    /// Spawns a prefab at `(x, y, z)` (`world.spawn_prefab`).
    SpawnPrefab {
        /// Prefab path or asset UUID.
        path: String,
        /// Fallback spawn X.
        x: f32,
        /// Fallback spawn Y.
        y: f32,
        /// Fallback spawn Z.
        z: f32,
    },
    /// Despawns the owning entity (`world.despawn_self`).
    DespawnSelf,
    /// Logs a message to the engine console (`events.log`).
    Log {
        /// Fallback message text when data pin `message` is unwired.
        message: String,
    },
}

/// A positioned node inside a [`VisualScriptGraph`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisualNode {
    /// Unique stable node identifier within the graph.
    pub id: String,
    /// Canvas X coordinate in the visual editor.
    pub x: f32,
    /// Canvas Y coordinate in the visual editor.
    pub y: f32,
    /// Node operation variant and inline parameters.
    pub kind: VisualNodeKind,
}

/// Directed connection between an output pin on `from_node` and an input pin on `to_node`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisualEdge {
    /// Unique stable edge identifier within the graph.
    pub id: String,
    /// Source node ID.
    pub from_node: String,
    /// Output pin name on `from_node`.
    pub from_pin: String,
    /// Destination node ID.
    pub to_node: String,
    /// Input pin name on `to_node`.
    pub to_pin: String,
}

/// Authoring representation of a visual script persisted in `.vscript.ron` and exchanged via BRP.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisualScriptGraph {
    /// Schema format version (currently [`VISUAL_SCRIPT_GRAPH_VERSION`] = `1`).
    #[serde(default = "default_graph_version")]
    pub version: u32,
    /// Script-scoped persistent variables.
    #[serde(default)]
    pub variables: Vec<VisualVariable>,
    /// Graph nodes.
    #[serde(default)]
    pub nodes: Vec<VisualNode>,
    /// Directed exec and data wires between pins.
    #[serde(default)]
    pub edges: Vec<VisualEdge>,
}

impl Default for VisualScriptGraph {
    fn default() -> Self {
        Self {
            version: VISUAL_SCRIPT_GRAPH_VERSION,
            variables: Vec::new(),
            nodes: Vec::new(),
            edges: Vec::new(),
        }
    }
}

/// Severity level for a [`VisualDiagnostic`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualDiagnosticSeverity {
    /// Fatal validation, compilation, or runtime error.
    Error,
    /// Non-fatal authoring or runtime warning.
    Warning,
}

/// Structured compile-time or runtime diagnostic mapped back to a visual script node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisualDiagnostic {
    /// Offending visual node identifier, when attributable to a specific node.
    pub node_id: Option<String>,
    /// 1-based line number in the compiled `.rhai` source, if known.
    pub line: Option<u32>,
    /// 1-based column number in the compiled `.rhai` source, if known.
    pub column: Option<u32>,
    /// Diagnostic severity.
    pub severity: VisualDiagnosticSeverity,
    /// Human-readable description of the error or warning.
    pub message: String,
    /// Owning scene entity name for live runtime diagnostics, if any.
    #[serde(default)]
    pub entity_name: Option<String>,
    /// Normalized relative `.rhai` script path under `assets/`, if known.
    #[serde(default)]
    pub script_path: Option<String>,
}

/// Parameters for [`METHOD_VSCRIPT_LOAD`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VscriptLoadParams {
    /// Optional indexed script [`AssetUuid`] in `AssetRegistry`.
    #[serde(default)]
    pub asset_uuid: Option<AssetUuid>,
    /// Optional script path relative to `assets/` (for example `"scripts/foo.rhai"`).
    #[serde(default)]
    pub script_path: Option<String>,
}

/// Response returned by [`METHOD_VSCRIPT_LOAD`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VscriptLoadResult {
    /// Indexed script [`AssetUuid`], if the `.rhai` asset already exists in `AssetRegistry`.
    pub asset_uuid: Option<AssetUuid>,
    /// Normalized relative `.rhai` path inside `assets/`.
    pub script_path: String,
    /// `true` when a companion `.vscript.ron` graph was loaded from disk.
    pub has_graph: bool,
    /// Loaded visual graph, or an empty default graph when `has_graph` is `false`.
    pub graph: VisualScriptGraph,
    /// Compiled (or on-disk) `.rhai` source code.
    pub rhai_source: String,
    /// Mapping of 1-based `.rhai` line numbers to [`VisualNode::id`].
    pub line_to_node: BTreeMap<usize, String>,
    /// Validation, compilation, and active runtime diagnostics for this script.
    pub diagnostics: Vec<VisualDiagnostic>,
}

/// Parameters for [`METHOD_VSCRIPT_COMPILE`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VscriptCompileParams {
    /// Visual graph to validate and transpile to Rhai.
    pub graph: VisualScriptGraph,
}

/// Response returned by [`METHOD_VSCRIPT_COMPILE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VscriptCompileResult {
    /// `true` when validation and Rhai AST compilation succeeded with zero errors.
    pub ok: bool,
    /// Generated `.rhai` source code (may be empty if validation failed before codegen).
    pub rhai_source: String,
    /// Mapping of 1-based `.rhai` line numbers to [`VisualNode::id`].
    pub line_to_node: BTreeMap<usize, String>,
    /// Validation and Rhai compiler diagnostics.
    pub diagnostics: Vec<VisualDiagnostic>,
}

/// Parameters for [`METHOD_VSCRIPT_DECOMPILE`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VscriptDecompileParams {
    /// Rhai source code to parse into a [`VisualScriptGraph`].
    pub rhai_source: String,
    /// Optional existing graph used to preserve user-arranged canvas node positions.
    #[serde(default)]
    pub existing_graph: Option<VisualScriptGraph>,
}

/// Response returned by [`METHOD_VSCRIPT_DECOMPILE`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VscriptDecompileResult {
    /// `true` when Rhai syntax checking, decompilation, and graph validation succeeded with zero errors.
    pub ok: bool,
    /// Reconstructed visual script graph (or an empty/partial graph when `ok` is `false`).
    pub graph: VisualScriptGraph,
    /// Mapping of 1-based line numbers in the input `rhai_source` to [`VisualNode::id`].
    pub line_to_node: BTreeMap<usize, String>,
    /// Syntax, unsupported-construct, and graph validation diagnostics.
    pub diagnostics: Vec<VisualDiagnostic>,
}

/// Parameters for [`METHOD_VSCRIPT_SAVE`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VscriptSaveParams {
    /// Optional existing script [`AssetUuid`].
    #[serde(default)]
    pub asset_uuid: Option<AssetUuid>,
    /// Target `.rhai` path relative to `assets/` (for example `"scripts/foo.rhai"`).
    pub script_path: String,
    /// Visual graph to validate, compile, and persist.
    pub graph: VisualScriptGraph,
}

/// Response returned by [`METHOD_VSCRIPT_SAVE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VscriptSaveResult {
    /// `true` when compilation succeeded and both `.vscript.ron` and `.rhai` were written to disk.
    pub saved: bool,
    /// Indexed script [`AssetUuid`] after `AssetRegistry` rescan, if available.
    pub asset_uuid: Option<AssetUuid>,
    /// Normalized relative `.rhai` path inside `assets/`.
    pub script_path: String,
    /// Normalized relative companion `.vscript.ron` path inside `assets/`.
    pub graph_path: String,
    /// Generated `.rhai` source code.
    pub rhai_source: String,
    /// Mapping of 1-based `.rhai` line numbers to [`VisualNode::id`].
    pub line_to_node: BTreeMap<usize, String>,
    /// Validation and compilation diagnostics.
    pub diagnostics: Vec<VisualDiagnostic>,
}

/// Optional filter parameters for [`METHOD_VSCRIPT_DIAGNOSTICS`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VscriptDiagnosticsParams {
    /// Optional script [`AssetUuid`] filter.
    #[serde(default)]
    pub asset_uuid: Option<AssetUuid>,
    /// Optional script path filter relative to `assets/`.
    #[serde(default)]
    pub script_path: Option<String>,
}

/// Response returned by [`METHOD_VSCRIPT_DIAGNOSTICS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VscriptDiagnosticsResult {
    /// Active runtime and compile diagnostics mapped to visual graph nodes.
    pub diagnostics: Vec<VisualDiagnostic>,
}
