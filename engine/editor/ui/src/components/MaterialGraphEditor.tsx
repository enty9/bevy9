import { useLayoutEffect, useRef, useState } from "react";
import type { AssetRecord } from "../protocol/types";
import {
  materialOps, type MaterialDomain, type MaterialGraph, type MaterialNode,
  type MaterialOp, type OutputName,
} from "../lib/materialGraph";
import "./MaterialGraphEditor.css";

const disconnected = -1;
const outputSockets: [OutputName, string][] = [
  ["base_color", "Base Color · RGBA"], ["roughness", "Roughness · scalar"],
  ["metallic", "Metallic · scalar"], ["normal", "Normal · tangent RGB"],
  ["emissive", "Emissive · RGBA"],
];

export function MaterialGraphEditor({ value, assets, domains, readOnly, onApply }: {
  value: MaterialGraph;
  assets: AssetRecord[];
  domains: MaterialDomain[];
  readOnly: boolean;
  onApply: (value: MaterialGraph) => Promise<void>;
}) {
  const [draft, setDraft] = useState(value);
  const [nextOp, setNextOp] = useState<MaterialOp>("Color");
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const [wires, setWires] = useState<string[]>([]);
  const canvas = useRef<HTMLDivElement>(null);
  const images = assets.filter(a => a.kind === "image");
  const disabled = readOnly || pending;

  useLayoutEffect(() => {
    const graph = canvas.current;
    if (!graph) return;
    function measure() {
      if (!graph) return;
      const bounds = graph.getBoundingClientRect();
      const sources = new Map(Array.from(graph.querySelectorAll<HTMLElement>("[data-source]"),
        port => [port.dataset.source, port.getBoundingClientRect()]));
      const paths = Array.from(graph.querySelectorAll<HTMLElement>("[data-wire]"), port => {
        const from = sources.get(port.dataset.wire);
        if (!from) return "";
        const to = port.getBoundingClientRect();
        const x1 = from.left - bounds.left;
        const x2 = to.left - bounds.left;
        const y1 = from.top + from.height / 2 - bounds.top;
        const y2 = to.top + to.height / 2 - bounds.top;
        const gutter = Math.max(2, Math.min(x1, x2) - 6 - Number(port.dataset.wire) % 4 * 3);
        return `M ${x1} ${y1} C ${gutter} ${y1}, ${gutter} ${y2}, ${x2} ${y2}`;
      }).filter(Boolean);
      setWires(paths);
    }
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(graph);
    return () => observer.disconnect();
  }, [draft]);

  function editNode(id: number, patch: Partial<MaterialNode>) {
    setDraft(current => ({ ...current, nodes: current.nodes.map(n => n.id === id ? { ...n, ...patch } : n) }));
  }

  function removeNode(id: number) {
    setDraft(current => ({
      ...current,
      nodes: current.nodes.filter(n => n.id !== id).map(n => ({
        ...n, inputs: n.inputs.map(input => input === id ? disconnected : input),
      })),
      outputs: Object.fromEntries(Object.entries(current.outputs).map(([name, input]) =>
        [name, input === id ? null : input])) as MaterialGraph["outputs"],
    }));
  }

  async function apply() {
    setError("");
    const nodes = draft.nodes.map(n => n.op === "Texture" && n.inputs[0] === disconnected
      ? { ...n, inputs: [] } : n);
    const incomplete = nodes.find(n => n.inputs.includes(disconnected) || (n.op === "Texture" && !n.texture));
    if (incomplete) {
      setError(`Connect the required inputs on #${incomplete.id} ${incomplete.op}.`);
      return;
    }
    setPending(true);
    try {
      await onApply({ ...draft, nodes });
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setPending(false);
    }
  }

  function connection(label: string, id: number | null | undefined, change: (id: number) => void, own?: number) {
    return <label key={label} data-wire={id == null || id === disconnected ? undefined : id}>
      {label}
      <select value={id ?? disconnected} onChange={event => change(Number(event.target.value))}>
        <option value={disconnected}>— Disconnected —</option>
        {draft.nodes.filter(node => node.id !== own).map(node =>
          <option value={node.id} key={node.id}>#{node.id} {node.op}</option>)}
      </select>
    </label>;
  }

  return <fieldset className="material-graph" disabled={disabled}>
    <div className="material-graph-toolbar">
      <select aria-label="Operation" value={nextOp} onChange={e => setNextOp(e.target.value as MaterialOp)}>
        {Object.keys(materialOps).map(op => <option key={op}>{op}</option>)}
      </select>
      <button type="button" disabled={draft.nodes.length >= 64} onClick={() => setDraft(current => {
        let id = 1;
        while (current.nodes.some(node => node.id === id)) id++;
        return { ...current, nodes: [...current.nodes, {
          id, op: nextOp, inputs: materialOps[nextOp].map(() => disconnected),
          value: nextOp === "Color" ? [1, 1, 1, 1] : [0, 0, 0, 0], texture: null,
        }] };
      })}>Add node</button>
    </div>
    <div className="material-graph-scroll">
      <div className="material-graph-canvas" ref={canvas}>
        <svg aria-hidden="true">{wires.map((path, i) => <path key={i} d={path} />)}</svg>
        {draft.nodes.map(node => <section key={node.id} className="material-graph-node">
          <header data-source={node.id}>
            <strong>#{node.id} {node.op}</strong>
            <button type="button" aria-label={`Remove node ${node.id}`} onClick={() => removeNode(node.id)}>×</button>
          </header>
          {materialOps[node.op].map((label, index) => connection(label, node.inputs[index], id => {
            const inputs = materialOps[node.op].map((_, i) => i === index ? id : node.inputs[i] ?? disconnected);
            editNode(node.id, { inputs });
          }, node.id))}
          {node.op === "Texture" && <label>Image<select value={node.texture ?? ""}
            onChange={e => editNode(node.id, { texture: e.target.value || null })}>
            <option value="">Select image…</option>
            {node.texture && !images.some(a => a.uuid === node.texture) &&
              <option value={node.texture}>Unavailable image</option>}
            {images.map(image => <option key={image.uuid} value={image.uuid}>{image.relative_path}</option>)}
          </select></label>}
          {(node.op === "Color" ? ["R", "G", "B", "A"] : node.op === "Scalar" ? ["Value"]
            : node.op === "Vector2" ? ["X", "Y"] : []).map((label, i) => <label key={label}>
            {label}<input type="number" step="any" min={-65504} max={65504} value={node.value[i]}
              onChange={e => {
                const value: MaterialNode["value"] = [...node.value];
                value[i] = e.target.valueAsNumber || 0;
                editNode(node.id, { value });
              }} />
          </label>)}
        </section>)}
        <section className="material-graph-node material-graph-surface">
          <header><strong>Surface</strong></header>
          <label>Domain<select value={draft.domain} onChange={e => {
            const domain = e.target.value as MaterialDomain;
            setDraft(current => ({ ...current, domain, outputs: domain === "Pbr" ? current.outputs : {
              base_color: current.outputs.base_color, roughness: null, metallic: null, normal: null, emissive: null,
            } }));
          }}>
            {!domains.includes(draft.domain) && <option disabled>{draft.domain}</option>}
            {domains.map(domain => <option key={domain}>{domain}</option>)}
          </select></label>
          {outputSockets.filter(([name]) => name === "base_color" || draft.domain === "Pbr")
            .map(([name, label]) => connection(label, draft.outputs[name], id => setDraft(current => ({
              ...current, outputs: { ...current.outputs, [name]: id === disconnected ? null : id },
            }))))}
        </section>
      </div>
    </div>
    {error && <p role="alert" className="material-graph-error">{error}</p>}
    {!domains.includes(draft.domain) && <p className="muted">The domain requires a matching primitive or sprite.</p>}
    <div className="material-graph-toolbar">
      <button type="button" onClick={() => { setDraft(value); setError(""); }}>Reset draft</button>
      <button type="button" className="primary" disabled={!domains.includes(draft.domain)} onClick={() => void apply()}>
        {pending ? "Applying…" : "Apply to viewport"}
      </button>
    </div>
  </fieldset>;
}
