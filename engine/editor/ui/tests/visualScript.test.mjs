import assert from "node:assert/strict";
import test from "node:test";
import {
  addEdge,
  addNode,
  addVariable,
  autoLayoutGraph,
  coerceLiteralType,
  createStarterGraph,
  defaultLiteralForType,
  disconnectInputPin,
  linesForNode,
  NODE_SPEC_LIST,
  NODE_SPECS,
  nodeForLine,
  normalizeVisualScriptPath,
  removeEdge,
  removeNode,
  resolvePinKind,
  updateVariable,
  validateVisualGraph,
  VISUAL_NODE_CATEGORIES,
  VISUAL_SCRIPT_VERSION,
} from "../src/lib/visualScript.ts";

const EXPECTED_NODE_TYPES = [
  // Events (7)
  "on_start",
  "on_update",
  "on_fixed_update",
  "on_collision",
  "on_trigger_enter",
  "on_trigger_exit",
  "on_animation_event",
  // Control Flow (4)
  "branch",
  "for_range",
  "while",
  "sequence",
  // Variables & Properties (3)
  "get_var",
  "set_var",
  "get_prop",
  // Literals & Math / Logic (6)
  "literal",
  "binary_op",
  "not",
  "make_vec2",
  "make_vec3",
  "break_vec3",
  // Transform / Entity (5)
  "translate",
  "set_position",
  "rotate_y",
  "get_field",
  "set_field",
  // Input (4)
  "input_pressed",
  "input_just_pressed",
  "input_axis_1d",
  "input_axis_2d",
  // Physics (5)
  "apply_impulse_2d",
  "apply_impulse_3d",
  "move_character_2d",
  "move_character_3d",
  "raycast_3d",
  // Audio (2)
  "play_audio",
  "play_emitter",
  // Animation (2)
  "play_sprite_animation",
  "play_model_animation",
  // World / Events / Debug (4)
  "emit_event",
  "spawn_prefab",
  "despawn_self",
  "log",
];

test("node catalog contains all 42 frozen VisualNodeKind variants with consistent specs", () => {
  assert.equal(NODE_SPEC_LIST.length, EXPECTED_NODE_TYPES.length);
  for (const type of EXPECTED_NODE_TYPES) {
    const spec = NODE_SPECS[type];
    assert.ok(spec, `Missing spec for node type '${type}'`);
    assert.equal(spec.type, type);
    assert.ok(
      VISUAL_NODE_CATEGORIES.includes(spec.category),
      `Invalid category '${spec.category}' on '${type}'`,
    );
    const kind = spec.createDefaultKind();
    assert.equal(kind.type, type);
  }

  // Spot-check critical pin names from frozen contract
  assert.deepEqual(
    NODE_SPECS.branch.outputs.map((p) => p.name),
    ["then", "else", "next"],
  );
  assert.deepEqual(
    NODE_SPECS.for_range.outputs.map((p) => p.name),
    ["body", "completed", "index"],
  );
  assert.deepEqual(
    NODE_SPECS.sequence.outputs.map((p) => p.name),
    ["then_0", "then_1", "then_2"],
  );
  assert.deepEqual(
    NODE_SPECS.input_axis_2d.outputs.map((p) => p.name),
    ["x", "y", "vec"],
  );
  assert.deepEqual(
    NODE_SPECS.raycast_3d.outputs.map((p) => p.name),
    ["hit", "distance"],
  );
  assert.deepEqual(
    NODE_SPECS.despawn_self.outputs.map((p) => p.name),
    [],
  );
});

test("edge connection enforces single-target on data inputs and exec outputs while allowing exec fan-in and data fan-out", () => {
  let g = { version: VISUAL_SCRIPT_VERSION, variables: [], nodes: [], edges: [] };
  let start, upd, branch, logA, logB, lit1, lit2, mul1, mul2;

  ({ graph: g, node: start } = addNode(g, "on_start", 0, 0));
  ({ graph: g, node: upd } = addNode(g, "on_update", 0, 100));
  ({ graph: g, node: branch } = addNode(g, "branch", 200, 0));
  ({ graph: g, node: logA } = addNode(g, "log", 400, 0));
  ({ graph: g, node: logB } = addNode(g, "log", 400, 100));
  ({ graph: g, node: lit1 } = addNode(g, "literal", 0, 250));
  ({ graph: g, node: lit2 } = addNode(g, "literal", 0, 350));
  ({ graph: g, node: mul1 } = addNode(g, "binary_op", 250, 250));
  ({ graph: g, node: mul2 } = addNode(g, "binary_op", 250, 350));

  // Exec output replacement: on_start.exec -> logA, then on_start.exec -> branch replaces previous
  let res = addEdge(g, start.id, "exec", logA.id, "exec");
  assert.ok(res.edge);
  g = res.graph;
  res = addEdge(g, start.id, "exec", branch.id, "exec");
  assert.ok(res.edge);
  g = res.graph;
  assert.equal(
    g.edges.filter((e) => e.from_node === start.id && e.from_pin === "exec").length,
    1,
  );
  assert.equal(
    g.edges.find((e) => e.from_node === start.id)?.to_node,
    branch.id,
  );

  // Exec input fan-in allowed: branch.then -> logA AND branch.else -> logA
  res = addEdge(g, branch.id, "then", logA.id, "exec");
  assert.ok(res.edge);
  g = res.graph;
  res = addEdge(g, branch.id, "else", logA.id, "exec");
  assert.ok(res.edge);
  g = res.graph;
  assert.equal(
    g.edges.filter((e) => e.to_node === logA.id && e.to_pin === "exec").length,
    2,
  );

  // Data input single-target replacement: lit1 -> mul1.a replaced by lit2 -> mul1.a
  res = addEdge(g, lit1.id, "value", mul1.id, "a");
  assert.ok(res.edge);
  g = res.graph;
  res = addEdge(g, lit2.id, "value", mul1.id, "a");
  assert.ok(res.edge);
  g = res.graph;
  const mul1AEdges = g.edges.filter(
    (e) => e.to_node === mul1.id && e.to_pin === "a",
  );
  assert.equal(mul1AEdges.length, 1);
  assert.equal(mul1AEdges[0].from_node, lit2.id);

  // Data output fan-out allowed: upd.dt -> mul1.b AND upd.dt -> mul2.b
  res = addEdge(g, upd.id, "dt", mul1.id, "b");
  assert.ok(res.edge);
  g = res.graph;
  res = addEdge(g, upd.id, "dt", mul2.id, "b");
  assert.ok(res.edge);
  g = res.graph;
  assert.equal(
    g.edges.filter((e) => e.from_node === upd.id && e.from_pin === "dt").length,
    2,
  );

  // Reject self-loops, exec/data mismatch, incompatible types (bool -> vec3)
  assert.equal(addEdge(g, logA.id, "exec", logA.id, "exec").edge, null);
  assert.equal(addEdge(g, upd.id, "exec", mul1.id, "a").edge, null);
  const { graph: g2, node: notNode } = addNode(g, "not", 0, 500);
  const { graph: g3, node: breakVec } = addNode(g2, "break_vec3", 200, 500);
  assert.equal(addEdge(g3, notNode.id, "value", breakVec.id, "vec").edge, null);

  // emit_event.payload accepts dynamic types such as int (for_range.index) and float (on_update.dt)
  const { graph: g4, node: rangeNode } = addNode(g3, "for_range", 0, 600);
  const { graph: g5, node: emitNode } = addNode(g4, "emit_event", 220, 600);
  const emitInt = addEdge(g5, rangeNode.id, "index", emitNode.id, "payload");
  assert.ok(emitInt.edge);
  const emitFloat = addEdge(emitInt.graph, upd.id, "dt", emitNode.id, "payload");
  assert.ok(emitFloat.edge);
  assert.deepEqual(
    validateVisualGraph({
      version: VISUAL_SCRIPT_VERSION,
      variables: [],
      nodes: [upd, emitNode],
      edges: [emitFloat.edge],
    }),
    [],
  );

  // Removing edge and disconnecting input pin
  const edgeToRemove = g.edges[0];
  const afterRemoveEdge = removeEdge(g, edgeToRemove.id);
  assert.equal(afterRemoveEdge.edges.length, g.edges.length - 1);
  const afterDisconnect = disconnectInputPin(g, logA.id, "exec");
  assert.equal(
    afterDisconnect.edges.filter((e) => e.to_node === logA.id).length,
    0,
  );
});

test("removeNode cleans up all incident incoming and outgoing edges", () => {
  const starter = createStarterGraph();
  // n5 (binary_op) has incoming edges e3, e4 and outgoing edge e5; e1 and e2 are unrelated
  const cleaned = removeNode(starter, "n5");
  assert.equal(
    cleaned.nodes.some((n) => n.id === "n5"),
    false,
  );
  assert.equal(
    cleaned.edges.some((e) => e.from_node === "n5" || e.to_node === "n5"),
    false,
  );
  assert.deepEqual(
    cleaned.edges.map((e) => e.id).sort(),
    ["e1", "e2"],
  );
});

test("starter graph is valid and autoLayout preserves all nodes and edges", () => {
  const starter = createStarterGraph();
  assert.equal(starter.version, 1);
  assert.deepEqual(validateVisualGraph(starter), []);

  const laidOut = autoLayoutGraph(starter);
  assert.equal(laidOut.nodes.length, starter.nodes.length);
  assert.equal(laidOut.edges.length, starter.edges.length);
  // Downstream node n6 should sit strictly right of root event n3
  const n3 = laidOut.nodes.find((n) => n.id === "n3");
  const n6 = laidOut.nodes.find((n) => n.id === "n6");
  assert.ok(n3 && n6 && n6.x > n3.x);
});

test("validation detects duplicate events, undeclared variables, and exec/data cycles", () => {
  let g = createStarterGraph();
  // Add duplicate OnStart
  let dupStart;
  ({ graph: g, node: dupStart } = addNode(g, "on_start", 100, 100));
  // Add undeclared get_var
  let badVar;
  ({ graph: g, node: badVar } = addNode(g, "get_var", 100, 200));
  g = {
    ...g,
    nodes: g.nodes.map((n) =>
      n.id === badVar.id ? { ...n, kind: { type: "get_var", name: "missing_var" } } : n,
    ),
  };
  // Create an exec cycle between two log nodes
  let log1, log2;
  ({ graph: g, node: log1 } = addNode(g, "log", 100, 300));
  ({ graph: g, node: log2 } = addNode(g, "log", 300, 300));
  g = addEdge(g, log1.id, "exec", log2.id, "exec").graph;
  g = addEdge(g, log2.id, "exec", log1.id, "exec").graph;

  // Create a data cycle between two binary_op nodes
  let op1, op2;
  ({ graph: g, node: op1 } = addNode(g, "binary_op", 100, 450));
  ({ graph: g, node: op2 } = addNode(g, "binary_op", 300, 450));
  g = addEdge(g, op1.id, "value", op2.id, "a").graph;
  g = addEdge(g, op2.id, "value", op1.id, "a").graph;

  const diags = validateVisualGraph(g);
  assert.ok(diags.some((d) => d.node_id === dupStart.id && /Duplicate/.test(d.message)));
  assert.ok(diags.some((d) => d.node_id === badVar.id && /not declared/.test(d.message)));
  assert.ok(diags.some((d) => /Execution cycle/.test(d.message) && d.node_id !== null));
  assert.ok(diags.some((d) => /Data cycle/.test(d.message) && d.node_id !== null));
});

test("line-to-node bidirectional mapping helpers handle sorted lines and missing entries", () => {
  const map = {
    "12": "n6",
    "4": "n2",
    "10": "n5",
    "9": "n5",
    "15": "n6",
  };
  assert.deepEqual(linesForNode(map, "n5"), [9, 10]);
  assert.deepEqual(linesForNode(map, "n6"), [12, 15]);
  assert.deepEqual(linesForNode(map, "n999"), []);
  assert.deepEqual(linesForNode(null, "n5"), []);

  assert.equal(nodeForLine(map, 4), "n2");
  assert.equal(nodeForLine(map, 10), "n5");
  assert.equal(nodeForLine(map, 1), null);
  assert.equal(nodeForLine(map, 0), null);
  assert.equal(nodeForLine(undefined, 4), null);
});

test("variable updates propagate renames, pin kind resolves dynamically, and script path normalization rejects traversal", () => {
  let g = createStarterGraph();
  g = addVariable(g, {
    name: "flag",
    var_type: "bool",
    initial: defaultLiteralForType("bool"),
  });
  g = updateVariable(g, "spin_speed", {
    name: "turn_rate",
    var_type: "float",
    initial: coerceLiteralType({ type: "int", value: 2 }, "float"),
  });
  const getVarNode = g.nodes.find((n) => n.id === "n4");
  assert.ok(getVarNode && getVarNode.kind.type === "get_var");
  assert.equal(getVarNode.kind.name, "turn_rate");
  assert.equal(
    resolvePinKind(g, getVarNode, NODE_SPECS.get_var.outputs[0]),
    "float",
  );

  assert.equal(normalizeVisualScriptPath("player_ctrl", "scripts"), "scripts/player_ctrl.rhai");
  assert.equal(normalizeVisualScriptPath("scripts/enemy.rhai", "other"), "scripts/enemy.rhai");
  assert.equal(normalizeVisualScriptPath("../escape.rhai", "scripts"), null);
  assert.equal(normalizeVisualScriptPath("", "scripts"), null);
});
