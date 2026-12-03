import assert from "node:assert/strict";
import test from "node:test";
import {
  addAudioEdge,
  addAudioNode,
  addAudioParam,
  AUDIO_GRAPH_BUSES,
  AUDIO_GRAPH_VERSION,
  AUDIO_NODE_CATEGORIES,
  AUDIO_NODE_SPEC_LIST,
  AUDIO_NODE_SPECS,
  AUDIO_PIN_COLORS,
  autoLayoutAudioGraph,
  createStarterAudioGraph,
  defaultPreviewParams,
  disconnectAudioInputPin,
  isAudioGraphPath,
  normalizeAudioGraphPath,
  removeAudioEdge,
  removeAudioNode,
  removeAudioParam,
  updateAudioParam,
  validateAudioGraph,
} from "../src/lib/audioGraph.ts";
import {
  buildDefaultValueForType,
  getComponentBadgeCategory,
} from "../src/lib/schemaDefaults.ts";

const EXPECTED_NODE_TYPES = [
  // Sources (3)
  "oscillator",
  "noise",
  "clip_player",
  // Modulation (3)
  "parameter",
  "randomizer",
  "math",
  // Effects (6)
  "gain",
  "mixer",
  "low_pass",
  "high_pass",
  "delay",
  "reverb",
  // Output (1)
  "output",
];

test("audio node catalog contains all 13 frozen AudioGraphNodeKind variants with exact pins and fields", () => {
  assert.equal(AUDIO_NODE_SPEC_LIST.length, EXPECTED_NODE_TYPES.length);
  assert.equal(AUDIO_NODE_SPEC_LIST.length, 13);
  assert.notEqual(AUDIO_PIN_COLORS.audio, AUDIO_PIN_COLORS.control);

  for (const type of EXPECTED_NODE_TYPES) {
    const spec = AUDIO_NODE_SPECS[type];
    assert.ok(spec, `Missing spec for '${type}'`);
    assert.equal(spec.type, type);
    assert.ok(
      AUDIO_NODE_CATEGORIES.includes(spec.category),
      `Invalid category '${spec.category}' for '${type}'`,
    );
    const kind = spec.createDefaultKind();
    assert.equal(kind.type, type);
  }

  // Verify exact frozen pin names and pin kinds for all 13 node types
  assert.deepEqual(
    AUDIO_NODE_SPECS.oscillator.inputs.map((p) => `${p.name}:${p.kind}`),
    ["freq:control", "gain:control"],
  );
  assert.deepEqual(
    AUDIO_NODE_SPECS.oscillator.outputs.map((p) => `${p.name}:${p.kind}`),
    ["out:audio"],
  );
  assert.deepEqual(
    AUDIO_NODE_SPECS.noise.inputs.map((p) => `${p.name}:${p.kind}`),
    ["gain:control"],
  );
  assert.deepEqual(
    AUDIO_NODE_SPECS.clip_player.inputs.map((p) => `${p.name}:${p.kind}`),
    ["gain:control", "pitch:control"],
  );
  assert.deepEqual(
    AUDIO_NODE_SPECS.parameter.outputs.map((p) => `${p.name}:${p.kind}`),
    ["value:control"],
  );
  assert.deepEqual(
    AUDIO_NODE_SPECS.randomizer.outputs.map((p) => `${p.name}:${p.kind}`),
    ["value:control"],
  );
  assert.deepEqual(
    AUDIO_NODE_SPECS.math.inputs.map((p) => `${p.name}:${p.kind}`),
    ["a:control", "b:control"],
  );
  assert.deepEqual(
    AUDIO_NODE_SPECS.gain.inputs.map((p) => `${p.name}:${p.kind}`),
    ["in:audio", "gain:control"],
  );
  assert.deepEqual(
    AUDIO_NODE_SPECS.mixer.inputs.map((p) => `${p.name}:${p.kind}`),
    ["in_a:audio", "in_b:audio"],
  );
  assert.deepEqual(
    AUDIO_NODE_SPECS.low_pass.inputs.map((p) => `${p.name}:${p.kind}`),
    ["in:audio", "cutoff:control"],
  );
  assert.deepEqual(
    AUDIO_NODE_SPECS.high_pass.inputs.map((p) => `${p.name}:${p.kind}`),
    ["in:audio", "cutoff:control"],
  );
  assert.deepEqual(
    AUDIO_NODE_SPECS.delay.inputs.map((p) => `${p.name}:${p.kind}`),
    ["in:audio", "mix:control"],
  );
  assert.deepEqual(
    AUDIO_NODE_SPECS.reverb.inputs.map((p) => `${p.name}:${p.kind}`),
    ["in:audio", "mix:control"],
  );
  assert.deepEqual(
    AUDIO_NODE_SPECS.output.inputs.map((p) => `${p.name}:${p.kind}`),
    ["in:audio"],
  );
  assert.deepEqual(AUDIO_NODE_SPECS.output.outputs, []);
  assert.deepEqual(AUDIO_GRAPH_BUSES, ["master", "sfx", "music", "ui", "voice"]);
});

test("pin-type compatibility enforces audio->audio and control->control and single-target on inputs", () => {
  let g = { version: AUDIO_GRAPH_VERSION, parameters: [], nodes: [], edges: [] };
  let osc, noise, param, lp, reverb, out;

  ({ graph: g, node: osc } = addAudioNode(g, "oscillator", 0, 0));
  ({ graph: g, node: noise } = addAudioNode(g, "noise", 0, 120));
  ({ graph: g, node: param } = addAudioNode(g, "parameter", 0, 240));
  ({ graph: g, node: lp } = addAudioNode(g, "low_pass", 260, 0));
  ({ graph: g, node: reverb } = addAudioNode(g, "reverb", 520, 0));
  ({ graph: g, node: out } = addAudioNode(g, "output", 780, 0));

  // Reject audio -> control and control -> audio mismatches
  assert.equal(addAudioEdge(g, osc.id, "out", lp.id, "cutoff").edge, null);
  assert.equal(addAudioEdge(g, param.id, "value", lp.id, "in").edge, null);
  // Reject self-loop
  assert.equal(addAudioEdge(g, lp.id, "out", lp.id, "in").edge, null);

  // Valid audio -> audio and control -> control connections
  let res = addAudioEdge(g, osc.id, "out", lp.id, "in");
  assert.ok(res.edge);
  g = res.graph;
  res = addAudioEdge(g, param.id, "value", lp.id, "cutoff");
  assert.ok(res.edge);
  g = res.graph;

  // Single-target on input pin: connecting noise.out -> lp.in replaces osc.out -> lp.in
  res = addAudioEdge(g, noise.id, "out", lp.id, "in");
  assert.ok(res.edge);
  g = res.graph;
  const lpInEdges = g.edges.filter((e) => e.to_node === lp.id && e.to_pin === "in");
  assert.equal(lpInEdges.length, 1);
  assert.equal(lpInEdges[0].from_node, noise.id);

  // Fan-out from output pins is allowed (param.value -> lp.cutoff AND param.value -> reverb.mix)
  res = addAudioEdge(g, param.id, "value", reverb.id, "mix");
  assert.ok(res.edge);
  g = res.graph;
  assert.equal(
    g.edges.filter((e) => e.from_node === param.id && e.from_pin === "value").length,
    2,
  );

  // Edge removal & pin disconnect
  res = addAudioEdge(g, lp.id, "out", out.id, "in");
  assert.ok(res.edge);
  g = res.graph;
  const edgeId = res.edge.id;
  assert.equal(removeAudioEdge(g, edgeId).edges.length, g.edges.length - 1);
  const disconnected = disconnectAudioInputPin(g, lp.id, "cutoff");
  assert.equal(
    disconnected.edges.filter((e) => e.to_node === lp.id && e.to_pin === "cutoff").length,
    0,
  );
});

test("removeAudioNode cleans up all incident incoming and outgoing edges", () => {
  const starter = createStarterAudioGraph();
  // n4 (low_pass) has incoming edges e2, e3 and outgoing edge e4
  const cleaned = removeAudioNode(starter, "n4");
  assert.equal(
    cleaned.nodes.some((n) => n.id === "n4"),
    false,
  );
  assert.equal(
    cleaned.edges.some((e) => e.from_node === "n4" || e.to_node === "n4"),
    false,
  );
  assert.deepEqual(
    cleaned.edges.map((e) => e.id).sort(),
    ["e1", "e5", "e6"],
  );
});

test("starter audio graph is valid and autoLayout preserves all nodes and places output rightmost", () => {
  const starter = createStarterAudioGraph();
  assert.equal(starter.version, 1);
  assert.deepEqual(validateAudioGraph(starter), []);
  assert.deepEqual(defaultPreviewParams(starter), {
    pitch_hz: 220,
    cutoff_hz: 1600,
    reverb_mix: 0.3,
  });

  const laidOut = autoLayoutAudioGraph(starter);
  assert.equal(laidOut.nodes.length, starter.nodes.length);
  assert.equal(laidOut.edges.length, starter.edges.length);
  const paramNode = laidOut.nodes.find((n) => n.id === "n1");
  const outNode = laidOut.nodes.find((n) => n.kind.type === "output");
  assert.ok(paramNode && outNode && outNode.x > paramNode.x);
});

test("validation detects DAG cycles, missing/duplicate output nodes, and undeclared parameters", () => {
  // Missing output node
  const empty = { version: AUDIO_GRAPH_VERSION, parameters: [], nodes: [], edges: [] };
  const emptyErrs = validateAudioGraph(empty);
  assert.ok(emptyErrs.some((e) => e.node_id === null && /Output node/.test(e.message)));

  // Cycle between two gain nodes + duplicate output + undeclared parameter
  let g = createStarterAudioGraph();
  let extraOut, g1, g2, badParam;
  ({ graph: g, node: extraOut } = addAudioNode(g, "output", 900, 400));
  ({ graph: g, node: g1 } = addAudioNode(g, "gain", 200, 450));
  ({ graph: g, node: g2 } = addAudioNode(g, "gain", 450, 450));
  g = addAudioEdge(g, g1.id, "out", g2.id, "in").graph;
  g = addAudioEdge(g, g2.id, "out", g1.id, "in").graph;

  ({ graph: g, node: badParam } = addAudioNode(g, "parameter", 50, 450));
  g = {
    ...g,
    nodes: g.nodes.map((n) =>
      n.id === badParam.id ? { ...n, kind: { type: "parameter", name: "missing_p" } } : n,
    ),
  };

  const errs = validateAudioGraph(g);
  assert.ok(errs.some((e) => e.node_id === extraOut.id && /Only one Output/.test(e.message)));
  assert.ok(errs.some((e) => e.node_id === badParam.id && /not declared/.test(e.message)));
  assert.ok(errs.some((e) => /Cycle detected/.test(e.message) && e.node_id !== null));

  // Delay bounds match Rust validator: delay_ms in (0, 5000]
  const delayGraph = (delay_ms) => ({
    version: AUDIO_GRAPH_VERSION,
    parameters: [],
    nodes: [
      { id: "d1", x: 0, y: 0, kind: { type: "delay", delay_ms, feedback: 0.35, mix: 0.3 } },
      { id: "o1", x: 200, y: 0, kind: { type: "output", bus: "sfx" } },
    ],
    edges: [{ id: "e1", from_node: "d1", from_pin: "out", to_node: "o1", to_pin: "in" }],
  });
  assert.ok(validateAudioGraph(delayGraph(0)).some((e) => e.node_id === "d1"));
  assert.ok(validateAudioGraph(delayGraph(5001)).some((e) => e.node_id === "d1"));
  assert.deepEqual(validateAudioGraph(delayGraph(1)), []);
  assert.deepEqual(validateAudioGraph(delayGraph(5000)), []);
});

test("parameter add/rename/remove propagates renames and audio graph path normalization rejects traversal", () => {
  let g = createStarterAudioGraph();
  g = addAudioParam(g, { name: "drive", default_value: 0.5, min: 0, max: 1 });
  assert.ok(g.parameters.some((p) => p.name === "drive"));

  g = updateAudioParam(g, "pitch_hz", {
    name: "base_freq",
    default_value: 330,
    min: 55,
    max: 880,
  });
  const paramNode = g.nodes.find((n) => n.id === "n1");
  assert.ok(paramNode && paramNode.kind.type === "parameter");
  assert.equal(paramNode.kind.name, "base_freq");

  g = removeAudioParam(g, "drive");
  assert.equal(g.parameters.some((p) => p.name === "drive"), false);

  assert.equal(normalizeAudioGraphPath("ambient_synth"), "audio/ambient_synth.agraph.ron");
  assert.equal(
    normalizeAudioGraphPath("ambient_synth.agraph.ron", "audio"),
    "audio/ambient_synth.agraph.ron",
  );
  assert.equal(
    normalizeAudioGraphPath("sfx/laser", "audio"),
    "sfx/laser.agraph.ron",
  );
  assert.equal(
    normalizeAudioGraphPath("wind", "audio/ambience"),
    "audio/ambience/wind.agraph.ron",
  );
  assert.equal(normalizeAudioGraphPath("../escape.agraph.ron", "audio"), null);
  assert.equal(normalizeAudioGraphPath(".agraph.ron", "audio"), null);
  assert.equal(normalizeAudioGraphPath("", "audio"), null);
  assert.equal(isAudioGraphPath("audio/ambient_synth.agraph.ron"), true);
  assert.equal(isAudioGraphPath("audio/click.wav"), false);
});

test("AudioGraphEmitter and ReverbVolume have Audio badge category and curated defaults", () => {
  assert.equal(getComponentBadgeCategory("engine_audio::AudioGraphEmitter"), "Audio");
  assert.equal(getComponentBadgeCategory("engine_audio::ReverbVolume"), "Audio");
  assert.equal(
    getComponentBadgeCategory("engine_audio::dsp_graph::AudioGraphEmitter"),
    "Audio",
  );

  const emitter = buildDefaultValueForType("engine_audio::AudioGraphEmitter", null);
  assert.deepEqual(emitter, {
    graph_path: "audio/ambient_synth.agraph.ron",
    enabled: true,
    autoplay: true,
    bus: "Sfx",
    space: "Global",
    min_distance: 1.0,
    max_distance: 100.0,
    parameters: {},
  });

  const reverb = buildDefaultValueForType("engine_audio::ReverbVolume", null);
  assert.deepEqual(reverb, {
    half_extents: [4.0, 3.0, 4.0],
    reverb_send: 0.45,
    room_size: 0.7,
    damping: 0.4,
    low_pass_hz: 12000.0,
    priority: 0,
    space: "Scene3D",
  });
});
