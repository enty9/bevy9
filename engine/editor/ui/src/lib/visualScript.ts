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
    inputs: [
      { name: "origin", label: "Origin", kind: "vec3", optional: true },
      { name: "direction", label: "Direction", kind: "vec3", optional: true },
      { name: "max_distance", label: "Max Dist", kind: "float", optional: true },
    ],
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

const EVENT_SORT_ORDER: Partial<Record<VisualNodeType, number>> = {
  on_start: 0,
  on_update: 1,
  on_fixed_update: 2,
  on_collision: 3,
  on_trigger_enter: 4,
  on_trigger_exit: 5,
  on_animation_event: 6,
};

const EXEC_OUTPUT_PINS = new Set([
  "exec",
  "then",
  "else",
  "next",
  "body",
  "completed",
  "then_0",
  "then_1",
  "then_2",
]);

function isExecNodeType(type: VisualNodeType): boolean {
  const spec = NODE_SPECS[type];
  return (
    spec.inputs.some((p) => p.kind === "exec") ||
    spec.outputs.some((p) => p.kind === "exec")
  );
}

function estimateNodeHeight(type: VisualNodeType): number {
  switch (type) {
    case "on_start":
    case "play_emitter":
    case "despawn_self":
      return 92;
    case "on_update":
    case "on_fixed_update":
    case "on_collision":
    case "on_trigger_enter":
    case "on_trigger_exit":
    case "on_animation_event":
    case "get_var":
    case "literal":
    case "not":
    case "input_pressed":
    case "input_just_pressed":
    case "input_axis_1d":
    case "rotate_y":
    case "play_audio":
    case "play_sprite_animation":
    case "play_model_animation":
    case "log":
      return 116;
    case "branch":
    case "while":
    case "sequence":
    case "set_var":
    case "get_prop":
    case "get_field":
    case "make_vec2":
    case "break_vec3":
    case "input_axis_2d":
    case "apply_impulse_2d":
    case "move_character_2d":
    case "emit_event":
      return 148;
    case "for_range":
    case "binary_op":
    case "make_vec3":
    case "set_field":
    case "apply_impulse_3d":
    case "move_character_3d":
      return 176;
    case "translate":
    case "set_position":
    case "spawn_prefab":
      return 196;
    case "raycast_3d":
      return 210;
  }
}

export function autoLayoutGraph(graph: VisualScriptGraph): VisualScriptGraph {
  if (graph.nodes.length === 0) {
    return graph;
  }

  const nodeById = new Map<string, VisualNode>();
  for (const node of graph.nodes) {
    nodeById.set(node.id, node);
  }

  const execOut = new Map<string, Array<{ pin: string; dst: string }>>();
  const dataIn = new Map<string, string[]>();
  const allOut = new Map<string, string[]>();

  for (const edge of graph.edges) {
    if (!nodeById.has(edge.from_node) || !nodeById.has(edge.to_node)) {
      continue;
    }
    const outs = allOut.get(edge.from_node) ?? [];
    outs.push(edge.to_node);
    allOut.set(edge.from_node, outs);

    if (EXEC_OUTPUT_PINS.has(edge.from_pin)) {
      const list = execOut.get(edge.from_node) ?? [];
      list.push({ pin: edge.from_pin, dst: edge.to_node });
      execOut.set(edge.from_node, list);
    } else {
      const list = dataIn.get(edge.to_node) ?? [];
      list.push(edge.from_node);
      dataIn.set(edge.to_node, list);
    }
  }

  const eventNodes = graph.nodes
    .filter((n) => EVENT_SORT_ORDER[n.kind.type] !== undefined)
    .sort((a, b) => {
      const ka = EVENT_SORT_ORDER[a.kind.type] ?? 99;
      const kb = EVENT_SORT_ORDER[b.kind.type] ?? 99;
      return ka !== kb ? ka - kb : a.id.localeCompare(b.id);
    });

  const assigned = new Set<string>();
  const lanes: string[][] = [];

  for (const ev of eventNodes) {
    const laneNodes: string[] = [ev.id];
    const laneSet = new Set<string>([ev.id]);
    const execQueue: string[] = [ev.id];
    let qIdx = 0;

    while (qIdx < execQueue.length) {
      const cur = execQueue[qIdx++];
      for (const { dst } of execOut.get(cur) ?? []) {
        if (!assigned.has(dst) && !laneSet.has(dst)) {
          laneSet.add(dst);
          laneNodes.push(dst);
          execQueue.push(dst);
        }
      }
    }

    const dataQueue: string[] = [...laneNodes];
    let dqIdx = 0;
    while (dqIdx < dataQueue.length) {
      const cur = dataQueue[dqIdx++];
      for (const src of dataIn.get(cur) ?? []) {
        const srcNode = nodeById.get(src);
        if (
          srcNode &&
          EVENT_SORT_ORDER[srcNode.kind.type] === undefined &&
          !assigned.has(src) &&
          !laneSet.has(src)
        ) {
          laneSet.add(src);
          laneNodes.push(src);
          dataQueue.push(src);
        }
      }
    }

    for (const id of laneNodes) {
      assigned.add(id);
    }
    lanes.push(laneNodes);
  }

  const orphans = graph.nodes.map((n) => n.id).filter((id) => !assigned.has(id));
  if (orphans.length > 0) {
    lanes.push(orphans);
  }

  const COL_SPACING = 300;
  const BASE_X = 60;
  const LANE_GAP = 72;
  const ROW_GAP = 32;

  const positions = new Map<string, { x: number; y: number }>();
  let laneTopY = 60;

  for (const lane of lanes) {
    const laneSet = new Set(lane);
    const col = new Map<string, number>(lane.map((id) => [id, 0]));
    const maxIters = Math.max(1, lane.length);

    for (let iter = 0; iter < maxIters; iter += 1) {
      let changed = false;
      for (const u of lane) {
        const uCol = col.get(u) ?? 0;
        for (const v of allOut.get(u) ?? []) {
          if (laneSet.has(v) && (col.get(v) ?? 0) < uCol + 1) {
            col.set(v, uCol + 1);
            changed = true;
          }
        }
      }
      // Keep Branch `next` / loop `completed` continuations right of their branch/loop body.
      for (const u of lane) {
        const nexts = execOut.get(u);
        if (!nexts) continue;
        const contEntry = nexts.find(
          (e) => e.pin === "next" || e.pin === "completed",
        );
        if (!contEntry || !laneSet.has(contEntry.dst)) continue;
        const cont = contEntry.dst;

        const contReach = new Set<string>([cont]);
        const cq: string[] = [cont];
        for (let ci = 0; ci < cq.length; ci += 1) {
          for (const { dst } of execOut.get(cq[ci]) ?? []) {
            if (laneSet.has(dst) && !contReach.has(dst)) {
              contReach.add(dst);
              cq.push(dst);
            }
          }
        }

        let maxBodyCol = col.get(u) ?? 0;
        const visitedBody = new Set<string>();
        const bq: string[] = [];
        for (const { pin, dst } of nexts) {
          if (
            (pin === "then" || pin === "else" || pin === "body") &&
            laneSet.has(dst) &&
            !contReach.has(dst) &&
            !visitedBody.has(dst)
          ) {
            visitedBody.add(dst);
            bq.push(dst);
          }
        }
        for (let bi = 0; bi < bq.length; bi += 1) {
          const b = bq[bi];
          maxBodyCol = Math.max(maxBodyCol, col.get(b) ?? 0);
          for (const { dst } of execOut.get(b) ?? []) {
            if (laneSet.has(dst) && !contReach.has(dst) && !visitedBody.has(dst)) {
              visitedBody.add(dst);
              bq.push(dst);
            }
          }
        }

        if ((col.get(cont) ?? 0) < maxBodyCol + 1) {
          col.set(cont, maxBodyCol + 1);
          changed = true;
        }
      }
      if (!changed) break;
    }

    const execRow = new Map<string, number>();
    if (lane.length > 0) {
      const root = lane[0];
      execRow.set(root, 0);
      const q: string[] = [root];
      for (let qi = 0; qi < q.length; qi += 1) {
        const cur = q[qi];
        const curRow = execRow.get(cur) ?? 0;
        for (const { pin, dst } of execOut.get(cur) ?? []) {
          if (!laneSet.has(dst) || execRow.has(dst)) continue;
          const delta =
            pin === "else" || pin === "body" || pin === "then_1"
              ? 1
              : pin === "then_2"
                ? 2
                : 0;
          execRow.set(dst, curRow + delta);
          q.push(dst);
        }
      }
    }

    const execGroups = new Map<string, { row: number; col: number; ids: string[] }>();
    const dataGroups = new Map<number, string[]>();
    let maxExecRow = 0;

    for (const id of lane) {
      const c = col.get(id) ?? 0;
      const node = nodeById.get(id)!;
      if (isExecNodeType(node.kind.type)) {
        const r = execRow.get(id) ?? 0;
        maxExecRow = Math.max(maxExecRow, r);
        const key = `${r}:${c}`;
        const group = execGroups.get(key) ?? { row: r, col: c, ids: [] };
        group.ids.push(id);
        execGroups.set(key, group);
      } else {
        const list = dataGroups.get(c) ?? [];
        list.push(id);
        dataGroups.set(c, list);
      }
    }

    const execRowY = new Map<number, number>();
    let cursorY = laneTopY;
    for (let r = 0; r <= maxExecRow; r += 1) {
      execRowY.set(r, cursorY);
      let maxStackH = 0;
      for (const group of execGroups.values()) {
        if (group.row !== r) continue;
        const stackH = group.ids.reduce(
          (acc, id) => acc + estimateNodeHeight(nodeById.get(id)!.kind.type) + ROW_GAP,
          0,
        );
        maxStackH = Math.max(maxStackH, stackH);
      }
      if (maxStackH > 0) {
        cursorY += maxStackH;
      }
    }

    let laneBottom = cursorY;
    for (const group of execGroups.values()) {
      const x = BASE_X + group.col * COL_SPACING;
      let y = execRowY.get(group.row) ?? laneTopY;
      for (const id of group.ids) {
        positions.set(id, { x: Math.round(x), y: Math.round(y) });
        y += estimateNodeHeight(nodeById.get(id)!.kind.type) + ROW_GAP;
        laneBottom = Math.max(laneBottom, y);
      }
    }

    const dataTopY = laneBottom > laneTopY ? laneBottom + 8 : laneTopY;
    const sortedDataCols = [...dataGroups.keys()].sort((a, b) => a - b);
    for (const c of sortedDataCols) {
      const x = BASE_X + c * COL_SPACING;
      let y = dataTopY;
      for (const id of dataGroups.get(c) ?? []) {
        positions.set(id, { x: Math.round(x), y: Math.round(y) });
        y += estimateNodeHeight(nodeById.get(id)!.kind.type) + ROW_GAP;
        laneBottom = Math.max(laneBottom, y);
      }
    }

    laneTopY = laneBottom + LANE_GAP;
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
 * Returns the 1-based line number containing character offset `offset` in `source`.
 */
export function lineNumberAtOffset(source: string, offset: number): number {
  const clamped = Math.max(0, Math.min(offset, source.length));
  let line = 1;
  for (let i = 0; i < clamped; i += 1) {
    if (source.charCodeAt(i) === 10) {
      line += 1;
    }
  }
  return line;
}

/**
 * Returns the 0-based character offset of the start of 1-based `line` in `source`.
 */
export function offsetForLine(source: string, line: number): number {
  if (line <= 1) {
    return 0;
  }
  let current = 1;
  for (let i = 0; i < source.length; i += 1) {
    if (source.charCodeAt(i) === 10) {
      current += 1;
      if (current === line) {
        return i + 1;
      }
    }
  }
  return source.length;
}

export interface TextEditResult {
  text: string;
  selectionStart: number;
  selectionEnd: number;
}

export interface TextHistorySnapshot {
  text: string;
  selectionStart: number;
  selectionEnd: number;
}

export type TextHistoryEditKind = "typing" | "discrete" | "external";

export interface TextHistoryState {
  undoStack: TextHistorySnapshot[];
  present: TextHistorySnapshot;
  redoStack: TextHistorySnapshot[];
  lastEditKind: TextHistoryEditKind | null;
  lastTypingOp: "insert" | "backspace" | "delete" | null;
  lastEditAt: number;
  maxEntries: number;
}

export interface TextHistoryPushOptions {
  now?: number;
  coalesceMs?: number;
  preEditSelection?: { start: number; end: number };
}

export interface TextHistoryStepResult {
  state: TextHistoryState;
  changed: boolean;
}

const DISCRETE_BEFORE_INPUT_TYPES = new Set([
  "insertFromPaste",
  "insertFromPasteAsQuotation",
  "insertFromDrop",
  "insertFromYank",
  "insertReplacementText",
  "insertLineBreak",
  "insertParagraph",
  "deleteByCut",
  "deleteByDrag",
  "deleteWordBackward",
  "deleteWordForward",
  "deleteSoftLineBackward",
  "deleteSoftLineForward",
  "deleteHardLineBackward",
  "deleteHardLineForward",
  "deleteEntireSoftLine",
]);

/**
 * Classifies a DOM `beforeinput` `inputType` into `"discrete"` (always its own undo step)
 * vs `"typing"` (eligible for single-character burst coalescing).
 */
export function classifyBeforeInputEditKind(inputType: string): TextHistoryEditKind {
  return DISCRETE_BEFORE_INPUT_TYPES.has(inputType) ? "discrete" : "typing";
}

/**
 * Matches a keyboard shortcut letter across both Latin remapped layouts (QWERTY/QWERTZ/AZERTY/Dvorak)
 * and non-Latin layouts (e.g. Russian/Cyrillic where `key` is non-ASCII and `code` is physical `KeyZ`).
 */
export function matchesShortcutKey(
  key: string,
  code: string,
  expectedLetter: string,
  expectedCode: string,
): boolean {
  if (/^[a-z]$/i.test(key)) {
    return key.toLowerCase() === expectedLetter.toLowerCase();
  }
  return code === expectedCode;
}

function clampSelection(
  textLength: number,
  selectionStart: number,
  selectionEnd: number,
): { selectionStart: number; selectionEnd: number } {
  const start = Math.max(0, Math.min(Math.trunc(selectionStart), textLength));
  const end = Math.max(start, Math.min(Math.trunc(selectionEnd), textLength));
  return { selectionStart: start, selectionEnd: end };
}

function classifySingleCharTypingOp(
  prev: TextHistorySnapshot,
  next: TextHistorySnapshot,
): "insert" | "backspace" | "delete" | null {
  if (
    prev.selectionStart !== prev.selectionEnd ||
    next.selectionStart !== next.selectionEnd
  ) {
    return null;
  }
  const delta = next.text.length - prev.text.length;
  if (delta === 1 && next.selectionStart === prev.selectionStart + 1) {
    const pos = prev.selectionStart;
    const inserted = next.text[pos];
    if (
      inserted !== "\n" &&
      inserted !== "\r" &&
      prev.text.slice(0, pos) === next.text.slice(0, pos) &&
      prev.text.slice(pos) === next.text.slice(pos + 1)
    ) {
      return "insert";
    }
    return null;
  }
  if (delta === -1) {
    // Backspace: deleted character immediately before previous caret
    if (next.selectionStart === prev.selectionStart - 1) {
      const pos = next.selectionStart;
      const deleted = prev.text[pos];
      if (
        deleted !== "\n" &&
        deleted !== "\r" &&
        prev.text.slice(0, pos) === next.text.slice(0, pos) &&
        prev.text.slice(pos + 1) === next.text.slice(pos)
      ) {
        return "backspace";
      }
      return null;
    }
    // Forward Delete: deleted character immediately at previous caret
    if (next.selectionStart === prev.selectionStart) {
      const pos = prev.selectionStart;
      const deleted = prev.text[pos];
      if (
        deleted !== "\n" &&
        deleted !== "\r" &&
        prev.text.slice(0, pos) === next.text.slice(0, pos) &&
        prev.text.slice(pos + 1) === next.text.slice(pos)
      ) {
        return "delete";
      }
      return null;
    }
  }
  return null;
}

/**
 * Creates a fresh undo/redo history state for the Rhai code editor.
 */
export function createTextHistory(
  text: string,
  selectionStart = 0,
  selectionEnd = selectionStart,
  maxEntries = 200,
): TextHistoryState {
  const clamped = clampSelection(text.length, selectionStart, selectionEnd);
  return {
    undoStack: [],
    present: {
      text,
      selectionStart: clamped.selectionStart,
      selectionEnd: clamped.selectionEnd,
    },
    redoStack: [],
    lastEditKind: null,
    lastTypingOp: null,
    lastEditAt: 0,
    maxEntries: Math.max(1, Math.trunc(maxEntries)),
  };
}

/**
 * Updates only the current snapshot's selection/caret range without creating an undo entry.
 * Moving the caret away breaks active typing coalescing so subsequent edits form a new step.
 */
export function updateTextHistorySelection(
  state: TextHistoryState,
  selectionStart: number,
  selectionEnd: number,
): TextHistoryState {
  const clamped = clampSelection(
    state.present.text.length,
    selectionStart,
    selectionEnd,
  );
  if (
    clamped.selectionStart === state.present.selectionStart &&
    clamped.selectionEnd === state.present.selectionEnd
  ) {
    return state;
  }
  return {
    ...state,
    present: {
      ...state.present,
      selectionStart: clamped.selectionStart,
      selectionEnd: clamped.selectionEnd,
    },
    lastTypingOp: null,
  };
}

/**
 * Records a text edit into undo history, preserving text and selection ranges.
 * Consecutive single-character typing bursts coalesce within `coalesceMs`; discrete edits
 * (Tab, Shift+Tab, Enter auto-indent, paste, multi-char replacements) and external graph
 * updates always create distinct undo steps.
 */
export function pushTextHistory(
  state: TextHistoryState,
  next: TextHistorySnapshot,
  kind: TextHistoryEditKind,
  options?: TextHistoryPushOptions,
): TextHistoryState {
  const now = options?.now ?? Date.now();
  const coalesceMs = options?.coalesceMs ?? 600;
  const clampedNextSel = clampSelection(
    next.text.length,
    next.selectionStart,
    next.selectionEnd,
  );
  const nextSnapshot: TextHistorySnapshot = {
    text: next.text,
    selectionStart: clampedNextSel.selectionStart,
    selectionEnd: clampedNextSel.selectionEnd,
  };

  if (nextSnapshot.text === state.present.text) {
    return updateTextHistorySelection(
      state,
      nextSnapshot.selectionStart,
      nextSnapshot.selectionEnd,
    );
  }

  let beforeSnapshot = state.present;
  let selectionMovedBeforeEdit = false;
  if (options?.preEditSelection) {
    const preClamped = clampSelection(
      state.present.text.length,
      options.preEditSelection.start,
      options.preEditSelection.end,
    );
    selectionMovedBeforeEdit =
      preClamped.selectionStart !== state.present.selectionStart ||
      preClamped.selectionEnd !== state.present.selectionEnd;
    beforeSnapshot = {
      text: state.present.text,
      selectionStart: preClamped.selectionStart,
      selectionEnd: preClamped.selectionEnd,
    };
  }

  const typingOp =
    kind === "typing"
      ? classifySingleCharTypingOp(beforeSnapshot, nextSnapshot)
      : null;

  const canCoalesce =
    kind === "typing" &&
    typingOp !== null &&
    !selectionMovedBeforeEdit &&
    state.lastEditKind === "typing" &&
    state.lastTypingOp === typingOp &&
    state.undoStack.length > 0 &&
    now - state.lastEditAt >= 0 &&
    now - state.lastEditAt <= coalesceMs;

  if (canCoalesce) {
    return {
      ...state,
      present: nextSnapshot,
      redoStack: [],
      lastEditKind: "typing",
      lastTypingOp: typingOp,
      lastEditAt: now,
    };
  }

  const nextUndo =
    state.undoStack.length >= state.maxEntries
      ? [...state.undoStack.slice(state.undoStack.length - state.maxEntries + 1), beforeSnapshot]
      : [...state.undoStack, beforeSnapshot];

  return {
    ...state,
    undoStack: nextUndo,
    present: nextSnapshot,
    redoStack: [],
    lastEditKind: kind,
    lastTypingOp: kind === "typing" ? typingOp : null,
    lastEditAt: now,
  };
}

/**
 * Steps backward one entry in text history, restoring both text and caret/selection.
 */
export function undoTextHistory(state: TextHistoryState): TextHistoryStepResult {
  if (state.undoStack.length === 0) {
    return { state, changed: false };
  }
  const previous = state.undoStack[state.undoStack.length - 1];
  const nextRedo =
    state.redoStack.length >= state.maxEntries
      ? [...state.redoStack.slice(state.redoStack.length - state.maxEntries + 1), state.present]
      : [...state.redoStack, state.present];
  return {
    state: {
      ...state,
      undoStack: state.undoStack.slice(0, -1),
      present: previous,
      redoStack: nextRedo,
      lastEditKind: null,
      lastTypingOp: null,
      lastEditAt: 0,
    },
    changed: true,
  };
}

/**
 * Steps forward one entry in text history, restoring both text and caret/selection.
 */
export function redoTextHistory(state: TextHistoryState): TextHistoryStepResult {
  if (state.redoStack.length === 0) {
    return { state, changed: false };
  }
  const next = state.redoStack[state.redoStack.length - 1];
  const nextUndo =
    state.undoStack.length >= state.maxEntries
      ? [...state.undoStack.slice(state.undoStack.length - state.maxEntries + 1), state.present]
      : [...state.undoStack, state.present];
  return {
    state: {
      ...state,
      undoStack: nextUndo,
      present: next,
      redoStack: state.redoStack.slice(0, -1),
      lastEditKind: null,
      lastTypingOp: null,
      lastEditAt: 0,
    },
    changed: true,
  };
}

export function canUndoTextHistory(state: TextHistoryState): boolean {
  return state.undoStack.length > 0;
}

export function canRedoTextHistory(state: TextHistoryState): boolean {
  return state.redoStack.length > 0;
}

export interface NodePositionOverride {
  x: number;
  y: number;
  nodeType?: VisualNodeType;
}

/**
 * Re-applies locally dragged node coordinates onto a freshly decompiled graph so
 * debounced or in-flight Rhai -> Graph sync responses never snap moved nodes back to old positions.
 * When `nodeType` is recorded on an override, coordinates are only applied if the node still has
 * the same kind (preventing a newly created node that reuses an auto-generated ID from inheriting
 * an unrelated deleted node's position).
 */
export function preserveNodePositions(
  graph: VisualScriptGraph,
  overrides: ReadonlyMap<string, NodePositionOverride>,
): VisualScriptGraph {
  if (overrides.size === 0) {
    return graph;
  }
  let changed = false;
  const nodes = graph.nodes.map((node) => {
    const pos = overrides.get(node.id);
    if (!pos || (pos.nodeType !== undefined && pos.nodeType !== node.kind.type)) {
      return node;
    }
    const rx = Math.round(pos.x);
    const ry = Math.round(pos.y);
    if (node.x === rx && node.y === ry) {
      return node;
    }
    changed = true;
    return { ...node, x: rx, y: ry };
  });
  return changed ? { ...graph, nodes } : graph;
}

export interface QueuedGraphMutation {
  updater: (prev: VisualScriptGraph) => VisualScriptGraph | null;
  onApplied?: (next: VisualScriptGraph) => void;
  onRejected?: () => void;
}

export interface QueuedGraphMutationsResult {
  graph: VisualScriptGraph;
  mutated: boolean;
  appliedCallbacks: Array<() => void>;
  rejectedCallbacks: Array<() => void>;
}

/**
 * Folds a queue of pending graph mutations sequentially onto a freshly flushed graph so rapid
 * concurrent edits (e.g. clicking `+Get` then `+Set` before async `vscriptDecompile` resolves)
 * are all preserved in order instead of dropping earlier mutations.
 */
export function applyQueuedGraphMutations(
  baseGraph: VisualScriptGraph,
  mutations: readonly QueuedGraphMutation[],
): QueuedGraphMutationsResult {
  let current = baseGraph;
  let mutated = false;
  const appliedCallbacks: Array<() => void> = [];
  const rejectedCallbacks: Array<() => void> = [];

  for (const item of mutations) {
    const next = item.updater(current);
    if (next) {
      current = next;
      mutated = true;
      if (item.onApplied) {
        const snapshot = next;
        const cb = item.onApplied;
        appliedCallbacks.push(() => cb(snapshot));
      }
    } else if (item.onRejected) {
      rejectedCallbacks.push(item.onRejected);
    }
  }

  return {
    graph: current,
    mutated,
    appliedCallbacks,
    rejectedCallbacks,
  };
}

/**
 * Resolves a diagnostic to a node ID that actually exists in the currently displayed graph,
 * falling back to `lineToNode` if `diag.node_id` came from a discarded decompile graph.
 */
export function resolveDiagnosticNodeId(
  diag: Pick<VisualDiagnostic, "node_id" | "line">,
  lineToNode: Record<string, string> | null | undefined,
  validNodeIds: ReadonlySet<string>,
): string | null {
  if (diag.node_id && validNodeIds.has(diag.node_id)) {
    return diag.node_id;
  }
  if (diag.line != null) {
    const mapped = nodeForLine(lineToNode, diag.line);
    if (mapped && validNodeIds.has(mapped)) {
      return mapped;
    }
  }
  return null;
}

function stripTrailingLineComment(line: string): string {
  let quote: string | null = null;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i];
    if (quote !== null) {
      if (ch === "\\") {
        i += 1;
      } else if (ch === quote) {
        quote = null;
      }
      continue;
    }
    if (ch === '"' || ch === "`") {
      quote = ch;
    } else if (ch === "/" && line[i + 1] === "/") {
      return line.slice(0, i);
    }
  }
  return line;
}

/**
 * Applies Tab / Shift+Tab 4-space indentation to a single caret or multi-line selection.
 */
export function applyTabIndent(
  source: string,
  selectionStart: number,
  selectionEnd: number,
  outdent = false,
): TextEditResult {
  const indent = "    ";
  const start = Math.max(0, Math.min(selectionStart, source.length));
  const end = Math.max(start, Math.min(selectionEnd, source.length));

  if (!outdent && start === end) {
    const text = source.slice(0, start) + indent + source.slice(end);
    return {
      text,
      selectionStart: start + indent.length,
      selectionEnd: start + indent.length,
    };
  }

  const lineStart = start === 0 ? 0 : source.lastIndexOf("\n", start - 1) + 1;
  const endLookup = end > start && source.charCodeAt(end - 1) === 10 ? end - 1 : end;
  const lineEndRaw = source.indexOf("\n", endLookup);
  const lineEnd = lineEndRaw === -1 ? source.length : lineEndRaw;

  const block = source.slice(lineStart, lineEnd);
  const lines = block.split("\n");
  let firstDelta = 0;
  let totalDelta = 0;

  const updatedLines = lines.map((line, idx) => {
    if (!outdent) {
      if (idx === 0) firstDelta = indent.length;
      totalDelta += indent.length;
      return indent + line;
    }
    let remove = 0;
    if (line.startsWith("\t")) {
      remove = 1;
    } else {
      while (remove < 4 && line.charCodeAt(remove) === 32) {
        remove += 1;
      }
    }
    if (idx === 0) firstDelta = -remove;
    totalDelta -= remove;
    return line.slice(remove);
  });

  const text = source.slice(0, lineStart) + updatedLines.join("\n") + source.slice(lineEnd);
  const nextStart = Math.max(lineStart, start + firstDelta);
  const nextEnd = Math.max(nextStart, end + totalDelta);
  return { text, selectionStart: nextStart, selectionEnd: nextEnd };
}

/**
 * Inserts a newline at the selection preserving current line indentation and adding
 * an extra 4 spaces after `{` (including before trailing `// @node:...` comments).
 */
export function applyNewlineAutoIndent(
  source: string,
  selectionStart: number,
  selectionEnd: number,
): TextEditResult {
  const start = Math.max(0, Math.min(selectionStart, source.length));
  const end = Math.max(start, Math.min(selectionEnd, source.length));
  const lineStart = start === 0 ? 0 : source.lastIndexOf("\n", start - 1) + 1;
  const linePrefix = source.slice(lineStart, start);
  const indentMatch = /^[ \t]*/.exec(linePrefix);
  const baseIndent = indentMatch ? indentMatch[0] : "";
  const codeBefore = stripTrailingLineComment(linePrefix).trimEnd();
  const opensBrace = codeBefore.endsWith("{");
  const nextNewline = source.indexOf("\n", end);
  const restOfCurrentLine = source.slice(end, nextNewline === -1 ? source.length : nextNewline);
  const closesBraceSameLine = /^[ \t]*\}/.test(restOfCurrentLine);

  if (opensBrace && closesBraceSameLine) {
    const insertion = `\n${baseIndent}    \n${baseIndent}`;
    const text = source.slice(0, start) + insertion + source.slice(end);
    const caret = start + 1 + baseIndent.length + 4;
    return { text, selectionStart: caret, selectionEnd: caret };
  }

  const extra = opensBrace ? "    " : "";
  const insertion = `\n${baseIndent}${extra}`;
  const text = source.slice(0, start) + insertion + source.slice(end);
  const caret = start + insertion.length;
  return { text, selectionStart: caret, selectionEnd: caret };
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
