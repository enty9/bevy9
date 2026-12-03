export const AUDIO_GRAPH_VERSION = 1 as const;
export const AUDIO_GRAPH_SUFFIX = ".agraph.ron";

export type AudioGraphBus = "master" | "sfx" | "music" | "ui" | "voice";

export const AUDIO_GRAPH_BUSES: readonly AudioGraphBus[] = [
  "master",
  "sfx",
  "music",
  "ui",
  "voice",
];

export type OscillatorWaveform = "sine" | "saw" | "square" | "triangle";

export const OSCILLATOR_WAVEFORMS: ReadonlyArray<{
  value: OscillatorWaveform;
  label: string;
}> = [
  { value: "sine", label: "Sine" },
  { value: "saw", label: "Saw" },
  { value: "square", label: "Square" },
  { value: "triangle", label: "Triangle" },
];

export type AudioMathOp = "add" | "mul" | "clamp" | "map";

export const AUDIO_MATH_OPS: ReadonlyArray<{
  value: AudioMathOp;
  label: string;
  symbol: string;
}> = [
  { value: "add", label: "Add (A + B)", symbol: "+" },
  { value: "mul", label: "Multiply (A × B)", symbol: "×" },
  { value: "clamp", label: "Clamp (A, 0..B)", symbol: "⌶" },
  { value: "map", label: "Map (A × B)", symbol: "↦" },
];

export interface AudioGraphParam {
  name: string;
  default_value: number;
  min: number;
  max: number;
}

export type AudioGraphNodeKind =
  // Sources
  | {
      type: "oscillator";
      waveform: OscillatorWaveform;
      frequency_hz: number;
      gain: number;
    }
  | {
      type: "noise";
      gain: number;
      seed: number;
    }
  | {
      type: "clip_player";
      clip: string | null;
      gain: number;
      pitch: number;
      looping: boolean;
    }
  // Modulation
  | {
      type: "parameter";
      name: string;
    }
  | {
      type: "randomizer";
      min: number;
      max: number;
      seed: number;
    }
  | {
      type: "math";
      op: AudioMathOp;
      a: number;
      b: number;
    }
  // Effects
  | {
      type: "gain";
      gain: number;
    }
  | {
      type: "mixer";
      gain_a: number;
      gain_b: number;
    }
  | {
      type: "low_pass";
      cutoff_hz: number;
      q: number;
    }
  | {
      type: "high_pass";
      cutoff_hz: number;
      q: number;
    }
  | {
      type: "delay";
      delay_ms: number;
      feedback: number;
      mix: number;
    }
  | {
      type: "reverb";
      room_size: number;
      damping: number;
      mix: number;
    }
  // Output
  | {
      type: "output";
      bus: AudioGraphBus;
    };

export type AudioGraphNodeType = AudioGraphNodeKind["type"];

export interface AudioGraphNode {
  id: string;
  x: number;
  y: number;
  kind: AudioGraphNodeKind;
}

export interface AudioGraphEdge {
  id: string;
  from_node: string;
  from_pin: string;
  to_node: string;
  to_pin: string;
}

export interface AudioGraphError {
  node_id: string | null;
  message: string;
}

export interface AudioGraphSpec {
  version: number;
  parameters: AudioGraphParam[];
  nodes: AudioGraphNode[];
  edges: AudioGraphEdge[];
}

export type AudioPinKind = "audio" | "control";

export type AudioNodeCategory = "Sources" | "Modulation" | "Effects" | "Output";

export const AUDIO_NODE_CATEGORIES: readonly AudioNodeCategory[] = [
  "Sources",
  "Modulation",
  "Effects",
  "Output",
];

export interface AudioPinSpec {
  name: string;
  label: string;
  kind: AudioPinKind;
  optional?: boolean;
}

export interface AudioNodeSpec {
  type: AudioGraphNodeType;
  category: AudioNodeCategory;
  label: string;
  headerColor: string;
  description: string;
  inputs: readonly AudioPinSpec[];
  outputs: readonly AudioPinSpec[];
  createDefaultKind: () => AudioGraphNodeKind;
}

export const AUDIO_PIN_COLORS: Record<AudioPinKind, string> = {
  audio: "#2ee6c5",
  control: "#f5b841",
};

const AUDIO_HEADER_COLORS: Record<AudioNodeCategory, string> = {
  Sources: "#156f75",
  Modulation: "#9a6412",
  Effects: "#2b528c",
  Output: "#8c2d5e",
};

export const AUDIO_NODE_SPECS: Record<AudioGraphNodeType, AudioNodeSpec> = {
  // Sources (3)
  oscillator: {
    type: "oscillator",
    category: "Sources",
    label: "Oscillator",
    headerColor: AUDIO_HEADER_COLORS.Sources,
    description: "Synthesizes a periodic waveform (sine, saw, square, or triangle).",
    inputs: [
      { name: "freq", label: "Freq", kind: "control", optional: true },
      { name: "gain", label: "Gain", kind: "control", optional: true },
    ],
    outputs: [{ name: "out", label: "Out", kind: "audio" }],
    createDefaultKind: () => ({
      type: "oscillator",
      waveform: "sine",
      frequency_hz: 220,
      gain: 0.4,
    }),
  },
  noise: {
    type: "noise",
    category: "Sources",
    label: "White Noise",
    headerColor: AUDIO_HEADER_COLORS.Sources,
    description: "Generates deterministic seeded white noise.",
    inputs: [{ name: "gain", label: "Gain", kind: "control", optional: true }],
    outputs: [{ name: "out", label: "Out", kind: "audio" }],
    createDefaultKind: () => ({
      type: "noise",
      gain: 0.25,
      seed: 1,
    }),
  },
  clip_player: {
    type: "clip_player",
    category: "Sources",
    label: "Clip Player",
    headerColor: AUDIO_HEADER_COLORS.Sources,
    description: "Plays a project audio clip asset with gain, pitch, and looping controls.",
    inputs: [
      { name: "gain", label: "Gain", kind: "control", optional: true },
      { name: "pitch", label: "Pitch", kind: "control", optional: true },
    ],
    outputs: [{ name: "out", label: "Out", kind: "audio" }],
    createDefaultKind: () => ({
      type: "clip_player",
      clip: null,
      gain: 1.0,
      pitch: 1.0,
      looping: false,
    }),
  },

  // Modulation (3)
  parameter: {
    type: "parameter",
    category: "Modulation",
    label: "Parameter",
    headerColor: AUDIO_HEADER_COLORS.Modulation,
    description: "Outputs a live gameplay-modulated float parameter.",
    inputs: [],
    outputs: [{ name: "value", label: "Value", kind: "control" }],
    createDefaultKind: () => ({
      type: "parameter",
      name: "intensity",
    }),
  },
  randomizer: {
    type: "randomizer",
    category: "Modulation",
    label: "Randomizer",
    headerColor: AUDIO_HEADER_COLORS.Modulation,
    description: "Generates a deterministic random control value in [min, max].",
    inputs: [],
    outputs: [{ name: "value", label: "Value", kind: "control" }],
    createDefaultKind: () => ({
      type: "randomizer",
      min: 0.85,
      max: 1.15,
      seed: 42,
    }),
  },
  math: {
    type: "math",
    category: "Modulation",
    label: "Math",
    headerColor: AUDIO_HEADER_COLORS.Modulation,
    description: "Combines or shapes control signals (add, mul, clamp, map).",
    inputs: [
      { name: "a", label: "A", kind: "control", optional: true },
      { name: "b", label: "B", kind: "control", optional: true },
    ],
    outputs: [{ name: "value", label: "Value", kind: "control" }],
    createDefaultKind: () => ({
      type: "math",
      op: "mul",
      a: 1.0,
      b: 1.0,
    }),
  },

  // Effects (6)
  gain: {
    type: "gain",
    category: "Effects",
    label: "Gain",
    headerColor: AUDIO_HEADER_COLORS.Effects,
    description: "Scales the amplitude of an audio signal.",
    inputs: [
      { name: "in", label: "In", kind: "audio" },
      { name: "gain", label: "Gain", kind: "control", optional: true },
    ],
    outputs: [{ name: "out", label: "Out", kind: "audio" }],
    createDefaultKind: () => ({
      type: "gain",
      gain: 0.8,
    }),
  },
  mixer: {
    type: "mixer",
    category: "Effects",
    label: "Mixer",
    headerColor: AUDIO_HEADER_COLORS.Effects,
    description: "Blends two audio streams with independent channel gains.",
    inputs: [
      { name: "in_a", label: "In A", kind: "audio" },
      { name: "in_b", label: "In B", kind: "audio", optional: true },
    ],
    outputs: [{ name: "out", label: "Out", kind: "audio" }],
    createDefaultKind: () => ({
      type: "mixer",
      gain_a: 0.5,
      gain_b: 0.5,
    }),
  },
  low_pass: {
    type: "low_pass",
    category: "Effects",
    label: "Low-Pass Filter",
    headerColor: AUDIO_HEADER_COLORS.Effects,
    description: "Attenuates frequencies above the cutoff frequency.",
    inputs: [
      { name: "in", label: "In", kind: "audio" },
      { name: "cutoff", label: "Cutoff", kind: "control", optional: true },
    ],
    outputs: [{ name: "out", label: "Out", kind: "audio" }],
    createDefaultKind: () => ({
      type: "low_pass",
      cutoff_hz: 1400,
      q: 0.707,
    }),
  },
  high_pass: {
    type: "high_pass",
    category: "Effects",
    label: "High-Pass Filter",
    headerColor: AUDIO_HEADER_COLORS.Effects,
    description: "Attenuates frequencies below the cutoff frequency.",
    inputs: [
      { name: "in", label: "In", kind: "audio" },
      { name: "cutoff", label: "Cutoff", kind: "control", optional: true },
    ],
    outputs: [{ name: "out", label: "Out", kind: "audio" }],
    createDefaultKind: () => ({
      type: "high_pass",
      cutoff_hz: 200,
      q: 0.707,
    }),
  },
  delay: {
    type: "delay",
    category: "Effects",
    label: "Delay",
    headerColor: AUDIO_HEADER_COLORS.Effects,
    description: "Stereo feedback delay line with wet/dry mix control.",
    inputs: [
      { name: "in", label: "In", kind: "audio" },
      { name: "mix", label: "Mix", kind: "control", optional: true },
    ],
    outputs: [{ name: "out", label: "Out", kind: "audio" }],
    createDefaultKind: () => ({
      type: "delay",
      delay_ms: 180,
      feedback: 0.35,
      mix: 0.3,
    }),
  },
  reverb: {
    type: "reverb",
    category: "Effects",
    label: "Reverb",
    headerColor: AUDIO_HEADER_COLORS.Effects,
    description: "Algorithmic room reverb with room size, damping, and wet/dry mix.",
    inputs: [
      { name: "in", label: "In", kind: "audio" },
      { name: "mix", label: "Mix", kind: "control", optional: true },
    ],
    outputs: [{ name: "out", label: "Out", kind: "audio" }],
    createDefaultKind: () => ({
      type: "reverb",
      room_size: 0.65,
      damping: 0.4,
      mix: 0.3,
    }),
  },

  // Output (1)
  output: {
    type: "output",
    category: "Output",
    label: "Audio Output",
    headerColor: AUDIO_HEADER_COLORS.Output,
    description: "Routes the final stereo DSP graph output to an audio mixer bus.",
    inputs: [{ name: "in", label: "In", kind: "audio" }],
    outputs: [],
    createDefaultKind: () => ({
      type: "output",
      bus: "sfx",
    }),
  },
};

export const AUDIO_NODE_SPEC_LIST: readonly AudioNodeSpec[] =
  Object.values(AUDIO_NODE_SPECS);

export function getAudioNodeSpec(type: AudioGraphNodeType): AudioNodeSpec {
  return AUDIO_NODE_SPECS[type];
}

export function isAudioGraphPath(path: string): boolean {
  return path.trim().toLowerCase().endsWith(AUDIO_GRAPH_SUFFIX);
}

const VALID_PARAM_RE = /^[A-Za-z_][A-Za-z0-9_]*$/;

export function isValidAudioParamName(name: string): boolean {
  return VALID_PARAM_RE.test(name);
}

export function nextAudioNodeId(graph: AudioGraphSpec, prefix = "n"): string {
  const existing = new Set(graph.nodes.map((n) => n.id));
  let counter = graph.nodes.length + 1;
  while (existing.has(`${prefix}${counter}`)) {
    counter += 1;
  }
  return `${prefix}${counter}`;
}

export function nextAudioEdgeId(graph: AudioGraphSpec): string {
  const existing = new Set(graph.edges.map((e) => e.id));
  let counter = graph.edges.length + 1;
  while (existing.has(`e${counter}`)) {
    counter += 1;
  }
  return `e${counter}`;
}

export function createAudioNode(
  id: string,
  type: AudioGraphNodeType,
  x: number,
  y: number,
): AudioGraphNode {
  return {
    id,
    x: Math.round(x),
    y: Math.round(y),
    kind: AUDIO_NODE_SPECS[type].createDefaultKind(),
  };
}

export function addAudioNode(
  graph: AudioGraphSpec,
  type: AudioGraphNodeType,
  x: number,
  y: number,
): { graph: AudioGraphSpec; node: AudioGraphNode } {
  const node = createAudioNode(nextAudioNodeId(graph), type, x, y);
  return {
    graph: {
      ...graph,
      nodes: [...graph.nodes, node],
    },
    node,
  };
}

export function updateAudioNode(
  graph: AudioGraphSpec,
  nodeId: string,
  updater: (node: AudioGraphNode) => AudioGraphNode,
): AudioGraphSpec {
  return {
    ...graph,
    nodes: graph.nodes.map((node) => (node.id === nodeId ? updater(node) : node)),
  };
}

export function updateAudioNodePosition(
  graph: AudioGraphSpec,
  nodeId: string,
  x: number,
  y: number,
): AudioGraphSpec {
  return updateAudioNode(graph, nodeId, (node) => ({
    ...node,
    x: Math.round(x),
    y: Math.round(y),
  }));
}

export function removeAudioNode(
  graph: AudioGraphSpec,
  nodeId: string,
): AudioGraphSpec {
  return {
    ...graph,
    nodes: graph.nodes.filter((n) => n.id !== nodeId),
    edges: graph.edges.filter(
      (e) => e.from_node !== nodeId && e.to_node !== nodeId,
    ),
  };
}

export function areAudioPinKindsCompatible(
  fromKind: AudioPinKind,
  toKind: AudioPinKind,
): boolean {
  return fromKind === toKind;
}

export function canConnectAudioPins(
  graph: AudioGraphSpec,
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
  const fromSpec = AUDIO_NODE_SPECS[fromNode.kind.type];
  const toSpec = AUDIO_NODE_SPECS[toNode.kind.type];
  const fromPin = fromSpec.outputs.find((p) => p.name === fromPinName);
  const toPin = toSpec.inputs.find((p) => p.name === toPinName);
  if (!fromPin) {
    return { ok: false, reason: `Unknown output pin '${fromPinName}'.` };
  }
  if (!toPin) {
    return { ok: false, reason: `Unknown input pin '${toPinName}'.` };
  }
  if (!areAudioPinKindsCompatible(fromPin.kind, toPin.kind)) {
    return {
      ok: false,
      reason: `Cannot connect '${fromPin.kind}' output to '${toPin.kind}' input.`,
    };
  }
  return { ok: true };
}

/**
 * Connects `(fromNodeId, fromPinName)` -> `(toNodeId, toPinName)`.
 * Enforces:
 * - `audio -> audio` and `control -> control` pin kind compatibility
 * - Single incoming edge per input pin (replaces any existing connection into `toNodeId.toPinName`)
 * - Fan-out allowed from output pins
 * - No self-loops or duplicate identical edges
 */
export function addAudioEdge(
  graph: AudioGraphSpec,
  fromNodeId: string,
  fromPinName: string,
  toNodeId: string,
  toPinName: string,
): { graph: AudioGraphSpec; edge: AudioGraphEdge | null; error?: string } {
  const check = canConnectAudioPins(
    graph,
    fromNodeId,
    fromPinName,
    toNodeId,
    toPinName,
  );
  if (!check.ok) {
    return { graph, edge: null, error: check.reason };
  }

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

  const filteredEdges = graph.edges.filter(
    (e) => !(e.to_node === toNodeId && e.to_pin === toPinName),
  );

  const edge: AudioGraphEdge = {
    id: nextAudioEdgeId(graph),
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

export function removeAudioEdge(
  graph: AudioGraphSpec,
  edgeId: string,
): AudioGraphSpec {
  return {
    ...graph,
    edges: graph.edges.filter((e) => e.id !== edgeId),
  };
}

export function disconnectAudioInputPin(
  graph: AudioGraphSpec,
  nodeId: string,
  pinName: string,
): AudioGraphSpec {
  return {
    ...graph,
    edges: graph.edges.filter(
      (e) => !(e.to_node === nodeId && e.to_pin === pinName),
    ),
  };
}

export function isAudioInputPinConnected(
  graph: AudioGraphSpec,
  nodeId: string,
  pinName: string,
): boolean {
  return graph.edges.some((e) => e.to_node === nodeId && e.to_pin === pinName);
}

export function addAudioParam(
  graph: AudioGraphSpec,
  param: AudioGraphParam,
): AudioGraphSpec {
  return {
    ...graph,
    parameters: [...graph.parameters, param],
  };
}

export function updateAudioParam(
  graph: AudioGraphSpec,
  previousName: string,
  next: AudioGraphParam,
): AudioGraphSpec {
  const renamed = previousName !== next.name;
  return {
    ...graph,
    parameters: graph.parameters.map((p) => (p.name === previousName ? next : p)),
    nodes: renamed
      ? graph.nodes.map((node) =>
          node.kind.type === "parameter" && node.kind.name === previousName
            ? { ...node, kind: { ...node.kind, name: next.name } }
            : node,
        )
      : graph.nodes,
  };
}

export function removeAudioParam(
  graph: AudioGraphSpec,
  name: string,
): AudioGraphSpec {
  return {
    ...graph,
    parameters: graph.parameters.filter((p) => p.name !== name),
  };
}

export function defaultPreviewParams(
  graph: AudioGraphSpec,
): Record<string, number> {
  const out: Record<string, number> = {};
  for (const param of graph.parameters) {
    out[param.name] = param.default_value;
  }
  return out;
}

export function createStarterAudioGraph(): AudioGraphSpec {
  return {
    version: AUDIO_GRAPH_VERSION,
    parameters: [
      { name: "pitch_hz", default_value: 220, min: 55, max: 880 },
      { name: "cutoff_hz", default_value: 1600, min: 120, max: 8000 },
      { name: "reverb_mix", default_value: 0.3, min: 0, max: 1 },
    ],
    nodes: [
      { id: "n1", x: 50, y: 60, kind: { type: "parameter", name: "pitch_hz" } },
      {
        id: "n2",
        x: 340,
        y: 60,
        kind: {
          type: "oscillator",
          waveform: "saw",
          frequency_hz: 220,
          gain: 0.35,
        },
      },
      { id: "n3", x: 340, y: 270, kind: { type: "parameter", name: "cutoff_hz" } },
      {
        id: "n4",
        x: 640,
        y: 120,
        kind: { type: "low_pass", cutoff_hz: 1600, q: 0.85 },
      },
      { id: "n5", x: 640, y: 310, kind: { type: "parameter", name: "reverb_mix" } },
      {
        id: "n6",
        x: 940,
        y: 150,
        kind: { type: "reverb", room_size: 0.65, damping: 0.4, mix: 0.3 },
      },
      { id: "n7", x: 1240, y: 170, kind: { type: "output", bus: "sfx" } },
    ],
    edges: [
      { id: "e1", from_node: "n1", from_pin: "value", to_node: "n2", to_pin: "freq" },
      { id: "e2", from_node: "n2", from_pin: "out", to_node: "n4", to_pin: "in" },
      { id: "e3", from_node: "n3", from_pin: "value", to_node: "n4", to_pin: "cutoff" },
      { id: "e4", from_node: "n4", from_pin: "out", to_node: "n6", to_pin: "in" },
      { id: "e5", from_node: "n5", from_pin: "value", to_node: "n6", to_pin: "mix" },
      { id: "e6", from_node: "n6", from_pin: "out", to_node: "n7", to_pin: "in" },
    ],
  };
}

export function autoLayoutAudioGraph(graph: AudioGraphSpec): AudioGraphSpec {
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
    if ((incoming.get(node.id) ?? 0) === 0) {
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

  // Ensure Output nodes sit at the rightmost column
  let maxNonOutputDepth = 0;
  for (const node of graph.nodes) {
    if (node.kind.type !== "output") {
      maxNonOutputDepth = Math.max(maxNonOutputDepth, depth.get(node.id) ?? 0);
    }
  }
  for (const node of graph.nodes) {
    if (node.kind.type === "output") {
      const current = depth.get(node.id) ?? 0;
      depth.set(node.id, Math.max(current, maxNonOutputDepth + (graph.nodes.length > 1 ? 1 : 0)));
    }
  }

  const columns = new Map<number, AudioGraphNode[]>();
  for (const node of graph.nodes) {
    const col = depth.get(node.id) ?? 0;
    const list = columns.get(col) ?? [];
    list.push(node);
    columns.set(col, list);
  }

  const positions = new Map<string, { x: number; y: number }>();
  const colSpacing = 300;
  const rowSpacing = 210;
  const sortedCols = [...columns.keys()].sort((a, b) => a - b);
  for (const col of sortedCols) {
    const list = columns.get(col) ?? [];
    list.forEach((node, rowIdx) => {
      positions.set(node.id, {
        x: 50 + col * colSpacing,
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

export function validateAudioGraph(graph: AudioGraphSpec): AudioGraphError[] {
  const errors: AudioGraphError[] = [];
  const nodeMap = new Map<string, AudioGraphNode>();
  const paramNames = new Set<string>();

  // 1. Validate parameters
  for (const param of graph.parameters) {
    if (!isValidAudioParamName(param.name)) {
      errors.push({
        node_id: null,
        message: `Invalid parameter name '${param.name}'. Use letters, digits, and '_' starting with a letter or '_'.`,
      });
    } else if (paramNames.has(param.name)) {
      errors.push({
        node_id: null,
        message: `Duplicate parameter '${param.name}'.`,
      });
    } else {
      paramNames.add(param.name);
    }

    if (
      !Number.isFinite(param.min) ||
      !Number.isFinite(param.max) ||
      !Number.isFinite(param.default_value)
    ) {
      errors.push({
        node_id: null,
        message: `Parameter '${param.name}' contains non-finite values.`,
      });
    } else if (param.min > param.max) {
      errors.push({
        node_id: null,
        message: `Parameter '${param.name}' has min (${param.min}) greater than max (${param.max}).`,
      });
    }
  }

  // 2. Validate nodes & output count
  const outputNodes: AudioGraphNode[] = [];
  for (const node of graph.nodes) {
    if (nodeMap.has(node.id)) {
      errors.push({
        node_id: node.id,
        message: `Duplicate node id '${node.id}'.`,
      });
      continue;
    }
    nodeMap.set(node.id, node);

    const spec = AUDIO_NODE_SPECS[node.kind.type];
    if (!spec) {
      errors.push({
        node_id: node.id,
        message: `Unknown node kind '${(node.kind as { type: string }).type}'.`,
      });
      continue;
    }

    if (node.kind.type === "output") {
      outputNodes.push(node);
    }

    if (node.kind.type === "parameter") {
      if (!isValidAudioParamName(node.kind.name)) {
        errors.push({
          node_id: node.id,
          message: `Invalid parameter reference '${node.kind.name}'.`,
        });
      } else if (!paramNames.has(node.kind.name)) {
        errors.push({
          node_id: node.id,
          message: `Parameter '${node.kind.name}' is not declared in Gameplay Parameters.`,
        });
      }
    }

    if (node.kind.type === "randomizer") {
      if (!Number.isFinite(node.kind.min) || !Number.isFinite(node.kind.max)) {
        errors.push({
          node_id: node.id,
          message: "Randomizer min/max must be finite numbers.",
        });
      } else if (node.kind.min > node.kind.max) {
        errors.push({
          node_id: node.id,
          message: `Randomizer min (${node.kind.min}) cannot exceed max (${node.kind.max}).`,
        });
      }
    }

    if (node.kind.type === "oscillator") {
      if (!Number.isFinite(node.kind.frequency_hz) || node.kind.frequency_hz <= 0) {
        errors.push({
          node_id: node.id,
          message: "Oscillator frequency must be greater than 0 Hz.",
        });
      }
    }

    if (node.kind.type === "low_pass" || node.kind.type === "high_pass") {
      if (
        !Number.isFinite(node.kind.cutoff_hz) ||
        node.kind.cutoff_hz < 20 ||
        node.kind.cutoff_hz > 20000
      ) {
        errors.push({
          node_id: node.id,
          message: "Filter cutoff must be between 20 Hz and 20000 Hz.",
        });
      }
      if (!Number.isFinite(node.kind.q) || node.kind.q <= 0 || node.kind.q > 24) {
        errors.push({
          node_id: node.id,
          message: "Filter Q must be in (0, 24].",
        });
      }
    }

    if (node.kind.type === "delay") {
      if (
        !Number.isFinite(node.kind.delay_ms) ||
        node.kind.delay_ms <= 0 ||
        node.kind.delay_ms > 5000
      ) {
        errors.push({
          node_id: node.id,
          message: "Delay time must be in (0, 5000] ms.",
        });
      }
      if (
        !Number.isFinite(node.kind.feedback) ||
        node.kind.feedback < 0 ||
        node.kind.feedback > 0.98
      ) {
        errors.push({
          node_id: node.id,
          message: "Delay feedback must be in [0, 0.98].",
        });
      }
      if (
        !Number.isFinite(node.kind.mix) ||
        node.kind.mix < 0 ||
        node.kind.mix > 1
      ) {
        errors.push({
          node_id: node.id,
          message: "Delay mix must be in [0, 1].",
        });
      }
    }

    if (node.kind.type === "reverb") {
      if (
        !Number.isFinite(node.kind.room_size) ||
        node.kind.room_size < 0 ||
        node.kind.room_size > 1
      ) {
        errors.push({
          node_id: node.id,
          message: "Reverb room_size must be in [0, 1].",
        });
      }
      if (
        !Number.isFinite(node.kind.damping) ||
        node.kind.damping < 0 ||
        node.kind.damping > 1
      ) {
        errors.push({
          node_id: node.id,
          message: "Reverb damping must be in [0, 1].",
        });
      }
      if (
        !Number.isFinite(node.kind.mix) ||
        node.kind.mix < 0 ||
        node.kind.mix > 1
      ) {
        errors.push({
          node_id: node.id,
          message: "Reverb mix must be in [0, 1].",
        });
      }
    }
  }

  if (outputNodes.length === 0) {
    errors.push({
      node_id: null,
      message: "Audio graph must contain an Output node.",
    });
  } else if (outputNodes.length > 1) {
    for (let i = 1; i < outputNodes.length; i++) {
      errors.push({
        node_id: outputNodes[i].id,
        message: "Only one Output node is allowed per audio graph.",
      });
    }
  }

  // 3. Validate edges & build adjacency for DAG cycle check
  const adj = new Map<string, string[]>();
  const targetedInputs = new Set<string>();
  for (const edge of graph.edges) {
    const fromNode = nodeMap.get(edge.from_node);
    const toNode = nodeMap.get(edge.to_node);
    if (!fromNode || !toNode) {
      errors.push({
        node_id: fromNode ? fromNode.id : toNode ? toNode.id : null,
        message: `Edge '${edge.id}' references missing node (${edge.from_node} -> ${edge.to_node}).`,
      });
      continue;
    }

    if (edge.from_node === edge.to_node) {
      errors.push({
        node_id: edge.from_node,
        message: `Self-loop edge '${edge.id}' is not allowed.`,
      });
      continue;
    }

    const fromPin = AUDIO_NODE_SPECS[fromNode.kind.type]?.outputs.find(
      (p) => p.name === edge.from_pin,
    );
    const toPin = AUDIO_NODE_SPECS[toNode.kind.type]?.inputs.find(
      (p) => p.name === edge.to_pin,
    );
    if (!fromPin || !toPin) {
      errors.push({
        node_id: !fromPin ? fromNode.id : toNode.id,
        message: `Edge '${edge.id}' references unknown pin (${edge.from_node}.${edge.from_pin} -> ${edge.to_node}.${edge.to_pin}).`,
      });
      continue;
    }

    if (!areAudioPinKindsCompatible(fromPin.kind, toPin.kind)) {
      errors.push({
        node_id: toNode.id,
        message: `Incompatible pin types on edge '${edge.id}' (${fromPin.kind} -> ${toPin.kind}).`,
      });
      continue;
    }

    const inputKey = `${edge.to_node}:${edge.to_pin}`;
    if (targetedInputs.has(inputKey)) {
      errors.push({
        node_id: toNode.id,
        message: `Input pin '${edge.to_node}.${edge.to_pin}' has multiple incoming connections.`,
      });
    } else {
      targetedInputs.add(inputKey);
    }

    const list = adj.get(edge.from_node) ?? [];
    list.push(edge.to_node);
    adj.set(edge.from_node, list);
  }

  // 4. DAG cycle detection (3-color DFS)
  const visitState = new Map<string, number>(); // 0=unvisited, 1=visiting, 2=visited
  const reportedCycles = new Set<string>();
  const dfs = (id: string) => {
    visitState.set(id, 1);
    for (const nextId of adj.get(id) ?? []) {
      const st = visitState.get(nextId) ?? 0;
      if (st === 1) {
        if (!reportedCycles.has(nextId)) {
          reportedCycles.add(nextId);
          errors.push({
            node_id: nextId,
            message: `Cycle detected in audio graph involving node '${nextId}'.`,
          });
        }
      } else if (st === 0) {
        dfs(nextId);
      }
    }
    visitState.set(id, 2);
  };
  for (const node of graph.nodes) {
    if ((visitState.get(node.id) ?? 0) === 0) {
      dfs(node.id);
    }
  }

  return errors;
}

/**
 * Normalizes a user-provided audio graph name into a safe assets-relative `.agraph.ron` path
 * (defaulting to `audio/<name>.agraph.ron`). Returns `null` if invalid or attempting path traversal.
 */
export function normalizeAudioGraphPath(
  rawName: string,
  folder = "audio",
): string | null {
  const cleaned = rawName.trim().replace(/\\/g, "/").replace(/^\/+|\/+$/g, "");
  if (!cleaned) {
    return null;
  }
  const withExt = cleaned.toLowerCase().endsWith(AUDIO_GRAPH_SUFFIX)
    ? cleaned
    : `${cleaned}${AUDIO_GRAPH_SUFFIX}`;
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
  const last = segments[segments.length - 1];
  const stem = last.slice(0, last.length - AUDIO_GRAPH_SUFFIX.length);
  if (!stem || stem.startsWith(".") || stem.endsWith(".")) {
    return null;
  }
  return combined;
}
