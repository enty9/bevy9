export const MODEL_ANIMATION = "engine_scene::model_animation::ModelAnimation";

export interface ModelSource {
  nodes: { name: string; children: number[] }[];
  skins: { name: string; joints: number[] }[];
  clips: { name: string; duration: number | null; channels: { node: number; property: string; interpolation: string; keys: number }[] }[];
}
export interface BlendState {
  name: string;
  inputs: { clip: number; weight: number }[];
  next: number | null;
  events: { time: number; name: string; sound: string | null }[];
}
export interface ModelAnimation { initial: number; states: BlendState[] }
export const newState = (name: string, clip = 0): BlendState => ({ name, inputs: [{ clip, weight: 1 }], next: null, events: [] });
export const defaultModelGraph = (): ModelAnimation => ({ initial: 0, states: [newState("Idle")] });

export function removeState(graph: ModelAnimation, index: number): ModelAnimation {
  const shift = (i: number) => i > index ? i - 1 : i;
  return {
    initial: graph.initial === index ? 0 : shift(graph.initial),
    states: graph.states.filter((_, i) => i !== index).map(s => ({ ...s, next: s.next === null || s.next === index ? null : shift(s.next) })),
  };
}

export function duration(state: BlendState, source: ModelSource): number | null {
  let end = 0;
  for (const { clip } of state.inputs) {
    const length = source.clips[clip]?.duration;
    if (length == null) return null;
    end = Math.max(end, length);
  }
  return end;
}

export function graphError(graph: ModelAnimation, source: ModelSource): string | null {
  if (!graph.states[graph.initial]) return "Choose a starting state.";
  for (const [i, state] of graph.states.entries()) {
    const prefix = `State ${i + 1}: `;
    if (state.next !== null && !graph.states[state.next]) return prefix + "missing destination.";
    if (!state.inputs.some(c => c.weight > 0) || state.inputs.some(c => !source.clips[c.clip] || !Number.isFinite(c.weight) || c.weight < 0 || c.weight > 1)) return prefix + "choose clips and weights (0–1) with at least one positive weight.";
    const end = duration(state, source);
    if (end !== null && end < 0.001) return prefix + "the blend must last at least 1 ms.";
    if (state.events.some(e => !Number.isFinite(e.time) || e.time < 0 || (end !== null && e.time > end) || (!e.name.trim() && !e.sound))) return prefix + "each key needs a time on the timeline and a marker name or sound.";
  }
  return null;
}

/** Keep the joint ancestry, including any non-joint spacer nodes, in hierarchy order. */
export function boneRows(source: ModelSource, skin: number) {
  const joints = new Set(source.skins[skin]?.joints);
  const parent = new Map<number, number>();
  source.nodes.forEach((n, i) => n.children.forEach(c => parent.set(c, i)));
  const included = new Set<number>();
  for (const joint of joints) {
    let node: number | undefined = joint;
    while (node !== undefined && !included.has(node)) { included.add(node); node = parent.get(node); }
  }
  const stack = [...included].filter(n => !parent.has(n)).reverse().map(node => ({ node, depth: 0 }));
  const rows = [];
  while (stack.length) {
    const {node, depth} = stack.pop()!;
    rows.push({ node, depth, joint: joints.has(node) });
    for (const c of [...source.nodes[node].children].reverse()) if (included.has(c)) stack.push({node: c, depth: depth + 1});
  }
  return rows;
}
