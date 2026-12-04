import assert from "node:assert/strict";
import test from "node:test";
import {
  addEdge,
  addNode,
  addVariable,
  applyNewlineAutoIndent,
  applyQueuedGraphMutations,
  applyTabIndent,
  autoLayoutGraph,
  canRedoTextHistory,
  canUndoTextHistory,
  classifyBeforeInputEditKind,
  coerceLiteralType,
  createStarterGraph,
  createTextHistory,
  defaultLiteralForType,
  disconnectInputPin,
  lineNumberAtOffset,
  linesForNode,
  matchesShortcutKey,
  NODE_SPEC_LIST,
  NODE_SPECS,
  nodeForLine,
  normalizeVisualScriptPath,
  offsetForLine,
  preserveNodePositions,
  pushTextHistory,
  redoTextHistory,
  removeEdge,
  removeNode,
  resolveDiagnosticNodeId,
  resolvePinKind,
  undoTextHistory,
  updateTextHistorySelection,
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

test("bidirectional code editor helpers compute line offsets, indentation, and raycast_3d input wires", () => {
  const sample = "let x = 1;\nfn on_update(dt) {\n    transform.rotate_y(dt);\n}";
  assert.equal(lineNumberAtOffset(sample, 0), 1);
  assert.equal(lineNumberAtOffset(sample, 10), 1);
  assert.equal(lineNumberAtOffset(sample, 11), 2);
  assert.equal(lineNumberAtOffset(sample, 30), 3);
  assert.equal(lineNumberAtOffset(sample, 999), 4);
  assert.equal(lineNumberAtOffset("", 0), 1);

  assert.equal(offsetForLine(sample, 1), 0);
  assert.equal(offsetForLine(sample, 2), 11);
  assert.equal(offsetForLine(sample, 3), 30);
  assert.equal(offsetForLine(sample, 99), sample.length);

  // Single caret Tab inserts 4 spaces
  const tabSingle = applyTabIndent("abc", 1, 1, false);
  assert.equal(tabSingle.text, "a    bc");
  assert.equal(tabSingle.selectionStart, 5);
  assert.equal(tabSingle.selectionEnd, 5);

  // Multi-line Tab indents all covered lines and Shift+Tab outdents them
  const ml = "line1\nline2\nline3";
  const indented = applyTabIndent(ml, 2, 10, false);
  assert.equal(indented.text, "    line1\n    line2\nline3");
  const outdented = applyTabIndent(indented.text, indented.selectionStart, indented.selectionEnd, true);
  assert.equal(outdented.text, ml);

  // Shift+Tab handles partial spaces and leading tab char safely
  const partialOutdent = applyTabIndent("  foo\n\tbar", 0, 10, true);
  assert.equal(partialOutdent.text, "foo\nbar");

  // Enter after '{' adds 4 spaces; between '{}' splits cleanly with closing line
  const afterBrace = applyNewlineAutoIndent("fn on_start() {", 15, 15);
  assert.equal(afterBrace.text, "fn on_start() {\n    ");
  assert.equal(afterBrace.selectionStart, 20);

  const betweenBraces = applyNewlineAutoIndent("fn on_start() {}", 15, 15);
  assert.equal(betweenBraces.text, "fn on_start() {\n    \n}");
  assert.equal(betweenBraces.selectionStart, 20);

  // Enter after '{' when '}' is already on the NEXT line must NOT insert an extra blank line
  const braceNextLine = applyNewlineAutoIndent("fn on_start() {\n}", 15, 15);
  assert.equal(braceNextLine.text, "fn on_start() {\n    \n}");
  assert.equal(braceNextLine.selectionStart, 20);

  // Enter after '{ // @node:ev_start' recognizes the opening brace before the trailing comment
  const braceWithTag = applyNewlineAutoIndent("fn on_start() { // @node:ev_start\n}", 33, 33);
  assert.equal(braceWithTag.text, "fn on_start() { // @node:ev_start\n    \n}");
  assert.equal(braceWithTag.selectionStart, 38);

  // Shift+Tab at offset 0 on a leading-newline file must NOT corrupt line 1 or jump to line 2
  const leadingNlOutdent = applyTabIndent("\n    foo", 0, 0, true);
  assert.equal(leadingNlOutdent.text, "\n    foo");
  assert.equal(leadingNlOutdent.selectionStart, 0);
  assert.equal(leadingNlOutdent.selectionEnd, 0);

  // Swimlane autoLayoutGraph places Branch.next after then/else and avoids overlaps across events
  let mg = { version: VISUAL_SCRIPT_VERSION, variables: [], nodes: [], edges: [] };
  let ev1, br, logT, logE, logNext, ev2, forN, logBody, logDone;
  ({ graph: mg, node: ev1 } = addNode(mg, "on_start", 0, 0));
  ({ graph: mg, node: br } = addNode(mg, "branch", 0, 0));
  ({ graph: mg, node: logT } = addNode(mg, "log", 0, 0));
  ({ graph: mg, node: logE } = addNode(mg, "log", 0, 0));
  ({ graph: mg, node: logNext } = addNode(mg, "log", 0, 0));
  ({ graph: mg, node: ev2 } = addNode(mg, "on_update", 0, 0));
  ({ graph: mg, node: forN } = addNode(mg, "for_range", 0, 0));
  ({ graph: mg, node: logBody } = addNode(mg, "log", 0, 0));
  ({ graph: mg, node: logDone } = addNode(mg, "log", 0, 0));
  mg = addEdge(mg, ev1.id, "exec", br.id, "exec").graph;
  mg = addEdge(mg, br.id, "then", logT.id, "exec").graph;
  mg = addEdge(mg, br.id, "else", logE.id, "exec").graph;
  mg = addEdge(mg, br.id, "next", logNext.id, "exec").graph;
  mg = addEdge(mg, ev2.id, "exec", forN.id, "exec").graph;
  mg = addEdge(mg, forN.id, "body", logBody.id, "exec").graph;
  mg = addEdge(mg, forN.id, "completed", logDone.id, "exec").graph;

  const arranged = autoLayoutGraph(mg);
  const posOf = (id) => arranged.nodes.find((n) => n.id === id);
  assert.ok(posOf(logNext.id).x > posOf(logT.id).x);
  assert.ok(posOf(logE.id).y > posOf(logT.id).y);
  assert.ok(posOf(logDone.id).x > posOf(logBody.id).x);
  assert.ok(posOf(ev2.id).y > posOf(logE.id).y);

  // Raycast3D exposes optional origin/direction/max_distance pins matching backend transpiler
  assert.deepEqual(
    NODE_SPECS.raycast_3d.inputs.map((p) => p.name),
    ["origin", "direction", "max_distance"],
  );
  let g = { version: VISUAL_SCRIPT_VERSION, variables: [], nodes: [], edges: [] };
  let mkOrigin, ray;
  ({ graph: g, node: mkOrigin } = addNode(g, "make_vec3", 0, 0));
  ({ graph: g, node: ray } = addNode(g, "raycast_3d", 300, 0));
  const wiredOrigin = addEdge(g, mkOrigin.id, "value", ray.id, "origin");
  assert.ok(wiredOrigin.edge);
  assert.deepEqual(validateVisualGraph(wiredOrigin.graph), []);
});

test("code editor undo/redo history tracks typing bursts, Tab/Shift+Tab, Enter auto-indent, and graph updates with exact selections", () => {
  // 1. Typing burst coalesces consecutive single-char inserts within coalesceMs,
  //    but splits on timeout, cursor jump, insert<->delete switch, and multi-char paste.
  let h = createTextHistory("", 0, 0);
  assert.equal(canUndoTextHistory(h), false);
  assert.equal(canRedoTextHistory(h), false);
  assert.equal(undoTextHistory(h).changed, false);
  assert.equal(redoTextHistory(h).changed, false);

  h = pushTextHistory(h, { text: "l", selectionStart: 1, selectionEnd: 1 }, "typing", { now: 100 });
  h = pushTextHistory(h, { text: "le", selectionStart: 2, selectionEnd: 2 }, "typing", { now: 200 });
  h = pushTextHistory(h, { text: "let", selectionStart: 3, selectionEnd: 3 }, "typing", { now: 300 });
  assert.equal(h.undoStack.length, 1);
  assert.deepEqual(h.present, { text: "let", selectionStart: 3, selectionEnd: 3 });

  // Timeout (>600ms) starts a new undo step
  h = pushTextHistory(h, { text: "let ", selectionStart: 4, selectionEnd: 4 }, "typing", { now: 1100 });
  h = pushTextHistory(h, { text: "let x", selectionStart: 5, selectionEnd: 5 }, "typing", { now: 1200 });
  assert.equal(h.undoStack.length, 2);

  // Backspace switches typing op from insert -> delete, creating a distinct step,
  // and consecutive backspaces coalesce together
  h = pushTextHistory(h, { text: "let ", selectionStart: 4, selectionEnd: 4 }, "typing", { now: 1250 });
  h = pushTextHistory(h, { text: "let", selectionStart: 3, selectionEnd: 3 }, "typing", { now: 1300 });
  assert.equal(h.undoStack.length, 3);
  assert.deepEqual(h.present, { text: "let", selectionStart: 3, selectionEnd: 3 });

  // Forward Delete on a different op or after cursor move breaks coalescing
  h = updateTextHistorySelection(h, 0, 0);
  h = pushTextHistory(h, { text: "et", selectionStart: 0, selectionEnd: 0 }, "typing", { now: 1350 });
  assert.equal(h.undoStack.length, 4);
  assert.deepEqual(h.undoStack[3], { text: "let", selectionStart: 0, selectionEnd: 0 });

  // Undo restores exact text + pre-edit caret
  let step = undoTextHistory(h);
  assert.equal(step.changed, true);
  h = step.state;
  assert.deepEqual(h.present, { text: "let", selectionStart: 0, selectionEnd: 0 });

  step = undoTextHistory(h);
  h = step.state;
  assert.deepEqual(h.present, { text: "let x", selectionStart: 5, selectionEnd: 5 });

  // Redo steps back forward cleanly to the snapshot we undid from
  step = redoTextHistory(h);
  assert.equal(step.changed, true);
  h = step.state;
  assert.deepEqual(h.present, { text: "let", selectionStart: 0, selectionEnd: 0 });
  step = redoTextHistory(h);
  assert.equal(step.changed, true);
  h = step.state;
  assert.deepEqual(h.present, { text: "et", selectionStart: 0, selectionEnd: 0 });

  // A new edit after undo clears redoStack; paste / newline typing never coalesces
  h = undoTextHistory(h).state;
  assert.equal(canRedoTextHistory(h), true);
  const undoLenBeforePaste = h.undoStack.length;
  h = pushTextHistory(
    h,
    { text: "let speed = 1.5;", selectionStart: 16, selectionEnd: 16 },
    "typing",
    { now: 1400 },
  );
  assert.equal(canRedoTextHistory(h), false);
  assert.equal(h.undoStack.length, undoLenBeforePaste + 1);
  // Immediately pasting another block within 50ms must STILL create a new undo step
  h = pushTextHistory(
    h,
    { text: "let speed = 1.5;\nlet x = 2;", selectionStart: 27, selectionEnd: 27 },
    "typing",
    { now: 1450 },
  );
  assert.equal(h.undoStack.length, undoLenBeforePaste + 2);
  // Typing a newline within 50ms also breaks coalescing
  h = pushTextHistory(
    h,
    { text: "let speed = 1.5;\nlet x = 2;\n", selectionStart: 28, selectionEnd: 28 },
    "typing",
    { now: 1500 },
  );
  assert.equal(h.undoStack.length, undoLenBeforePaste + 3);

  // 2. Enter auto-indent and Tab / Shift+Tab discrete steps preserve selection ranges
  let codeH = createTextHistory("fn on_start() {", 15, 15);
  const afterEnter = applyNewlineAutoIndent(codeH.present.text, 15, 15);
  codeH = pushTextHistory(
    codeH,
    {
      text: afterEnter.text,
      selectionStart: afterEnter.selectionStart,
      selectionEnd: afterEnter.selectionEnd,
    },
    "discrete",
    { preEditSelection: { start: 15, end: 15 }, now: 100 },
  );
  assert.equal(codeH.present.text, "fn on_start() {\n    ");
  assert.equal(codeH.present.selectionStart, 20);

  // Type a statement on line 2
  codeH = pushTextHistory(
    codeH,
    { text: "fn on_start() {\n    log(\"hi\");\n}", selectionStart: 30, selectionEnd: 30 },
    "discrete",
    { now: 200 },
  );

  // Select lines 1-2 and Tab indent, then Shift+Tab outdent
  const selStart = 0;
  const selEnd = 25;
  const tabbed = applyTabIndent(codeH.present.text, selStart, selEnd, false);
  codeH = pushTextHistory(
    codeH,
    {
      text: tabbed.text,
      selectionStart: tabbed.selectionStart,
      selectionEnd: tabbed.selectionEnd,
    },
    "discrete",
    { preEditSelection: { start: selStart, end: selEnd }, now: 300 },
  );
  assert.equal(codeH.present.text, "    fn on_start() {\n        log(\"hi\");\n}");

  const outdented = applyTabIndent(
    codeH.present.text,
    codeH.present.selectionStart,
    codeH.present.selectionEnd,
    true,
  );
  codeH = pushTextHistory(
    codeH,
    {
      text: outdented.text,
      selectionStart: outdented.selectionStart,
      selectionEnd: outdented.selectionEnd,
    },
    "discrete",
    {
      preEditSelection: {
        start: codeH.present.selectionStart,
        end: codeH.present.selectionEnd,
      },
      now: 400,
    },
  );
  assert.equal(codeH.present.text, "fn on_start() {\n    log(\"hi\");\n}");

  // Undo Shift+Tab -> back to indented selection
  codeH = undoTextHistory(codeH).state;
  assert.equal(codeH.present.text, "    fn on_start() {\n        log(\"hi\");\n}");
  assert.equal(codeH.present.selectionStart, tabbed.selectionStart);
  assert.equal(codeH.present.selectionEnd, tabbed.selectionEnd);

  // Undo Tab -> back to original selection (0..25)
  codeH = undoTextHistory(codeH).state;
  assert.equal(codeH.present.text, "fn on_start() {\n    log(\"hi\");\n}");
  assert.equal(codeH.present.selectionStart, selStart);
  assert.equal(codeH.present.selectionEnd, selEnd);

  // Undo statement and undo Enter -> back to "fn on_start() {" at caret 15
  codeH = undoTextHistory(codeH).state;
  assert.equal(codeH.present.text, "fn on_start() {\n    ");
  codeH = undoTextHistory(codeH).state;
  assert.deepEqual(codeH.present, { text: "fn on_start() {", selectionStart: 15, selectionEnd: 15 });

  // Redo Enter -> back to auto-indented caret 20
  codeH = redoTextHistory(codeH).state;
  assert.deepEqual(codeH.present, {
    text: "fn on_start() {\n    ",
    selectionStart: 20,
    selectionEnd: 20,
  });

  // 3. External graph compile updates form an undoable step and ignore identical text
  let graphH = createTextHistory("let a = 1;", 10, 10);
  // Identical external update is a no-op
  const sameExternal = pushTextHistory(
    graphH,
    { text: "let a = 1;", selectionStart: 10, selectionEnd: 10 },
    "external",
  );
  assert.equal(sameExternal.undoStack.length, 0);

  // Graph compile changing text pushes undo step and clamps out-of-bounds selection
  graphH = pushTextHistory(
    graphH,
    { text: "let a = 2;", selectionStart: 99, selectionEnd: 120 },
    "external",
  );
  assert.equal(graphH.undoStack.length, 1);
  assert.deepEqual(graphH.present, { text: "let a = 2;", selectionStart: 10, selectionEnd: 10 });

  graphH = pushTextHistory(
    graphH,
    { text: "let b = 3;\nfn on_start() {}", selectionStart: 4, selectionEnd: 4 },
    "external",
  );
  assert.equal(graphH.undoStack.length, 2);

  // Undo graph update restores previous code & caret
  graphH = undoTextHistory(graphH).state;
  assert.deepEqual(graphH.present, { text: "let a = 2;", selectionStart: 10, selectionEnd: 10 });
  graphH = undoTextHistory(graphH).state;
  assert.deepEqual(graphH.present, { text: "let a = 1;", selectionStart: 10, selectionEnd: 10 });
  graphH = redoTextHistory(graphH).state;
  assert.deepEqual(graphH.present, { text: "let a = 2;", selectionStart: 10, selectionEnd: 10 });

  // 4. History capacity cap evicts oldest snapshots deterministically
  let capped = createTextHistory("v0", 0, 0, 3);
  for (let i = 1; i <= 5; i += 1) {
    capped = pushTextHistory(
      capped,
      { text: `v${i}`, selectionStart: 2, selectionEnd: 2 },
      "discrete",
      { now: i * 1000 },
    );
  }
  assert.equal(capped.undoStack.length, 3);
  assert.deepEqual(
    capped.undoStack.map((s) => s.text),
    ["v2", "v3", "v4"],
  );
  assert.equal(capped.present.text, "v5");
});

test("preserveNodePositions keeps locally dragged node coordinates across async decompile responses and rejects type mismatches", () => {
  const starter = createStarterGraph();
  const emptyOverrides = new Map();
  assert.equal(preserveNodePositions(starter, emptyOverrides), starter);

  const overrides = new Map([
    ["n2", { x: 512.4, y: 188.7, nodeType: "log" }],
    ["n6", { x: 999, y: 999, nodeType: "log" }], // mismatched type: n6 is rotate_y
    ["removed_node", { x: 10, y: 20, nodeType: "log" }],
  ]);
  const preserved = preserveNodePositions(starter, overrides);
  assert.notEqual(preserved, starter);
  const n2 = preserved.nodes.find((n) => n.id === "n2");
  const n1 = preserved.nodes.find((n) => n.id === "n1");
  const n6 = preserved.nodes.find((n) => n.id === "n6");
  assert.deepEqual({ x: n2?.x, y: n2?.y }, { x: 512, y: 189 });
  assert.deepEqual({ x: n1?.x, y: n1?.y }, { x: 60, y: 60 });
  assert.deepEqual({ x: n6?.x, y: n6?.y }, { x: 640, y: 240 });

  // Idempotent when coordinates already match
  assert.equal(preserveNodePositions(preserved, overrides), preserved);
});

test("shortcut matching, beforeinput classification, backspace vs forward-delete splitting, queued flush mutations, and diagnostic node fallback", () => {
  // 1. Shortcut layout matching: QWERTY, QWERTZ (Z/Y swapped), Dvorak, Russian, control chars
  assert.equal(matchesShortcutKey("z", "KeyZ", "z", "KeyZ"), true);
  assert.equal(matchesShortcutKey("Z", "KeyZ", "z", "KeyZ"), true);
  // QWERTZ: physical KeyZ produces 'y' -> MUST match Redo ('y'), NOT Undo ('z')
  assert.equal(matchesShortcutKey("y", "KeyZ", "z", "KeyZ"), false);
  assert.equal(matchesShortcutKey("y", "KeyZ", "y", "KeyY"), true);
  assert.equal(matchesShortcutKey("z", "KeyY", "z", "KeyZ"), true);
  assert.equal(matchesShortcutKey("z", "KeyY", "y", "KeyY"), false);
  // Dvorak: 's' is on physical Semicolon
  assert.equal(matchesShortcutKey("s", "Semicolon", "s", "KeyS"), true);
  // Russian layout: non-ASCII keys fall back to physical key code
  assert.equal(matchesShortcutKey("я", "KeyZ", "z", "KeyZ"), true);
  assert.equal(matchesShortcutKey("н", "KeyY", "y", "KeyY"), true);
  assert.equal(matchesShortcutKey("ы", "KeyS", "s", "KeyS"), true);
  assert.equal(matchesShortcutKey("я", "KeyZ", "y", "KeyY"), false);
  // Control char fallback
  assert.equal(matchesShortcutKey("\u001a", "KeyZ", "z", "KeyZ"), true);

  // 2. DOM beforeinput classification separates discrete edits (paste/cut/drop/word-delete) from typing
  assert.equal(classifyBeforeInputEditKind("insertFromPaste"), "discrete");
  assert.equal(classifyBeforeInputEditKind("deleteByCut"), "discrete");
  assert.equal(classifyBeforeInputEditKind("insertFromDrop"), "discrete");
  assert.equal(classifyBeforeInputEditKind("deleteWordBackward"), "discrete");
  assert.equal(classifyBeforeInputEditKind("insertText"), "typing");
  assert.equal(classifyBeforeInputEditKind("deleteContentBackward"), "typing");
  assert.equal(classifyBeforeInputEditKind("deleteContentForward"), "typing");

  // 3. Backspace followed immediately by Forward Delete at the SAME caret creates two distinct undo steps,
  //    and single-char paste (discrete) never coalesces with prior typing while preserving range selection.
  let h = createTextHistory("abcd", 2, 2);
  // Backspace deletes 'b' -> "acd", caret 1
  h = pushTextHistory(h, { text: "acd", selectionStart: 1, selectionEnd: 1 }, "typing", {
    now: 100,
    preEditSelection: { start: 2, end: 2 },
  });
  // Forward Delete at caret 1 deletes 'c' -> "ad", caret 1 (same caret, different op!)
  h = pushTextHistory(h, { text: "ad", selectionStart: 1, selectionEnd: 1 }, "typing", {
    now: 150,
    preEditSelection: { start: 1, end: 1 },
  });
  assert.equal(h.undoStack.length, 2);
  assert.deepEqual(undoTextHistory(h).state.present, {
    text: "acd",
    selectionStart: 1,
    selectionEnd: 1,
  });

  // Single-char paste replacing a selection restores the exact pre-edit selection on undo
  h = pushTextHistory(h, { text: "X", selectionStart: 1, selectionEnd: 1 }, classifyBeforeInputEditKind("insertFromPaste"), {
    now: 200,
    preEditSelection: { start: 0, end: 2 },
  });
  assert.equal(h.undoStack.length, 3);
  const afterUndoPaste = undoTextHistory(h).state;
  assert.deepEqual(afterUndoPaste.present, { text: "ad", selectionStart: 0, selectionEnd: 2 });

  // 4. Queued graph mutations fold sequentially without dropping concurrent edits
  const starter = createStarterGraph();
  const appliedIds = [];
  let rejectedCount = 0;
  const folded = applyQueuedGraphMutations(starter, [
    {
      updater: (prev) => addNode(prev, "get_var", 100, 100).graph,
      onApplied: (next) => appliedIds.push(next.nodes[next.nodes.length - 1].id),
    },
    {
      updater: () => null,
      onRejected: () => {
        rejectedCount += 1;
      },
    },
    {
      updater: (prev) => addNode(prev, "set_var", 300, 100).graph,
      onApplied: (next) => appliedIds.push(next.nodes[next.nodes.length - 1].id),
    },
  ]);
  assert.equal(folded.mutated, true);
  assert.equal(folded.graph.nodes.length, starter.nodes.length + 2);
  for (const cb of folded.appliedCallbacks) cb();
  for (const cb of folded.rejectedCallbacks) cb();
  assert.equal(appliedIds.length, 2);
  assert.notEqual(appliedIds[0], appliedIds[1]);
  assert.equal(rejectedCount, 1);

  // All-rejected queue leaves graph untouched and mutated=false
  const noOpFold = applyQueuedGraphMutations(starter, [{ updater: () => null }]);
  assert.equal(noOpFold.mutated, false);
  assert.equal(noOpFold.graph, starter);

  // 5. Diagnostic node resolution falls back to displayed lineToNode when diag.node_id came from a discarded graph
  const validIds = new Set(["n1", "n2", "n6"]);
  const lineMap = { "4": "n2", "9": "n6", "12": "stale_node" };
  assert.equal(
    resolveDiagnosticNodeId({ node_id: "n2", line: 9 }, lineMap, validIds),
    "n2",
  );
  assert.equal(
    resolveDiagnosticNodeId({ node_id: "discarded_tmp_node", line: 9 }, lineMap, validIds),
    "n6",
  );
  assert.equal(
    resolveDiagnosticNodeId({ node_id: "discarded_tmp_node", line: 12 }, lineMap, validIds),
    null,
  );
  assert.equal(
    resolveDiagnosticNodeId({ node_id: null, line: 4 }, lineMap, validIds),
    "n2",
  );
});
