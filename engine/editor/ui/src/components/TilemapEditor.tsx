import { useEffect, useRef, useState, type PointerEvent } from "react";
import { newLayer, paint, type Cell, type Layer, type Tilemap, type Tool } from "../lib/tilemap";
import { focusEditorWindow } from "../lib/tauriBridge";
import type { BrpClient } from "../protocol/brpClient";
import type { AssetRecord } from "../protocol/types";

interface Props {
  client: BrpClient; uuid: string | null; folder: string; assets: AssetRecord[]; close: () => void;
}

function numberField(label: string, value: number, change: (n: number) => void, min = 1, max = 4096) {
  return <label>{label}<input type="number" className="text-input" value={value} min={min} max={max}
    onChange={e => { const n = e.target.valueAsNumber; if (Number.isInteger(n) && n >= min && n <= max) change(n); }} /></label>;
}

export function TilemapEditor({ client, uuid, folder, assets, close }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const stroke = useRef<Cell | null>(null);
  const [map, setMap] = useState<Tilemap>({schema_version: 1, tileset_texture: null, tile_size: [32, 32], grid_columns: 2, grid_rows: 2, layers: [newLayer("Ground", 16, 12, 0)]});
  const [hash, setHash] = useState<string | null>(null);
  const [name, setName] = useState("Map.tilemap.ron");
  const [index, setIndex] = useState(0);
  const [tool, setTool] = useState<Tool>("Brush");
  const [tile, setTile] = useState(0);
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  const layer = map.layers[index];
  const loaded = !uuid || hash !== null;

  useEffect(() => {
    let active = true;
    const el = dialog.current!;
    focusEditorWindow();
    el.showModal();
    if (uuid) void client.call<{ map: Tilemap; hash: string }>("engine.tilemap.open", { uuid }).then(res => {
      if (active) { setMap(res.map); setHash(res.hash); }
    }).catch(err => { if (active) setError(String(err)); });
    return () => { active = false; el.close(); };
  }, [client, uuid]);

  useEffect(() => {
    const c = canvas.current, g = c?.getContext("2d");
    if (!c || !g || !layer) return;
    const w = c.width / layer.width, h = c.height / layer.height;
    g.clearRect(0, 0, c.width, c.height);
    g.textAlign = "center"; g.textBaseline = "middle";
    const solid = new Set(layer.metadata.filter(m => m.solid).map(m => m.tile_index));
    layer.tiles.forEach((v, i) => {
      const x = (i % layer.width) * w, y = Math.floor(i / layer.width) * h;
      if (v !== null) {
        g.fillStyle = `hsl(${(v * 67) % 360} 50% 38%)`; g.fillRect(x, y, w, h);
        if (w >= 16 && h >= 13) { g.fillStyle = "white"; g.fillText(String(v), x + w/2, y + h/2); }
        if (solid.has(v)) { g.fillStyle = "orange"; g.fillRect(x, y, w, Math.min(3, h)); }
      }
      if (w >= 4 && h >= 4) { g.strokeStyle = "#394660"; g.strokeRect(x, y, w, h); }
    });
  }, [layer, loaded]);

  function editLayer(fn: (l: Layer) => Layer) {
    setMap(m => ({ ...m, layers: m.layers.map((l, i) => i === index ? fn(l) : l) }));
  }
  function resize(width: number, height: number) {
    editLayer(l => ({...l, width, height, tiles: Array.from({ length: width * height }, (_, i) => {
      const col = i % width, row = Math.floor(i / width);
      return col < l.width && row < l.height ? l.tiles[row * l.width + col] : null;
    })}));
  }
  function cell(e: PointerEvent<HTMLCanvasElement>): Cell {
    const r = e.currentTarget.getBoundingClientRect();
    return [Math.min(layer.width - 1, Math.max(0, Math.floor((e.clientX - r.left) * layer.width / r.width))),
      Math.min(layer.height - 1, Math.max(0, Math.floor((e.clientY - r.top) * layer.height / r.height)))];
  }
  async function save() {
    setSaving(true); setError("");
    try {
      const destination = uuid ? { kind: "existing", uuid, hash } : { kind: "new", relative_path: [folder, name.trim()].filter(Boolean).join("/") };
      await client.call("engine.tilemap.save", { destination, map });
      close();
    } catch (err) { setError(String(err)); } finally { setSaving(false); }
  }
  return <dialog ref={dialog} className="project-settings tilemap-editor" aria-label="Tilemap Editor"
    onCancel={e => { e.preventDefault(); if (!saving) close(); }}>
    <h2>Tilemap — {assets.find(a => a.uuid === uuid)?.name ?? "New map"}</h2>
    {error && <p className="error-strip" role="alert">{error}</p>}
    {!loaded && !error && <p>Loading…</p>}
    {loaded && <fieldset disabled={saving}>
      {!uuid && <label>File name in assets/{folder}<input className="text-input" value={name} onChange={e => setName(e.target.value)} /></label>}
      <label>Tileset texture<select value={map.tileset_texture ?? ""} onChange={e => setMap({...map, tileset_texture: e.target.value || null})}>
        <option value="">Color tiles</option>{assets.filter(a => a.kind === "image").map(a => <option key={a.uuid} value={a.uuid}>{a.relative_path}</option>)}
      </select></label>
      <div className="tile-controls">{numberField("Tile width", map.tile_size[0], n => setMap({...map, tile_size: [n, map.tile_size[1]]}))}
        {numberField("Tile height", map.tile_size[1], n => setMap({...map, tile_size: [map.tile_size[0], n]}))}
        {numberField("Atlas columns", map.grid_columns, n => {setTile(0); setMap({...map, grid_columns: n});}, 1, 256)}
        {numberField("Atlas rows", map.grid_rows, n => {setTile(0); setMap({...map, grid_rows: n});}, 1, 256)}</div>
      <div className="tile-controls"><label>Layer<select value={index} onChange={e => setIndex(Number(e.target.value))}>
        {map.layers.map((l,i) => <option key={i} value={i}>{i+1}: {l.name}</option>)}</select></label>
        <button onClick={() => { setIndex(map.layers.length); setMap({...map, layers: [...map.layers, newLayer(`Layer ${map.layers.length+1}`, layer?.width ?? 16, layer?.height ?? 12, (layer?.z_offset ?? -1)+1)]}); }}>Add layer</button>
        <button disabled={!layer} onClick={() => {setMap({...map, layers: map.layers.filter((_,i) => i !== index)}); setIndex(Math.max(0,index-1));}}>Remove layer</button></div>
      {layer && <><div className="tile-controls"><label>Name<input value={layer.name} onChange={e => editLayer(l => ({...l, name: e.target.value}))} /></label>
        {numberField("Width", layer.width, n => resize(n,layer.height), 1, 256)}{numberField("Height", layer.height, n => resize(layer.width,n), 1, 256)}
        {numberField("Depth", layer.z_offset, n => editLayer(l => ({...l, z_offset:n})), -4096, 4096)}
        <label>Visible<input type="checkbox" checked={layer.visible} onChange={e => editLayer(l => ({...l, visible:e.target.checked}))} /></label></div>
        <div className="tile-controls"><label>Tool<select value={tool} onChange={e => setTool(e.target.value as Tool)}>{["Brush","Fill","Erase","Rectangle"].map(t => <option key={t}>{t}</option>)}</select></label>
          {numberField("Atlas index", tile, setTile, 0, map.grid_columns * map.grid_rows - 1)}
          <label>Solid on this layer<input type="checkbox" checked={layer.metadata.some(m => m.tile_index === tile && m.solid)} onChange={e => {
            const solid = e.target.checked;
            editLayer(l => ({...l, metadata: [...l.metadata.filter(m => m.tile_index !== tile), {tile_index: tile, solid, tag: l.metadata.find(m => m.tile_index === tile)?.tag ?? ""}]}));
          }} /></label></div>
        <canvas ref={canvas} width={640} height={320} aria-label="Active layer tile indices"
          onPointerDown={e => { if (saving || e.button !== 0 || !e.isPrimary) return; const p = cell(e); stroke.current=p; e.currentTarget.setPointerCapture(e.pointerId); if(tool !== "Rectangle") editLayer(l => paint(l,tool,p,p,tile)); }}
          onPointerMove={e => { const a=stroke.current; if (!e.isPrimary || !a || tool === "Rectangle" || tool === "Fill") return; const b=cell(e); if(a[0]===b[0] && a[1]===b[1]) return; stroke.current=b; editLayer(l => paint(l,tool,a,b,tile)); }}
          onPointerUp={e => { const a=stroke.current; if (a && e.isPrimary) {const b=cell(e); if(tool !== "Fill") editLayer(l => paint(l,tool,a,b,tile)); stroke.current=null;} }}
          onLostPointerCapture={() => {stroke.current=null;}} />
      </>}
    </fieldset>}
    <footer><button disabled={saving} onClick={close}>Cancel</button><button className="primary" disabled={!loaded || saving} onClick={() => void save()}>Save tilemap</button></footer>
  </dialog>;
}
