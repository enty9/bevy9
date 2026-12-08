import { useCallback, useEffect, useRef, useState } from "react";
import { Mountain, Paintbrush, Plus, Redo2, Save, Trash2, Undo2 } from "lucide-react";
import type { BrpClient } from "../protocol/brpClient";
import type { AssetRecord } from "../protocol/types";
import {
  BRUSH_FALLOFFS,
  clampTerrainBrush,
  createDefaultTerrainLayer,
  DEFAULT_TERRAIN_BRUSH,
  hexToRgba,
  isSameTerrainToolState,
  rgbaToHex,
  TERRAIN_BRUSH_MODES,
  type BrushFalloff,
  type TerrainBrushMode,
  type TerrainBrushParams,
  type TerrainInspectResult,
  type TerrainLayer,
  type TerrainToolStatePayload,
} from "../lib/terrainFoliage";

interface Props {
  client: BrpClient;
  entityGuid: string;
  assets: AssetRecord[];
  readOnly: boolean;
  revision?: number;
  onToolStateChange?: (state: TerrainToolStatePayload) => void;
  onAssetsMutated?: () => void;
}

interface DraftTerrainLayer {
  sourceIndex: number | null;
  layer: TerrainLayer;
}

export function TerrainEditor({
  client,
  entityGuid,
  assets,
  readOnly,
  revision = 0,
  onToolStateChange,
  onAssetsMutated,
}: Props) {
  const [info, setInfo] = useState<TerrainInspectResult | null>(null);
  const [brush, setBrush] = useState<TerrainBrushParams>(DEFAULT_TERRAIN_BRUSH);
  const [brushArmed, setBrushArmed] = useState(false);
  const [autoResnap, setAutoResnap] = useState(true);
  const [layersDraft, setLayersDraft] = useState<DraftTerrainLayer[]>([]);
  const [hillsAmp, setHillsAmp] = useState(4.5);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const lastToolStateRef = useRef<TerrainToolStatePayload | null>(null);

  const emitToolState = useCallback(
    (next: TerrainToolStatePayload) => {
      if (isSameTerrainToolState(lastToolStateRef.current, next)) {
        return;
      }
      lastToolStateRef.current = next;
      onToolStateChange?.(next);
    },
    [onToolStateChange],
  );

  const imageAssets = assets.filter((a) => a.kind === "image");

  const refresh = useCallback(async () => {
    try {
      const [inspected, tool] = await Promise.all([
        client.terrainInspect(entityGuid),
        client.terrainToolState(),
      ]);
      setInfo(inspected);
      setLayersDraft(
        inspected.layers.map((layer, idx) => ({ sourceIndex: idx, layer })),
      );
      setBrush(clampTerrainBrush(tool.terrain_brush, inspected.layers.length));
      setAutoResnap(tool.auto_resnap_foliage);
      setBrushArmed(tool.active && tool.target === "terrain" && tool.target_entity === entityGuid);
      emitToolState(tool);
      setError(null);
    } catch (err) {
      setError(String(err));
    }
  }, [client, entityGuid, emitToolState]);

  useEffect(() => {
    void revision;
    void refresh();
  }, [refresh, revision]);

  useEffect(() => {
    if (!brushArmed) return;
    let live = true;
    let inFlight = false;
    const id = window.setInterval(() => {
      if (!live || inFlight) return;
      inFlight = true;
      void Promise.all([
        client.terrainInspect(entityGuid).catch(() => null),
        client.terrainToolState().catch(() => null),
      ])
        .then(([inspected, tool]) => {
          if (!live) return;
          if (inspected) {
            setInfo((prev) =>
              prev &&
              prev.loaded === inspected.loaded &&
              prev.unsaved_edits === inspected.unsaved_edits &&
              prev.can_undo === inspected.can_undo &&
              prev.can_redo === inspected.can_redo &&
              prev.height_min === inspected.height_min &&
              prev.height_max === inspected.height_max &&
              prev.chunk_count === inspected.chunk_count &&
              prev.rows === inspected.rows &&
              prev.columns === inspected.columns
                ? prev
                : inspected,
            );
          }
          if (tool) {
            const activeHere =
              tool.active && tool.target === "terrain" && tool.target_entity === entityGuid;
            setBrushArmed(activeHere);
            emitToolState(tool);
          }
        })
        .finally(() => {
          inFlight = false;
        });
    }, 600);
    return () => {
      live = false;
      window.clearInterval(id);
    };
  }, [brushArmed, client, entityGuid, emitToolState]);

  const pushTool = useCallback(
    async (armed: boolean, nextBrush: TerrainBrushParams, nextResnap: boolean) => {
      const clamped = clampTerrainBrush(nextBrush, info?.layers.length ?? 4);
      setBrush(clamped);
      setAutoResnap(nextResnap);
      try {
        const state = await client.terrainToolState({
          target: armed ? "terrain" : "off",
          target_entity: armed ? entityGuid : null,
          terrain_brush: clamped,
          auto_resnap_foliage: nextResnap,
        });
        setBrushArmed(state.active && state.target === "terrain" && state.target_entity === entityGuid);
        emitToolState(state);
        setError(null);
      } catch (err) {
        setError(String(err));
      }
    },
    [client, entityGuid, info?.layers.length, emitToolState],
  );

  const runAction = async (fn: () => Promise<void>) => {
    if (busy || readOnly) return;
    setBusy(true);
    setError(null);
    try {
      await fn();
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  if (!info) {
    return (
      <section className="component-card">
        <div className="component-card-body muted">Loading terrain inspector…</div>
      </section>
    );
  }

  return (
    <section className="component-card terrain-editor-card" aria-label="Terrain tools">
      <div className="component-card-header">
        <span className="component-card-title">
          <Mountain size={13} />
          <span>Terrain Sculpt &amp; Splat</span>
          {info.unsaved_edits && <span className="override-badge">Unsaved</span>}
        </span>
      </div>
      <div className="component-card-body terrain-editor-body">
        {!info.enabled && (
          <div className="error-strip">
            Terrain &amp; Foliage is disabled. Enable <code>[terrain]</code> in Project Settings and restart host.
          </div>
        )}
        {error && <div className="error-strip">{error}</div>}
        {info.enabled && !info.loaded && (
          <div className="muted">
            Assign a <code>.terrain.ron</code> asset above (or create one from Content Browser → + Terrain).
          </div>
        )}
        {info.enabled && info.loaded && (
          <>
            <div className="terrain-stats-row">
              <span>Grid: <strong>{info.rows}×{info.columns}</strong></span>
              <span>Size: <strong>{info.size[0]}×{info.size[1]}m</strong></span>
              <span>Chunks: <strong>{info.chunk_count}</strong></span>
              <span>Y: <strong>{info.height_min.toFixed(1)}..{info.height_max.toFixed(1)}</strong></span>
              <span>Collider: <strong>{info.has_collider ? "Heightfield" : "Off"}</strong></span>
            </div>

            <div className="terrain-action-row">
              <button
                type="button"
                className={brushArmed ? "primary" : ""}
                disabled={readOnly || busy}
                onClick={() => void pushTool(!brushArmed, brush, autoResnap)}
              >
                <Paintbrush size={12} /> {brushArmed ? "Exit Viewport Brush" : "Sculpt / Paint in Viewport"}
              </button>
              <button
                type="button"
                disabled={readOnly || busy || !info.can_undo}
                title="Undo terrain stroke"
                onClick={() => void runAction(async () => { await client.terrainUndo(entityGuid); })}
              >
                <Undo2 size={12} />
              </button>
              <button
                type="button"
                disabled={readOnly || busy || !info.can_redo}
                title="Redo terrain stroke"
                onClick={() => void runAction(async () => { await client.terrainRedo(entityGuid); })}
              >
                <Redo2 size={12} />
              </button>
              <button
                type="button"
                className={info.unsaved_edits ? "primary" : ""}
                disabled={readOnly || busy}
                onClick={() =>
                  void runAction(async () => {
                    await client.terrainSave(entityGuid);
                    onAssetsMutated?.();
                  })
                }
              >
                <Save size={12} /> Save .terrain.ron
              </button>
            </div>

            <div className="terrain-brush-grid">
              <label>
                Brush mode
                <select
                  className="select-input"
                  value={brush.mode}
                  disabled={readOnly}
                  onChange={(e) => {
                    const next = { ...brush, mode: e.target.value as TerrainBrushMode };
                    void pushTool(brushArmed, next, autoResnap);
                  }}
                >
                  {TERRAIN_BRUSH_MODES.map((m) => (
                    <option key={m.id} value={m.id}>{m.label}</option>
                  ))}
                </select>
              </label>

              <label>
                Falloff
                <select
                  className="select-input"
                  value={brush.falloff}
                  disabled={readOnly}
                  onChange={(e) => {
                    const next = { ...brush, falloff: e.target.value as BrushFalloff };
                    void pushTool(brushArmed, next, autoResnap);
                  }}
                >
                  {BRUSH_FALLOFFS.map((f) => (
                    <option key={f.id} value={f.id}>{f.label}</option>
                  ))}
                </select>
              </label>

              <label>
                Radius ({brush.radius.toFixed(1)}m)
                <input
                  type="range"
                  min={0.5}
                  max={32}
                  step={0.5}
                  value={brush.radius}
                  disabled={readOnly}
                  onChange={(e) => {
                    const next = { ...brush, radius: Number(e.target.value) };
                    void pushTool(brushArmed, next, autoResnap);
                  }}
                />
              </label>

              <label>
                Strength ({brush.strength.toFixed(2)})
                <input
                  type="range"
                  min={0.05}
                  max={brush.mode === "paint_layer" || brush.mode === "smooth" || brush.mode === "flatten" ? 1.0 : 4.0}
                  step={0.05}
                  value={brush.strength}
                  disabled={readOnly}
                  onChange={(e) => {
                    const next = { ...brush, strength: Number(e.target.value) };
                    void pushTool(brushArmed, next, autoResnap);
                  }}
                />
              </label>

              {brush.mode === "paint_layer" && (
                <label>
                  Active splat layer
                  <select
                    className="select-input"
                    value={brush.layer_index}
                    disabled={readOnly}
                    onChange={(e) => {
                      const next = { ...brush, layer_index: Number(e.target.value) };
                      void pushTool(brushArmed, next, autoResnap);
                    }}
                  >
                    {info.layers.map((layer, idx) => (
                      <option key={idx} value={idx}>
                        #{idx} — {layer.name}
                      </option>
                    ))}
                  </select>
                </label>
              )}

              {brush.mode === "flatten" && (
                <label>
                  Target Y (empty = sample under cursor)
                  <input
                    className="text-input"
                    type="number"
                    step="0.25"
                    placeholder="Auto"
                    value={brush.target_height ?? ""}
                    disabled={readOnly}
                    onChange={(e) => {
                      const raw = e.target.value.trim();
                      const next = {
                        ...brush,
                        target_height: raw === "" ? null : Number(raw),
                      };
                      void pushTool(brushArmed, next, autoResnap);
                    }}
                  />
                </label>
              )}
            </div>

            <label className="checkbox-row">
              <input
                type="checkbox"
                checked={autoResnap}
                disabled={readOnly}
                onChange={(e) => void pushTool(brushArmed, brush, e.target.checked)}
              />
              <span>Auto-resnap linked foliage after sculpting</span>
            </label>

            <div className="terrain-generators-row">
              <input
                className="text-input terrain-amp-input"
                type="number"
                min={0.5}
                max={50}
                step={0.5}
                value={hillsAmp}
                disabled={readOnly || busy}
                title="Rolling hills amplitude"
                onChange={(e) => setHillsAmp(Number(e.target.value) || 4.0)}
              />
              <button
                type="button"
                disabled={readOnly || busy}
                onClick={() =>
                  void runAction(async () => {
                    await client.terrainGenerate(entityGuid, {
                      kind: "rolling_hills",
                      amplitude: hillsAmp,
                    });
                  })
                }
              >
                Generate Hills
              </button>
              <button
                type="button"
                disabled={readOnly || busy}
                onClick={() =>
                  void runAction(async () => {
                    await client.terrainGenerate(entityGuid, { kind: "flat", height: 0 });
                  })
                }
              >
                Flatten
              </button>
              <button
                type="button"
                disabled={readOnly || busy}
                onClick={() =>
                  void runAction(async () => {
                    await client.terrainGenerate(entityGuid, { kind: "auto_paint" });
                  })
                }
              >
                Auto-Paint
              </button>
            </div>

            <div className="terrain-subhead">
              <strong>PBR Splat Layers ({layersDraft.length}/4)</strong>
              <div className="panel-actions">
                {layersDraft.length < 4 && (
                  <button
                    type="button"
                    disabled={readOnly || busy}
                    onClick={() =>
                      setLayersDraft((prev) => [
                        ...prev,
                        { sourceIndex: null, layer: createDefaultTerrainLayer(prev.length) },
                      ])
                    }
                  >
                    <Plus size={11} /> Layer
                  </button>
                )}
                <button
                  type="button"
                  className="primary"
                  disabled={readOnly || busy}
                  onClick={() =>
                    void runAction(async () => {
                      await client.terrainUpdateLayers(
                        entityGuid,
                        layersDraft.map((d) => d.layer),
                        undefined,
                        undefined,
                        layersDraft.map((d) => d.sourceIndex),
                      );
                    })
                  }
                >
                  Apply Layers
                </button>
              </div>
            </div>

            <div className="terrain-layers-list">
              {layersDraft.map(({ layer }, idx) => (
                <div key={idx} className="terrain-layer-item">
                  <div className="terrain-layer-row">
                    <span className="terrain-layer-idx">#{idx}</span>
                    <input
                      className="text-input"
                      value={layer.name}
                      disabled={readOnly}
                      onChange={(e) =>
                        setLayersDraft((prev) =>
                          prev.map((d, i) =>
                            i === idx ? { ...d, layer: { ...d.layer, name: e.target.value } } : d,
                          ),
                        )
                      }
                    />
                    <input
                      type="color"
                      value={rgbaToHex(layer.color)}
                      disabled={readOnly}
                      onChange={(e) =>
                        setLayersDraft((prev) =>
                          prev.map((d, i) =>
                            i === idx
                              ? { ...d, layer: { ...d.layer, color: hexToRgba(e.target.value, 1.0) } }
                              : d,
                          ),
                        )
                      }
                    />
                    {layersDraft.length > 1 && (
                      <button
                        type="button"
                        className="ghost-btn icon-mini"
                        title="Remove layer"
                        disabled={readOnly}
                        onClick={() =>
                          setLayersDraft((prev) => prev.filter((_, i) => i !== idx))
                        }
                      >
                        <Trash2 size={11} />
                      </button>
                    )}
                  </div>
                  <div className="terrain-layer-meta">
                    <select
                      className="select-input"
                      value={layer.albedo_texture ?? ""}
                      disabled={readOnly}
                      onChange={(e) =>
                        setLayersDraft((prev) =>
                          prev.map((d, i) =>
                            i === idx
                              ? {
                                  ...d,
                                  layer: {
                                    ...d.layer,
                                    albedo_texture: e.target.value || null,
                                  },
                                }
                              : d,
                          ),
                        )
                      }
                    >
                      <option value="">Solid color (no texture)</option>
                      {imageAssets.map((img) => (
                        <option key={img.uuid} value={img.uuid}>
                          {img.relative_path}
                        </option>
                      ))}
                    </select>
                    <label>
                      UV
                      <input
                        className="text-input"
                        type="number"
                        min={0.1}
                        step={1}
                        value={layer.uv_scale[0]}
                        disabled={readOnly}
                        onChange={(e) => {
                          const v = Math.max(0.1, Number(e.target.value) || 1);
                          setLayersDraft((prev) =>
                            prev.map((d, i) =>
                              i === idx ? { ...d, layer: { ...d.layer, uv_scale: [v, v] } } : d,
                            ),
                          );
                        }}
                      />
                    </label>
                    <label>
                      Rough
                      <input
                        className="text-input"
                        type="number"
                        min={0}
                        max={1}
                        step={0.05}
                        value={layer.roughness}
                        disabled={readOnly}
                        onChange={(e) => {
                          const v = Math.min(1, Math.max(0, Number(e.target.value) || 0));
                          setLayersDraft((prev) =>
                            prev.map((d, i) =>
                              i === idx ? { ...d, layer: { ...d.layer, roughness: v } } : d,
                            ),
                          );
                        }}
                      />
                    </label>
                  </div>
                </div>
              ))}
            </div>
          </>
        )}
      </div>
    </section>
  );
}
