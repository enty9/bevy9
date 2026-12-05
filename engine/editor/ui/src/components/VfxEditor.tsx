import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertCircle,
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  Copy,
  Flame,
  Pause,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  Sparkles,
  Trash2,
  Zap,
} from "lucide-react";
import {
  clampEmitterIndex,
  createDefaultEmitter,
  createDefaultModule,
  createStarterFire3d,
  createStarterSparks2d,
  createStarterSparks3d,
  createUniqueEmitterId,
  hexToRgb,
  moveModule,
  removeCurveKey,
  removeGradientStop,
  rgbaToCss,
  rgbToHex,
  sampleFloatCurve,
  sortCurveKeys,
  sortGradientStops,
  upsertCurveKey,
  upsertGradientStop,
  validateVfxEffect,
  VFX_MODULE_CATALOG,
  type ColorGradient,
  type FloatCurve,
  type VfxBlendMode,
  type VfxEffectSpec,
  type VfxEmitterSpec,
  type VfxModuleKind,
  type VfxModuleSpec,
  type VfxSimSpace,
  type VfxSpace,
  type VfxSpawnShape,
} from "../lib/vfx";
import { matchesShortcutKey } from "../lib/visualScript";
import type { BrpClient } from "../protocol/brpClient";
import type {
  AssetRecord,
  VfxPreviewResult,
  VfxSaveResult,
  VfxStatsResult,
} from "../protocol/types";
import "./VfxEditor.css";

function errorMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export interface VfxTabState {
  path: string;
  dirty: boolean;
  errorCount: number;
}

interface VfxEditorProps {
  active: boolean;
  occluded?: boolean;
  path: string;
  brpClient: BrpClient | null;
  imageAssets: AssetRecord[];
  onStateChange?: (state: VfxTabState) => void;
  onSaved?: (result: VfxSaveResult) => void;
}

export function VfxEditor({
  active,
  occluded = false,
  path,
  brpClient,
  imageAssets,
  onStateChange,
  onSaved,
}: VfxEditorProps) {
  const [effect, setEffect] = useState<VfxEffectSpec>(() => createStarterSparks3d());
  const [selectedEmitterIdx, setSelectedEmitterIdx] = useState(0);
  const [dirty, setDirty] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [reloadSeq, setReloadSeq] = useState(0);
  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [stats, setStats] = useState<VfxStatsResult | null>(null);

  const [previewPlaying, setPreviewPlaying] = useState(true);
  const [previewTime, setPreviewTime] = useState(0.9);
  const [previewAxis, setPreviewAxis] = useState<"xy" | "xz">("xy");
  const [previewResult, setPreviewResult] = useState<VfxPreviewResult | null>(null);
  const [addModuleKind, setAddModuleKind] = useState<VfxModuleKind>("gravity");

  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const loadedPathRef = useRef<string | null>(null);
  const mountedRef = useRef(true);
  const loadedRef = useRef(loaded);
  loadedRef.current = loaded;
  const savingRef = useRef(false);
  const editRevRef = useRef(0);
  const onStateChangeRef = useRef(onStateChange);
  onStateChangeRef.current = onStateChange;
  const onSavedRef = useRef(onSaved);
  onSavedRef.current = onSaved;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const localErrors = useMemo(() => validateVfxEffect(effect), [effect]);

  useEffect(() => {
    onStateChangeRef.current?.({
      path,
      dirty,
      errorCount: loaded ? localErrors.length : 0,
    });
  }, [path, dirty, loaded, localErrors.length]);

  // Load .vfx.ron from Engine Host when tab opens, path changes, host reconnects, or user retries.
  useEffect(() => {
    if (loadedPathRef.current === path) {
      setLoading(false);
      return;
    }

    loadedPathRef.current = null;
    setLoaded(false);
    setDirty(false);
    setPreviewResult(null);

    if (!brpClient) {
      setLoading(false);
      setLoadError("Engine host is disconnected — reconnect to load this VFX effect.");
      setStatusMessage(null);
      return;
    }

    let live = true;
    setLoading(true);
    setLoadError(null);
    setStatusMessage(null);
    void brpClient
      .vfxLoad({ path })
      .then((res) => {
        if (!live || !mountedRef.current) return;
        loadedPathRef.current = path;
        editRevRef.current += 1;
        setEffect(res.effect);
        setSelectedEmitterIdx(0);
        setDirty(!res.exists);
        setLoadError(null);
        setLoaded(true);
        setStatusMessage(
          res.exists
            ? `Loaded ${res.path}`
            : `New VFX effect (${res.path}) — press Save to write to disk`,
        );
      })
      .catch((err) => {
        if (!live || !mountedRef.current) return;
        const msg = errorMessage(err);
        setLoaded(false);
        setLoadError(msg);
        setStatusMessage(`Load error: ${msg}`);
      })
      .finally(() => {
        if (live && mountedRef.current) {
          setLoading(false);
        }
      });
    return () => {
      live = false;
    };
  }, [brpClient, path, reloadSeq]);

  // Poll live GPU/2D-lighting stats while editor tab is active.
  useEffect(() => {
    if (!active || !brpClient) return;
    let alive = true;
    const poll = () => {
      void brpClient
        .vfxStats()
        .then((res) => {
          if (alive) setStats(res);
        })
        .catch(() => {});
    };
    poll();
    const timer = window.setInterval(poll, 2000);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [active, brpClient]);

  // Animate preview time when Play is active and tab is visible.
  useEffect(() => {
    if (!active || !loaded || !previewPlaying) return;
    const timer = window.setInterval(() => {
      setPreviewTime((prev) => {
        const next = prev + 0.12;
        return next > 2.4 ? 0.12 : Number(next.toFixed(2));
      });
    }, 180);
    return () => window.clearInterval(timer);
  }, [active, loaded, previewPlaying]);

  // Run deterministic simulation preview via BRP whenever effect or previewTime changes.
  useEffect(() => {
    if (!active || !loaded || !brpClient || localErrors.length > 0) {
      return;
    }
    let cancelled = false;
    const handle = window.setTimeout(() => {
      void brpClient
        .vfxPreview({
          effect,
          duration_secs: previewTime,
          dt_secs: 1 / 60,
          seed: 1337,
          max_particles: 768,
        })
        .then((res) => {
          if (!cancelled) setPreviewResult(res);
        })
        .catch(() => {});
    }, 60);
    return () => {
      cancelled = true;
      window.clearTimeout(handle);
    };
  }, [active, loaded, brpClient, effect, previewTime, localErrors.length]);

  // Draw particle preview onto `<canvas>`.
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const width = canvas.width;
    const height = canvas.height;
    ctx.fillStyle = "#0b0e14";
    ctx.fillRect(0, 0, width, height);

    // Subtle reference grid
    ctx.strokeStyle = "rgba(148, 163, 184, 0.12)";
    ctx.lineWidth = 1;
    const cx = width * 0.5;
    const cy = effect.space === "2d" ? height * 0.5 : height * 0.72;
    for (let x = 0; x < width; x += 32) {
      ctx.beginPath();
      ctx.moveTo(x, 0);
      ctx.lineTo(x, height);
      ctx.stroke();
    }
    for (let y = 0; y < height; y += 32) {
      ctx.beginPath();
      ctx.moveTo(0, y);
      ctx.lineTo(width, y);
      ctx.stroke();
    }

    // Origin crosshair
    ctx.strokeStyle = "rgba(255, 148, 66, 0.55)";
    ctx.beginPath();
    ctx.moveTo(cx - 10, cy);
    ctx.lineTo(cx + 10, cy);
    ctx.moveTo(cx, cy - 10);
    ctx.lineTo(cx, cy + 10);
    ctx.stroke();

    if (!previewResult || !previewResult.ok) return;

    // Auto-fit world units to canvas
    const maxAbs = Math.max(
      effect.space === "2d" ? 120 : 3.2,
      Math.abs(previewResult.bounds_min[0]),
      Math.abs(previewResult.bounds_max[0]),
      Math.abs(previewResult.bounds_min[1]),
      Math.abs(previewResult.bounds_max[1]),
      Math.abs(previewResult.bounds_min[2]),
      Math.abs(previewResult.bounds_max[2]),
    );
    const scale = (Math.min(width, height) * 0.42) / maxAbs;

    for (const p of previewResult.particles) {
      const px = cx + p.position[0] * scale;
      const py =
        previewAxis === "xy"
          ? cy - p.position[1] * scale
          : cy - p.position[2] * scale;
      const r = Math.max(1.8, Math.min(28, p.size * scale * 0.5));
      const em = effect.emitters[p.emitter_index];
      ctx.globalCompositeOperation =
        em?.blend_mode === "additive" ? "lighter" : "source-over";

      const grad = ctx.createRadialGradient(px, py, 0, px, py, r);
      const centerColor = rgbaToCss(p.color);
      const edgeColor = rgbaToCss([p.color[0], p.color[1], p.color[2], 0]);
      grad.addColorStop(0, centerColor);
      grad.addColorStop(1, edgeColor);
      ctx.fillStyle = grad;
      ctx.beginPath();
      ctx.arc(px, py, r, 0, Math.PI * 2);
      ctx.fill();
    }
    ctx.globalCompositeOperation = "source-over";
  }, [active, loaded, previewResult, previewAxis, effect]);

  const mutateEffect = useCallback((updater: (prev: VfxEffectSpec) => VfxEffectSpec) => {
    if (!loadedRef.current) return;
    editRevRef.current += 1;
    setEffect((prev) => updater(prev));
    setDirty(true);
  }, []);

  const clampedEmitterIdx = clampEmitterIndex(selectedEmitterIdx, effect.emitters.length);
  const selectedEmitter = effect.emitters[clampedEmitterIdx] ?? null;

  const updateSelectedEmitter = useCallback(
    (updater: (em: VfxEmitterSpec) => VfxEmitterSpec) => {
      mutateEffect((prev) => {
        if (prev.emitters.length === 0) return prev;
        const targetIdx = clampEmitterIndex(selectedEmitterIdx, prev.emitters.length);
        return {
          ...prev,
          emitters: prev.emitters.map((em, idx) =>
            idx === targetIdx ? updater(em) : em,
          ),
        };
      });
    },
    [mutateEffect, selectedEmitterIdx],
  );

  const handleSave = useCallback(async () => {
    if (
      !brpClient ||
      !loaded ||
      loading ||
      saving ||
      savingRef.current ||
      localErrors.length > 0
    ) {
      return;
    }
    savingRef.current = true;
    setSaving(true);
    setStatusMessage(null);
    const savedRev = editRevRef.current;
    const savedPath = path;
    try {
      const res = await brpClient.vfxSave({ path: savedPath, effect });
      if (!mountedRef.current) return;
      if (res.saved) {
        if (editRevRef.current === savedRev && loadedPathRef.current === savedPath) {
          setDirty(false);
        }
        setStatusMessage(`Saved ${res.path}`);
        onSavedRef.current?.(res);
      } else {
        setStatusMessage(
          `Save rejected (${res.errors.length} validation error${res.errors.length === 1 ? "" : "s"})`,
        );
      }
    } catch (err) {
      if (!mountedRef.current) return;
      setStatusMessage(`Save failed: ${errorMessage(err)}`);
    } finally {
      savingRef.current = false;
      if (mountedRef.current) {
        setSaving(false);
      }
    }
  }, [brpClient, loaded, loading, saving, localErrors.length, path, effect]);

  const handleBurst = useCallback(async () => {
    if (!brpClient) return;
    try {
      const res = await brpClient.vfxBurst({});
      if (!mountedRef.current) return;
      setStatusMessage(`Triggered burst on ${res.triggered} live emitter(s)`);
    } catch (err) {
      if (!mountedRef.current) return;
      setStatusMessage(`Burst failed: ${errorMessage(err)}`);
    }
  }, [brpClient]);

  // Ctrl+S saves the active VFX effect without triggering global scene save.
  useEffect(() => {
    if (!active || occluded) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (
        (e.ctrlKey || e.metaKey) &&
        !e.altKey &&
        !e.shiftKey &&
        matchesShortcutKey(e.key, e.code, "s", "KeyS")
      ) {
        e.preventDefault();
        e.stopPropagation();
        if (!e.repeat && loaded && !loading && localErrors.length === 0) {
          void handleSave();
        }
      }
    };
    window.addEventListener("keydown", onKeyDown, { capture: true });
    return () => window.removeEventListener("keydown", onKeyDown, { capture: true });
  }, [active, occluded, loaded, loading, localErrors.length, handleSave]);

  if (!active) {
    return null;
  }

  const applyPreset = (preset: VfxEffectSpec) => {
    if (!loaded) return;
    mutateEffect(() => preset);
    setSelectedEmitterIdx(0);
    setStatusMessage(`Loaded preset '${preset.name}'`);
  };

  return (
    <div className="vfx-editor">
      <div className="vfx-toolbar">
        <div className="vfx-toolbar-group">
          <Sparkles size={14} />
          <input
            className="text-input"
            style={{ width: 150 }}
            value={loaded ? effect.name : ""}
            placeholder={loading ? "Loading…" : "Unavailable"}
            disabled={!loaded}
            aria-label="VFX Effect Name"
            onChange={(e) => mutateEffect((prev) => ({ ...prev, name: e.target.value }))}
          />
          <span className="vfx-path-badge">{path}</span>
        </div>

        <div className="vfx-toolbar-group">
          <select
            className="select-input"
            aria-label="Effect Space"
            disabled={!loaded}
            value={effect.space}
            onChange={(e) =>
              mutateEffect((prev) => ({ ...prev, space: e.target.value as VfxSpace }))
            }
          >
            <option value="3d">3D Billboards</option>
            <option value="2d">2D Sprites</option>
          </select>
          <select
            className="select-input"
            aria-label="Simulation Space"
            disabled={!loaded}
            value={effect.sim_space}
            onChange={(e) =>
              mutateEffect((prev) => ({ ...prev, sim_space: e.target.value as VfxSimSpace }))
            }
          >
            <option value="world">World Sim</option>
            <option value="local">Local Sim</option>
          </select>
        </div>

        <div className="vfx-toolbar-group">
          <button
            type="button"
            className="vfx-btn"
            disabled={!loaded}
            onClick={() => applyPreset(createStarterSparks3d())}
            title="Load 3D Sparks starter preset"
          >
            <Zap size={12} /> Sparks 3D
          </button>
          <button
            type="button"
            className="vfx-btn"
            disabled={!loaded}
            onClick={() => applyPreset(createStarterFire3d())}
            title="Load 3D Campfire multi-emitter preset"
          >
            <Flame size={12} /> Fire 3D
          </button>
          <button
            type="button"
            className="vfx-btn"
            disabled={!loaded}
            onClick={() => applyPreset(createStarterSparks2d())}
            title="Load 2D Fireflies preset"
          >
            <Sparkles size={12} /> 2D Glow
          </button>
        </div>

        <div className="vfx-toolbar-spacer" />

        <div className="vfx-toolbar-group">
          <button
            type="button"
            className="vfx-btn"
            disabled={!brpClient}
            onClick={() => void handleBurst()}
            title="Trigger immediate burst on all live VfxEmitter entities in viewport"
          >
            <Zap size={12} /> Burst Live
          </button>
          <button
            type="button"
            className="vfx-btn primary"
            disabled={!brpClient || !loaded || saving || loading || localErrors.length > 0}
            onClick={() => void handleSave()}
          >
            <Save size={12} /> {saving ? "Saving…" : dirty ? "Save*" : "Save"}
          </button>
        </div>
      </div>

      {stats && !stats.vfx_enabled && (
        <div className="vfx-banner-warn">
          <AlertTriangle size={14} />
          <span>
            GPU VFX simulation is disabled in <code>project.toml</code> (<code>[vfx].enabled = false</code>).
            Enable it in <strong>Project Settings → VFX GPU particles &amp; 2D lighting</strong> and restart the host to render particles live in the viewport.
          </span>
        </div>
      )}

      {!loaded ? (
        <div className="vfx-loading">
          {loading || !loadError ? (
            <span>Loading VFX effect…</span>
          ) : (
            <div className="vfx-load-error-card" role="alert">
              <AlertCircle size={20} className="vfx-load-error-icon" />
              <strong>Could not load VFX effect</strong>
              <p>{loadError}</p>
              <button
                type="button"
                className="vfx-btn primary"
                disabled={!brpClient || loading}
                onClick={() => setReloadSeq((n) => n + 1)}
              >
                <RotateCcw size={12} />
                Retry
              </button>
            </div>
          )}
        </div>
      ) : (
      <div className="vfx-body">
        {/* LEFT PANE: Emitters & Spawn Settings */}
        <div className="vfx-pane">
          <div className="vfx-pane-header">
            <span>Emitters ({effect.emitters.length})</span>
            <button
              type="button"
              className="vfx-btn"
              onClick={() => {
                const created = createDefaultEmitter(effect.emitters, effect.space);
                mutateEffect((prev) => ({
                  ...prev,
                  emitters: [...prev.emitters, created],
                }));
                setSelectedEmitterIdx(effect.emitters.length);
              }}
            >
              <Plus size={12} /> Add
            </button>
          </div>
          <div className="vfx-pane-scroll">
            <div className="vfx-emitter-list">
              {effect.emitters.map((em, idx) => (
                <div
                  key={`${em.id}-${idx}`}
                  className={`vfx-emitter-row ${idx === clampedEmitterIdx ? "selected" : ""}`}
                  onClick={() => setSelectedEmitterIdx(idx)}
                >
                  <input
                    type="checkbox"
                    checked={em.enabled}
                    onClick={(e) => e.stopPropagation()}
                    onChange={(e) =>
                      mutateEffect((prev) => ({
                        ...prev,
                        emitters: prev.emitters.map((item, i) =>
                          i === idx ? { ...item, enabled: e.target.checked } : item,
                        ),
                      }))
                    }
                  />
                  <span className="vfx-emitter-row-name">{em.name}</span>
                  <span className="vfx-emitter-row-cap">{em.capacity}</span>
                  <button
                    type="button"
                    className="vfx-btn"
                    title="Duplicate emitter"
                    onClick={(e) => {
                      e.stopPropagation();
                      const clone: VfxEmitterSpec = {
                        ...structuredClone(em),
                        id: createUniqueEmitterId(effect.emitters, em.id),
                        name: `${em.name} Copy`,
                      };
                      mutateEffect((prev) => ({
                        ...prev,
                        emitters: [...prev.emitters, clone],
                      }));
                      setSelectedEmitterIdx(effect.emitters.length);
                    }}
                  >
                    <Copy size={11} />
                  </button>
                  <button
                    type="button"
                    className="vfx-btn"
                    disabled={effect.emitters.length <= 1}
                    title="Delete emitter"
                    onClick={(e) => {
                      e.stopPropagation();
                      mutateEffect((prev) => ({
                        ...prev,
                        emitters: prev.emitters.filter((_, i) => i !== idx),
                      }));
                      setSelectedEmitterIdx((cur) => Math.max(0, Math.min(cur, effect.emitters.length - 2)));
                    }}
                  >
                    <Trash2 size={11} />
                  </button>
                </div>
              ))}
            </div>

            {selectedEmitter && (
              <>
                <div className="vfx-section">
                  <div className="vfx-section-title">Emitter &amp; Spawn</div>
                  <div className="vfx-field-grid">
                    <div className="vfx-field">
                      <label>Name</label>
                      <input
                        value={selectedEmitter.name}
                        onChange={(e) =>
                          updateSelectedEmitter((em) => ({ ...em, name: e.target.value }))
                        }
                      />
                    </div>
                    <div className="vfx-field">
                      <label>GPU Capacity</label>
                      <input
                        type="number"
                        min={64}
                        max={1048576}
                        step={256}
                        value={selectedEmitter.capacity}
                        onChange={(e) =>
                          updateSelectedEmitter((em) => ({
                            ...em,
                            capacity: Math.max(64, Math.round(Number(e.target.value) || 64)),
                          }))
                        }
                      />
                    </div>
                    <div className="vfx-field">
                      <label>Spawn Rate (/s)</label>
                      <input
                        type="number"
                        min={0}
                        step={5}
                        value={selectedEmitter.spawn_rate}
                        onChange={(e) =>
                          updateSelectedEmitter((em) => ({
                            ...em,
                            spawn_rate: Math.max(0, Number(e.target.value) || 0),
                          }))
                        }
                      />
                    </div>
                    <div className="vfx-field">
                      <label>Burst Count</label>
                      <input
                        type="number"
                        min={0}
                        step={8}
                        value={selectedEmitter.burst_count}
                        onChange={(e) =>
                          updateSelectedEmitter((em) => ({
                            ...em,
                            burst_count: Math.max(0, Math.round(Number(e.target.value) || 0)),
                          }))
                        }
                      />
                    </div>
                    <div className="vfx-field">
                      <label>Burst Interval (s)</label>
                      <input
                        type="number"
                        min={0}
                        step={0.1}
                        value={selectedEmitter.burst_interval}
                        onChange={(e) =>
                          updateSelectedEmitter((em) => ({
                            ...em,
                            burst_interval: Math.max(0, Number(e.target.value) || 0),
                          }))
                        }
                      />
                    </div>
                    <div className="vfx-field">
                      <label>Blend Mode</label>
                      <select
                        value={selectedEmitter.blend_mode}
                        onChange={(e) =>
                          updateSelectedEmitter((em) => ({
                            ...em,
                            blend_mode: e.target.value as VfxBlendMode,
                          }))
                        }
                      >
                        <option value="alpha">Alpha</option>
                        <option value="additive">Additive</option>
                        <option value="premultiplied">Premultiplied</option>
                      </select>
                    </div>
                  </div>
                  <div className="vfx-field">
                    <label>Particle Texture (optional AssetUuid)</label>
                    <select
                      value={selectedEmitter.texture ?? ""}
                      onChange={(e) =>
                        updateSelectedEmitter((em) => ({
                          ...em,
                          texture: e.target.value || null,
                        }))
                      }
                    >
                      <option value="">Procedural Soft Glow (Default)</option>
                      {imageAssets.map((img) => (
                        <option key={img.uuid} value={img.uuid}>
                          {img.relative_path}
                        </option>
                      ))}
                    </select>
                  </div>
                </div>

                <div className="vfx-section">
                  <div className="vfx-section-title">Spawn Shape &amp; Initial State</div>
                  <div className="vfx-field">
                    <label>Shape</label>
                    <select
                      value={selectedEmitter.shape.kind}
                      onChange={(e) => {
                        const kind = e.target.value as VfxSpawnShape["kind"];
                        const nextShape: VfxSpawnShape =
                          kind === "point"
                            ? { kind: "point" }
                            : kind === "sphere"
                              ? { kind: "sphere", radius: 0.3, shell_only: false }
                              : kind === "box"
                                ? { kind: "box", half_extents: [0.5, 0.2, 0.5] }
                                : kind === "cone"
                                  ? { kind: "cone", angle_deg: 25, radius: 0.15 }
                                  : { kind: "circle_2d", radius: 48, edge_only: false };
                        updateSelectedEmitter((em) => ({ ...em, shape: nextShape }));
                      }}
                    >
                      <option value="point">Point</option>
                      <option value="sphere">Sphere</option>
                      <option value="box">Box</option>
                      <option value="cone">Cone</option>
                      <option value="circle_2d">Circle 2D</option>
                    </select>
                  </div>

                  {selectedEmitter.shape.kind === "sphere" && (
                    <div className="vfx-field-grid">
                      <div className="vfx-field">
                        <label>Radius</label>
                        <input
                          type="number"
                          min={0}
                          step={0.05}
                          value={selectedEmitter.shape.radius}
                          onChange={(e) =>
                            updateSelectedEmitter((em) =>
                              em.shape.kind === "sphere"
                                ? { ...em, shape: { ...em.shape, radius: Number(e.target.value) || 0 } }
                                : em,
                            )
                          }
                        />
                      </div>
                      <label className="vfx-checkbox" style={{ alignSelf: "end" }}>
                        <input
                          type="checkbox"
                          checked={selectedEmitter.shape.shell_only}
                          onChange={(e) =>
                            updateSelectedEmitter((em) =>
                              em.shape.kind === "sphere"
                                ? { ...em, shape: { ...em.shape, shell_only: e.target.checked } }
                                : em,
                            )
                          }
                        />
                        Shell only
                      </label>
                    </div>
                  )}

                  {selectedEmitter.shape.kind === "cone" && (
                    <div className="vfx-field-grid">
                      <div className="vfx-field">
                        <label>Angle (°)</label>
                        <input
                          type="number"
                          min={0}
                          max={89}
                          step={1}
                          value={selectedEmitter.shape.angle_deg}
                          onChange={(e) =>
                            updateSelectedEmitter((em) =>
                              em.shape.kind === "cone"
                                ? { ...em, shape: { ...em.shape, angle_deg: Number(e.target.value) || 0 } }
                                : em,
                            )
                          }
                        />
                      </div>
                      <div className="vfx-field">
                        <label>Base Radius</label>
                        <input
                          type="number"
                          min={0}
                          step={0.05}
                          value={selectedEmitter.shape.radius}
                          onChange={(e) =>
                            updateSelectedEmitter((em) =>
                              em.shape.kind === "cone"
                                ? { ...em, shape: { ...em.shape, radius: Number(e.target.value) || 0 } }
                                : em,
                            )
                          }
                        />
                      </div>
                    </div>
                  )}

                  {selectedEmitter.shape.kind === "box" && (
                    <div className="vfx-field-grid-3">
                      {(["X", "Y", "Z"] as const).map((axis, i) => (
                        <div className="vfx-field" key={axis}>
                          <label>Half {axis}</label>
                          <input
                            type="number"
                            min={0}
                            step={0.05}
                            value={
                              selectedEmitter.shape.kind === "box"
                                ? selectedEmitter.shape.half_extents[i]
                                : 0
                            }
                            onChange={(e) =>
                              updateSelectedEmitter((em) => {
                                if (em.shape.kind !== "box") return em;
                                const he: [number, number, number] = [...em.shape.half_extents];
                                he[i] = Math.max(0, Number(e.target.value) || 0);
                                return { ...em, shape: { ...em.shape, half_extents: he } };
                              })
                            }
                          />
                        </div>
                      ))}
                    </div>
                  )}

                  {selectedEmitter.shape.kind === "circle_2d" && (
                    <div className="vfx-field-grid">
                      <div className="vfx-field">
                        <label>Radius</label>
                        <input
                          type="number"
                          min={0}
                          step={2}
                          value={selectedEmitter.shape.radius}
                          onChange={(e) =>
                            updateSelectedEmitter((em) =>
                              em.shape.kind === "circle_2d"
                                ? { ...em, shape: { ...em.shape, radius: Number(e.target.value) || 0 } }
                                : em,
                            )
                          }
                        />
                      </div>
                      <label className="vfx-checkbox" style={{ alignSelf: "end" }}>
                        <input
                          type="checkbox"
                          checked={selectedEmitter.shape.edge_only}
                          onChange={(e) =>
                            updateSelectedEmitter((em) =>
                              em.shape.kind === "circle_2d"
                                ? { ...em, shape: { ...em.shape, edge_only: e.target.checked } }
                                : em,
                            )
                          }
                        />
                        Edge only
                      </label>
                    </div>
                  )}

                  <div className="vfx-field-grid">
                    <div className="vfx-field">
                      <label>Lifetime Min (s)</label>
                      <input
                        type="number"
                        min={0.05}
                        step={0.05}
                        value={selectedEmitter.lifetime_min}
                        onChange={(e) =>
                          updateSelectedEmitter((em) => ({
                            ...em,
                            lifetime_min: Math.max(0.05, Number(e.target.value) || 0.05),
                          }))
                        }
                      />
                    </div>
                    <div className="vfx-field">
                      <label>Lifetime Max (s)</label>
                      <input
                        type="number"
                        min={0.05}
                        step={0.05}
                        value={selectedEmitter.lifetime_max}
                        onChange={(e) =>
                          updateSelectedEmitter((em) => ({
                            ...em,
                            lifetime_max: Math.max(0.05, Number(e.target.value) || 0.05),
                          }))
                        }
                      />
                    </div>
                    <div className="vfx-field">
                      <label>Speed Min</label>
                      <input
                        type="number"
                        step={0.2}
                        value={selectedEmitter.initial_speed_min}
                        onChange={(e) =>
                          updateSelectedEmitter((em) => ({
                            ...em,
                            initial_speed_min: Number(e.target.value) || 0,
                          }))
                        }
                      />
                    </div>
                    <div className="vfx-field">
                      <label>Speed Max</label>
                      <input
                        type="number"
                        step={0.2}
                        value={selectedEmitter.initial_speed_max}
                        onChange={(e) =>
                          updateSelectedEmitter((em) => ({
                            ...em,
                            initial_speed_max: Number(e.target.value) || 0,
                          }))
                        }
                      />
                    </div>
                    <div className="vfx-field">
                      <label>Size Min</label>
                      <input
                        type="number"
                        min={0.01}
                        step={0.02}
                        value={selectedEmitter.initial_size_min}
                        onChange={(e) =>
                          updateSelectedEmitter((em) => ({
                            ...em,
                            initial_size_min: Math.max(0.005, Number(e.target.value) || 0.01),
                          }))
                        }
                      />
                    </div>
                    <div className="vfx-field">
                      <label>Size Max</label>
                      <input
                        type="number"
                        min={0.01}
                        step={0.02}
                        value={selectedEmitter.initial_size_max}
                        onChange={(e) =>
                          updateSelectedEmitter((em) => ({
                            ...em,
                            initial_size_max: Math.max(0.005, Number(e.target.value) || 0.01),
                          }))
                        }
                      />
                    </div>
                    <div className="vfx-field">
                      <label>Rot Min (°)</label>
                      <input
                        type="number"
                        step={15}
                        value={selectedEmitter.initial_rotation_min_deg}
                        onChange={(e) =>
                          updateSelectedEmitter((em) => ({
                            ...em,
                            initial_rotation_min_deg: Number(e.target.value) || 0,
                          }))
                        }
                      />
                    </div>
                    <div className="vfx-field">
                      <label>Rot Max (°)</label>
                      <input
                        type="number"
                        step={15}
                        value={selectedEmitter.initial_rotation_max_deg}
                        onChange={(e) =>
                          updateSelectedEmitter((em) => ({
                            ...em,
                            initial_rotation_max_deg: Number(e.target.value) || 0,
                          }))
                        }
                      />
                    </div>
                    <div className="vfx-field">
                      <label>Spin Min (°/s)</label>
                      <input
                        type="number"
                        step={15}
                        value={selectedEmitter.angular_velocity_min_deg}
                        onChange={(e) =>
                          updateSelectedEmitter((em) => ({
                            ...em,
                            angular_velocity_min_deg: Number(e.target.value) || 0,
                          }))
                        }
                      />
                    </div>
                    <div className="vfx-field">
                      <label>Spin Max (°/s)</label>
                      <input
                        type="number"
                        step={15}
                        value={selectedEmitter.angular_velocity_max_deg}
                        onChange={(e) =>
                          updateSelectedEmitter((em) => ({
                            ...em,
                            angular_velocity_max_deg: Number(e.target.value) || 0,
                          }))
                        }
                      />
                    </div>
                  </div>
                  <div className="vfx-field-grid-3" style={{ marginTop: 6 }}>
                    {(["Dir X", "Dir Y", "Dir Z"] as const).map((lbl, i) => (
                      <div className="vfx-field" key={lbl}>
                        <label>{lbl}</label>
                        <input
                          type="number"
                          step={0.1}
                          value={selectedEmitter.initial_direction[i]}
                          onChange={(e) =>
                            updateSelectedEmitter((em) => {
                              const nextDir: [number, number, number] = [
                                ...em.initial_direction,
                              ];
                              nextDir[i] = Number(e.target.value) || 0;
                              return { ...em, initial_direction: nextDir };
                            })
                          }
                        />
                      </div>
                    ))}
                  </div>
                </div>
              </>
            )}
          </div>
        </div>

        {/* CENTER PANE: Live Preview Canvas + Telemetry + Diagnostics */}
        <div className="vfx-pane">
          <div className="vfx-pane-header">
            <span>Simulation Preview</span>
            <span>{statusMessage ?? (loading ? "Loading…" : "Ready")}</span>
          </div>
          <div className="vfx-preview-wrap">
            <canvas
              ref={canvasRef}
              width={560}
              height={400}
              className="vfx-preview-canvas"
            />
            <div className="vfx-preview-controls">
              <button
                type="button"
                className="vfx-btn"
                onClick={() => setPreviewPlaying((p) => !p)}
              >
                {previewPlaying ? <Pause size={12} /> : <Play size={12} />}
                {previewPlaying ? "Pause" : "Play"}
              </button>
              <button
                type="button"
                className="vfx-btn"
                onClick={() => setPreviewTime(0.15)}
              >
                <RefreshCw size={12} /> Restart
              </button>
              <label style={{ display: "flex", alignItems: "center", gap: 6, flex: 1 }}>
                <span>t = {previewTime.toFixed(2)}s</span>
                <input
                  type="range"
                  min={0.05}
                  max={2.4}
                  step={0.05}
                  value={previewTime}
                  style={{ flex: 1 }}
                  onChange={(e) => {
                    setPreviewPlaying(false);
                    setPreviewTime(Number(e.target.value));
                  }}
                />
              </label>
              {effect.space === "3d" && (
                <select
                  className="select-input"
                  value={previewAxis}
                  onChange={(e) => setPreviewAxis(e.target.value as "xy" | "xz")}
                >
                  <option value="xy">Front (X/Y)</option>
                  <option value="xz">Top (X/Z)</option>
                </select>
              )}
            </div>

            <div className="vfx-stats-strip">
              <span>
                Preview alive: <strong>{previewResult?.alive_count ?? 0}</strong>
              </span>
              <span>
                Collision hits: <strong>{previewResult?.collision_hits ?? 0}</strong>
              </span>
              {stats && (
                <>
                  <span>
                    GPU slots: <strong>{stats.allocated_gpu_particles}</strong>
                  </span>
                  <span>
                    2D lights: <strong>{stats.light_2d_count}</strong>
                  </span>
                  <span>
                    2D casters: <strong>{stats.shadow_caster_2d_count}</strong>
                  </span>
                </>
              )}
            </div>

            {localErrors.length > 0 && (
              <div className="vfx-errors" role="alert">
                {localErrors.map((err, i) => (
                  <div key={i}>
                    {err.emitter_id ? `[${err.emitter_id}] ` : ""}
                    {err.module_index !== null ? `Module #${err.module_index + 1}: ` : ""}
                    {err.message}
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>

        {/* RIGHT PANE: Niagara-style Module Stack (Forces, Curves, Gradient, Collisions) */}
        <div className="vfx-pane">
          <div className="vfx-pane-header">
            <span>Modules ({selectedEmitter?.modules.length ?? 0})</span>
            <div className="vfx-toolbar-group">
              <select
                className="select-input"
                aria-label="Add Module Kind"
                value={addModuleKind}
                onChange={(e) => setAddModuleKind(e.target.value as VfxModuleKind)}
              >
                {VFX_MODULE_CATALOG.map((item) => (
                  <option key={item.kind} value={item.kind}>
                    {item.category}: {item.label}
                  </option>
                ))}
              </select>
              <button
                type="button"
                className="vfx-btn"
                disabled={!selectedEmitter}
                onClick={() =>
                  updateSelectedEmitter((em) => ({
                    ...em,
                    modules: [...em.modules, createDefaultModule(addModuleKind)],
                  }))
                }
              >
                <Plus size={12} /> Add
              </button>
            </div>
          </div>

          <div className="vfx-pane-scroll">
            {selectedEmitter?.modules.map((mod, idx) => (
              <ModuleCard
                key={`${mod.kind}-${idx}`}
                module={mod}
                index={idx}
                total={selectedEmitter.modules.length}
                onChange={(nextMod) =>
                  updateSelectedEmitter((em) => ({
                    ...em,
                    modules: em.modules.map((m, i) => (i === idx ? nextMod : m)),
                  }))
                }
                onMove={(delta) =>
                  updateSelectedEmitter((em) => ({
                    ...em,
                    modules: moveModule(em.modules, idx, delta),
                  }))
                }
                onDelete={() =>
                  updateSelectedEmitter((em) => ({
                    ...em,
                    modules: em.modules.filter((_, i) => i !== idx),
                  }))
                }
              />
            ))}
          </div>
        </div>
      </div>
      )}
    </div>
  );
}

interface ModuleCardProps {
  module: VfxModuleSpec;
  index: number;
  total: number;
  onChange: (next: VfxModuleSpec) => void;
  onMove: (delta: -1 | 1) => void;
  onDelete: () => void;
}

function ModuleCard({ module, index, total, onChange, onMove, onDelete }: ModuleCardProps) {
  const catalog = VFX_MODULE_CATALOG.find((c) => c.kind === module.kind);
  return (
    <div className="vfx-module-card">
      <div className="vfx-module-card-header">
        <span className="vfx-module-card-title">
          {index + 1}. {catalog?.label ?? module.kind}
        </span>
        <div className="vfx-module-actions">
          <button
            type="button"
            className="vfx-btn"
            disabled={index === 0}
            onClick={() => onMove(-1)}
            title="Move module up"
          >
            <ArrowUp size={11} />
          </button>
          <button
            type="button"
            className="vfx-btn"
            disabled={index === total - 1}
            onClick={() => onMove(1)}
            title="Move module down"
          >
            <ArrowDown size={11} />
          </button>
          <button type="button" className="vfx-btn" onClick={onDelete} title="Remove module">
            <Trash2 size={11} />
          </button>
        </div>
      </div>

      {module.kind === "gravity" && (
        <div className="vfx-field-grid-3">
          {(["X", "Y", "Z"] as const).map((axis, i) => (
            <div className="vfx-field" key={axis}>
              <label>Accel {axis}</label>
              <input
                type="number"
                step={0.5}
                value={module.acceleration[i]}
                onChange={(e) => {
                  const next: [number, number, number] = [...module.acceleration];
                  next[i] = Number(e.target.value) || 0;
                  onChange({ ...module, acceleration: next });
                }}
              />
            </div>
          ))}
        </div>
      )}

      {module.kind === "drag" && (
        <div className="vfx-field">
          <label>Coefficient</label>
          <input
            type="number"
            min={0}
            step={0.05}
            value={module.coefficient}
            onChange={(e) =>
              onChange({ ...module, coefficient: Math.max(0, Number(e.target.value) || 0) })
            }
          />
        </div>
      )}

      {module.kind === "turbulence" && (
        <div className="vfx-field-grid-3">
          <div className="vfx-field">
            <label>Strength</label>
            <input
              type="number"
              step={0.2}
              value={module.strength}
              onChange={(e) => onChange({ ...module, strength: Number(e.target.value) || 0 })}
            />
          </div>
          <div className="vfx-field">
            <label>Frequency</label>
            <input
              type="number"
              min={0}
              step={0.1}
              value={module.frequency}
              onChange={(e) =>
                onChange({ ...module, frequency: Math.max(0, Number(e.target.value) || 0) })
              }
            />
          </div>
          <div className="vfx-field">
            <label>Scroll</label>
            <input
              type="number"
              step={0.1}
              value={module.scroll_speed}
              onChange={(e) => onChange({ ...module, scroll_speed: Number(e.target.value) || 0 })}
            />
          </div>
        </div>
      )}

      {module.kind === "vortex" && (
        <>
          <div className="vfx-field-grid-3">
            {(["X", "Y", "Z"] as const).map((axis, i) => (
              <div className="vfx-field" key={axis}>
                <label>Axis {axis}</label>
                <input
                  type="number"
                  step={0.1}
                  value={module.axis[i]}
                  onChange={(e) => {
                    const next: [number, number, number] = [...module.axis];
                    next[i] = Number(e.target.value) || 0;
                    onChange({ ...module, axis: next });
                  }}
                />
              </div>
            ))}
          </div>
          <div className="vfx-field-grid">
            <div className="vfx-field">
              <label>Swirl Strength</label>
              <input
                type="number"
                step={0.2}
                value={module.strength}
                onChange={(e) => onChange({ ...module, strength: Number(e.target.value) || 0 })}
              />
            </div>
            <div className="vfx-field">
              <label>Inward Pull</label>
              <input
                type="number"
                step={0.1}
                value={module.pull}
                onChange={(e) => onChange({ ...module, pull: Number(e.target.value) || 0 })}
              />
            </div>
          </div>
        </>
      )}

      {(module.kind === "size_over_lifetime" || module.kind === "velocity_over_lifetime") && (
        <FloatCurveEditor
          curve={module.curve}
          onChange={(curve) => onChange({ ...module, curve })}
        />
      )}

      {module.kind === "color_over_lifetime" && (
        <ColorGradientEditor
          gradient={module.gradient}
          onChange={(gradient) => onChange({ ...module, gradient })}
        />
      )}

      {module.kind === "collision" && (
        <>
          <div className="vfx-field-grid">
            <div className="vfx-field">
              <label>Restitution (0–1.5)</label>
              <input
                type="number"
                min={0}
                max={1.5}
                step={0.05}
                value={module.restitution}
                onChange={(e) =>
                  onChange({
                    ...module,
                    restitution: Math.max(0, Math.min(1.5, Number(e.target.value) || 0)),
                  })
                }
              />
            </div>
            <div className="vfx-field">
              <label>Friction (0–1)</label>
              <input
                type="number"
                min={0}
                max={1}
                step={0.05}
                value={module.friction}
                onChange={(e) =>
                  onChange({
                    ...module,
                    friction: Math.max(0, Math.min(1, Number(e.target.value) || 0)),
                  })
                }
              />
            </div>
          </div>
          <div className="vfx-field-grid">
            <label className="vfx-checkbox">
              <input
                type="checkbox"
                checked={module.collide_scene}
                onChange={(e) => onChange({ ...module, collide_scene: e.target.checked })}
              />
              Collide Scene Colliders
            </label>
            <label className="vfx-checkbox">
              <input
                type="checkbox"
                checked={module.kill_on_hit}
                onChange={(e) => onChange({ ...module, kill_on_hit: e.target.checked })}
              />
              Kill On Hit
            </label>
          </div>
          <div className="vfx-toolbar-group" style={{ justifyContent: "space-between" }}>
            <span style={{ fontSize: 10, color: "#9aa4b8" }}>
              Planes ({module.planes.length})
            </span>
            <button
              type="button"
              className="vfx-btn"
              onClick={() =>
                onChange({
                  ...module,
                  planes: [...module.planes, { origin: [0, 0, 0], normal: [0, 1, 0] }],
                })
              }
            >
              <Plus size={10} /> Plane
            </button>
          </div>
          {module.planes.map((plane, pIdx) => (
            <div key={pIdx} style={{ display: "flex", flexDirection: "column", gap: 4 }}>
              <div className="vfx-field-grid-3">
                {(["Ox", "Oy", "Oz"] as const).map((lbl, axis) => (
                  <div className="vfx-field" key={lbl}>
                    <label>{lbl}</label>
                    <input
                      type="number"
                      step={0.25}
                      value={plane.origin[axis]}
                      onChange={(e) => {
                        const planes = module.planes.map((pl, idx2) => {
                          if (idx2 !== pIdx) return pl;
                          const origin: [number, number, number] = [...pl.origin];
                          origin[axis] = Number(e.target.value) || 0;
                          return { ...pl, origin };
                        });
                        onChange({ ...module, planes });
                      }}
                    />
                  </div>
                ))}
              </div>
              <div className="vfx-field-grid-3">
                {(["Nx", "Ny", "Nz"] as const).map((lbl, axis) => (
                  <div className="vfx-field" key={lbl}>
                    <label>{lbl}</label>
                    <input
                      type="number"
                      step={0.1}
                      value={plane.normal[axis]}
                      onChange={(e) => {
                        const planes = module.planes.map((pl, idx2) => {
                          if (idx2 !== pIdx) return pl;
                          const normal: [number, number, number] = [...pl.normal];
                          normal[axis] = Number(e.target.value) || 0;
                          return { ...pl, normal };
                        });
                        onChange({ ...module, planes });
                      }}
                    />
                  </div>
                ))}
              </div>
              <button
                type="button"
                className="vfx-btn"
                onClick={() =>
                  onChange({
                    ...module,
                    planes: module.planes.filter((_, idx2) => idx2 !== pIdx),
                  })
                }
              >
                <Trash2 size={10} /> Remove plane #{pIdx + 1}
              </button>
            </div>
          ))}
        </>
      )}
    </div>
  );
}

function FloatCurveEditor({
  curve,
  onChange,
}: {
  curve: FloatCurve;
  onChange: (next: FloatCurve) => void;
}) {
  const maxVal = Math.max(1.5, ...curve.keys.map((k) => k.value));
  const points = Array.from({ length: 33 }, (_, i) => {
    const t = i / 32;
    const v = sampleFloatCurve(curve, t);
    const x = 6 + t * 288;
    const y = 70 - (Math.min(maxVal, Math.max(0, v)) / maxVal) * 62;
    return `${x.toFixed(1)},${y.toFixed(1)}`;
  }).join(" ");

  return (
    <>
      <svg
        className="vfx-curve-svg"
        viewBox="0 0 300 76"
        style={{ cursor: "crosshair" }}
        onClick={(e) => {
          const rect = e.currentTarget.getBoundingClientRect();
          if (rect.width <= 0 || rect.height <= 0) return;
          const svgX = ((e.clientX - rect.left) / rect.width) * 300;
          const svgY = ((e.clientY - rect.top) / rect.height) * 76;
          const time = Number(Math.max(0, Math.min(1, (svgX - 6) / 288)).toFixed(2));
          const value = Number(
            Math.max(0, Math.min(maxVal, ((70 - svgY) / 62) * maxVal)).toFixed(2),
          );
          onChange(upsertCurveKey(curve, { time, value }));
        }}
      >
        <title>Click to insert a lifetime curve keyframe</title>
        <polyline fill="none" stroke="#f59e0b" strokeWidth="2" points={points} />
        {curve.keys.map((k, idx) => {
          const cx = 6 + Math.max(0, Math.min(1, k.time)) * 288;
          const cy = 70 - (Math.min(maxVal, Math.max(0, k.value)) / maxVal) * 62;
          return <circle key={idx} cx={cx} cy={cy} r={3.5} fill="#fde68a" />;
        })}
      </svg>
      {curve.keys.map((k, idx) => (
        <div className="vfx-key-row" key={idx}>
          <input
            type="number"
            min={0}
            max={1}
            step={0.05}
            aria-label={`Curve key ${idx} time`}
            value={k.time}
            onChange={(e) => {
              const keys = curve.keys.map((item, i) =>
                i === idx
                  ? { ...item, time: Math.max(0, Math.min(1, Number(e.target.value) || 0)) }
                  : item,
              );
              onChange({ keys });
            }}
            onBlur={() => {
              const sorted = sortCurveKeys(curve);
              if (sorted !== curve) {
                onChange(sorted);
              }
            }}
          />
          <input
            type="number"
            min={0}
            step={0.1}
            aria-label={`Curve key ${idx} value`}
            value={k.value}
            onChange={(e) => {
              const keys = curve.keys.map((item, i) =>
                i === idx ? { ...item, value: Math.max(0, Number(e.target.value) || 0) } : item,
              );
              onChange({ keys });
            }}
          />
          <button
            type="button"
            className="vfx-btn"
            disabled={curve.keys.length <= 1}
            onClick={() => onChange(removeCurveKey(curve, idx))}
          >
            <Trash2 size={10} />
          </button>
        </div>
      ))}
      <button
        type="button"
        className="vfx-btn"
        onClick={() => onChange(upsertCurveKey(curve, { time: 0.5, value: 1.0 }))}
      >
        <Plus size={10} /> Add Key
      </button>
    </>
  );
}

function ColorGradientEditor({
  gradient,
  onChange,
}: {
  gradient: ColorGradient;
  onChange: (next: ColorGradient) => void;
}) {
  const sorted = [...gradient.stops].sort((a, b) => a.time - b.time);
  const cssStops = sorted
    .map((s) => `${rgbaToCss(s.color)} ${(s.time * 100).toFixed(1)}%`)
    .join(", ");

  return (
    <>
      <div
        className="vfx-gradient-bar"
        style={{
          background:
            sorted.length >= 2
              ? `linear-gradient(90deg, ${cssStops})`
              : sorted.length === 1
                ? rgbaToCss(sorted[0]!.color)
                : "#ffffff",
        }}
      />
      {gradient.stops.map((s, idx) => (
        <div className="vfx-stop-row" key={idx}>
          <input
            type="number"
            min={0}
            max={1}
            step={0.05}
            aria-label={`Gradient stop ${idx} time`}
            value={s.time}
            onChange={(e) => {
              const stops = gradient.stops.map((item, i) =>
                i === idx
                  ? { ...item, time: Math.max(0, Math.min(1, Number(e.target.value) || 0)) }
                  : item,
              );
              onChange({ stops });
            }}
            onBlur={() => {
              const sorted = sortGradientStops(gradient);
              if (sorted !== gradient) {
                onChange(sorted);
              }
            }}
          />
          <input
            type="color"
            aria-label={`Gradient stop ${idx} color`}
            value={rgbToHex(s.color)}
            onChange={(e) => {
              const [r, g, b] = hexToRgb(e.target.value);
              const stops = gradient.stops.map((item, i) =>
                i === idx
                  ? { ...item, color: [r, g, b, item.color[3]] as [number, number, number, number] }
                  : item,
              );
              onChange({ stops });
            }}
          />
          <input
            type="range"
            min={0}
            max={1}
            step={0.05}
            title={`Alpha: ${s.color[3].toFixed(2)}`}
            value={s.color[3]}
            onChange={(e) => {
              const a = Number(e.target.value);
              const stops = gradient.stops.map((item, i) =>
                i === idx
                  ? {
                      ...item,
                      color: [item.color[0], item.color[1], item.color[2], a] as [
                        number,
                        number,
                        number,
                        number,
                      ],
                    }
                  : item,
              );
              onChange({ stops });
            }}
          />
          <button
            type="button"
            className="vfx-btn"
            disabled={gradient.stops.length <= 1}
            onClick={() => onChange(removeGradientStop(gradient, idx))}
          >
            <Trash2 size={10} />
          </button>
        </div>
      ))}
      <button
        type="button"
        className="vfx-btn"
        onClick={() =>
          onChange(upsertGradientStop(gradient, { time: 0.5, color: [1, 0.7, 0.25, 0.9] }))
        }
      >
        <Plus size={10} /> Add Stop
      </button>
    </>
  );
}
