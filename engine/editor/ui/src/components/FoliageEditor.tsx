import { useCallback, useEffect, useRef, useState } from "react";
import { Paintbrush, Plus, Redo2, RefreshCw, Save, Sparkles, Trash2, Trees, Undo2 } from "lucide-react";
import type { BrpClient } from "../protocol/brpClient";
import type { AssetRecord } from "../protocol/types";
import {
  createDefaultFoliageSpecies,
  DEFAULT_FOLIAGE_BRUSH,
  foliageMeshKindTag,
  hexToRgba,
  isSameTerrainToolState,
  rgbaToHex,
  validateFoliageSpeciesDraft,
  type FoliageBrushMode,
  type FoliageBrushParams,
  type FoliageInspectResult,
  type FoliageMeshKind,
  type FoliageSpecies,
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

interface DraftFoliageSpecies {
  sourceIndex: number | null;
  species: FoliageSpecies;
}

export function FoliageEditor({
  client,
  entityGuid,
  assets,
  readOnly,
  revision = 0,
  onToolStateChange,
  onAssetsMutated,
}: Props) {
  const [info, setInfo] = useState<FoliageInspectResult | null>(null);
  const [brush, setBrush] = useState<FoliageBrushParams>(DEFAULT_FOLIAGE_BRUSH);
  const [brushArmed, setBrushArmed] = useState(false);
  const [speciesDraft, setSpeciesDraft] = useState<DraftFoliageSpecies[]>([]);
  const [scatterCount, setScatterCount] = useState(120);
  const [scatterSeed, setScatterSeed] = useState(1337);
  const [replaceExisting, setReplaceExisting] = useState(false);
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

  const gltfAssets = assets.filter((a) => a.kind === "gltf_model");

  const refresh = useCallback(async () => {
    try {
      const [inspected, tool] = await Promise.all([
        client.foliageInspect(entityGuid),
        client.terrainToolState(),
      ]);
      setInfo(inspected);
      setSpeciesDraft(
        inspected.species.map((species, idx) => ({ sourceIndex: idx, species })),
      );
      const maxIdx = Math.max(0, inspected.species.length - 1);
      setBrush({
        ...tool.foliage_brush,
        species_index: Math.min(maxIdx, Math.max(0, tool.foliage_brush.species_index)),
      });
      setBrushArmed(tool.active && tool.target === "foliage" && tool.target_entity === entityGuid);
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
        client.foliageInspect(entityGuid).catch(() => null),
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
              prev.total_instances === inspected.total_instances &&
              prev.hydrated_instances === inspected.hydrated_instances &&
              prev.cluster_count === inspected.cluster_count &&
              prev.species.length === inspected.species.length &&
              prev.species_counts.length === inspected.species_counts.length &&
              prev.species_counts.every((count, idx) => count === inspected.species_counts[idx])
                ? prev
                : inspected,
            );
          }
          if (tool) {
            const activeHere =
              tool.active && tool.target === "foliage" && tool.target_entity === entityGuid;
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
    async (armed: boolean, nextBrush: FoliageBrushParams) => {
      setBrush(nextBrush);
      try {
        const state = await client.terrainToolState({
          target: armed ? "foliage" : "off",
          target_entity: armed ? entityGuid : null,
          foliage_brush: nextBrush,
        });
        setBrushArmed(state.active && state.target === "foliage" && state.target_entity === entityGuid);
        emitToolState(state);
        setError(null);
      } catch (err) {
        setError(String(err));
      }
    },
    [client, entityGuid, emitToolState],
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
        <div className="component-card-body muted">Loading foliage inspector…</div>
      </section>
    );
  }

  return (
    <section className="component-card terrain-editor-card" aria-label="Foliage tools">
      <div className="component-card-header">
        <span className="component-card-title">
          <Trees size={13} />
          <span>Foliage Instancing &amp; Scatter</span>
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
            Assign a <code>.foliage.ron</code> asset above (or create one from Content Browser → + Foliage).
          </div>
        )}
        {info.enabled && info.loaded && (
          <>
            <div className="terrain-stats-row">
              <span>Instances: <strong>{info.total_instances}</strong></span>
              <span>Hydrated: <strong>{info.hydrated_instances}/{info.max_foliage_instances}</strong></span>
              <span>Clusters: <strong>{info.cluster_count}</strong></span>
              <span>Species: <strong>{info.species.length}</strong></span>
            </div>

            <div className="terrain-action-row">
              <button
                type="button"
                className={brushArmed ? "primary" : ""}
                disabled={readOnly || busy || info.species.length === 0}
                onClick={() => void pushTool(!brushArmed, brush)}
              >
                <Paintbrush size={12} /> {brushArmed ? "Exit Foliage Brush" : "Paint Foliage in Viewport"}
              </button>
              <button
                type="button"
                disabled={readOnly || busy || !info.can_undo}
                title="Undo foliage edit"
                onClick={() => void runAction(async () => { await client.foliageUndo(entityGuid); })}
              >
                <Undo2 size={12} />
              </button>
              <button
                type="button"
                disabled={readOnly || busy || !info.can_redo}
                title="Redo foliage edit"
                onClick={() => void runAction(async () => { await client.foliageRedo(entityGuid); })}
              >
                <Redo2 size={12} />
              </button>
              <button
                type="button"
                className={info.unsaved_edits ? "primary" : ""}
                disabled={readOnly || busy}
                onClick={() =>
                  void runAction(async () => {
                    await client.foliageSave(entityGuid);
                    onAssetsMutated?.();
                  })
                }
              >
                <Save size={12} /> Save .foliage.ron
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
                    const next = { ...brush, mode: e.target.value as FoliageBrushMode };
                    void pushTool(brushArmed, next);
                  }}
                >
                  <option value="paint">Paint Instances</option>
                  <option value="erase">Erase Instances</option>
                </select>
              </label>

              <label>
                Active species
                <select
                  className="select-input"
                  value={brush.species_index}
                  disabled={readOnly || info.species.length === 0}
                  onChange={(e) => {
                    const next = { ...brush, species_index: Number(e.target.value) };
                    void pushTool(brushArmed, next);
                  }}
                >
                  {info.species.map((sp, idx) => (
                    <option key={idx} value={idx}>
                      #{idx} {sp.name} ({info.species_counts[idx] ?? 0})
                    </option>
                  ))}
                </select>
              </label>

              <label>
                Radius ({brush.radius.toFixed(1)}m)
                <input
                  type="range"
                  min={0.5}
                  max={24}
                  step={0.5}
                  value={brush.radius}
                  disabled={readOnly}
                  onChange={(e) => {
                    const next = { ...brush, radius: Number(e.target.value) };
                    void pushTool(brushArmed, next);
                  }}
                />
              </label>

              <label>
                Density / dab ({brush.density})
                <input
                  type="range"
                  min={1}
                  max={40}
                  step={1}
                  value={brush.density}
                  disabled={readOnly}
                  onChange={(e) => {
                    const next = { ...brush, density: Number(e.target.value) };
                    void pushTool(brushArmed, next);
                  }}
                />
              </label>
            </div>

            {brush.mode === "erase" && (
              <label className="checkbox-row">
                <input
                  type="checkbox"
                  checked={brush.erase_all_species}
                  disabled={readOnly}
                  onChange={(e) =>
                    void pushTool(brushArmed, { ...brush, erase_all_species: e.target.checked })
                  }
                />
                <span>Erase all species inside brush</span>
              </label>
            )}

            <div className="terrain-subhead">
              <strong>Procedural Scatter on Terrain</strong>
            </div>
            <div className="terrain-generators-row">
              <label>
                Count
                <input
                  className="text-input terrain-amp-input"
                  type="number"
                  min={1}
                  max={20000}
                  value={scatterCount}
                  disabled={readOnly || busy}
                  onChange={(e) => setScatterCount(Math.max(1, Number(e.target.value) || 50))}
                />
              </label>
              <label>
                Seed
                <input
                  className="text-input terrain-amp-input"
                  type="number"
                  value={scatterSeed}
                  disabled={readOnly || busy}
                  onChange={(e) => setScatterSeed(Math.max(0, Number(e.target.value) || 0))}
                />
              </label>
              <button
                type="button"
                className="primary"
                disabled={readOnly || busy || info.species.length === 0}
                onClick={() =>
                  void runAction(async () => {
                    await client.foliageScatter({
                      entity_guid: entityGuid,
                      species_index: brush.species_index,
                      target_count: scatterCount,
                      seed: scatterSeed,
                      clear_existing_species: replaceExisting,
                    });
                  })
                }
              >
                <Sparkles size={12} /> Scatter
              </button>
              <button
                type="button"
                disabled={readOnly || busy}
                title="Resnap all instances to current terrain heights"
                onClick={() =>
                  void runAction(async () => {
                    await client.foliageResnap(entityGuid);
                  })
                }
              >
                <RefreshCw size={12} /> Resnap
              </button>
              <button
                type="button"
                disabled={readOnly || busy || info.total_instances === 0}
                onClick={() =>
                  void runAction(async () => {
                    await client.foliageClear(entityGuid, brush.species_index);
                  })
                }
              >
                Clear Species
              </button>
            </div>
            <label className="checkbox-row">
              <input
                type="checkbox"
                checked={replaceExisting}
                disabled={readOnly}
                onChange={(e) => setReplaceExisting(e.target.checked)}
              />
              <span>Replace existing instances of active species when scattering</span>
            </label>

            <div className="terrain-subhead">
              <strong>Species Catalog ({speciesDraft.length}/16)</strong>
              <div className="panel-actions">
                {speciesDraft.length < 16 && (
                  <button
                    type="button"
                    disabled={readOnly || busy}
                    onClick={() =>
                      setSpeciesDraft((prev) => [
                        ...prev,
                        {
                          sourceIndex: null,
                          species: createDefaultFoliageSpecies(`Species ${prev.length + 1}`),
                        },
                      ])
                    }
                  >
                    <Plus size={11} /> Species
                  </button>
                )}
                <button
                  type="button"
                  className="primary"
                  disabled={readOnly || busy}
                  onClick={() => {
                    const nextSpecies = speciesDraft.map((d) => d.species);
                    const validationErr = validateFoliageSpeciesDraft(nextSpecies);
                    if (validationErr) {
                      setError(validationErr);
                      return;
                    }
                    void runAction(async () => {
                      await client.foliageUpdateSpecies(
                        entityGuid,
                        nextSpecies,
                        speciesDraft.map((d) => d.sourceIndex),
                      );
                    });
                  }}
                >
                  Apply Species
                </button>
              </div>
            </div>

            <div className="terrain-layers-list">
              {speciesDraft.map(({ species: sp }, idx) => {
                const tag = foliageMeshKindTag(sp.mesh);
                const gltfUuid = typeof sp.mesh === "object" ? sp.mesh.GltfMesh.asset : "";
                const gltfLabel =
                  typeof sp.mesh === "object" ? (sp.mesh.GltfMesh.mesh_label ?? "") : "";
                return (
                  <div key={idx} className="terrain-layer-item">
                    <div className="terrain-layer-row">
                      <span className="terrain-layer-idx">#{idx}</span>
                      <input
                        className="text-input"
                        value={sp.name}
                        disabled={readOnly}
                        onChange={(e) =>
                          setSpeciesDraft((prev) =>
                            prev.map((d, i) =>
                              i === idx
                                ? { ...d, species: { ...d.species, name: e.target.value } }
                                : d,
                            ),
                          )
                        }
                      />
                      <input
                        type="color"
                        value={rgbaToHex(sp.base_color)}
                        disabled={readOnly}
                        title="Base color"
                        onChange={(e) =>
                          setSpeciesDraft((prev) =>
                            prev.map((d, i) =>
                              i === idx
                                ? {
                                    ...d,
                                    species: {
                                      ...d.species,
                                      base_color: hexToRgba(e.target.value, 1.0),
                                    },
                                  }
                                : d,
                            ),
                          )
                        }
                      />
                      <button
                        type="button"
                        className="ghost-btn icon-mini"
                        title="Remove species"
                        disabled={readOnly}
                        onClick={() =>
                          setSpeciesDraft((prev) => prev.filter((_, i) => i !== idx))
                        }
                      >
                        <Trash2 size={11} />
                      </button>
                    </div>
                    <div className="terrain-layer-meta">
                      <select
                        className="select-input"
                        value={tag}
                        disabled={readOnly}
                        onChange={(e) => {
                          const nextTag = e.target.value;
                          const nextMesh: FoliageMeshKind =
                            nextTag === "GltfMesh"
                              ? {
                                  GltfMesh: {
                                    asset: gltfAssets[0]?.uuid ?? "",
                                    mesh_label: null,
                                  },
                                }
                              : (nextTag as FoliageMeshKind);
                          setSpeciesDraft((prev) =>
                            prev.map((d, i) =>
                              i === idx ? { ...d, species: { ...d.species, mesh: nextMesh } } : d,
                            ),
                          );
                        }}
                      >
                        <option value="GrassClump">Grass Clump</option>
                        <option value="Bush">Bush</option>
                        <option value="StylizedTree">Stylized Tree</option>
                        <option value="Rock">Rock</option>
                        <option value="GltfMesh">Custom glTF Mesh</option>
                      </select>
                      {tag === "GltfMesh" && (
                        <>
                          <select
                            className="select-input"
                            value={gltfUuid}
                            disabled={readOnly}
                            onChange={(e) =>
                              setSpeciesDraft((prev) =>
                                prev.map((d, i) =>
                                  i === idx
                                    ? {
                                        ...d,
                                        species: {
                                          ...d.species,
                                          mesh: {
                                            GltfMesh: {
                                              asset: e.target.value,
                                              mesh_label:
                                                typeof d.species.mesh === "object"
                                                  ? d.species.mesh.GltfMesh.mesh_label
                                                  : null,
                                            },
                                          },
                                        },
                                      }
                                    : d,
                                ),
                              )
                            }
                          >
                            <option value="">Select .glb/.gltf…</option>
                            {gltfAssets.map((g) => (
                              <option key={g.uuid} value={g.uuid}>
                                {g.relative_path}
                              </option>
                            ))}
                          </select>
                          <input
                            className="text-input"
                            type="text"
                            placeholder="Mesh0/Primitive0"
                            title="Optional glTF sub-asset mesh label (defaults to Mesh0/Primitive0)"
                            value={gltfLabel}
                            disabled={readOnly}
                            onChange={(e) => {
                              const raw = e.target.value.trim();
                              setSpeciesDraft((prev) =>
                                prev.map((d, i) =>
                                  i === idx
                                    ? {
                                        ...d,
                                        species: {
                                          ...d.species,
                                          mesh: {
                                            GltfMesh: {
                                              asset: gltfUuid,
                                              mesh_label: raw === "" ? null : raw,
                                            },
                                          },
                                        },
                                      }
                                    : d,
                                ),
                              );
                            }}
                          />
                        </>
                      )}
                      <label>
                        Space
                        <input
                          className="text-input"
                          type="number"
                          min={0}
                          step={0.2}
                          value={sp.min_spacing}
                          disabled={readOnly}
                          onChange={(e) => {
                            const v = Math.max(0, Number(e.target.value) || 0);
                            setSpeciesDraft((prev) =>
                              prev.map((d, i) =>
                                i === idx
                                  ? { ...d, species: { ...d.species, min_spacing: v } }
                                  : d,
                              ),
                            );
                          }}
                        />
                      </label>
                      <label>
                        Wind
                        <input
                          className="text-input"
                          type="number"
                          min={0}
                          max={2}
                          step={0.02}
                          value={sp.wind_strength}
                          disabled={readOnly}
                          onChange={(e) => {
                            const v = Math.max(0, Number(e.target.value) || 0);
                            setSpeciesDraft((prev) =>
                              prev.map((d, i) =>
                                i === idx
                                  ? { ...d, species: { ...d.species, wind_strength: v } }
                                  : d,
                              ),
                            );
                          }}
                        />
                      </label>
                      <label>
                        Cull m
                        <input
                          className="text-input"
                          type="number"
                          min={0}
                          step={10}
                          value={sp.cull_distance}
                          disabled={readOnly}
                          onChange={(e) => {
                            const v = Math.max(0, Number(e.target.value) || 0);
                            setSpeciesDraft((prev) =>
                              prev.map((d, i) =>
                                i === idx
                                  ? { ...d, species: { ...d.species, cull_distance: v } }
                                  : d,
                              ),
                            );
                          }}
                        />
                      </label>
                    </div>
                  </div>
                );
              })}
            </div>
          </>
        )}
      </div>
    </section>
  );
}
