export const VISUAL_SCRIPT_VERSION = 1 as const;

export type VisualVarType =
  | "bool"
  | "int"
  | "float"
  | "string"
  | "vec2"
  | "vec3";

export const VISUAL_VAR_TYPES: readonly VisualVarType[] = [
  "bool",
  "int",
  "float",
  "string",
  "vec2",
  "vec3",
];

export type VisualLiteral =
  | { type: "bool"; value: boolean }
  | { type: "int"; value: number }
  | { type: "float"; value: number }
  | { type: "string"; value: string }
  | { type: "vec2"; value: [number, number] }
  | { type: "vec3"; value: [number, number, number] };

export interface VisualVariable {
  name: string;
  var_type: VisualVarType;
  initial: VisualLiteral;
}

export type VisualBinaryOp =
  | "add"
  | "sub"
  | "mul"
  | "div"
  | "eq"
  | "ne"
  | "lt"
  | "le"
  | "gt"
  | "ge"
  | "and"
  | "or";

export const VISUAL_BINARY_OPS: ReadonlyArray<{
  value: VisualBinaryOp;
  label: string;
  symbol: string;
}> = [
  { value: "add", label: "Add (+)", symbol: "+" },
  { value: "sub", label: "Subtract (-)", symbol: "-" },
  { value: "mul", label: "Multiply (*)", symbol: "*" },
  { value: "div", label: "Divide (/)", symbol: "/" },
  { value: "eq", label: "Equal (==)", symbol: "==" },
  { value: "ne", label: "Not Equal (!=)", symbol: "!=" },
  { value: "lt", label: "Less (<)", symbol: "<" },
  { value: "le", label: "Less or Equal (<=)", symbol: "<=" },
  { value: "gt", label: "Greater (>)", symbol: ">" },
  { value: "ge", label: "Greater or Equal (>=)", symbol: ">=" },
  { value: "and", label: "And (&&)", symbol: "&&" },
  { value: "or", label: "Or (||)", symbol: "||" },
];

export type VisualNodeKind =
  // Events
  | { type: "on_start" }
  | { type: "on_update" }
  | { type: "on_fixed_update" }
  | { type: "on_collision" }
  | { type: "on_trigger_enter" }
  | { type: "on_trigger_exit" }
  | { type: "on_animation_event" }
  // Control Flow
  | { type: "branch" }
  | { type: "for_range"; start: number; end: number }
  | { type: "while" }
  | { type: "sequence" }
  // Variables & Properties
  | { type: "get_var"; name: string }
  | { type: "set_var"; name: string; value: VisualLiteral }
  | { type: "get_prop"; name: string; default_value: VisualLiteral }
  // Literals & Math / Logic
  | { type: "literal"; value: VisualLiteral }
  | { type: "binary_op"; op: VisualBinaryOp; a: VisualLiteral; b: VisualLiteral }
  | { type: "not"; value: boolean }
  | { type: "make_vec2"; x: number; y: number }
  | { type: "make_vec3"; x: number; y: number; z: number }
  | { type: "break_vec3" }
  // Transform / Entity
  | { type: "translate"; x: number; y: number; z: number }
  | { type: "set_position"; x: number; y: number; z: number }
  | { type: "rotate_y"; radians: number }
  | { type: "get_field"; component: string; field: string }
  | { type: "set_field"; component: string; field: string; value: VisualLiteral }
  // Input
  | { type: "input_pressed"; action: string }
  | { type: "input_just_pressed"; action: string }
  | { type: "input_axis_1d"; action: string }
  | { type: "input_axis_2d"; action: string }
  // Physics
  | { type: "apply_impulse_2d"; x: number; y: number }
  | { type: "apply_impulse_3d"; x: number; y: number; z: number }
  | { type: "move_character_2d"; x: number; y: number }
  | { type: "move_character_3d"; x: number; y: number; z: number }
  | {
      type: "raycast_3d";
      ox: number;
      oy: number;
      oz: number;
      dx: number;
      dy: number;
      dz: number;
      max_distance: number;
    }
  // Audio
  | { type: "play_audio"; clip: string }
  | { type: "play_emitter" }
  // Animation
  | { type: "play_sprite_animation"; state: string }
  | { type: "play_model_animation"; state: string }
  // World / Events / Debug
  | { type: "emit_event"; name: string; payload: string }
  | { type: "spawn_prefab"; path: string; x: number; y: number; z: number }
  | { type: "despawn_self" }
  | { type: "log"; message: string };

export type VisualNodeType = VisualNodeKind["type"];

export interface VisualNode {
  id: string;
  x: number;
  y: number;
  kind: VisualNodeKind;
}

export interface VisualEdge {
  id: string;
  from_node: string;
  from_pin: string;
  to_node: string;
  to_pin: string;
}

export interface VisualScriptGraph {
  version: number;
  variables: VisualVariable[];
  nodes: VisualNode[];
  edges: VisualEdge[];
}

export type VisualDiagnosticSeverity = "error" | "warning";

export interface VisualDiagnostic {
  node_id: string | null;
  line: number | null;
  column: number | null;
  severity: VisualDiagnosticSeverity;
  message: string;
  entity_name?: string | null;
  script_path?: string | null;
}

export type VisualPinKind =
  | "exec"
  | "bool"
  | "int"
  | "float"
  | "string"
  | "vec2"
  | "vec3"
  | "any";

export type VisualNodeCategory =
  | "Events"
  | "Flow"
  | "Variables"
  | "Math"
  | "Transform"
  | "Input"
  | "Physics"
  | "Audio"
  | "Animation"
  | "World";

export const VISUAL_NODE_CATEGORIES: readonly VisualNodeCategory[] = [
  "Events",
  "Flow",
  "Variables",
  "Math",
  "Transform",
  "Input",
  "Physics",
  "Audio",
  "Animation",
  "World",
];

export interface VisualPinSpec {
  name: string;
  label: string;
  kind: VisualPinKind;
  optional?: boolean;
}

export interface VisualNodeSpec {
  type: VisualNodeType;
  category: VisualNodeCategory;
  label: string;
  headerColor: string;
  description: string;
  inputs: readonly VisualPinSpec[];
  outputs: readonly VisualPinSpec[];
  createDefaultKind: () => VisualNodeKind;
}

export const PIN_COLORS: Record<VisualPinKind, string> = {
  exec: "#f0f4ff",
  bool: "#ef5350",
  int: "#38c6d9",
  float: "#56d364",
  string: "#e879c0",
  vec2: "#f5b841",
  vec3: "#f59e0b",
  any: "#9ca8c2",
};

const HEADER_COLORS: Record<VisualNodeCategory, string> = {
  Events: "#9e2a2b",
  Flow: "#4a5568",
  Variables: "#1f6f54",
  Math: "#2e6b3e",
  Transform: "#22577a",
  Input: "#6b3fa0",
  Physics: "#9c4a1a",
  Audio: "#8c2d6e",
  Animation: "#2b6cb0",
  World: "#3b4c6b",
};

export function defaultLiteralForType(varType: VisualVarType): VisualLiteral {
  switch (varType) {
    case "bool":
      return { type: "bool", value: false };
    case "int":
      return { type: "int", value: 0 };
    case "float":
      return { type: "float", value: 0 };
    case "string":
      return { type: "string", value: "" };
    case "vec2":
      return { type: "vec2", value: [0, 0] };
    case "vec3":
      return { type: "vec3", value: [0, 0, 0] };
  }
}

export function coerceLiteralType(
  lit: VisualLiteral,
  targetType: VisualVarType,
): VisualLiteral {
  if (lit.type === targetType) {
    return lit;
  }
  switch (targetType) {
    case "bool":
      if (lit.type === "int" || lit.type === "float") {
        return { type: "bool", value: lit.value !== 0 };
      }
      if (lit.type === "string") {
        return { type: "bool", value: lit.value.toLowerCase() === "true" };
      }
      return { type: "bool", value: false };
    case "int":
      if (lit.type === "float") {
        return { type: "int", value: Math.trunc(lit.value) };
      }
      if (lit.type === "bool") {
        return { type: "int", value: lit.value ? 1 : 0 };
      }
      if (lit.type === "string") {
        const parsed = Number.parseInt(lit.value, 10);
        return { type: "int", value: Number.isFinite(parsed) ? parsed : 0 };
      }
      return { type: "int", value: 0 };
    case "float":
      if (lit.type === "int") {
        return { type: "float", value: lit.value };
      }
      if (lit.type === "bool") {
        return { type: "float", value: lit.value ? 1 : 0 };
      }
      if (lit.type === "string") {
        const parsed = Number(lit.value);
        return { type: "float", value: Number.isFinite(parsed) ? parsed : 0 };
      }
      return { type: "float", value: 0 };
    case "string":
      if (lit.type === "vec2" || lit.type === "vec3") {
        return { type: "string", value: lit.value.join(", ") };
      }
      return { type: "string", value: String(lit.value) };
    case "vec2":
      if (lit.type === "vec3") {
        return { type: "vec2", value: [lit.value[0], lit.value[1]] };
      }
      if (lit.type === "float" || lit.type === "int") {
        return { type: "vec2", value: [lit.value, lit.value] };
      }
      return { type: "vec2", value: [0, 0] };
    case "vec3":
      if (lit.type === "vec2") {
        return { type: "vec3", value: [lit.value[0], lit.value[1], 0] };
      }
      if (lit.type === "float" || lit.type === "int") {
        return { type: "vec3", value: [lit.value, lit.value, lit.value] };
      }
      return { type: "vec3", value: [0, 0, 0] };
  }
}

const EXEC_IN: VisualPinSpec = { name: "exec", label: "Exec", kind: "exec" };
const EXEC_OUT: VisualPinSpec = { name: "exec", label: "Exec", kind: "exec" };

export const NODE_SPECS: Record<VisualNodeType, VisualNodeSpec> = {
  // Events
  on_start: {
    type: "on_start",
    category: "Events",
    label: "On Start",
    headerColor: HEADER_COLORS.Events,
    description: "Runs once when the scripted entity initializes.",
    inputs: [],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({ type: "on_start" }),
  },
  on_update: {
    type: "on_update",
    category: "Events",
    label: "On Update",
    headerColor: HEADER_COLORS.Events,
    description: "Runs every frame with delta time in seconds.",
    inputs: [],
    outputs: [EXEC_OUT, { name: "dt", label: "dt", kind: "float" }],
    createDefaultKind: () => ({ type: "on_update" }),
  },
  on_fixed_update: {
    type: "on_fixed_update",
    category: "Events",
    label: "On Fixed Update",
    headerColor: HEADER_COLORS.Events,
    description: "Runs on the fixed physics timestep with delta time.",
    inputs: [],
    outputs: [EXEC_OUT, { name: "dt", label: "dt", kind: "float" }],
    createDefaultKind: () => ({ type: "on_fixed_update" }),
  },
  on_collision: {
    type: "on_collision",
    category: "Events",
    label: "On Collision",
    headerColor: HEADER_COLORS.Events,
    description: "Runs when this entity collides with another collider.",
    inputs: [],
    outputs: [EXEC_OUT, { name: "other", label: "Other", kind: "any" }],
    createDefaultKind: () => ({ type: "on_collision" }),
  },
  on_trigger_enter: {
    type: "on_trigger_enter",
    category: "Events",
    label: "On Trigger Enter",
    headerColor: HEADER_COLORS.Events,
    description: "Runs when another entity enters this trigger volume.",
    inputs: [],
    outputs: [EXEC_OUT, { name: "other", label: "Other", kind: "any" }],
    createDefaultKind: () => ({ type: "on_trigger_enter" }),
  },
  on_trigger_exit: {
    type: "on_trigger_exit",
    category: "Events",
    label: "On Trigger Exit",
    headerColor: HEADER_COLORS.Events,
    description: "Runs when another entity exits this trigger volume.",
    inputs: [],
    outputs: [EXEC_OUT, { name: "other", label: "Other", kind: "any" }],
    createDefaultKind: () => ({ type: "on_trigger_exit" }),
  },
  on_animation_event: {
    type: "on_animation_event",
    category: "Events",
    label: "On Animation Event",
    headerColor: HEADER_COLORS.Events,
    description: "Runs when an animation clip triggers a named event.",
    inputs: [],
    outputs: [EXEC_OUT, { name: "name", label: "Name", kind: "string" }],
    createDefaultKind: () => ({ type: "on_animation_event" }),
  },

  // Control Flow
  branch: {
    type: "branch",
    category: "Flow",
    label: "Branch (If)",
    headerColor: HEADER_COLORS.Flow,
    description: "Routes execution based on a boolean condition.",
    inputs: [EXEC_IN, { name: "condition", label: "Condition", kind: "bool" }],
    outputs: [
      { name: "then", label: "True", kind: "exec" },
      { name: "else", label: "False", kind: "exec" },
      { name: "next", label: "Next", kind: "exec", optional: true },
    ],
    createDefaultKind: () => ({ type: "branch" }),
  },
  for_range: {
    type: "for_range",
    category: "Flow",
    label: "For Range",
    headerColor: HEADER_COLORS.Flow,
    description: "Iterates index from start (inclusive) to end (exclusive).",
    inputs: [
      EXEC_IN,
      { name: "start", label: "Start", kind: "int", optional: true },
      { name: "end", label: "End", kind: "int", optional: true },
    ],
    outputs: [
      { name: "body", label: "Loop Body", kind: "exec" },
      { name: "completed", label: "Completed", kind: "exec" },
      { name: "index", label: "Index", kind: "int" },
    ],
    createDefaultKind: () => ({ type: "for_range", start: 0, end: 5 }),
  },
  while: {
    type: "while",
    category: "Flow",
    label: "While Loop",
    headerColor: HEADER_COLORS.Flow,
    description: "Repeats body while condition evaluates to true.",
    inputs: [EXEC_IN, { name: "condition", label: "Condition", kind: "bool" }],
    outputs: [
      { name: "body", label: "Loop Body", kind: "exec" },
      { name: "completed", label: "Completed", kind: "exec" },
    ],
    createDefaultKind: () => ({ type: "while" }),
  },
  sequence: {
    type: "sequence",
    category: "Flow",
    label: "Sequence",
    headerColor: HEADER_COLORS.Flow,
    description: "Executes output branches in order (then_0, then_1, then_2).",
    inputs: [EXEC_IN],
    outputs: [
      { name: "then_0", label: "Then 0", kind: "exec" },
      { name: "then_1", label: "Then 1", kind: "exec" },
      { name: "then_2", label: "Then 2", kind: "exec" },
    ],
    createDefaultKind: () => ({ type: "sequence" }),
  },

  // Variables & Properties
  get_var: {
    type: "get_var",
    category: "Variables",
    label: "Get Variable",
    headerColor: HEADER_COLORS.Variables,
    description: "Reads a graph state variable.",
    inputs: [],
    outputs: [{ name: "value", label: "Value", kind: "any" }],
    createDefaultKind: () => ({ type: "get_var", name: "speed" }),
  },
  set_var: {
    type: "set_var",
    category: "Variables",
    label: "Set Variable",
    headerColor: HEADER_COLORS.Variables,
    description: "Writes a value to a graph state variable.",
    inputs: [
      EXEC_IN,
      { name: "value", label: "Value", kind: "any", optional: true },
    ],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({
      type: "set_var",
      name: "speed",
      value: { type: "float", value: 1 },
    }),
  },
  get_prop: {
    type: "get_prop",
    category: "Variables",
    label: "Get Inspector Prop",
    headerColor: HEADER_COLORS.Variables,
    description: "Reads a ScriptComponent property with a default fallback.",
    inputs: [],
    outputs: [{ name: "value", label: "Value", kind: "any" }],
    createDefaultKind: () => ({
      type: "get_prop",
      name: "speed",
      default_value: { type: "float", value: 1 },
    }),
  },

  // Literals & Math / Logic
  literal: {
    type: "literal",
    category: "Math",
    label: "Literal",
    headerColor: HEADER_COLORS.Math,
    description: "Outputs a constant typed literal value.",
    inputs: [],
    outputs: [{ name: "value", label: "Value", kind: "any" }],
    createDefaultKind: () => ({
      type: "literal",
      value: { type: "float", value: 1 },
    }),
  },
  binary_op: {
    type: "binary_op",
    category: "Math",
    label: "Math / Compare",
    headerColor: HEADER_COLORS.Math,
    description: "Evaluates a binary arithmetic, comparison, or logic operation.",
    inputs: [
      { name: "a", label: "A", kind: "any", optional: true },
      { name: "b", label: "B", kind: "any", optional: true },
    ],
    outputs: [{ name: "value", label: "Result", kind: "any" }],
    createDefaultKind: () => ({
      type: "binary_op",
      op: "mul",
      a: { type: "float", value: 1 },
      b: { type: "float", value: 1 },
    }),
  },
  not: {
    type: "not",
    category: "Math",
    label: "Logical Not",
    headerColor: HEADER_COLORS.Math,
    description: "Inverts a boolean value.",
    inputs: [{ name: "value", label: "Value", kind: "bool", optional: true }],
    outputs: [{ name: "value", label: "Result", kind: "bool" }],
    createDefaultKind: () => ({ type: "not", value: false }),
  },
  make_vec2: {
    type: "make_vec2",
    category: "Math",
    label: "Make Vec2",
    headerColor: HEADER_COLORS.Math,
    description: "Constructs a 2D vector from X and Y components.",
    inputs: [
      { name: "x", label: "X", kind: "float", optional: true },
      { name: "y", label: "Y", kind: "float", optional: true },
    ],
    outputs: [{ name: "value", label: "Vec2", kind: "vec2" }],
    createDefaultKind: () => ({ type: "make_vec2", x: 0, y: 0 }),
  },
  make_vec3: {
    type: "make_vec3",
    category: "Math",
    label: "Make Vec3",
    headerColor: HEADER_COLORS.Math,
    description: "Constructs a 3D vector from X, Y, and Z components.",
    inputs: [
      { name: "x", label: "X", kind: "float", optional: true },
      { name: "y", label: "Y", kind: "float", optional: true },
      { name: "z", label: "Z", kind: "float", optional: true },
    ],
    outputs: [{ name: "value", label: "Vec3", kind: "vec3" }],
    createDefaultKind: () => ({ type: "make_vec3", x: 0, y: 0, z: 0 }),
  },
  break_vec3: {
    type: "break_vec3",
    category: "Math",
    label: "Break Vec3",
    headerColor: HEADER_COLORS.Math,
    description: "Splits a 3D vector into X, Y, and Z floats.",
    inputs: [{ name: "vec", label: "Vec3", kind: "vec3" }],
    outputs: [
      { name: "x", label: "X", kind: "float" },
      { name: "y", label: "Y", kind: "float" },
      { name: "z", label: "Z", kind: "float" },
    ],
    createDefaultKind: () => ({ type: "break_vec3" }),
  },

  // Transform / Entity
  translate: {
    type: "translate",
    category: "Transform",
    label: "Translate",
    headerColor: HEADER_COLORS.Transform,
    description: "Moves the entity by a 3D delta offset.",
    inputs: [
      EXEC_IN,
      { name: "delta", label: "Delta", kind: "vec3", optional: true },
      { name: "x", label: "X", kind: "float", optional: true },
      { name: "y", label: "Y", kind: "float", optional: true },
      { name: "z", label: "Z", kind: "float", optional: true },
    ],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({ type: "translate", x: 0, y: 0, z: 0 }),
  },
  set_position: {
    type: "set_position",
    category: "Transform",
    label: "Set Position",
    headerColor: HEADER_COLORS.Transform,
    description: "Sets the entity world position directly.",
    inputs: [
      EXEC_IN,
      { name: "pos", label: "Pos", kind: "vec3", optional: true },
      { name: "x", label: "X", kind: "float", optional: true },
      { name: "y", label: "Y", kind: "float", optional: true },
      { name: "z", label: "Z", kind: "float", optional: true },
    ],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({ type: "set_position", x: 0, y: 0, z: 0 }),
  },
  rotate_y: {
    type: "rotate_y",
    category: "Transform",
    label: "Rotate Y",
    headerColor: HEADER_COLORS.Transform,
    description: "Rotates the entity around the Y axis by radians.",
    inputs: [
      EXEC_IN,
      { name: "radians", label: "Radians", kind: "float", optional: true },
    ],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({ type: "rotate_y", radians: 0.05 }),
  },
  get_field: {
    type: "get_field",
    category: "Transform",
    label: "Get Component Field",
    headerColor: HEADER_COLORS.Transform,
    description: "Reads a reflected component field from the current entity.",
    inputs: [],
    outputs: [{ name: "value", label: "Value", kind: "any" }],
    createDefaultKind: () => ({
      type: "get_field",
      component: "Transform",
      field: "translation",
    }),
  },
  set_field: {
    type: "set_field",
    category: "Transform",
    label: "Set Component Field",
    headerColor: HEADER_COLORS.Transform,
    description: "Writes a reflected component field on the current entity.",
    inputs: [
      EXEC_IN,
      { name: "value", label: "Value", kind: "any", optional: true },
    ],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({
      type: "set_field",
      component: "Transform",
      field: "translation",
      value: { type: "vec3", value: [0, 0, 0] },
    }),
  },

  // Input
  input_pressed: {
    type: "input_pressed",
    category: "Input",
    label: "Input Pressed",
    headerColor: HEADER_COLORS.Input,
    description: "True while the named input action is held.",
    inputs: [],
    outputs: [{ name: "value", label: "Pressed", kind: "bool" }],
    createDefaultKind: () => ({ type: "input_pressed", action: "jump" }),
  },
  input_just_pressed: {
    type: "input_just_pressed",
    category: "Input",
    label: "Input Just Pressed",
    headerColor: HEADER_COLORS.Input,
    description: "True on the frame the named input action is pressed.",
    inputs: [],
    outputs: [{ name: "value", label: "Just Pressed", kind: "bool" }],
    createDefaultKind: () => ({ type: "input_just_pressed", action: "jump" }),
  },
  input_axis_1d: {
    type: "input_axis_1d",
    category: "Input",
    label: "Input Axis 1D",
    headerColor: HEADER_COLORS.Input,
    description: "Reads a 1D scalar input axis.",
    inputs: [],
    outputs: [{ name: "value", label: "Axis", kind: "float" }],
    createDefaultKind: () => ({ type: "input_axis_1d", action: "move_x" }),
  },
  input_axis_2d: {
    type: "input_axis_2d",
    category: "Input",
    label: "Input Axis 2D",
    headerColor: HEADER_COLORS.Input,
    description: "Reads a 2D directional input axis.",
    inputs: [],
    outputs: [
      { name: "x", label: "X", kind: "float" },
      { name: "y", label: "Y", kind: "float" },
      { name: "vec", label: "Vec2", kind: "vec2" },
    ],
    createDefaultKind: () => ({ type: "input_axis_2d", action: "move" }),
  },

  // Physics
  apply_impulse_2d: {
    type: "apply_impulse_2d",
    category: "Physics",
    label: "Apply Impulse 2D",
    headerColor: HEADER_COLORS.Physics,
    description: "Applies an instantaneous 2D physics impulse.",
    inputs: [
      EXEC_IN,
      { name: "x", label: "X", kind: "float", optional: true },
      { name: "y", label: "Y", kind: "float", optional: true },
    ],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({ type: "apply_impulse_2d", x: 0, y: 200 }),
  },
  apply_impulse_3d: {
    type: "apply_impulse_3d",
    category: "Physics",
    label: "Apply Impulse 3D",
    headerColor: HEADER_COLORS.Physics,
    description: "Applies an instantaneous 3D physics impulse.",
    inputs: [
      EXEC_IN,
      { name: "x", label: "X", kind: "float", optional: true },
      { name: "y", label: "Y", kind: "float", optional: true },
      { name: "z", label: "Z", kind: "float", optional: true },
    ],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({ type: "apply_impulse_3d", x: 0, y: 5, z: 0 }),
  },
  move_character_2d: {
    type: "move_character_2d",
    category: "Physics",
    label: "Move Character 2D",
    headerColor: HEADER_COLORS.Physics,
    description: "Moves a 2D kinematic character controller with collision.",
    inputs: [
      EXEC_IN,
      { name: "x", label: "X", kind: "float", optional: true },
      { name: "y", label: "Y", kind: "float", optional: true },
    ],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({ type: "move_character_2d", x: 0, y: 0 }),
  },
  move_character_3d: {
    type: "move_character_3d",
    category: "Physics",
    label: "Move Character 3D",
    headerColor: HEADER_COLORS.Physics,
    description: "Moves a 3D kinematic character controller with collision.",
    inputs: [
      EXEC_IN,
      { name: "x", label: "X", kind: "float", optional: true },
      { name: "y", label: "Y", kind: "float", optional: true },
      { name: "z", label: "Z", kind: "float", optional: true },
    ],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({ type: "move_character_3d", x: 0, y: 0, z: 0 }),
  },
  raycast_3d: {
    type: "raycast_3d",
    category: "Physics",
    label: "Raycast 3D",
    headerColor: HEADER_COLORS.Physics,
    description: "Casts a 3D ray and outputs hit status and distance.",
    inputs: [],
    outputs: [
      { name: "hit", label: "Hit", kind: "bool" },
      { name: "distance", label: "Distance", kind: "float" },
    ],
    createDefaultKind: () => ({
      type: "raycast_3d",
      ox: 0,
      oy: 1,
      oz: 0,
      dx: 0,
      dy: -1,
      dz: 0,
      max_distance: 10,
    }),
  },

  // Audio
  play_audio: {
    type: "play_audio",
    category: "Audio",
    label: "Play Audio Clip",
    headerColor: HEADER_COLORS.Audio,
    description: "Plays a one-shot audio clip by asset path.",
    inputs: [
      EXEC_IN,
      { name: "clip", label: "Clip", kind: "string", optional: true },
    ],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({ type: "play_audio", clip: "audio/click.wav" }),
  },
  play_emitter: {
    type: "play_emitter",
    category: "Audio",
    label: "Play Emitter",
    headerColor: HEADER_COLORS.Audio,
    description: "Triggers the AudioEmitter component on this entity.",
    inputs: [EXEC_IN],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({ type: "play_emitter" }),
  },

  // Animation
  play_sprite_animation: {
    type: "play_sprite_animation",
    category: "Animation",
    label: "Play Sprite Anim",
    headerColor: HEADER_COLORS.Animation,
    description: "Switches the 2D SpriteAnimation state on this entity.",
    inputs: [
      EXEC_IN,
      { name: "state", label: "State", kind: "string", optional: true },
    ],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({ type: "play_sprite_animation", state: "idle" }),
  },
  play_model_animation: {
    type: "play_model_animation",
    category: "Animation",
    label: "Play Model Anim",
    headerColor: HEADER_COLORS.Animation,
    description: "Switches the 3D ModelAnimation state on this entity.",
    inputs: [
      EXEC_IN,
      { name: "state", label: "State", kind: "string", optional: true },
    ],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({ type: "play_model_animation", state: "idle" }),
  },

  // World / Events / Debug
  emit_event: {
    type: "emit_event",
    category: "World",
    label: "Emit Event",
    headerColor: HEADER_COLORS.World,
    description: "Broadcasts a custom gameplay event with a dynamic payload.",
    inputs: [
      EXEC_IN,
      { name: "payload", label: "Payload", kind: "any", optional: true },
    ],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({
      type: "emit_event",
      name: "score",
      payload: "1",
    }),
  },
  spawn_prefab: {
    type: "spawn_prefab",
    category: "World",
    label: "Spawn Prefab",
    headerColor: HEADER_COLORS.World,
    description: "Instantiates a prefab asset at a world position.",
    inputs: [
      EXEC_IN,
      { name: "x", label: "X", kind: "float", optional: true },
      { name: "y", label: "Y", kind: "float", optional: true },
      { name: "z", label: "Z", kind: "float", optional: true },
    ],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({
      type: "spawn_prefab",
      path: "prefabs/crate.prefab.ron",
      x: 0,
      y: 0,
      z: 0,
    }),
  },
  despawn_self: {
    type: "despawn_self",
    category: "World",
    label: "Despawn Self",
    headerColor: HEADER_COLORS.World,
    description: "Destroys the current scripted entity.",
    inputs: [EXEC_IN],
    outputs: [],
    createDefaultKind: () => ({ type: "despawn_self" }),
  },
  log: {
    type: "log",
    category: "World",
    label: "Log Message",
    headerColor: HEADER_COLORS.World,
    description: "Prints a message to the editor Console.",
    inputs: [
      EXEC_IN,
      { name: "message", label: "Message", kind: "any", optional: true },
    ],
    outputs: [EXEC_OUT],
    createDefaultKind: () => ({ type: "log", message: "Hello from Visual Script" }),
  },
};

export const NODE_SPEC_LIST: readonly VisualNodeSpec[] = Object.values(NODE_SPECS);

export function getNodeSpec(type: VisualNodeType): VisualNodeSpec {
  return NODE_SPECS[type];
}

export function isEventNodeType(type: VisualNodeType): boolean {
  return NODE_SPECS[type].category === "Events";
}

export function resolvePinKind(
  graph: VisualScriptGraph,
  node: VisualNode,
  pin: VisualPinSpec,
): VisualPinKind {
  if (pin.kind !== "any") {
    return pin.kind;
  }
  const kind = node.kind;
  if (kind.type === "literal") {
    return kind.value.type;
  }
  if (kind.type === "get_prop") {
    return kind.default_value.type;
  }
  if (kind.type === "get_var" || kind.type === "set_var") {
    const variable = graph.variables.find((v) => v.name === kind.name);
    if (variable) {
      return variable.var_type;
    }
    if (kind.type === "set_var") {
      return kind.value.type;
    }
  }
  if (kind.type === "set_field") {
    return kind.value.type;
  }
  if (kind.type === "binary_op" && pin.name === "value") {
    if (
      kind.op === "eq" ||
      kind.op === "ne" ||
      kind.op === "lt" ||
      kind.op === "le" ||
      kind.op === "gt" ||
      kind.op === "ge" ||
      kind.op === "and" ||
      kind.op === "or"
    ) {
      return "bool";
    }
    return kind.a.type;
  }
  return "any";
}

export function nextNodeId(graph: VisualScriptGraph, prefix = "n"): string {
  const existing = new Set(graph.nodes.map((n) => n.id));
  let counter = graph.nodes.length + 1;
  while (existing.has(`${prefix}${counter}`)) {
    counter += 1;
  }
  return `${prefix}${counter}`;
}

export function nextEdgeId(graph: VisualScriptGraph): string {
  const existing = new Set(graph.edges.map((e) => e.id));
  let counter = graph.edges.length + 1;
  while (existing.has(`e${counter}`)) {
    counter += 1;
  }
  return `e${counter}`;
}

export function createVisualNode(
  id: string,
  type: VisualNodeType,
  x: number,
  y: number,
): VisualNode {
  return {
    id,
    x: Math.round(x),
    y: Math.round(y),
    kind: NODE_SPECS[type].createDefaultKind(),
  };
}

export function addNode(
  graph: VisualScriptGraph,
  type: VisualNodeType,
  x: number,
  y: number,
): { graph: VisualScriptGraph; node: VisualNode } {
  const node = createVisualNode(nextNodeId(graph), type, x, y);
  return {
    graph: {
      ...graph,
      nodes: [...graph.nodes, node],
    },
    node,
  };
}

export function updateNode(
  graph: VisualScriptGraph,
  nodeId: string,
  updater: (node: VisualNode) => VisualNode,
): VisualScriptGraph {
  return {
    ...graph,
    nodes: graph.nodes.map((node) => (node.id === nodeId ? updater(node) : node)),
  };
}

export function updateNodePosition(
  graph: VisualScriptGraph,
  nodeId: string,
  x: number,
  y: number,
): VisualScriptGraph {
  return updateNode(graph, nodeId, (node) => ({
    ...node,
    x: Math.round(x),
    y: Math.round(y),
  }));
}

export function removeNode(
  graph: VisualScriptGraph,
  nodeId: string,
): VisualScriptGraph {
  return {
    ...graph,
    nodes: graph.nodes.filter((n) => n.id !== nodeId),
    edges: graph.edges.filter(
      (e) => e.from_node !== nodeId && e.to_node !== nodeId,
    ),
  };
}

export function arePinKindsCompatible(
  fromKind: VisualPinKind,
  toKind: VisualPinKind,
): boolean {
  if (fromKind === "exec" || toKind === "exec") {
    return fromKind === "exec" && toKind === "exec";
  }
  if (fromKind === "any" || toKind === "any") {
    return true;
  }
  if (fromKind === toKind) {
    return true;
  }
  if (
    (fromKind === "int" && toKind === "float") ||
    (fromKind === "float" && toKind === "int")
  ) {
    return true;
  }
  return false;
}

export function canConnectPins(
  graph: VisualScriptGraph,
  fromNodeId: string,
  fromPinName: string,
  toNodeId: string,
  toPinName: string,
): { ok: boolean; reason?: string } {
  if (fromNodeId === toNodeId) {
    return { ok: false, reason: "Cannot connect a node to itself." };
  }
  const fromNode = graph.nodes.find((n) => n.id === fromNodeId);
  const toNode = graph.nodes.find((n) => n.id === toNodeId);
  if (!fromNode || !toNode) {
    return { ok: false, reason: "Source or target node does not exist." };
  }
  const fromSpec = NODE_SPECS[fromNode.kind.type];
  const toSpec = NODE_SPECS[toNode.kind.type];
  const fromPin = fromSpec.outputs.find((p) => p.name === fromPinName);
  const toPin = toSpec.inputs.find((p) => p.name === toPinName);
  if (!fromPin) {
    return { ok: false, reason: `Unknown output pin '${fromPinName}'.` };
  }
  if (!toPin) {
    return { ok: false, reason: `Unknown input pin '${toPinName}'.` };
  }
  if (!arePinKindsCompatible(fromPin.kind, toPin.kind)) {
    return {
      ok: false,
      reason: `Cannot connect '${fromPin.kind}' output to '${toPin.kind}' input.`,
    };
  }
  return { ok: true };
}

/**
 * Adds a directed edge from `(fromNodeId, fromPinName)` to `(toNodeId, toPinName)`.
 * Enforces:
 * - Single outgoing edge per `exec` output pin (replaces previous outgoing edge).
 * - Single incoming edge per data input pin (replaces previous incoming edge).
 * - Prevents duplicate identical edges and invalid/incompatible connections.
 */
export function addEdge(
  graph: VisualScriptGraph,
  fromNodeId: string,
  fromPinName: string,
  toNodeId: string,
  toPinName: string,
): { graph: VisualScriptGraph; edge: VisualEdge | null; error?: string } {
  const check = canConnectPins(graph, fromNodeId, fromPinName, toNodeId, toPinName);
  if (!check.ok) {
    return { graph, edge: null, error: check.reason };
  }

  const fromNode = graph.nodes.find((n) => n.id === fromNodeId)!;
  const toNode = graph.nodes.find((n) => n.id === toNodeId)!;
  const fromPin = NODE_SPECS[fromNode.kind.type].outputs.find(
    (p) => p.name === fromPinName,
  )!;
  const toPin = NODE_SPECS[toNode.kind.type].inputs.find(
    (p) => p.name === toPinName,
  )!;

  const existingExact = graph.edges.find(
    (e) =>
      e.from_node === fromNodeId &&
      e.from_pin === fromPinName &&
      e.to_node === toNodeId &&
      e.to_pin === toPinName,
  );
  if (existingExact) {
    return { graph, edge: existingExact };
  }

  const filteredEdges = graph.edges.filter((e) => {
    if (fromPin.kind === "exec" && e.from_node === fromNodeId && e.from_pin === fromPinName) {
      return false;
    }
    if (toPin.kind !== "exec" && e.to_node === toNodeId && e.to_pin === toPinName) {
      return false;
    }
    return true;
  });

  const edge: VisualEdge = {
    id: nextEdgeId(graph),
    from_node: fromNodeId,
    from_pin: fromPinName,
    to_node: toNodeId,
    to_pin: toPinName,
  };

  return {
    graph: {
      ...graph,
      edges: [...filteredEdges, edge],
    },
    edge,
  };
}

export function removeEdge(
  graph: VisualScriptGraph,
  edgeId: string,
): VisualScriptGraph {
  return {
    ...graph,
    edges: graph.edges.filter((e) => e.id !== edgeId),
  };
}

export function disconnectInputPin(
  graph: VisualScriptGraph,
  nodeId: string,
  pinName: string,
): VisualScriptGraph {
  return {
    ...graph,
    edges: graph.edges.filter(
      (e) => !(e.to_node === nodeId && e.to_pin === pinName),
    ),
  };
}

export function isInputPinConnected(
  graph: VisualScriptGraph,
  nodeId: string,
  pinName: string,
): boolean {
  return graph.edges.some((e) => e.to_node === nodeId && e.to_pin === pinName);
}

export function addVariable(
  graph: VisualScriptGraph,
  variable: VisualVariable,
): VisualScriptGraph {
  return {
    ...graph,
    variables: [...graph.variables, variable],
  };
}

export function updateVariable(
  graph: VisualScriptGraph,
  previousName: string,
  next: VisualVariable,
): VisualScriptGraph {
  const renamed = previousName !== next.name;
  return {
    ...graph,
    variables: graph.variables.map((v) => (v.name === previousName ? next : v)),
    nodes: renamed
      ? graph.nodes.map((node) => {
          if (node.kind.type === "get_var" && node.kind.name === previousName) {
            return { ...node, kind: { ...node.kind, name: next.name } };
          }
          if (node.kind.type === "set_var" && node.kind.name === previousName) {
            return { ...node, kind: { ...node.kind, name: next.name } };
          }
          return node;
        })
      : graph.nodes,
  };
}

export function removeVariable(
  graph: VisualScriptGraph,
  name: string,
): VisualScriptGraph {
  return {
    ...graph,
    variables: graph.variables.filter((v) => v.name !== name),
  };
}

export function createStarterGraph(): VisualScriptGraph {
  return {
    version: VISUAL_SCRIPT_VERSION,
    variables: [
      {
        name: "spin_speed",
        var_type: "float",
        initial: { type: "float", value: 1.5 },
      },
    ],
    nodes: [
      { id: "n1", x: 60, y: 60, kind: { type: "on_start" } },
      {
        id: "n2",
        x: 340,
        y: 60,
        kind: { type: "log", message: "Visual script started" },
      },
      { id: "n3", x: 60, y: 240, kind: { type: "on_update" } },
      { id: "n4", x: 60, y: 400, kind: { type: "get_var", name: "spin_speed" } },
      {
        id: "n5",
        x: 340,
        y: 320,
        kind: {
          type: "binary_op",
          op: "mul",
          a: { type: "float", value: 1 },
          b: { type: "float", value: 1 },
        },
      },
      { id: "n6", x: 640, y: 240, kind: { type: "rotate_y", radians: 0 } },
    ],
    edges: [
      { id: "e1", from_node: "n1", from_pin: "exec", to_node: "n2", to_pin: "exec" },
      { id: "e2", from_node: "n3", from_pin: "exec", to_node: "n6", to_pin: "exec" },
      { id: "e3", from_node: "n3", from_pin: "dt", to_node: "n5", to_pin: "a" },
      { id: "e4", from_node: "n4", from_pin: "value", to_node: "n5", to_pin: "b" },
      { id: "e5", from_node: "n5", from_pin: "value", to_node: "n6", to_pin: "radians" },
    ],
  };
}

export function autoLayoutGraph(graph: VisualScriptGraph): VisualScriptGraph {
  if (graph.nodes.length === 0) {
    return graph;
  }

  const incoming = new Map<string, number>();
  const outgoing = new Map<string, string[]>();
  for (const node of graph.nodes) {
    incoming.set(node.id, 0);
    outgoing.set(node.id, []);
  }
  for (const edge of graph.edges) {
    if (incoming.has(edge.to_node) && outgoing.has(edge.from_node)) {
      incoming.set(edge.to_node, (incoming.get(edge.to_node) ?? 0) + 1);
      outgoing.get(edge.from_node)!.push(edge.to_node);
    }
  }

  const depth = new Map<string, number>();
  const queue: string[] = [];

  for (const node of graph.nodes) {
    if (isEventNodeType(node.kind.type) || (incoming.get(node.id) ?? 0) === 0) {
      depth.set(node.id, 0);
      queue.push(node.id);
    }
  }

  let cursor = 0;
  while (cursor < queue.length) {
    const id = queue[cursor++];
    const d = depth.get(id) ?? 0;
    for (const nextId of outgoing.get(id) ?? []) {
      const nextDepth = d + 1;
      if ((depth.get(nextId) ?? -1) < nextDepth && nextDepth <= graph.nodes.length) {
        depth.set(nextId, nextDepth);
        queue.push(nextId);
      }
    }
  }

  for (const node of graph.nodes) {
    if (!depth.has(node.id)) {
      depth.set(node.id, 0);
    }
  }

  const columns = new Map<number, VisualNode[]>();
  for (const node of graph.nodes) {
    const col = depth.get(node.id) ?? 0;
    const list = columns.get(col) ?? [];
    list.push(node);
    columns.set(col, list);
  }

  const positions = new Map<string, { x: number; y: number }>();
  const colSpacing = 310;
  const rowSpacing = 195;
  const sortedCols = [...columns.keys()].sort((a, b) => a - b);
  for (const col of sortedCols) {
    const list = columns.get(col) ?? [];
    list.forEach((node, rowIdx) => {
      positions.set(node.id, {
        x: 60 + col * colSpacing,
        y: 60 + rowIdx * rowSpacing,
      });
    });
  }

  return {
    ...graph,
    nodes: graph.nodes.map((node) => {
      const pos = positions.get(node.id);
      return pos ? { ...node, x: pos.x, y: pos.y } : node;
    }),
  };
}

const VALID_IDENT_RE = /^[A-Za-z_][A-Za-z0-9_]*$/;

export function isValidIdentifier(name: string): boolean {
  return VALID_IDENT_RE.test(name);
}

export function validateVisualGraph(graph: VisualScriptGraph): VisualDiagnostic[] {
  const diagnostics: VisualDiagnostic[] = [];
  const nodeMap = new Map<string, VisualNode>();
  const seenEventTypes = new Map<VisualNodeType, string>();

  // 1. Validate variables
  const varNames = new Set<string>();
  for (const variable of graph.variables) {
    if (!isValidIdentifier(variable.name)) {
      diagnostics.push({
        node_id: null,
        line: null,
        column: null,
        severity: "error",
        message: `Invalid variable name '${variable.name}'. Use letters, digits, and underscores starting with a letter or '_'.`,
      });
    } else if (varNames.has(variable.name)) {
      diagnostics.push({
        node_id: null,
        line: null,
        column: null,
        severity: "error",
        message: `Duplicate variable '${variable.name}'.`,
      });
    } else {
      varNames.add(variable.name);
    }
  }

  // 2. Validate nodes & duplicate event handlers
  for (const node of graph.nodes) {
    if (nodeMap.has(node.id)) {
      diagnostics.push({
        node_id: node.id,
        line: null,
        column: null,
        severity: "error",
        message: `Duplicate node id '${node.id}'.`,
      });
      continue;
    }
    nodeMap.set(node.id, node);

    const spec = NODE_SPECS[node.kind.type];
    if (!spec) {
      diagnostics.push({
        node_id: node.id,
        line: null,
        column: null,
        severity: "error",
        message: `Unknown node kind '${(node.kind as { type: string }).type}'.`,
      });
      continue;
    }

    if (spec.category === "Events") {
      if (seenEventTypes.has(node.kind.type)) {
        diagnostics.push({
          node_id: node.id,
          line: null,
          column: null,
          severity: "error",
          message: `Duplicate '${spec.label}' event handler. Only one per script is allowed.`,
        });
      } else {
        seenEventTypes.set(node.kind.type, node.id);
      }
    }

    if (node.kind.type === "get_var" || node.kind.type === "set_var") {
      if (!isValidIdentifier(node.kind.name)) {
        diagnostics.push({
          node_id: node.id,
          line: null,
          column: null,
          severity: "error",
          message: `Invalid variable identifier '${node.kind.name}'.`,
        });
      } else if (!varNames.has(node.kind.name)) {
        diagnostics.push({
          node_id: node.id,
          line: null,
          column: null,
          severity: "error",
          message: `Variable '${node.kind.name}' is not declared in Variables.`,
        });
      }
    }
  }

  // 3. Validate edges & collect exec/data adjacency for cycle checks
  const execAdj = new Map<string, string[]>();
  const dataAdj = new Map<string, string[]>();
  for (const edge of graph.edges) {
    const fromNode = nodeMap.get(edge.from_node);
    const toNode = nodeMap.get(edge.to_node);
    if (!fromNode || !toNode) {
      diagnostics.push({
        node_id: fromNode ? fromNode.id : toNode ? toNode.id : null,
        line: null,
        column: null,
        severity: "error",
        message: `Edge '${edge.id}' references missing node (${edge.from_node} -> ${edge.to_node}).`,
      });
      continue;
    }

    const fromPin = NODE_SPECS[fromNode.kind.type]?.outputs.find(
      (p) => p.name === edge.from_pin,
    );
    const toPin = NODE_SPECS[toNode.kind.type]?.inputs.find(
      (p) => p.name === edge.to_pin,
    );
    if (!fromPin || !toPin) {
      diagnostics.push({
        node_id: !fromPin ? fromNode.id : toNode.id,
        line: null,
        column: null,
        severity: "error",
        message: `Edge '${edge.id}' references unknown pin (${edge.from_node}.${edge.from_pin} -> ${edge.to_node}.${edge.to_pin}).`,
      });
      continue;
    }
    if (!arePinKindsCompatible(fromPin.kind, toPin.kind)) {
      diagnostics.push({
        node_id: toNode.id,
        line: null,
        column: null,
        severity: "error",
        message: `Incompatible pin types on edge '${edge.id}' (${fromPin.kind} -> ${toPin.kind}).`,
      });
      continue;
    }

    const adj = fromPin.kind === "exec" ? execAdj : dataAdj;
    const list = adj.get(edge.from_node) ?? [];
    list.push(edge.to_node);
    adj.set(edge.from_node, list);
  }

  // 4. Detect exec cycles & data cycles
  const detectCycles = (
    adj: Map<string, string[]>,
    kindLabel: "Execution" | "Data",
  ) => {
    // 0 = unvisited, 1 = visiting, 2 = visited
    const state = new Map<string, number>();
    const reported = new Set<string>();
    const dfs = (id: string) => {
      state.set(id, 1);
      for (const nextId of adj.get(id) ?? []) {
        const nextState = state.get(nextId) ?? 0;
        if (nextState === 1) {
          if (!reported.has(nextId)) {
            reported.add(nextId);
            diagnostics.push({
              node_id: nextId,
              line: null,
              column: null,
              severity: "error",
              message: `${kindLabel} cycle detected involving node '${nextId}'.`,
            });
          }
        } else if (nextState === 0) {
          dfs(nextId);
        }
      }
      state.set(id, 2);
    };
    for (const node of graph.nodes) {
      if ((state.get(node.id) ?? 0) === 0) {
        dfs(node.id);
      }
    }
  };

  detectCycles(execAdj, "Execution");
  detectCycles(dataAdj, "Data");

  return diagnostics;
}

/**
 * Returns sorted 1-based line numbers in the generated Rhai source mapped to `nodeId`.
 */
export function linesForNode(
  lineToNode: Record<string, string> | null | undefined,
  nodeId: string | null | undefined,
): number[] {
  if (!lineToNode || !nodeId) {
    return [];
  }
  const lines: number[] = [];
  for (const [rawLine, mappedNodeId] of Object.entries(lineToNode)) {
    if (mappedNodeId === nodeId) {
      const lineNum = Number(rawLine);
      if (Number.isInteger(lineNum) && lineNum > 0) {
        lines.push(lineNum);
      }
    }
  }
  lines.sort((a, b) => a - b);
  return lines;
}

/**
 * Returns the node ID responsible for a 1-based line number in the generated Rhai source.
 */
export function nodeForLine(
  lineToNode: Record<string, string> | null | undefined,
  line: number,
): string | null {
  if (!lineToNode || !Number.isInteger(line) || line <= 0) {
    return null;
  }
  return lineToNode[String(line)] ?? null;
}

/**
 * Normalizes a user-provided script file name into a safe assets-relative `.rhai` path.
 * Returns `null` if invalid or attempting path traversal.
 */
export function normalizeVisualScriptPath(
  rawName: string,
  folder = "",
): string | null {
  const cleaned = rawName.trim().replace(/\\/g, "/").replace(/^\/+|\/+$/g, "");
  if (!cleaned) {
    return null;
  }
  const withExt = cleaned.toLowerCase().endsWith(".rhai")
    ? cleaned
    : `${cleaned}.rhai`;
  const cleanFolder = folder.trim().replace(/\\/g, "/").replace(/^\/+|\/+$/g, "");
  const combined =
    withExt.includes("/") || !cleanFolder
      ? withExt
      : `${cleanFolder}/${withExt}`;
  const segments = combined.split("/");
  for (const seg of segments) {
    if (
      !seg ||
      seg === "." ||
      seg === ".." ||
      seg.startsWith(".") ||
      /[\\:*?"<>|]/.test(seg)
    ) {
      return null;
    }
  }
  return combined;
}
