import { useEffect, useState } from "react";
import { boneRows, duration, graphError, newState, removeState, type BlendState, type ModelAnimation, type ModelSource } from "../lib/modelAnimation";
import type { BrpClient } from "../protocol/brpClient";
import type { AssetRecord } from "../protocol/types";

function ClipInspector({source}: {source: ModelSource}) {
  const [skin, setSkin] = useState(0);
  const [clip, setClip] = useState(0);
  const current = source.clips[clip];
  return <>
    <details open><summary>Skeleton hierarchy ({source.skins.length})</summary>
      {source.skins.length ? <><select aria-label="Skeleton" value={skin} onChange={e => setSkin(+e.target.value)}>{source.skins.map((s,i) => <option key={i} value={i}>{s.name}</option>)}</select>
        {boneRows(source, skin).map(({node, depth, joint}) => <div key={node} className={joint ? "" : "muted"} style={{paddingInlineStart: 10 * depth}}>{joint ? "◇" : "└"} {source.nodes[node].name}</div>)}
      </> : <p className="muted">No skin; node transform clips can still play.</p>}
    </details>
    <details><summary>AnimationClip inspector ({source.clips.length})</summary>
      {current ? <><select aria-label="Inspect clip" value={clip} onChange={e => setClip(+e.target.value)}>{source.clips.map((c,i) => <option key={i} value={i}>#{i} {c.name}</option>)}</select>
        <p>{current.duration ?? "?"} s · {current.channels.length} channels</p>
        {current.channels.map((c,i) => <div key={i}>{source.nodes[c.node].name} · {c.property} · {c.keys} keys ({c.interpolation})</div>)}</> : <p>No animation clips.</p>}
    </details>
  </>;
}

function GraphEditor({value, source, assets, onApply}: {value: ModelAnimation; source: ModelSource; assets: AssetRecord[]; onApply: (v: ModelAnimation) => void}) {
  const [graph, setGraph] = useState(value);
  const [selected, select] = useState(value.initial);
  const [selectedKey, selectKey] = useState(0);
  const state = graph.states[selected];
  const error = graphError(graph, source);
  const options = graph.states.map((s,i) => <option key={i} value={i}>{i+1}: {s.name}</option>);
  const edit = (patch: Partial<BlendState>) => setGraph({...graph, states: graph.states.map((s,i) => i === selected ? {...s, ...patch} : s)});
  const editInput = (index: number, patch: Partial<BlendState["inputs"][number]>) => edit({inputs: state.inputs.map((c,i) => i === index ? {...c,...patch} : c)});
  const editKey = (index: number, patch: Partial<BlendState["events"][number]>) => edit({events: state.events.map((k,i) => i === index ? {...k,...patch} : k)});
  const end = state && duration(state, source);
  return <>
    <strong>AnimationGraph</strong>
    <label>Start<select value={graph.initial} onChange={e => setGraph({...graph, initial: +e.target.value})}>{options}</select></label>
    <div className="model-state-map" aria-label="State graph">{graph.states.map((s,i) => <div key={i}>
      <button type="button" aria-pressed={i === selected} onClick={() => select(i)}>{i === graph.initial ? "▶ " : ""}{s.name || `State ${i+1}`}</button>
      <span aria-label="On finish"> → </span>{s.next === null ? "Hold" : <button type="button" onClick={() => select(s.next!)}>{s.next === i ? "↻ Loop" : graph.states[s.next]?.name}</button>}
    </div>)}</div>
    <button type="button" onClick={() => {select(graph.states.length); setGraph({...graph, states: [...graph.states, newState(`State ${graph.states.length+1}`)]});}}>Add state</button>
    {state && <fieldset><legend>State {selected + 1}</legend>
      <label>Name<input value={state.name} onChange={e => edit({name: e.target.value})} /></label>
      <label>On finish<select value={state.next ?? -1} onChange={e => edit({next: +e.target.value < 0 ? null : +e.target.value})}><option value={-1}>Hold</option>{options}</select></label>
      <fieldset><legend>Blend node</legend>{state.inputs.map((c,i) => <div key={i} className="model-blend-input">
        <select aria-label={`Input clip ${i+1}`} value={c.clip} onChange={e => editInput(i, {clip: +e.target.value})}>{source.clips.map((clip,j) => <option key={j} value={j}>#{j} {clip.name}</option>)}</select>
        <label>Weight <input type="number" min="0" max="1" step="0.05" value={c.weight} onChange={e => editInput(i, {weight: +e.target.value})} /></label>
        <button type="button" aria-label="Remove input" onClick={() => edit({inputs: state.inputs.filter((_,j) => j !== i)})}>×</button>
      </div>)}<button type="button" onClick={() => edit({inputs: [...state.inputs, {clip: 0, weight: 1}]})}>Add clip input</button></fieldset>
      <fieldset><legend>Event timeline · {end ?? "?"} s</legend>
        {end != null && end > 0 && <div className="model-timeline" aria-label="Timeline markers">{state.events.map((k,i) => <button key={i} type="button"
          style={{left:`${Math.min(100, Math.max(0, k.time / end * 100))}%`}} aria-pressed={i === selectedKey} title={`${k.name || 'SFX'} @ ${k.time} s`} aria-label={`Select key ${i+1}`} onClick={() => selectKey(i)}>◆</button>)}</div>}
        {state.events.length > 0 && <select aria-label="Edit event" value={Math.min(selectedKey, state.events.length-1)} onChange={e => selectKey(+e.target.value)}>{state.events.map((k,i) => <option key={i} value={i}>Key {i+1} · {k.name || 'SFX'} @ {k.time} s</option>)}</select>}
        {state.events.map((k,i) => i === Math.min(selectedKey, state.events.length-1) && <fieldset key={i}><legend>Key {i+1}</legend>
          {end != null && end > 0 && <input aria-label="Move timeline key" type="range" min="0" max={end} step="any" value={k.time} onChange={e => editKey(i,{time: +e.target.value})} />}
          <label>Time (s)<input type="number" min="0" max={end ?? undefined} step="any" value={k.time} onChange={e => editKey(i, {time: +e.target.value})} /></label>
          <label>Rhai marker<input placeholder="on_animation_event(name)" value={k.name} onChange={e => editKey(i, {name: e.target.value})} /></label>
          <label>SFX<select value={k.sound ?? ""} onChange={e => editKey(i,{sound: e.target.value || null})}><option value="">None</option>{assets.filter(a => a.kind === "audio").map(a => <option key={a.uuid} value={a.uuid}>{a.relative_path}</option>)}</select></label>
          <button type="button" onClick={() => edit({events: state.events.filter((_,j) => j !== i)})}>Remove key</button>
        </fieldset>)}
        <button type="button" onClick={() => {selectKey(state.events.length); edit({events: [...state.events, {time: 0, name: "marker", sound: null}]});}}>Add event key</button>
      </fieldset>
      <button type="button" onClick={() => {setGraph(removeState(graph, selected)); select(0);}}>Remove state</button>
    </fieldset>}
    {error && <span role="alert" className="muted">{error}</span>}
    <button type="button" className="primary" disabled={!!error} onClick={() => onApply(graph)}>Apply graph</button>
  </>;
}

export function ModelAnimationEditor({ value, valueRevision = 0, asset, client, assets, onApply }: {
  value: ModelAnimation; valueRevision?: number; asset?: AssetRecord; client: BrpClient; assets: AssetRecord[]; onApply: (v: ModelAnimation) => void;
}) {
  const [source, setSource] = useState<ModelSource | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    setSource(null); setError("");
    if (asset) client.call<ModelSource>("engine.animation.inspect", {uuid: asset.uuid}).then(s => {if (active) setSource(s);}, e => {if (active) setError(String(e));});
    return () => {active = false;};
  }, [client, asset?.uuid, asset?.source_hash]);
  if (!asset) return <p className="muted">Assign a glTF asset in SceneGltfModel on this entity.</p>;
  if (!source) return <p className="muted">{error || "Reading glTF…"}</p>;
  return <div className="clip-editor"><ClipInspector source={source}/>
    {asset.import_settings.kind === "gltf" && !asset.import_settings.load_animations && <p role="alert">Enable animation import for playback.</p>}
    <GraphEditor key={`${asset.uuid}:${valueRevision}`} value={value} source={source} assets={assets} onApply={onApply}/>
  </div>;
}
