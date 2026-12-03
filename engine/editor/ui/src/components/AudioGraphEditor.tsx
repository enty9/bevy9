import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from "react";
import {
  Activity,
  AlertCircle,
  AudioWaveform,
  Check,
  ChevronDown,
  ChevronRight,
  LayoutGrid,
  Play,
  Plus,
  RotateCcw,
  Save,
  Search,
  Trash2,
  X,
} from "lucide-react";
import type { BrpClient } from "../protocol/brpClient";
import type {
  AssetRecord,
  AudioGraphPreviewResult,
  AudioGraphSaveResult,
} from "../protocol/types";
import {
  addAudioEdge,
  addAudioNode,
  addAudioParam,
  AUDIO_GRAPH_BUSES,
  AUDIO_MATH_OPS,
  AUDIO_NODE_CATEGORIES,
  AUDIO_NODE_SPEC_LIST,
  AUDIO_PIN_COLORS,
  autoLayoutAudioGraph,
  createStarterAudioGraph,
  defaultPreviewParams,
  disconnectAudioInputPin,
  getAudioNodeSpec,
  isAudioGraphPath,
  isAudioInputPinConnected,
  isValidAudioParamName,
  OSCILLATOR_WAVEFORMS,
  removeAudioEdge,
  removeAudioNode,
  removeAudioParam,
  updateAudioNode,
  updateAudioNodePosition,
  updateAudioParam,
  validateAudioGraph,
  type AudioGraphBus,
  type AudioGraphError,
  type AudioGraphNode,
  type AudioGraphNodeKind,
  type AudioGraphNodeType,
  type AudioGraphSpec,
  type AudioMathOp,
  type AudioNodeCategory,
  type AudioPinKind,
  type OscillatorWaveform,
} from "../lib/audioGraph";
import "./AudioGraphEditor.css";

export interface AudioGraphTabState {
  dirty: boolean;
  errorCount: number;
  graphPath: string;
}

export interface AudioGraphEditorProps {
  active: boolean;
  occluded?: boolean;
  brpClient: BrpClient | null;
  initialGraphPath: string;
  isNewGraph?: boolean;
  pieActive?: boolean;
  assets: AssetRecord[];
  onStateChange?: (state: AudioGraphTabState) => void;
  onSaved?: (result: AudioGraphSaveResult) => Promise<void> | void;
  onClose: () => void;
}

interface Point {
  x: number;
  y: number;
}

interface PendingWire {
  nodeId: string;
  pinName: string;
  direction: "input" | "output";
  kind: AudioPinKind;
  startX: number;
  startY: number;
  cursorX: number;
  cursorY: number;
  dragging: boolean;
  moved: boolean;
}

function bezierPath(x1: number, y1: number, x2: number, y2: number): string {
  const dx = Math.max(48, Math.min(220, Math.abs(x2 - x1) * 0.5));
  return `M ${x1} ${y1} C ${x1 + dx} ${y1}, ${x2 - dx} ${y2}, ${x2} ${y2}`;
}

function errorMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function parseNum(raw: string, fallback: number, isInt = false): number {
  const n = isInt ? Number.parseInt(raw, 10) : Number(raw);
  return Number.isFinite(n) ? n : fallback;
}

function formatDb(level: number): string {
  if (!Number.isFinite(level) || level <= 0.00001) {
    return "-∞ dB";
  }
  const db = 20 * Math.log10(level);
  return `${db >= 0 ? "+" : ""}${db.toFixed(1)} dB`;
}

function meterSeverity(level: number): "ok" | "hot" | "clip" {
  if (level >= 0.98) return "clip";
  if (level >= 0.72) return "hot";
  return "ok";
}

function WaveformPlot({ waveform }: { waveform: number[] }) {
  if (!waveform || waveform.length === 0) {
    return (
      <div className="agraph-waveform-empty">
        Click <strong>Preview DSP</strong> to synthesize audio output and inspect the waveform.
      </div>
    );
  }

  const width = 272;
  const height = 112;
  const midY = height / 2;
  const amp = height * 0.44;
  const count = waveform.length;
  const stepX = count > 1 ? width / (count - 1) : width;

  // Detect whether backend returned signed samples (-1..1) or magnitude peaks (0..1)
  const hasNegative = waveform.some((v) => v < -0.0001);
  const clamped = waveform.map((v) =>
    Number.isFinite(v) ? Math.max(-1, Math.min(1, v)) : 0,
  );

  const polyPoints = clamped
    .map((v, i) => {
      const x = (i * stepX).toFixed(1);
      const y = (midY - v * amp).toFixed(1);
      return `${x},${y}`;
    })
    .join(" ");

  const barWidth = Math.max(1.2, width / Math.max(1, count) - 0.6);

  return (
    <svg
      className="agraph-waveform-svg"
      viewBox={`0 0 ${width} ${height}`}
      role="img"
      aria-label="DSP preview waveform"
    >
      <line x1={0} y1={midY} x2={width} y2={midY} stroke="rgba(140,151,172,0.35)" strokeWidth={1} />
      <line
        x1={0}
        y1={midY - amp * 0.5}
        x2={width}
        y2={midY - amp * 0.5}
        stroke="rgba(140,151,172,0.14)"
        strokeDasharray="3 3"
      />
      <line
        x1={0}
        y1={midY + amp * 0.5}
        x2={width}
        y2={midY + amp * 0.5}
        stroke="rgba(140,151,172,0.14)"
        strokeDasharray="3 3"
      />
      {hasNegative ? (
        <>
          {clamped.map((v, i) => {
            const x = i * (width / count);
            const h = Math.max(1, Math.abs(v) * amp);
            const y = v >= 0 ? midY - h : midY;
            return (
              <rect
                key={i}
                x={x}
                y={y}
                width={barWidth}
                height={h}
                fill="rgba(46, 230, 197, 0.35)"
              />
            );
          })}
          <polyline
            fill="none"
            stroke="#2ee6c5"
            strokeWidth={1.6}
            strokeLinejoin="round"
            points={polyPoints}
          />
        </>
      ) : (
        clamped.map((v, i) => {
          const x = i * (width / count);
          const halfH = Math.max(1, Math.abs(v) * amp);
          return (
            <rect
              key={i}
              x={x}
              y={midY - halfH}
              width={barWidth}
              height={halfH * 2}
              rx={0.5}
              fill="#2ee6c5"
              fillOpacity={0.8}
            />
          );
        })
      )}
    </svg>
  );
}

function AudioNodeInlineFields({
  graph,
  node,
  audioClips,
  onPatchKind,
}: {
  graph: AudioGraphSpec;
  node: AudioGraphNode;
  audioClips: AssetRecord[];
  onPatchKind: (nextKind: AudioGraphNodeKind) => void;
}) {
  const kind = node.kind;
  const wired = (pin: string) => isAudioInputPinConnected(graph, node.id, pin);

  const sliderRow = (
    label: string,
    val: number,
    min: number,
    max: number,
    step: number,
    onSet: (n: number) => void,
    pinName?: string,
  ) => {
    if (pinName && wired(pinName)) {
      return (
        <div className="agraph-field-row" key={label}>
          <span className="agraph-field-label">{label}</span>
          <span className="agraph-wired-badge">Modulated via {pinName}</span>
        </div>
      );
    }
    return (
      <div className="agraph-field-row" key={label}>
        <span className="agraph-field-label">{label}</span>
        <div className="agraph-field-slider-wrap">
          <input
            type="range"
            className="agraph-field-slider"
            min={min}
            max={max}
            step={step}
            value={Math.max(min, Math.min(max, Number.isFinite(val) ? val : min))}
            onChange={(e) => onSet(e.currentTarget.valueAsNumber)}
          />
          <input
            type="number"
            className="agraph-field-num-compact"
            step={step}
            value={val}
            onChange={(e) => onSet(parseNum(e.target.value, val))}
          />
        </div>
      </div>
    );
  };

  const numRow = (
    label: string,
    val: number,
    onSet: (n: number) => void,
    pinName?: string,
    isInt = false,
  ) => {
    if (pinName && wired(pinName)) {
      return (
        <div className="agraph-field-row" key={label}>
          <span className="agraph-field-label">{label}</span>
          <span className="agraph-wired-badge">Modulated via {pinName}</span>
        </div>
      );
    }
    return (
      <div className="agraph-field-row" key={label}>
        <span className="agraph-field-label">{label}</span>
        <input
          type="number"
          step={isInt ? 1 : "any"}
          className="agraph-field-input"
          value={val}
          onChange={(e) => onSet(parseNum(e.target.value, val, isInt))}
        />
      </div>
    );
  };

  let content: React.ReactNode = null;

  switch (kind.type) {
    case "oscillator":
      content = (
        <>
          <div className="agraph-field-row">
            <span className="agraph-field-label">Wave</span>
            <select
              className="agraph-field-select"
              value={kind.waveform}
              onChange={(e) =>
                onPatchKind({
                  ...kind,
                  waveform: e.target.value as OscillatorWaveform,
                })
              }
            >
              {OSCILLATOR_WAVEFORMS.map((w) => (
                <option key={w.value} value={w.value}>
                  {w.label}
                </option>
              ))}
            </select>
          </div>
          {sliderRow(
            "Freq Hz",
            kind.frequency_hz,
            20,
            2000,
            1,
            (frequency_hz) => onPatchKind({ ...kind, frequency_hz }),
            "freq",
          )}
          {sliderRow(
            "Gain",
            kind.gain,
            0,
            1,
            0.01,
            (gain) => onPatchKind({ ...kind, gain }),
            "gain",
          )}
        </>
      );
      break;

    case "noise":
      content = (
        <>
          {sliderRow(
            "Gain",
            kind.gain,
            0,
            1,
            0.01,
            (gain) => onPatchKind({ ...kind, gain }),
            "gain",
          )}
          {numRow(
            "Seed",
            kind.seed,
            (seed) => onPatchKind({ ...kind, seed: Math.max(0, Math.trunc(seed)) }),
            undefined,
            true,
          )}
        </>
      );
      break;

    case "clip_player": {
      const currentClip = kind.clip ?? "";
      const hasClipInList =
        currentClip !== "" && audioClips.some((a) => a.uuid === currentClip);
      content = (
        <>
          <div className="agraph-field-row">
            <span className="agraph-field-label">Clip</span>
            <select
              className="agraph-field-select"
              value={currentClip}
              onChange={(e) =>
                onPatchKind({ ...kind, clip: e.target.value || null })
              }
            >
              <option value="">None</option>
              {currentClip !== "" && !hasClipInList && (
                <option value={currentClip}>
                  Missing ({currentClip.slice(0, 8)}…)
                </option>
              )}
              {audioClips.map((asset) => (
                <option key={asset.uuid} value={asset.uuid}>
                  {asset.relative_path}
                </option>
              ))}
            </select>
          </div>
          {sliderRow(
            "Gain",
            kind.gain,
            0,
            2,
            0.02,
            (gain) => onPatchKind({ ...kind, gain }),
            "gain",
          )}
          {sliderRow(
            "Pitch",
            kind.pitch,
            0.25,
            4,
            0.05,
            (pitch) => onPatchKind({ ...kind, pitch }),
            "pitch",
          )}
          <div className="agraph-field-row">
            <span className="agraph-field-label">Loop</span>
            <label style={{ display: "inline-flex", alignItems: "center", gap: 5 }}>
              <input
                type="checkbox"
                checked={kind.looping}
                onChange={(e) =>
                  onPatchKind({ ...kind, looping: e.target.checked })
                }
              />
              <span className="muted">{kind.looping ? "Looping" : "One-shot"}</span>
            </label>
          </div>
        </>
      );
      break;
    }

    case "parameter": {
      const hasParam = graph.parameters.some((p) => p.name === kind.name);
      content = (
        <div className="agraph-field-row">
          <span className="agraph-field-label">Param</span>
          <select
            className="agraph-field-select"
            value={kind.name}
            onChange={(e) => onPatchKind({ ...kind, name: e.target.value })}
          >
            {!hasParam && (
              <option value={kind.name}>
                {kind.name || "(select)"} (undeclared)
              </option>
            )}
            {graph.parameters.map((p) => (
              <option key={p.name} value={p.name}>
                {p.name} ({p.min}..{p.max})
              </option>
            ))}
          </select>
        </div>
      );
      break;
    }

    case "randomizer":
      content = (
        <>
          {numRow("Min", kind.min, (min) => onPatchKind({ ...kind, min }))}
          {numRow("Max", kind.max, (max) => onPatchKind({ ...kind, max }))}
          {numRow(
            "Seed",
            kind.seed,
            (seed) => onPatchKind({ ...kind, seed: Math.max(0, Math.trunc(seed)) }),
            undefined,
            true,
          )}
        </>
      );
      break;

    case "math":
      content = (
        <>
          <div className="agraph-field-row">
            <span className="agraph-field-label">Op</span>
            <select
              className="agraph-field-select"
              value={kind.op}
              onChange={(e) =>
                onPatchKind({ ...kind, op: e.target.value as AudioMathOp })
              }
            >
              {AUDIO_MATH_OPS.map((op) => (
                <option key={op.value} value={op.value}>
                  {op.label}
                </option>
              ))}
            </select>
          </div>
          {numRow("A", kind.a, (a) => onPatchKind({ ...kind, a }), "a")}
          {numRow("B", kind.b, (b) => onPatchKind({ ...kind, b }), "b")}
        </>
      );
      break;

    case "gain":
      content = sliderRow(
        "Gain",
        kind.gain,
        0,
        2,
        0.02,
        (gain) => onPatchKind({ ...kind, gain }),
        "gain",
      );
      break;

    case "mixer":
      content = (
        <>
          {sliderRow("Gain A", kind.gain_a, 0, 2, 0.02, (gain_a) =>
            onPatchKind({ ...kind, gain_a }),
          )}
          {sliderRow("Gain B", kind.gain_b, 0, 2, 0.02, (gain_b) =>
            onPatchKind({ ...kind, gain_b }),
          )}
        </>
      );
      break;

    case "low_pass":
    case "high_pass":
      content = (
        <>
          {sliderRow(
            "Cutoff",
            kind.cutoff_hz,
            20,
            20000,
            10,
            (cutoff_hz) => onPatchKind({ ...kind, cutoff_hz }),
            "cutoff",
          )}
          {sliderRow("Q", kind.q, 0.1, 12, 0.05, (q) =>
            onPatchKind({ ...kind, q }),
          )}
        </>
      );
      break;

    case "delay":
      content = (
        <>
          {sliderRow("Delay ms", kind.delay_ms, 1, 5000, 5, (delay_ms) =>
            onPatchKind({ ...kind, delay_ms }),
          )}
          {sliderRow("Feedback", kind.feedback, 0, 0.98, 0.01, (feedback) =>
            onPatchKind({ ...kind, feedback }),
          )}
          {sliderRow(
            "Mix",
            kind.mix,
            0,
            1,
            0.01,
            (mix) => onPatchKind({ ...kind, mix }),
            "mix",
          )}
        </>
      );
      break;

    case "reverb":
      content = (
        <>
          {sliderRow("Room", kind.room_size, 0, 1, 0.01, (room_size) =>
            onPatchKind({ ...kind, room_size }),
          )}
          {sliderRow("Damping", kind.damping, 0, 1, 0.01, (damping) =>
            onPatchKind({ ...kind, damping }),
          )}
          {sliderRow(
            "Mix",
            kind.mix,
            0,
            1,
            0.01,
            (mix) => onPatchKind({ ...kind, mix }),
            "mix",
          )}
        </>
      );
      break;

    case "output":
      content = (
        <div className="agraph-field-row">
          <span className="agraph-field-label">Bus</span>
          <select
            className="agraph-field-select"
            value={kind.bus}
            onChange={(e) =>
              onPatchKind({ ...kind, bus: e.target.value as AudioGraphBus })
            }
          >
            {AUDIO_GRAPH_BUSES.map((bus) => (
              <option key={bus} value={bus}>
                {bus.toUpperCase()}
              </option>
            ))}
          </select>
        </div>
      );
      break;
  }

  if (!content) return null;
  return <div className="agraph-inline-fields">{content}</div>;
}

export function AudioGraphEditor({
  active,
  occluded = false,
  brpClient,
  initialGraphPath,
  isNewGraph = false,
  pieActive = false,
  assets,
  onStateChange,
  onSaved,
  onClose,
}: AudioGraphEditorProps) {
  const [graphPath, setGraphPath] = useState(initialGraphPath);
  const [graph, setGraph] = useState<AudioGraphSpec>(() =>
    createStarterAudioGraph(),
  );
  const [previewParams, setPreviewParams] = useState<Record<string, number>>(() =>
    defaultPreviewParams(createStarterAudioGraph()),
  );
  const [durationSecs, setDurationSecs] = useState(0.5);
  const [autoPreviewOnParam, setAutoPreviewOnParam] = useState(true);
  const [graphRev, setGraphRev] = useState(0);
  const [loaded, setLoaded] = useState(isNewGraph);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [reloadSeq, setReloadSeq] = useState(0);
  const [existsOnDisk, setExistsOnDisk] = useState(!isNewGraph);
  const [dirty, setDirty] = useState(isNewGraph);
  const [busy, setBusy] = useState(false);
  const [validating, setValidating] = useState(false);
  const [previewing, setPreviewing] = useState(false);
  const [bannerError, setBannerError] = useState<string | null>(null);
  const [infoNote, setInfoNote] = useState<string | null>(
    isNewGraph ? "New audio DSP graph — click Save (Ctrl+S) to create it." : null,
  );

  const [errors, setErrors] = useState<AudioGraphError[]>([]);
  const [previewResult, setPreviewResult] =
    useState<AudioGraphPreviewResult | null>(null);

  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [showPreviewPane, setShowPreviewPane] = useState(true);
  const [paletteSearch, setPaletteSearch] = useState("");
  const [collapsedCats, setCollapsedCats] = useState<Set<AudioNodeCategory>>(
    () => new Set(),
  );

  const [newParamName, setNewParamName] = useState("");
  const [paramError, setParamError] = useState<string | null>(null);

  const [pan, setPan] = useState<Point>({ x: 24, y: 24 });
  const [zoom, setZoom] = useState(1);
  const [isPanning, setIsPanning] = useState(false);
  const [pendingWire, setPendingWire] = useState<PendingWire | null>(null);
  const [pinPositions, setPinPositions] = useState<Record<string, Point>>({});

  const canvasRef = useRef<HTMLDivElement | null>(null);
  const panRef = useRef(pan);
  panRef.current = pan;
  const zoomRef = useRef(zoom);
  zoomRef.current = zoom;
  const graphRef = useRef(graph);
  graphRef.current = graph;
  const previewParamsRef = useRef(previewParams);
  previewParamsRef.current = previewParams;
  const durationRef = useRef(durationSecs);
  durationRef.current = durationSecs;
  const spaceHeldRef = useRef(false);
  const spawnOffsetRef = useRef(0);
  const validateSeqRef = useRef(0);
  const previewSeqRef = useRef(0);
  const initializedPathRef = useRef<string | null>(null);
  const paramPreviewTimerRef = useRef<number | null>(null);
  const mountedRef = useRef(true);
  const onStateChangeRef = useRef(onStateChange);
  onStateChangeRef.current = onStateChange;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (paramPreviewTimerRef.current !== null) {
        window.clearTimeout(paramPreviewTimerRef.current);
      }
    };
  }, []);

  const audioClips = useMemo(
    () =>
      assets.filter(
        (a) => a.kind === "audio" && !isAudioGraphPath(a.relative_path),
      ),
    [assets],
  );

  const mutateGraph = useCallback(
    (updater: (prev: AudioGraphSpec) => AudioGraphSpec) => {
      setGraph((prev) => updater(prev));
      setDirty(true);
      setGraphRev((r) => r + 1);
    },
    [],
  );

  const runValidate = useCallback(
    async (targetGraph: AudioGraphSpec) => {
      const localErrors = validateAudioGraph(targetGraph);
      if (!brpClient) {
        setErrors(localErrors);
        return;
      }
      const seq = ++validateSeqRef.current;
      setValidating(true);
      try {
        const res = await brpClient.audioGraphValidate({ graph: targetGraph });
        if (!mountedRef.current || validateSeqRef.current !== seq) return;
        setErrors(res.errors ?? []);
        setBannerError(null);
      } catch (err) {
        if (!mountedRef.current || validateSeqRef.current !== seq) return;
        setErrors(localErrors);
        setBannerError(`Validation failed: ${errorMessage(err)}`);
      } finally {
        if (mountedRef.current && validateSeqRef.current === seq) {
          setValidating(false);
        }
      }
    },
    [brpClient],
  );

  const runPreview = useCallback(
    async (
      targetGraph: AudioGraphSpec = graphRef.current,
      paramsOverride: Record<string, number> = previewParamsRef.current,
      durationOverride: number = durationRef.current,
    ) => {
      if (!brpClient) {
        const localErrors = validateAudioGraph(targetGraph);
        setErrors(localErrors);
        setBannerError("Engine host is disconnected — cannot synthesize DSP preview.");
        return;
      }
      const seq = ++previewSeqRef.current;
      setPreviewing(true);
      try {
        const res = await brpClient.audioGraphPreview({
          graph: targetGraph,
          parameters: paramsOverride,
          duration_secs: durationOverride,
        });
        if (!mountedRef.current || previewSeqRef.current !== seq) return;
        setPreviewResult(res);
        setErrors(res.errors ?? []);
        setBannerError(null);
      } catch (err) {
        if (!mountedRef.current || previewSeqRef.current !== seq) return;
        setBannerError(`Preview failed: ${errorMessage(err)}`);
      } finally {
        if (mountedRef.current && previewSeqRef.current === seq) {
          setPreviewing(false);
        }
      }
    },
    [brpClient],
  );

  // Initial load from disk (or starter graph for new graphs).
  // Once initialized for this path, do not reset edited/saved graphs on host reconnect.
  useEffect(() => {
    let live = true;
    async function init() {
      if (initializedPathRef.current === initialGraphPath) {
        if (brpClient) {
          void runValidate(graphRef.current);
        }
        return;
      }

      if (isNewGraph) {
        initializedPathRef.current = initialGraphPath;
        const starter = createStarterAudioGraph();
        const defaults = defaultPreviewParams(starter);
        setGraph(starter);
        setPreviewParams(defaults);
        setLoadError(null);
        setLoaded(true);
        if (brpClient) {
          await runValidate(starter);
        } else {
          setErrors(validateAudioGraph(starter));
        }
        return;
      }

      if (!brpClient) {
        const msg =
          "Engine host is disconnected — reconnect to load this audio graph.";
        setLoaded(false);
        setLoadError(msg);
        setBannerError(msg);
        return;
      }

      setLoaded(false);
      setBusy(true);
      setLoadError(null);
      setBannerError(null);
      try {
        const res = await brpClient.audioGraphLoad({ path: initialGraphPath });
        if (!live || !mountedRef.current) return;
        initializedPathRef.current = initialGraphPath;
        const resolvedGraph =
          !res.exists && res.graph.nodes.length === 0
            ? createStarterAudioGraph()
            : res.graph;
        const nextParams = defaultPreviewParams(resolvedGraph);
        setGraphPath(res.path || initialGraphPath);
        setExistsOnDisk(res.exists);
        setGraph(resolvedGraph);
        setPreviewParams(nextParams);
        setErrors(res.exists ? (res.errors ?? []) : validateAudioGraph(resolvedGraph));
        setDirty(!res.exists);
        setInfoNote(
          res.exists
            ? null
            : "No .agraph.ron file existed at this path yet. Loaded starter synth graph — click Save (Ctrl+S) to write it.",
        );
        setLoadError(null);
        setLoaded(true);
      } catch (err) {
        if (!live || !mountedRef.current) return;
        const msg = `Failed to load audio graph: ${errorMessage(err)}`;
        setLoadError(msg);
        setBannerError(msg);
      } finally {
        if (live && mountedRef.current) {
          setBusy(false);
        }
      }
    }
    void init();
    return () => {
      live = false;
    };
  }, [brpClient, initialGraphPath, isNewGraph, reloadSeq, runValidate]);

  // Debounced live validation on graph edits
  useEffect(() => {
    if (!loaded || graphRev === 0) return;
    const timer = window.setTimeout(() => {
      void runValidate(graphRef.current);
    }, 320);
    return () => window.clearTimeout(timer);
  }, [graphRev, loaded, runValidate]);

  const handleSave = useCallback(async () => {
    if (!brpClient || busy || !loaded) return;
    setBusy(true);
    setBannerError(null);
    try {
      const res = await brpClient.audioGraphSave({
        path: graphPath,
        graph: graphRef.current,
      });
      if (!mountedRef.current) return;
      setErrors(res.errors ?? []);
      if (res.saved) {
        setGraphPath(res.path || graphPath);
        setExistsOnDisk(true);
        setDirty(false);
        setInfoNote(null);
        await onSaved?.(res);
      } else {
        setBannerError(
          "Save blocked due to validation errors. Fix highlighted nodes and try again.",
        );
      }
    } catch (err) {
      if (mountedRef.current) {
        setBannerError(`Save failed: ${errorMessage(err)}`);
      }
    } finally {
      if (mountedRef.current) {
        setBusy(false);
      }
    }
  }, [brpClient, busy, graphPath, loaded, onSaved]);

  const handleSaveRef = useRef(handleSave);
  handleSaveRef.current = handleSave;

  const errorCount = errors.length;

  useEffect(() => {
    onStateChangeRef.current?.({ dirty, errorCount, graphPath });
  }, [dirty, errorCount, graphPath]);

  const errorsByNode = useMemo(() => {
    const map = new Map<string, AudioGraphError[]>();
    for (const err of errors) {
      if (!err.node_id) continue;
      const list = map.get(err.node_id) ?? [];
      list.push(err);
      map.set(err.node_id, list);
    }
    return map;
  }, [errors]);

  const focusNode = useCallback((nodeId: string) => {
    setSelectedNodeId(nodeId);
    const node = graphRef.current.nodes.find((n) => n.id === nodeId);
    const canvas = canvasRef.current;
    if (!node || !canvas) return;
    const rect = canvas.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;
    const z = zoomRef.current;
    setPan({
      x: Math.round(rect.width / 2 - (node.x + 124) * z),
      y: Math.round(rect.height / 2 - (node.y + 60) * z),
    });
  }, []);

  // Keyboard shortcuts respecting occluded modal/dialog state
  useEffect(() => {
    if (!active || occluded) return;

    const isTextTarget = (target: EventTarget | null): boolean => {
      const el = target as HTMLElement | null;
      const tag = el?.tagName;
      return (
        tag === "INPUT" ||
        tag === "TEXTAREA" ||
        tag === "SELECT" ||
        el?.isContentEditable === true
      );
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.code === "KeyS") {
        e.preventDefault();
        e.stopPropagation();
        if (!e.repeat) {
          void handleSaveRef.current();
        }
        return;
      }

      if (e.key === "Escape") {
        if (pendingWire) {
          e.preventDefault();
          e.stopPropagation();
          setPendingWire(null);
        }
        return;
      }

      if (isTextTarget(e.target)) {
        return;
      }

      if (e.code === "Space") {
        spaceHeldRef.current = true;
        return;
      }

      if ((e.key === "Delete" || e.key === "Backspace") && selectedNodeId) {
        e.preventDefault();
        e.stopPropagation();
        const idToRemove = selectedNodeId;
        mutateGraph((prev) => removeAudioNode(prev, idToRemove));
        setSelectedNodeId(null);
      }
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if (e.code === "Space") {
        spaceHeldRef.current = false;
      }
    };

    window.addEventListener("keydown", onKeyDown, { capture: true });
    window.addEventListener("keyup", onKeyUp);
    return () => {
      window.removeEventListener("keydown", onKeyDown, { capture: true });
      window.removeEventListener("keyup", onKeyUp);
      spaceHeldRef.current = false;
    };
  }, [active, occluded, pendingWire, selectedNodeId, mutateGraph]);

  // Measure pin centers in world space for SVG wires
  const measurePins = useCallback(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const canvasRect = canvas.getBoundingClientRect();
    if (canvasRect.width <= 0 || canvasRect.height <= 0) return;
    const curPan = panRef.current;
    const curZoom = zoomRef.current;
    const next: Record<string, Point> = {};
    const pins = canvas.querySelectorAll<HTMLElement>("[data-pin-key]");
    for (const el of pins) {
      const key = el.dataset.pinKey;
      if (!key) continue;
      const r = el.getBoundingClientRect();
      next[key] = {
        x: (r.left + r.width / 2 - canvasRect.left - curPan.x) / curZoom,
        y: (r.top + r.height / 2 - canvasRect.top - curPan.y) / curZoom,
      };
    }
    setPinPositions(next);
  }, []);

  useLayoutEffect(() => {
    if (!active || !loaded) return;
    measurePins();
    const canvas = canvasRef.current;
    if (!canvas) return;
    const observer = new ResizeObserver(() => measurePins());
    observer.observe(canvas);
    return () => observer.disconnect();
  }, [active, loaded, graph, showPreviewPane, measurePins]);

  const clientToWorld = useCallback((clientX: number, clientY: number): Point => {
    const canvas = canvasRef.current;
    if (!canvas) return { x: 0, y: 0 };
    const rect = canvas.getBoundingClientRect();
    return {
      x: (clientX - rect.left - panRef.current.x) / zoomRef.current,
      y: (clientY - rect.top - panRef.current.y) / zoomRef.current,
    };
  }, []);

  const handleSpawnNode = useCallback(
    (
      type: AudioGraphNodeType,
      customizer?: (kind: AudioGraphNodeKind) => AudioGraphNodeKind,
    ) => {
      const canvas = canvasRef.current;
      const rect = canvas?.getBoundingClientRect();
      const offset = (spawnOffsetRef.current++ % 6) * 24;
      const centerWorldX = rect
        ? (rect.width * 0.45 - panRef.current.x) / zoomRef.current - 120 + offset
        : 140 + offset;
      const centerWorldY = rect
        ? (rect.height * 0.4 - panRef.current.y) / zoomRef.current - 40 + offset
        : 120 + offset;

      let createdId = "";
      mutateGraph((prev) => {
        const res = addAudioNode(prev, type, centerWorldX, centerWorldY);
        createdId = res.node.id;
        if (customizer) {
          return updateAudioNode(res.graph, res.node.id, (n) => ({
            ...n,
            kind: customizer(n.kind),
          }));
        }
        return res.graph;
      });
      if (createdId) {
        setSelectedNodeId(createdId);
      }
    },
    [mutateGraph],
  );

  // Canvas panning (middle-drag, Space+drag, or empty background left-drag)
  const handleCanvasPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    const target = e.target as HTMLElement;
    const isBackground =
      target === canvasRef.current ||
      target.classList.contains("agraph-world") ||
      target.classList.contains("agraph-wires-svg");

    if (e.button === 1 || (e.button === 0 && (isBackground || spaceHeldRef.current))) {
      e.preventDefault();
      const startX = e.clientX;
      const startY = e.clientY;
      const originPan = { ...panRef.current };
      let moved = false;
      setIsPanning(true);

      const onMove = (ev: PointerEvent) => {
        const dx = ev.clientX - startX;
        const dy = ev.clientY - startY;
        if (Math.hypot(dx, dy) > 3) {
          moved = true;
        }
        setPan({ x: Math.round(originPan.x + dx), y: Math.round(originPan.y + dy) });
      };
      const onUp = () => {
        setIsPanning(false);
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        if (!moved && isBackground && e.button === 0) {
          setSelectedNodeId(null);
          setPendingWire(null);
        }
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
    }
  };

  const handleCanvasPointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (pendingWire && !pendingWire.dragging) {
      const pt = clientToWorld(e.clientX, e.clientY);
      setPendingWire((prev) =>
        prev ? { ...prev, cursorX: pt.x, cursorY: pt.y } : null,
      );
    }
  };

  // Dragging a node by its header
  const handleNodeHeaderPointerDown = (
    e: ReactPointerEvent<HTMLElement>,
    node: AudioGraphNode,
  ) => {
    if (e.button !== 0 || spaceHeldRef.current) return;
    e.stopPropagation();
    setSelectedNodeId(node.id);
    const startClientX = e.clientX;
    const startClientY = e.clientY;
    const originX = node.x;
    const originY = node.y;
    let moved = false;

    const onMove = (ev: PointerEvent) => {
      const dx = (ev.clientX - startClientX) / zoomRef.current;
      const dy = (ev.clientY - startClientY) / zoomRef.current;
      if (Math.hypot(dx, dy) > 2) {
        moved = true;
      }
      if (!moved) return;
      setGraph((prev) =>
        updateAudioNodePosition(prev, node.id, originX + dx, originY + dy),
      );
    };

    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      if (moved) {
        setDirty(true);
      }
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  const commitConnection = useCallback(
    (
      a: { nodeId: string; pinName: string; direction: "input" | "output" },
      b: { nodeId: string; pinName: string; direction: "input" | "output" },
    ) => {
      if (a.direction === b.direction) {
        setBannerError("Connect an output pin to an input pin.");
        return;
      }
      const from = a.direction === "output" ? a : b;
      const to = a.direction === "input" ? a : b;
      const res = addAudioEdge(
        graphRef.current,
        from.nodeId,
        from.pinName,
        to.nodeId,
        to.pinName,
      );
      if (res.error) {
        setBannerError(res.error);
        return;
      }
      setBannerError(null);
      setGraph(res.graph);
      setDirty(true);
      setGraphRev((r) => r + 1);
    },
    [],
  );

  const handlePinPointerDown = (
    e: ReactPointerEvent<HTMLButtonElement>,
    nodeId: string,
    pinName: string,
    direction: "input" | "output",
    kind: AudioPinKind,
  ) => {
    if (e.button !== 0 || spaceHeldRef.current) return;
    e.stopPropagation();
    e.preventDefault();

    if (pendingWire && !pendingWire.dragging) {
      if (
        pendingWire.nodeId === nodeId &&
        pendingWire.pinName === pinName &&
        pendingWire.direction === direction
      ) {
        setPendingWire(null);
        return;
      }
      if (pendingWire.direction !== direction) {
        commitConnection(pendingWire, { nodeId, pinName, direction });
        setPendingWire(null);
        return;
      }
    }

    const pinKey = `${nodeId}:${direction}:${pinName}`;
    const anchor = pinPositions[pinKey] ?? clientToWorld(e.clientX, e.clientY);
    const startClientX = e.clientX;
    const startClientY = e.clientY;
    let dragged = false;

    setPendingWire({
      nodeId,
      pinName,
      direction,
      kind,
      startX: anchor.x,
      startY: anchor.y,
      cursorX: anchor.x,
      cursorY: anchor.y,
      dragging: true,
      moved: false,
    });

    const onMove = (ev: PointerEvent) => {
      if (Math.hypot(ev.clientX - startClientX, ev.clientY - startClientY) > 4) {
        dragged = true;
      }
      const pt = clientToWorld(ev.clientX, ev.clientY);
      setPendingWire((prev) =>
        prev
          ? { ...prev, cursorX: pt.x, cursorY: pt.y, moved: dragged }
          : null,
      );
    };

    const onUp = (ev: PointerEvent) => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);

      if (dragged) {
        const hit = document
          .elementFromPoint(ev.clientX, ev.clientY)
          ?.closest<HTMLElement>("[data-pin-key]");
        const hitNodeId = hit?.dataset.nodeId;
        const hitDir = hit?.dataset.pinDir;
        const hitPinName = hit?.dataset.pinName;
        if (
          hitNodeId &&
          (hitDir === "input" || hitDir === "output") &&
          hitPinName &&
          hitDir !== direction
        ) {
          commitConnection(
            { nodeId, pinName, direction },
            { nodeId: hitNodeId, pinName: hitPinName, direction: hitDir },
          );
        }
        setPendingWire(null);
        return;
      }

      if (
        direction === "input" &&
        isAudioInputPinConnected(graphRef.current, nodeId, pinName)
      ) {
        mutateGraph((prev) => disconnectAudioInputPin(prev, nodeId, pinName));
        setPendingWire(null);
        return;
      }

      setPendingWire((prev) => (prev ? { ...prev, dragging: false } : null));
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  const handleAddParam = () => {
    const trimmed = newParamName.trim();
    if (!isValidAudioParamName(trimmed)) {
      setParamError("Use letters, digits, '_' starting with a letter or '_'.");
      return;
    }
    if (graph.parameters.some((p) => p.name === trimmed)) {
      setParamError(`Parameter '${trimmed}' already exists.`);
      return;
    }
    setParamError(null);
    mutateGraph((prev) =>
      addAudioParam(prev, {
        name: trimmed,
        default_value: 0.5,
        min: 0,
        max: 1,
      }),
    );
    setPreviewParams((prev) => ({ ...prev, [trimmed]: 0.5 }));
    setNewParamName("");
  };

  const handleLiveParamSlide = (name: string, value: number) => {
    const nextParams = { ...previewParamsRef.current, [name]: value };
    setPreviewParams(nextParams);
    if (brpClient && pieActive) {
      void brpClient.audioGraphSetParam({ name, value }).catch(() => {});
    }
    if (brpClient && autoPreviewOnParam) {
      if (paramPreviewTimerRef.current !== null) {
        window.clearTimeout(paramPreviewTimerRef.current);
      }
      paramPreviewTimerRef.current = window.setTimeout(() => {
        paramPreviewTimerRef.current = null;
        void runPreview(graphRef.current, nextParams, durationRef.current);
      }, 180);
    }
  };

  const filteredCategories = useMemo(() => {
    const q = paletteSearch.trim().toLowerCase();
    return AUDIO_NODE_CATEGORIES.map((category) => {
      const specs = AUDIO_NODE_SPEC_LIST.filter((spec) => {
        if (spec.category !== category) return false;
        if (!q) return true;
        return (
          spec.label.toLowerCase().includes(q) ||
          spec.type.toLowerCase().includes(q) ||
          spec.category.toLowerCase().includes(q) ||
          spec.description.toLowerCase().includes(q)
        );
      });
      return { category, specs };
    }).filter((group) => group.specs.length > 0);
  }, [paletteSearch]);

  const statusBadge = !loaded
    ? busy
      ? { cls: "starting", label: "Loading…" }
      : { cls: "crashed", label: "Load Error" }
    : busy
      ? { cls: "starting", label: "Saving…" }
      : errorCount > 0
        ? { cls: "crashed", label: `${errorCount} error${errorCount === 1 ? "" : "s"}` }
        : dirty
          ? { cls: "starting", label: "Modified" }
          : existsOnDisk
            ? { cls: "running", label: "Saved" }
            : { cls: "starting", label: "Unsaved" };

  return (
    <div className={`agraph-root ${active ? "" : "agraph-hidden"}`}>
      {/* Top Bar */}
      <div className="agraph-topbar">
        <div className="agraph-topbar-left">
          <span className="agraph-brand">
            <AudioWaveform size={14} />
            Audio DSP Graph
          </span>
          <span className="agraph-path" title={graphPath}>
            {graphPath}
            {dirty && <span className="agraph-dirty-dot"> *</span>}
          </span>
          <span className={`badge ${statusBadge.cls}`}>{statusBadge.label}</span>
          {validating && (
            <span className="muted" style={{ fontSize: 11 }}>
              Validating…
            </span>
          )}
        </div>

        <div className="agraph-topbar-right">
          <button
            type="button"
            disabled={!loaded || busy || validating}
            title="Validate audio DSP graph topology and parameters"
            onClick={() => void runValidate(graph)}
          >
            <Check size={13} />
            Validate
          </button>
          <button
            type="button"
            disabled={!loaded || busy || previewing || !brpClient}
            title="Synthesize and meter DSP preview using live gameplay parameter sliders"
            onClick={() => void runPreview()}
          >
            <Play size={12} />
            {previewing ? "Rendering…" : "Preview"}
          </button>
          <button
            type="button"
            className="primary"
            disabled={!loaded || busy || !brpClient}
            title="Save .agraph.ron graph to project assets (Ctrl+S)"
            onClick={() => void handleSave()}
          >
            <Save size={13} />
            Save
          </button>
          <button
            type="button"
            disabled={!loaded || busy}
            title="Auto-arrange DSP nodes left-to-right"
            onClick={() => {
              mutateGraph((prev) => autoLayoutAudioGraph(prev));
              setPan({ x: 24, y: 24 });
              setZoom(1);
            }}
          >
            <LayoutGrid size={12} />
            Auto-Layout
          </button>
          <button
            type="button"
            title="Reset canvas pan and zoom"
            onClick={() => {
              setPan({ x: 24, y: 24 });
              setZoom(1);
            }}
          >
            <RotateCcw size={12} />
            Reset View
          </button>
          <button
            type="button"
            className={showPreviewPane ? "active-toggle" : ""}
            title="Toggle DSP Preview & Meter panel"
            onClick={() => setShowPreviewPane((v) => !v)}
          >
            <Activity size={13} />
            Meters
          </button>
          <button
            type="button"
            className="ghost-btn"
            title="Close Audio Graph tab"
            onClick={onClose}
          >
            <X size={14} />
            Close
          </button>
        </div>
      </div>

      {bannerError && (
        <div className="agraph-banner error" role="alert">
          <span>{bannerError}</span>
          <button
            type="button"
            className="ghost-btn"
            onClick={() => setBannerError(null)}
          >
            Dismiss
          </button>
        </div>
      )}

      {infoNote && !bannerError && (
        <div className="agraph-banner info" role="status">
          <span>{infoNote}</span>
          <button
            type="button"
            className="ghost-btn"
            onClick={() => setInfoNote(null)}
          >
            Dismiss
          </button>
        </div>
      )}

      {!loaded ? (
        <div className="agraph-loading">
          {busy ? (
            <span>Loading audio DSP graph…</span>
          ) : (
            <div className="agraph-load-error-card" role="alert">
              <AlertCircle size={20} className="agraph-load-error-icon" />
              <strong>Could not load audio graph</strong>
              <p className="muted">
                {loadError ?? "Audio graph unavailable."}
              </p>
              <button
                type="button"
                className="primary"
                disabled={!brpClient || busy}
                onClick={() => setReloadSeq((n) => n + 1)}
              >
                <RotateCcw size={12} />
                Retry
              </button>
            </div>
          )}
        </div>
      ) : (
        <div className="agraph-body">
          {/* Left Sidebar: Gameplay Parameters + Add Node Palette */}
          <aside className="agraph-sidebar">
            <section className="agraph-side-section">
              <div className="agraph-side-header">
                <span>Gameplay Parameters ({graph.parameters.length})</span>
              </div>
              <div className="agraph-params-body">
                {graph.parameters.length === 0 ? (
                  <div className="muted" style={{ fontSize: 11 }}>
                    No gameplay parameters yet. Add one below to modulate DSP nodes in real time.
                  </div>
                ) : (
                  graph.parameters.map((param) => {
                    const liveVal =
                      previewParams[param.name] ?? param.default_value;
                    const rangeSpan = Math.max(0.0001, param.max - param.min);
                    const sliderStep =
                      rangeSpan >= 100 ? 1 : rangeSpan >= 10 ? 0.1 : 0.01;
                    return (
                      <div key={param.name} className="agraph-param-card">
                        <div className="agraph-param-top">
                          <input
                            type="text"
                            className="text-input agraph-param-name"
                            aria-label={`Parameter name ${param.name}`}
                            defaultValue={param.name}
                            onBlur={(e) => {
                              const nextName = e.target.value.trim();
                              if (
                                nextName &&
                                nextName !== param.name &&
                                isValidAudioParamName(nextName) &&
                                !graph.parameters.some((p) => p.name === nextName)
                              ) {
                                mutateGraph((prev) =>
                                  updateAudioParam(prev, param.name, {
                                    ...param,
                                    name: nextName,
                                  }),
                                );
                                setPreviewParams((prev) => {
                                  const copy = { ...prev };
                                  const prevVal = copy[param.name] ?? param.default_value;
                                  delete copy[param.name];
                                  copy[nextName] = prevVal;
                                  return copy;
                                });
                              } else {
                                e.target.value = param.name;
                              }
                            }}
                          />
                          <button
                            type="button"
                            style={{ padding: "2px 5px", fontSize: 10 }}
                            title={`Spawn Parameter node for '${param.name}'`}
                            onClick={() =>
                              handleSpawnNode("parameter", () => ({
                                type: "parameter",
                                name: param.name,
                              }))
                            }
                          >
                            +Node
                          </button>
                          <button
                            type="button"
                            className="ghost-btn icon-mini"
                            title={`Delete parameter ${param.name}`}
                            onClick={() => {
                              mutateGraph((prev) =>
                                removeAudioParam(prev, param.name),
                              );
                              setPreviewParams((prev) => {
                                const copy = { ...prev };
                                delete copy[param.name];
                                return copy;
                              });
                            }}
                          >
                            <Trash2 size={11} />
                          </button>
                        </div>

                        <div className="agraph-param-slider-row">
                          <input
                            type="range"
                            className="agraph-param-slider"
                            aria-label={`Live test slider for ${param.name}`}
                            min={param.min}
                            max={Math.max(param.min, param.max)}
                            step={sliderStep}
                            value={Math.max(
                              param.min,
                              Math.min(Math.max(param.min, param.max), liveVal),
                            )}
                            onChange={(e) =>
                              handleLiveParamSlide(
                                param.name,
                                e.currentTarget.valueAsNumber,
                              )
                            }
                          />
                          <span className="agraph-param-live-val">
                            {Number.isFinite(liveVal)
                              ? Math.round(liveVal * 100) / 100
                              : 0}
                          </span>
                        </div>

                        <div className="agraph-param-bounds">
                          <label className="agraph-param-bound">
                            <span>Min</span>
                            <input
                              type="number"
                              step="any"
                              value={param.min}
                              onChange={(e) =>
                                mutateGraph((prev) =>
                                  updateAudioParam(prev, param.name, {
                                    ...param,
                                    min: parseNum(e.target.value, param.min),
                                  }),
                                )
                              }
                            />
                          </label>
                          <label className="agraph-param-bound">
                            <span>Default</span>
                            <input
                              type="number"
                              step="any"
                              value={param.default_value}
                              onChange={(e) => {
                                const defVal = parseNum(
                                  e.target.value,
                                  param.default_value,
                                );
                                mutateGraph((prev) =>
                                  updateAudioParam(prev, param.name, {
                                    ...param,
                                    default_value: defVal,
                                  }),
                                );
                                setPreviewParams((prev) => ({
                                  ...prev,
                                  [param.name]: defVal,
                                }));
                              }}
                            />
                          </label>
                          <label className="agraph-param-bound">
                            <span>Max</span>
                            <input
                              type="number"
                              step="any"
                              value={param.max}
                              onChange={(e) =>
                                mutateGraph((prev) =>
                                  updateAudioParam(prev, param.name, {
                                    ...param,
                                    max: parseNum(e.target.value, param.max),
                                  }),
                                )
                              }
                            />
                          </label>
                        </div>
                      </div>
                    );
                  })
                )}
              </div>

              <form
                className="agraph-param-add"
                onSubmit={(e) => {
                  e.preventDefault();
                  handleAddParam();
                }}
              >
                <input
                  type="text"
                  className="text-input"
                  placeholder="New param (e.g. rpm)..."
                  aria-label="New gameplay parameter name"
                  value={newParamName}
                  onChange={(e) => {
                    setNewParamName(e.target.value);
                    if (paramError) setParamError(null);
                  }}
                />
                <button
                  type="submit"
                  className="primary"
                  disabled={!newParamName.trim()}
                >
                  <Plus size={11} />
                </button>
              </form>
              {paramError && (
                <div
                  className="script-prop-error"
                  style={{ padding: "3px 8px" }}
                  role="alert"
                >
                  {paramError}
                </div>
              )}
            </section>

            <section className="agraph-side-section agraph-palette-section">
              <div className="agraph-side-header">
                <span>Add DSP Node</span>
                <span className="muted">{AUDIO_NODE_SPEC_LIST.length}</span>
              </div>
              <div className="agraph-palette-search">
                <Search size={12} />
                <input
                  type="text"
                  className="text-input"
                  placeholder="Search DSP nodes..."
                  value={paletteSearch}
                  onChange={(e) => setPaletteSearch(e.target.value)}
                />
              </div>
              <div className="agraph-palette-list">
                {filteredCategories.map(({ category, specs }) => {
                  const collapsed =
                    !paletteSearch.trim() && collapsedCats.has(category);
                  return (
                    <div key={category} className="agraph-palette-group">
                      <button
                        type="button"
                        className="agraph-palette-cat"
                        onClick={() =>
                          setCollapsedCats((prev) => {
                            const next = new Set(prev);
                            if (next.has(category)) next.delete(category);
                            else next.add(category);
                            return next;
                          })
                        }
                      >
                        <span
                          style={{
                            display: "inline-flex",
                            alignItems: "center",
                            gap: 4,
                          }}
                        >
                          {collapsed ? (
                            <ChevronRight size={12} />
                          ) : (
                            <ChevronDown size={12} />
                          )}
                          {category}
                        </span>
                        <span>{specs.length}</span>
                      </button>
                      {!collapsed && (
                        <div className="agraph-palette-items">
                          {specs.map((spec) => (
                            <button
                              key={spec.type}
                              type="button"
                              className="agraph-palette-btn"
                              title={spec.description}
                              onClick={() => handleSpawnNode(spec.type)}
                            >
                              <span
                                className="agraph-cat-dot"
                                style={{ background: spec.headerColor }}
                              />
                              <span className="truncate">{spec.label}</span>
                            </button>
                          ))}
                        </div>
                      )}
                    </div>
                  );
                })}
                {filteredCategories.length === 0 && (
                  <div className="muted" style={{ fontSize: 11, padding: 6 }}>
                    No DSP nodes match “{paletteSearch}”.
                  </div>
                )}
              </div>
            </section>
          </aside>

          {/* Center Interactive DSP Canvas */}
          <div className="agraph-center">
            <div
              ref={canvasRef}
              className={`agraph-canvas ${isPanning ? "panning" : ""} ${
                pendingWire ? "wiring" : ""
              }`}
              style={{
                backgroundSize: `${24 * zoom}px ${24 * zoom}px, ${120 * zoom}px ${120 * zoom}px`,
                backgroundPosition: `${pan.x}px ${pan.y}px, ${pan.x}px ${pan.y}px`,
              }}
              onPointerDown={handleCanvasPointerDown}
              onPointerMove={handleCanvasPointerMove}
              onWheel={(e) => {
                if (!e.ctrlKey && !e.metaKey) return;
                e.preventDefault();
                const factor = e.deltaY < 0 ? 1.08 : 0.92;
                setZoom((z) =>
                  Math.max(0.45, Math.min(1.6, Number((z * factor).toFixed(3)))),
                );
              }}
            >
              {pendingWire && (
                <div className="agraph-wiring-hint">
                  <span>
                    Wiring <strong>{pendingWire.kind}</strong> from{" "}
                    <strong>
                      {pendingWire.nodeId}.{pendingWire.pinName}
                    </strong>{" "}
                    — click a matching{" "}
                    {pendingWire.direction === "output" ? "input" : "output"} pin (Esc to cancel)
                  </span>
                </div>
              )}

              <div className="agraph-canvas-hud">
                <span className="agraph-legend-chip">
                  <i
                    className="agraph-legend-dot"
                    style={{ background: AUDIO_PIN_COLORS.audio }}
                  />
                  Audio
                </span>
                <span className="agraph-legend-chip">
                  <i
                    className="agraph-legend-dot"
                    style={{ background: AUDIO_PIN_COLORS.control }}
                  />
                  Control
                </span>
                <span>·</span>
                <span>{graph.nodes.length} nodes</span>
                <span>·</span>
                <span>{graph.edges.length} wires</span>
                <span>·</span>
                <span>{Math.round(zoom * 100)}%</span>
              </div>

              <div
                className="agraph-world"
                style={{
                  transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})`,
                }}
              >
                {/* SVG Cubic Bezier Wires */}
                <svg className="agraph-wires-svg" aria-hidden="true">
                  {graph.edges.map((edge) => {
                    const p1 =
                      pinPositions[`${edge.from_node}:output:${edge.from_pin}`];
                    const p2 =
                      pinPositions[`${edge.to_node}:input:${edge.to_pin}`];
                    if (!p1 || !p2) return null;
                    const fromNode = graph.nodes.find(
                      (n) => n.id === edge.from_node,
                    );
                    const fromPin = fromNode
                      ? getAudioNodeSpec(fromNode.kind.type).outputs.find(
                          (p) => p.name === edge.from_pin,
                        )
                      : undefined;
                    const pinKind: AudioPinKind = fromPin?.kind ?? "audio";
                    const stroke = AUDIO_PIN_COLORS[pinKind];
                    const d = bezierPath(p1.x, p1.y, p2.x, p2.y);

                    return (
                      <g
                        key={edge.id}
                        className="agraph-wire-group"
                        onPointerDown={(e) => {
                          if (e.button === 1 || spaceHeldRef.current) return;
                          e.stopPropagation();
                          if (e.button === 0) {
                            mutateGraph((prev) => removeAudioEdge(prev, edge.id));
                          }
                        }}
                      >
                        <path className="agraph-wire-hit" d={d}>
                          <title>
                            {edge.from_node}.{edge.from_pin} → {edge.to_node}.
                            {edge.to_pin} ({pinKind} — click to disconnect)
                          </title>
                        </path>
                        <path
                          className="agraph-wire-visible"
                          d={d}
                          stroke={stroke}
                          strokeWidth={pinKind === "audio" ? 2.6 : 2.0}
                        />
                      </g>
                    );
                  })}

                  {pendingWire && (
                    <path
                      className="agraph-wire-draft"
                      d={
                        pendingWire.direction === "output"
                          ? bezierPath(
                              pendingWire.startX,
                              pendingWire.startY,
                              pendingWire.cursorX,
                              pendingWire.cursorY,
                            )
                          : bezierPath(
                              pendingWire.cursorX,
                              pendingWire.cursorY,
                              pendingWire.startX,
                              pendingWire.startY,
                            )
                      }
                      stroke={AUDIO_PIN_COLORS[pendingWire.kind]}
                      strokeWidth={pendingWire.kind === "audio" ? 2.6 : 2.0}
                    />
                  )}
                </svg>

                {/* DSP Graph Nodes */}
                {graph.nodes.map((node) => {
                  const spec = getAudioNodeSpec(node.kind.type);
                  const nodeErrs = errorsByNode.get(node.id) ?? [];
                  const hasErr = nodeErrs.length > 0;
                  const isSelected = selectedNodeId === node.id;

                  return (
                    <section
                      key={node.id}
                      className={`agraph-node ${isSelected ? "selected" : ""} ${
                        hasErr ? "has-error" : ""
                      }`}
                      style={{ left: node.x, top: node.y }}
                      onPointerDown={(e) => {
                        if (e.button === 1 || spaceHeldRef.current) return;
                        e.stopPropagation();
                        setSelectedNodeId(node.id);
                      }}
                    >
                      <header
                        className="agraph-node-header"
                        style={{ background: spec.headerColor }}
                        title={
                          hasErr
                            ? nodeErrs.map((d) => d.message).join("\n")
                            : spec.description
                        }
                        onPointerDown={(e) => handleNodeHeaderPointerDown(e, node)}
                      >
                        <span className="agraph-node-title">
                          <span className="truncate">{spec.label}</span>
                          <span className="agraph-node-id">#{node.id}</span>
                        </span>
                        <span className="agraph-node-header-right">
                          {hasErr && (
                            <span
                              className="agraph-node-err-badge"
                              title={nodeErrs.map((d) => d.message).join("\n")}
                            >
                              ! {nodeErrs.length}
                            </span>
                          )}
                          <button
                            type="button"
                            className="agraph-node-del"
                            aria-label={`Delete node ${node.id}`}
                            title="Delete node"
                            onPointerDown={(e) => {
                              if (e.button === 1 || spaceHeldRef.current) return;
                              e.stopPropagation();
                            }}
                            onClick={() => {
                              mutateGraph((prev) => removeAudioNode(prev, node.id));
                              if (selectedNodeId === node.id) {
                                setSelectedNodeId(null);
                              }
                            }}
                          >
                            ×
                          </button>
                        </span>
                      </header>

                      <div className="agraph-node-body">
                        {(spec.inputs.length > 0 || spec.outputs.length > 0) && (
                          <div className="agraph-pins-columns">
                            <div className="agraph-pins-col inputs">
                              {spec.inputs.map((pin) => {
                                const connected = isAudioInputPinConnected(
                                  graph,
                                  node.id,
                                  pin.name,
                                );
                                const isPending =
                                  pendingWire?.nodeId === node.id &&
                                  pendingWire?.pinName === pin.name &&
                                  pendingWire?.direction === "input";
                                return (
                                  <div key={pin.name} className="agraph-pin-row">
                                    <button
                                      type="button"
                                      data-pin-key={`${node.id}:input:${pin.name}`}
                                      data-node-id={node.id}
                                      data-pin-dir="input"
                                      data-pin-name={pin.name}
                                      className={`agraph-pin-btn ${pin.kind} ${
                                        connected ? "connected" : ""
                                      } ${isPending ? "pending" : ""}`}
                                      style={{ color: AUDIO_PIN_COLORS[pin.kind] }}
                                      title={
                                        connected
                                          ? `${pin.label} (${pin.kind}) — click to disconnect`
                                          : `${pin.label} (${pin.kind}) — drag or click to wire`
                                      }
                                      onPointerDown={(e) =>
                                        handlePinPointerDown(
                                          e,
                                          node.id,
                                          pin.name,
                                          "input",
                                          pin.kind,
                                        )
                                      }
                                    />
                                    <span
                                      className={`agraph-pin-label ${
                                        connected ? "connected" : ""
                                      }`}
                                    >
                                      {pin.label}
                                    </span>
                                  </div>
                                );
                              })}
                            </div>

                            <div className="agraph-pins-col outputs">
                              {spec.outputs.map((pin) => {
                                const connected = graph.edges.some(
                                  (e) =>
                                    e.from_node === node.id &&
                                    e.from_pin === pin.name,
                                );
                                const isPending =
                                  pendingWire?.nodeId === node.id &&
                                  pendingWire?.pinName === pin.name &&
                                  pendingWire?.direction === "output";
                                return (
                                  <div key={pin.name} className="agraph-pin-row">
                                    <span
                                      className={`agraph-pin-label ${
                                        connected ? "connected" : ""
                                      }`}
                                    >
                                      {pin.label}
                                    </span>
                                    <button
                                      type="button"
                                      data-pin-key={`${node.id}:output:${pin.name}`}
                                      data-node-id={node.id}
                                      data-pin-dir="output"
                                      data-pin-name={pin.name}
                                      className={`agraph-pin-btn ${pin.kind} ${
                                        connected ? "connected" : ""
                                      } ${isPending ? "pending" : ""}`}
                                      style={{ color: AUDIO_PIN_COLORS[pin.kind] }}
                                      title={`${pin.label} (${pin.kind}) — drag or click to wire`}
                                      onPointerDown={(e) =>
                                        handlePinPointerDown(
                                          e,
                                          node.id,
                                          pin.name,
                                          "output",
                                          pin.kind,
                                        )
                                      }
                                    />
                                  </div>
                                );
                              })}
                            </div>
                          </div>
                        )}

                        <AudioNodeInlineFields
                          graph={graph}
                          node={node}
                          audioClips={audioClips}
                          onPatchKind={(nextKind) =>
                            mutateGraph((prev) =>
                              updateAudioNode(prev, node.id, (n) => ({
                                ...n,
                                kind: nextKind,
                              })),
                            )
                          }
                        />
                      </div>
                    </section>
                  );
                })}
              </div>
            </div>
          </div>

          {/* Right DSP Preview & Meter Panel */}
          {showPreviewPane && (
            <aside
              className="agraph-preview-pane"
              aria-label="DSP preview and meters"
            >
              <div className="agraph-preview-header">
                <span>DSP Preview &amp; Meters</span>
                {previewResult && (
                  <span
                    className={`badge ${previewResult.ok ? "running" : "crashed"}`}
                  >
                    {previewResult.ok ? "OK" : "Error"}
                  </span>
                )}
              </div>

              <div className="agraph-preview-body">
                <div className="agraph-preview-controls">
                  <button
                    type="button"
                    className="primary"
                    disabled={previewing || !brpClient}
                    onClick={() => void runPreview()}
                  >
                    <Play size={12} />
                    {previewing ? "Rendering…" : "Preview DSP"}
                  </button>
                  <select
                    className="select-input agraph-duration-select"
                    aria-label="Preview duration"
                    value={durationSecs}
                    onChange={(e) => setDurationSecs(Number(e.target.value))}
                  >
                    <option value={0.25}>0.25s</option>
                    <option value={0.5}>0.50s</option>
                    <option value={1}>1.00s</option>
                    <option value={2}>2.00s</option>
                  </select>
                </div>

                <label className="agraph-auto-preview-row">
                  <input
                    type="checkbox"
                    checked={autoPreviewOnParam}
                    onChange={(e) => setAutoPreviewOnParam(e.target.checked)}
                  />
                  <span>Re-render preview when sliding parameters</span>
                </label>

                <div className="agraph-waveform-box">
                  <div className="agraph-errors-title">
                    <span>Output Waveform</span>
                    <span className="muted">
                      {previewResult?.waveform?.length ?? 0} pts
                    </span>
                  </div>
                  <WaveformPlot waveform={previewResult?.waveform ?? []} />
                </div>

                <div className="agraph-meters-card">
                  <div className="agraph-errors-title">
                    <span>Output Levels</span>
                    <span className="muted">Linear / dBFS</span>
                  </div>
                  {(
                    [
                      { label: "Peak L", val: previewResult?.peak_l ?? 0 },
                      { label: "Peak R", val: previewResult?.peak_r ?? 0 },
                      { label: "RMS", val: previewResult?.rms ?? 0 },
                    ] as const
                  ).map(({ label, val }) => {
                    const clamped = Math.max(0, Math.min(1, Number.isFinite(val) ? val : 0));
                    return (
                      <div key={label} className="agraph-meter-row">
                        <div className="agraph-meter-label-row">
                          <span>{label}</span>
                          <span className="muted">
                            {val.toFixed(3)} · {formatDb(val)}
                          </span>
                        </div>
                        <div className="agraph-meter-track">
                          <div
                            className={`agraph-meter-fill ${meterSeverity(val)}`}
                            style={{ width: `${Math.round(clamped * 100)}%` }}
                          />
                        </div>
                      </div>
                    );
                  })}
                </div>

                <div className="agraph-errors-section">
                  <div className="agraph-errors-title">
                    <span>Validation ({errors.length})</span>
                  </div>
                  {errors.length === 0 ? (
                    <div className="agraph-ok-pill">
                      <Check size={12} />
                      <span>Graph valid — ready for Firewheel DSP playback.</span>
                    </div>
                  ) : (
                    <div className="agraph-errors-list">
                      {errors.map((err, idx) => (
                        <button
                          key={`${err.node_id ?? "global"}-${idx}`}
                          type="button"
                          className="agraph-error-item"
                          onClick={() => {
                            if (err.node_id) {
                              focusNode(err.node_id);
                            }
                          }}
                        >
                          <AlertCircle size={13} style={{ flexShrink: 0, marginTop: 1 }} />
                          {err.node_id && (
                            <span className="agraph-error-chip">#{err.node_id}</span>
                          )}
                          <span>{err.message}</span>
                        </button>
                      ))}
                    </div>
                  )}
                </div>
              </div>
            </aside>
          )}
        </div>
      )}
    </div>
  );
}
