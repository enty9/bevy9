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
  AlertCircle,
  AlertTriangle,
  ChevronDown,
  ChevronRight,
  Code2,
  Cpu,
  FileCode2,
  LayoutGrid,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  Search,
  Trash2,
  X,
} from "lucide-react";
import type { BrpClient } from "../protocol/brpClient";
import type { AssetRecord, VScriptSaveResult } from "../protocol/types";
import {
  addEdge,
  addNode,
  addVariable,
  autoLayoutGraph,
  coerceLiteralType,
  createStarterGraph,
  defaultLiteralForType,
  disconnectInputPin,
  getNodeSpec,
  isInputPinConnected,
  isValidIdentifier,
  linesForNode,
  NODE_SPEC_LIST,
  nodeForLine,
  PIN_COLORS,
  removeEdge,
  removeNode,
  removeVariable,
  resolvePinKind,
  updateNode,
  updateNodePosition,
  updateVariable,
  validateVisualGraph,
  VISUAL_BINARY_OPS,
  VISUAL_NODE_CATEGORIES,
  VISUAL_VAR_TYPES,
  type VisualBinaryOp,
  type VisualDiagnostic,
  type VisualLiteral,
  type VisualNode,
  type VisualNodeCategory,
  type VisualNodeKind,
  type VisualNodeType,
  type VisualPinKind,
  type VisualScriptGraph,
  type VisualVariable,
  type VisualVarType,
} from "../lib/visualScript";
import "./VisualScriptEditor.css";

export interface VisualScriptTabState {
  dirty: boolean;
  errorCount: number;
  scriptPath: string;
  assetUuid: string | null;
}

export interface VisualScriptEditorProps {
  active: boolean;
  occluded?: boolean;
  brpClient: BrpClient | null;
  initialScriptPath: string;
  initialAssetUuid: string | null;
  isNewScript?: boolean;
  pieActive: boolean;
  assets: AssetRecord[];
  onStateChange?: (state: VisualScriptTabState) => void;
  onSaved?: (result: VScriptSaveResult) => Promise<void> | void;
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
  kind: VisualPinKind;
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

function parseNumberOrZero(raw: string, fallback: number, isInt = false): number {
  const n = isInt ? Number.parseInt(raw, 10) : Number(raw);
  return Number.isFinite(n) ? n : fallback;
}

function LiteralValueControl({
  value,
  allowTypeChange,
  onChange,
}: {
  value: VisualLiteral;
  allowTypeChange?: boolean;
  onChange: (next: VisualLiteral) => void;
}) {
  return (
    <div className="vscript-literal-inline">
      <div className="vscript-literal-inline-top">
        {allowTypeChange && (
          <select
            className="vscript-field-select"
            style={{ width: 64, flex: "none" }}
            aria-label="Literal type"
            value={value.type}
            onChange={(e) =>
              onChange(coerceLiteralType(value, e.target.value as VisualVarType))
            }
          >
            {VISUAL_VAR_TYPES.map((t) => (
              <option key={t} value={t}>
                {t}
              </option>
            ))}
          </select>
        )}

        {value.type === "bool" && (
          <label style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
            <input
              type="checkbox"
              checked={value.value}
              onChange={(e) => onChange({ type: "bool", value: e.target.checked })}
            />
            <span className="muted">{value.value ? "true" : "false"}</span>
          </label>
        )}

        {value.type === "int" && (
          <input
            type="number"
            step={1}
            className="vscript-field-input"
            value={value.value}
            onChange={(e) =>
              onChange({
                type: "int",
                value: parseNumberOrZero(e.target.value, value.value, true),
              })
            }
          />
        )}

        {value.type === "float" && (
          <input
            type="number"
            step="any"
            className="vscript-field-input"
            value={value.value}
            onChange={(e) =>
              onChange({
                type: "float",
                value: parseNumberOrZero(e.target.value, value.value, false),
              })
            }
          />
        )}

        {value.type === "string" && (
          <input
            type="text"
            className="vscript-field-input"
            value={value.value}
            onChange={(e) => onChange({ type: "string", value: e.target.value })}
          />
        )}
      </div>

      {value.type === "vec2" && (
        <div className="vscript-vec-inputs">
          {(["X", "Y"] as const).map((axis, idx) => (
            <input
              key={axis}
              type="number"
              step="any"
              title={axis}
              value={value.value[idx]}
              onChange={(e) => {
                const next: [number, number] = [value.value[0], value.value[1]];
                next[idx] = parseNumberOrZero(e.target.value, next[idx]);
                onChange({ type: "vec2", value: next });
              }}
            />
          ))}
        </div>
      )}

      {value.type === "vec3" && (
        <div className="vscript-vec-inputs">
          {(["X", "Y", "Z"] as const).map((axis, idx) => (
            <input
              key={axis}
              type="number"
              step="any"
              title={axis}
              value={value.value[idx]}
              onChange={(e) => {
                const next: [number, number, number] = [
                  value.value[0],
                  value.value[1],
                  value.value[2],
                ];
                next[idx] = parseNumberOrZero(e.target.value, next[idx]);
                onChange({ type: "vec3", value: next });
              }}
            />
          ))}
        </div>
      )}
    </div>
  );
}

function NodeInlineFields({
  graph,
  node,
  audioPaths,
  prefabPaths,
  onPatchKind,
}: {
  graph: VisualScriptGraph;
  node: VisualNode;
  audioPaths: string[];
  prefabPaths: string[];
  onPatchKind: (nextKind: VisualNodeKind) => void;
}) {
  const kind = node.kind;
  const wired = (pin: string) => isInputPinConnected(graph, node.id, pin);

  const numRow = (
    label: string,
    val: number,
    onSet: (n: number) => void,
    pinName?: string,
    isInt = false,
  ) => {
    if (pinName && wired(pinName)) {
      return null;
    }
    return (
      <div className="vscript-field-row" key={label}>
        <span className="vscript-field-label">{label}</span>
        <input
          type="number"
          step={isInt ? 1 : "any"}
          className="vscript-field-input"
          value={val}
          onChange={(e) => onSet(parseNumberOrZero(e.target.value, val, isInt))}
        />
      </div>
    );
  };

  const textRow = (
    label: string,
    val: string,
    onSet: (s: string) => void,
    pinName?: string,
    listId?: string,
  ) => {
    if (pinName && wired(pinName)) {
      return null;
    }
    return (
      <div className="vscript-field-row" key={label}>
        <span className="vscript-field-label">{label}</span>
        <input
          type="text"
          list={listId}
          className="vscript-field-input"
          value={val}
          onChange={(e) => onSet(e.target.value)}
        />
      </div>
    );
  };

  let content: React.ReactNode = null;

  switch (kind.type) {
    case "for_range": {
      const s = numRow(
        "Start",
        kind.start,
        (start) => onPatchKind({ ...kind, start }),
        "start",
        true,
      );
      const e = numRow(
        "End",
        kind.end,
        (end) => onPatchKind({ ...kind, end }),
        "end",
        true,
      );
      if (s || e) content = <>{s}{e}</>;
      break;
    }

    case "get_var": {
      const hasVar = graph.variables.some((v) => v.name === kind.name);
      content = (
        <div className="vscript-field-row">
          <span className="vscript-field-label">Var</span>
          <select
            className="vscript-field-select"
            value={kind.name}
            onChange={(e) => onPatchKind({ ...kind, name: e.target.value })}
          >
            {!hasVar && <option value={kind.name}>{kind.name || "(select)"} (undeclared)</option>}
            {graph.variables.map((v) => (
              <option key={v.name} value={v.name}>
                {v.name} ({v.var_type})
              </option>
            ))}
          </select>
        </div>
      );
      break;
    }

    case "set_var": {
      const hasVar = graph.variables.some((v) => v.name === kind.name);
      content = (
        <>
          <div className="vscript-field-row">
            <span className="vscript-field-label">Var</span>
            <select
              className="vscript-field-select"
              value={kind.name}
              onChange={(e) => {
                const nextName = e.target.value;
                const matched = graph.variables.find((v) => v.name === nextName);
                onPatchKind({
                  ...kind,
                  name: nextName,
                  value: matched
                    ? coerceLiteralType(kind.value, matched.var_type)
                    : kind.value,
                });
              }}
            >
              {!hasVar && (
                <option value={kind.name}>{kind.name || "(select)"} (undeclared)</option>
              )}
              {graph.variables.map((v) => (
                <option key={v.name} value={v.name}>
                  {v.name} ({v.var_type})
                </option>
              ))}
            </select>
          </div>
          {!wired("value") && (
            <div className="vscript-field-row">
              <span className="vscript-field-label">Value</span>
              <LiteralValueControl
                value={kind.value}
                allowTypeChange
                onChange={(value) => onPatchKind({ ...kind, value })}
              />
            </div>
          )}
        </>
      );
      break;
    }

    case "get_prop":
      content = (
        <>
          {textRow("Prop", kind.name, (name) => onPatchKind({ ...kind, name }))}
          <div className="vscript-field-row">
            <span className="vscript-field-label">Default</span>
            <LiteralValueControl
              value={kind.default_value}
              allowTypeChange
              onChange={(default_value) => onPatchKind({ ...kind, default_value })}
            />
          </div>
        </>
      );
      break;

    case "literal":
      content = (
        <div className="vscript-field-row">
          <span className="vscript-field-label">Value</span>
          <LiteralValueControl
            value={kind.value}
            allowTypeChange
            onChange={(value) => onPatchKind({ ...kind, value })}
          />
        </div>
      );
      break;

    case "binary_op":
      content = (
        <>
          <div className="vscript-field-row">
            <span className="vscript-field-label">Op</span>
            <select
              className="vscript-field-select"
              value={kind.op}
              onChange={(e) =>
                onPatchKind({ ...kind, op: e.target.value as VisualBinaryOp })
              }
            >
              {VISUAL_BINARY_OPS.map((op) => (
                <option key={op.value} value={op.value}>
                  {op.label}
                </option>
              ))}
            </select>
          </div>
          {!wired("a") && (
            <div className="vscript-field-row">
              <span className="vscript-field-label">A</span>
              <LiteralValueControl
                value={kind.a}
                allowTypeChange
                onChange={(a) => onPatchKind({ ...kind, a })}
              />
            </div>
          )}
          {!wired("b") && (
            <div className="vscript-field-row">
              <span className="vscript-field-label">B</span>
              <LiteralValueControl
                value={kind.b}
                allowTypeChange
                onChange={(b) => onPatchKind({ ...kind, b })}
              />
            </div>
          )}
        </>
      );
      break;

    case "not":
      if (!wired("value")) {
        content = (
          <div className="vscript-field-row">
            <span className="vscript-field-label">Value</span>
            <label style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
              <input
                type="checkbox"
                checked={kind.value}
                onChange={(e) => onPatchKind({ ...kind, value: e.target.checked })}
              />
              <span className="muted">{kind.value ? "true" : "false"}</span>
            </label>
          </div>
        );
      }
      break;

    case "make_vec2":
    case "apply_impulse_2d":
    case "move_character_2d": {
      const rx = numRow("X", kind.x, (x) => onPatchKind({ ...kind, x }), "x");
      const ry = numRow("Y", kind.y, (y) => onPatchKind({ ...kind, y }), "y");
      if (rx || ry) content = <>{rx}{ry}</>;
      break;
    }

    case "make_vec3":
    case "apply_impulse_3d":
    case "move_character_3d": {
      const rx = numRow("X", kind.x, (x) => onPatchKind({ ...kind, x }), "x");
      const ry = numRow("Y", kind.y, (y) => onPatchKind({ ...kind, y }), "y");
      const rz = numRow("Z", kind.z, (z) => onPatchKind({ ...kind, z }), "z");
      if (rx || ry || rz) content = <>{rx}{ry}{rz}</>;
      break;
    }

    case "translate": {
      if (!wired("delta")) {
        const rx = numRow("X", kind.x, (x) => onPatchKind({ ...kind, x }), "x");
        const ry = numRow("Y", kind.y, (y) => onPatchKind({ ...kind, y }), "y");
        const rz = numRow("Z", kind.z, (z) => onPatchKind({ ...kind, z }), "z");
        if (rx || ry || rz) content = <>{rx}{ry}{rz}</>;
      }
      break;
    }

    case "set_position": {
      if (!wired("pos")) {
        const rx = numRow("X", kind.x, (x) => onPatchKind({ ...kind, x }), "x");
        const ry = numRow("Y", kind.y, (y) => onPatchKind({ ...kind, y }), "y");
        const rz = numRow("Z", kind.z, (z) => onPatchKind({ ...kind, z }), "z");
        if (rx || ry || rz) content = <>{rx}{ry}{rz}</>;
      }
      break;
    }

    case "rotate_y":
      content = numRow(
        "Radians",
        kind.radians,
        (radians) => onPatchKind({ ...kind, radians }),
        "radians",
      );
      break;

    case "get_field":
      content = (
        <>
          {textRow("Comp", kind.component, (component) =>
            onPatchKind({ ...kind, component }),
          )}
          {textRow("Field", kind.field, (field) => onPatchKind({ ...kind, field }))}
        </>
      );
      break;

    case "set_field":
      content = (
        <>
          {textRow("Comp", kind.component, (component) =>
            onPatchKind({ ...kind, component }),
          )}
          {textRow("Field", kind.field, (field) => onPatchKind({ ...kind, field }))}
          {!wired("value") && (
            <div className="vscript-field-row">
              <span className="vscript-field-label">Value</span>
              <LiteralValueControl
                value={kind.value}
                allowTypeChange
                onChange={(value) => onPatchKind({ ...kind, value })}
              />
            </div>
          )}
        </>
      );
      break;

    case "input_pressed":
    case "input_just_pressed":
    case "input_axis_1d":
    case "input_axis_2d":
      content = textRow("Action", kind.action, (action) =>
        onPatchKind({ ...kind, action }),
      );
      break;

    case "raycast_3d":
      content = (
        <>
          <div className="vscript-field-row">
            <span className="vscript-field-label">Origin</span>
            <div className="vscript-vec-inputs">
              <input
                type="number"
                step="any"
                title="Origin X"
                value={kind.ox}
                onChange={(e) =>
                  onPatchKind({ ...kind, ox: parseNumberOrZero(e.target.value, kind.ox) })
                }
              />
              <input
                type="number"
                step="any"
                title="Origin Y"
                value={kind.oy}
                onChange={(e) =>
                  onPatchKind({ ...kind, oy: parseNumberOrZero(e.target.value, kind.oy) })
                }
              />
              <input
                type="number"
                step="any"
                title="Origin Z"
                value={kind.oz}
                onChange={(e) =>
                  onPatchKind({ ...kind, oz: parseNumberOrZero(e.target.value, kind.oz) })
                }
              />
            </div>
          </div>
          <div className="vscript-field-row">
            <span className="vscript-field-label">Dir</span>
            <div className="vscript-vec-inputs">
              <input
                type="number"
                step="any"
                title="Direction X"
                value={kind.dx}
                onChange={(e) =>
                  onPatchKind({ ...kind, dx: parseNumberOrZero(e.target.value, kind.dx) })
                }
              />
              <input
                type="number"
                step="any"
                title="Direction Y"
                value={kind.dy}
                onChange={(e) =>
                  onPatchKind({ ...kind, dy: parseNumberOrZero(e.target.value, kind.dy) })
                }
              />
              <input
                type="number"
                step="any"
                title="Direction Z"
                value={kind.dz}
                onChange={(e) =>
                  onPatchKind({ ...kind, dz: parseNumberOrZero(e.target.value, kind.dz) })
                }
              />
            </div>
          </div>
          {numRow("Max Dist", kind.max_distance, (max_distance) =>
            onPatchKind({ ...kind, max_distance }),
          )}
        </>
      );
      break;

    case "play_audio":
      content = textRow(
        "Clip",
        kind.clip,
        (clip) => onPatchKind({ ...kind, clip }),
        "clip",
        audioPaths.length > 0 ? "vscript-audio-datalist" : undefined,
      );
      break;

    case "play_sprite_animation":
    case "play_model_animation":
      content = textRow(
        "State",
        kind.state,
        (state) => onPatchKind({ ...kind, state }),
        "state",
      );
      break;

    case "emit_event":
      content = (
        <>
          {textRow("Name", kind.name, (name) => onPatchKind({ ...kind, name }))}
          {textRow(
            "Payload",
            kind.payload,
            (payload) => onPatchKind({ ...kind, payload }),
            "payload",
          )}
        </>
      );
      break;

    case "spawn_prefab":
      content = (
        <>
          {textRow(
            "Prefab",
            kind.path,
            (path) => onPatchKind({ ...kind, path }),
            undefined,
            prefabPaths.length > 0 ? "vscript-prefab-datalist" : undefined,
          )}
          {numRow("X", kind.x, (x) => onPatchKind({ ...kind, x }), "x")}
          {numRow("Y", kind.y, (y) => onPatchKind({ ...kind, y }), "y")}
          {numRow("Z", kind.z, (z) => onPatchKind({ ...kind, z }), "z")}
        </>
      );
      break;

    case "log":
      content = textRow(
        "Message",
        kind.message,
        (message) => onPatchKind({ ...kind, message }),
        "message",
      );
      break;

    default:
      break;
  }

  if (!content) {
    return null;
  }

  return (
    <div className="vscript-inline-fields">
      {content}
    </div>
  );
}

export function VisualScriptEditor({
  active,
  occluded = false,
  brpClient,
  initialScriptPath,
  initialAssetUuid,
  isNewScript = false,
  pieActive,
  assets,
  onStateChange,
  onSaved,
  onClose,
}: VisualScriptEditorProps) {
  const [scriptPath, setScriptPath] = useState(initialScriptPath);
  const [assetUuid, setAssetUuid] = useState<string | null>(initialAssetUuid);
  const [graph, setGraph] = useState<VisualScriptGraph>(() => createStarterGraph());
  const [graphRev, setGraphRev] = useState(0);
  const [loaded, setLoaded] = useState(isNewScript);
  const [hasGraphOnDisk, setHasGraphOnDisk] = useState(!isNewScript);
  const [dirty, setDirty] = useState(isNewScript);
  const [busy, setBusy] = useState(false);
  const [compiling, setCompiling] = useState(false);
  const [bannerError, setBannerError] = useState<string | null>(null);
  const [infoNote, setInfoNote] = useState<string | null>(
    isNewScript ? "New visual script — click Save & Compile (Ctrl+S) to create it." : null,
  );

  const [rhaiSource, setRhaiSource] = useState("");
  const [lineToNode, setLineToNode] = useState<Record<string, string>>({});
  const [compileDiagnostics, setCompileDiagnostics] = useState<VisualDiagnostic[]>([]);
  const [runtimeDiagnostics, setRuntimeDiagnostics] = useState<VisualDiagnostic[]>([]);

  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [showCodePane, setShowCodePane] = useState(true);
  const [paletteSearch, setPaletteSearch] = useState("");
  const [collapsedCats, setCollapsedCats] = useState<Set<VisualNodeCategory>>(
    () => new Set(),
  );

  const [newVarName, setNewVarName] = useState("");
  const [newVarType, setNewVarType] = useState<VisualVarType>("float");
  const [varError, setVarError] = useState<string | null>(null);

  const [pan, setPan] = useState<Point>({ x: 24, y: 24 });
  const [zoom, setZoom] = useState(1);
  const [isPanning, setIsPanning] = useState(false);
  const [pendingWire, setPendingWire] = useState<PendingWire | null>(null);
  const [pinPositions, setPinPositions] = useState<Record<string, Point>>({});

  const canvasRef = useRef<HTMLDivElement | null>(null);
  const codeLineRefs = useRef<Map<number, HTMLDivElement>>(new Map());
  const panRef = useRef(pan);
  panRef.current = pan;
  const zoomRef = useRef(zoom);
  zoomRef.current = zoom;
  const graphRef = useRef(graph);
  graphRef.current = graph;
  const spaceHeldRef = useRef(false);
  const spawnOffsetRef = useRef(0);
  const compileSeqRef = useRef(0);
  const mountedRef = useRef(true);
  const onStateChangeRef = useRef(onStateChange);
  onStateChangeRef.current = onStateChange;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const audioPaths = useMemo(
    () => assets.filter((a) => a.kind === "audio").map((a) => a.relative_path),
    [assets],
  );
  const prefabPaths = useMemo(
    () => assets.filter((a) => a.kind === "prefab").map((a) => a.relative_path),
    [assets],
  );

  const mutateGraph = useCallback(
    (updater: (prev: VisualScriptGraph) => VisualScriptGraph) => {
      setGraph((prev) => updater(prev));
      setDirty(true);
      setGraphRev((r) => r + 1);
    },
    [],
  );

  const runCompile = useCallback(
    async (targetGraph: VisualScriptGraph) => {
      if (!brpClient) {
        const localDiags = validateVisualGraph(targetGraph);
        setCompileDiagnostics(localDiags);
        return;
      }
      const seq = ++compileSeqRef.current;
      setCompiling(true);
      try {
        const res = await brpClient.vscriptCompile({ graph: targetGraph });
        if (!mountedRef.current || compileSeqRef.current !== seq) return;
        setRhaiSource(res.rhai_source);
        setLineToNode(res.line_to_node ?? {});
        setCompileDiagnostics(res.diagnostics ?? []);
        setBannerError(null);
      } catch (err) {
        if (!mountedRef.current || compileSeqRef.current !== seq) return;
        setCompileDiagnostics(validateVisualGraph(targetGraph));
        setBannerError(`Compile request failed: ${errorMessage(err)}`);
      } finally {
        if (mountedRef.current && compileSeqRef.current === seq) {
          setCompiling(false);
        }
      }
    },
    [brpClient],
  );

  const refreshDiagnostics = useCallback(async () => {
    if (!brpClient) return;
    try {
      const res = await brpClient.vscriptDiagnostics({
        asset_uuid: assetUuid,
        script_path: scriptPath || null,
      });
      if (!mountedRef.current) return;
      setRuntimeDiagnostics(res.diagnostics ?? []);
    } catch (err) {
      if (!mountedRef.current) return;
      setBannerError(`Diagnostics refresh failed: ${errorMessage(err)}`);
    }
  }, [brpClient, assetUuid, scriptPath]);

  // Initial load or compile for new script
  useEffect(() => {
    let live = true;
    async function init() {
      if (isNewScript) {
        const starter = createStarterGraph();
        setGraph(starter);
        setLoaded(true);
        if (brpClient) {
          await runCompile(starter);
        }
        return;
      }
      if (!brpClient) {
        setLoaded(true);
        setBannerError("Engine host is disconnected — editing locally.");
        return;
      }
      setBusy(true);
      setBannerError(null);
      try {
        const [loadRes, diagRes] = await Promise.all([
          brpClient.vscriptLoad({
            asset_uuid: initialAssetUuid,
            script_path: initialScriptPath || null,
          }),
          brpClient
            .vscriptDiagnostics({
              asset_uuid: initialAssetUuid,
              script_path: initialScriptPath || null,
            })
            .catch(() => null),
        ]);
        if (!live || !mountedRef.current) return;
        const resolvedGraph =
          !loadRes.has_graph && loadRes.graph.nodes.length === 0
            ? createStarterGraph()
            : loadRes.graph;
        const runtimeDiags =
          diagRes?.diagnostics ??
          (!loadRes.has_graph ? (loadRes.diagnostics ?? []) : []);
        const runtimeKeys = new Set(
          runtimeDiags.map(
            (d) => `${d.severity}|${d.node_id ?? ""}|${d.line ?? ""}|${d.message}`,
          ),
        );
        const initialCompileDiags = loadRes.has_graph
          ? (loadRes.diagnostics ?? []).filter(
              (d) =>
                d.entity_name == null &&
                !runtimeKeys.has(
                  `${d.severity}|${d.node_id ?? ""}|${d.line ?? ""}|${d.message}`,
                ),
            )
          : [];
        setScriptPath(loadRes.script_path || initialScriptPath);
        setAssetUuid(loadRes.asset_uuid ?? initialAssetUuid);
        setHasGraphOnDisk(loadRes.has_graph);
        setGraph(resolvedGraph);
        setRhaiSource(loadRes.rhai_source ?? "");
        setLineToNode(loadRes.line_to_node ?? {});
        setCompileDiagnostics(initialCompileDiags);
        setRuntimeDiagnostics(runtimeDiags);
        setDirty(!loadRes.has_graph);
        setInfoNote(
          loadRes.has_graph
            ? null
            : "No .vscript.ron graph existed for this .rhai script yet. Loaded a starter graph — Save & Compile to overwrite.",
        );
        if (!loadRes.has_graph && loadRes.graph.nodes.length === 0) {
          void runCompile(resolvedGraph);
        }
      } catch (err) {
        if (!live || !mountedRef.current) return;
        setBannerError(`Failed to load visual script: ${errorMessage(err)}`);
      } finally {
        if (live && mountedRef.current) {
          setLoaded(true);
          setBusy(false);
        }
      }
    }
    void init();
    return () => {
      live = false;
    };
  }, [brpClient, initialAssetUuid, initialScriptPath, isNewScript, runCompile]);

  // Debounced live compile on graph edits
  useEffect(() => {
    if (!loaded || graphRev === 0) return;
    const timer = window.setTimeout(() => {
      void runCompile(graphRef.current);
    }, 350);
    return () => window.clearTimeout(timer);
  }, [graphRev, loaded, runCompile]);

  // Refresh diagnostics when switching back to tab or when PIE state changes
  useEffect(() => {
    if (!loaded || !brpClient) return;
    if (active || pieActive) {
      void refreshDiagnostics();
    }
  }, [active, pieActive, loaded, brpClient, refreshDiagnostics]);

  // Poll live PIE runtime diagnostics while PIE is active and this tab is visible
  useEffect(() => {
    if (!loaded || !brpClient || !pieActive) return;
    const interval = window.setInterval(() => {
      void refreshDiagnostics();
    }, 900);
    return () => window.clearInterval(interval);
  }, [loaded, brpClient, pieActive, refreshDiagnostics]);

  const handleSave = useCallback(async () => {
    if (!brpClient || busy) return;
    setBusy(true);
    setBannerError(null);
    try {
      const res = await brpClient.vscriptSave({
        asset_uuid: assetUuid,
        script_path: scriptPath,
        graph: graphRef.current,
      });
      if (!mountedRef.current) return;
      setRhaiSource(res.rhai_source ?? "");
      setLineToNode(res.line_to_node ?? {});
      setCompileDiagnostics(res.diagnostics ?? []);
      if (res.saved) {
        setAssetUuid(res.asset_uuid ?? assetUuid);
        setScriptPath(res.script_path || scriptPath);
        setHasGraphOnDisk(true);
        setDirty(false);
        setInfoNote(null);
        await onSaved?.(res);
        void refreshDiagnostics();
      } else {
        setBannerError(
          "Save blocked due to compile/validation errors. Fix highlighted nodes and try again.",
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
  }, [brpClient, busy, assetUuid, scriptPath, onSaved, refreshDiagnostics]);

  const handleSaveRef = useRef(handleSave);
  handleSaveRef.current = handleSave;

  // Combine compile + runtime diagnostics
  const allDiagnostics = useMemo(() => {
    const out: VisualDiagnostic[] = [...compileDiagnostics];
    const seen = new Set(
      out.map((d) => `${d.severity}|${d.node_id ?? ""}|${d.line ?? ""}|${d.message}`),
    );
    for (const rd of runtimeDiagnostics) {
      const key = `${rd.severity}|${rd.node_id ?? ""}|${rd.line ?? ""}|${rd.message}`;
      if (!seen.has(key)) {
        seen.add(key);
        out.push(rd);
      }
    }
    return out;
  }, [compileDiagnostics, runtimeDiagnostics]);

  const errorCount = useMemo(
    () => allDiagnostics.filter((d) => d.severity === "error").length,
    [allDiagnostics],
  );

  useEffect(() => {
    onStateChangeRef.current?.({ dirty, errorCount, scriptPath, assetUuid });
  }, [dirty, errorCount, scriptPath, assetUuid]);

  const diagnosticsByNode = useMemo(() => {
    const map = new Map<string, VisualDiagnostic[]>();
    for (const d of allDiagnostics) {
      const resolvedNodeId =
        d.node_id ?? (d.line != null ? nodeForLine(lineToNode, d.line) : null);
      if (!resolvedNodeId) continue;
      const list = map.get(resolvedNodeId) ?? [];
      list.push(d);
      map.set(resolvedNodeId, list);
    }
    return map;
  }, [allDiagnostics, lineToNode]);

  const diagnosticsByLine = useMemo(() => {
    const map = new Map<number, VisualDiagnostic[]>();
    for (const d of allDiagnostics) {
      if (!d.line) continue;
      const list = map.get(d.line) ?? [];
      list.push(d);
      map.set(d.line, list);
    }
    return map;
  }, [allDiagnostics]);

  const highlightedLines = useMemo(
    () => new Set(linesForNode(lineToNode, selectedNodeId)),
    [lineToNode, selectedNodeId],
  );

  // Scroll first highlighted code line into view when node selection changes
  useEffect(() => {
    if (!selectedNodeId || !showCodePane) return;
    const lines = linesForNode(lineToNode, selectedNodeId);
    if (lines.length > 0) {
      const el = codeLineRefs.current.get(lines[0]);
      el?.scrollIntoView({ block: "nearest" });
    }
  }, [selectedNodeId, lineToNode, showCodePane]);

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

  // Keyboard shortcuts when active and not occluded by a modal/dialog: Ctrl+S, Delete/Backspace, Escape, Space pan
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
        mutateGraph((prev) => removeNode(prev, idToRemove));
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

  // Measure pin centers in world space for accurate SVG cubic bezier wires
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
  }, [active, loaded, graph, showCodePane, measurePins]);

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
      type: VisualNodeType,
      customizer?: (kind: VisualNodeKind) => VisualNodeKind,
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
        const res = addNode(prev, type, centerWorldX, centerWorldY);
        createdId = res.node.id;
        if (customizer) {
          return updateNode(res.graph, res.node.id, (n) => ({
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

  // Canvas panning (middle-drag, space+drag, or empty background left-drag)
  const handleCanvasPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    const target = e.target as HTMLElement;
    const isBackground =
      target === canvasRef.current ||
      target.classList.contains("vscript-world") ||
      target.classList.contains("vscript-wires-svg");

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
    node: VisualNode,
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
      setGraph((prev) => updateNodePosition(prev, node.id, originX + dx, originY + dy));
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

  // Attempt to connect two pins (in either direction)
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
      const res = addEdge(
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

  // Pin click-to-wire / drag-to-wire / click-input-to-disconnect
  const handlePinPointerDown = (
    e: ReactPointerEvent<HTMLButtonElement>,
    nodeId: string,
    pinName: string,
    direction: "input" | "output",
    kind: VisualPinKind,
  ) => {
    if (e.button !== 0 || spaceHeldRef.current) return;
    e.stopPropagation();
    e.preventDefault();

    // If click-to-wire mode is already active, complete or switch it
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

    const initial: PendingWire = {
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
    };
    setPendingWire(initial);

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

      // Short click without drag:
      // Clicking a connected input pin disconnects it; otherwise enter click-to-wire mode!
      if (
        direction === "input" &&
        isInputPinConnected(graphRef.current, nodeId, pinName)
      ) {
        mutateGraph((prev) => disconnectInputPin(prev, nodeId, pinName));
        setPendingWire(null);
        return;
      }

      setPendingWire((prev) => (prev ? { ...prev, dragging: false } : null));
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  // Add variable handler
  const handleAddVariable = () => {
    const trimmed = newVarName.trim();
    if (!isValidIdentifier(trimmed)) {
      setVarError("Use letters, digits, '_' starting with a letter or '_'.");
      return;
    }
    if (graph.variables.some((v) => v.name === trimmed)) {
      setVarError(`Variable '${trimmed}' already exists.`);
      return;
    }
    setVarError(null);
    const variable: VisualVariable = {
      name: trimmed,
      var_type: newVarType,
      initial: defaultLiteralForType(newVarType),
    };
    mutateGraph((prev) => addVariable(prev, variable));
    setNewVarName("");
  };

  const filteredCategories = useMemo(() => {
    const q = paletteSearch.trim().toLowerCase();
    return VISUAL_NODE_CATEGORIES.map((category) => {
      const specs = NODE_SPEC_LIST.filter((spec) => {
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

  const codeLines = useMemo(
    () => (rhaiSource ? rhaiSource.split("\n") : []),
    [rhaiSource],
  );

  const statusBadge = busy
    ? { cls: "starting", label: "Saving…" }
    : errorCount > 0
      ? { cls: "crashed", label: `${errorCount} error${errorCount === 1 ? "" : "s"}` }
      : dirty
        ? { cls: "starting", label: "Modified" }
        : hasGraphOnDisk
          ? { cls: "running", label: "Saved" }
          : { cls: "starting", label: "Unsaved" };

  return (
    <div className={`vscript-root ${active ? "" : "vscript-hidden"}`}>
      {audioPaths.length > 0 && (
        <datalist id="vscript-audio-datalist">
          {audioPaths.map((p) => (
            <option key={p} value={p} />
          ))}
        </datalist>
      )}
      {prefabPaths.length > 0 && (
        <datalist id="vscript-prefab-datalist">
          {prefabPaths.map((p) => (
            <option key={p} value={p} />
          ))}
        </datalist>
      )}

      {/* Top Toolbar */}
      <div className="vscript-topbar">
        <div className="vscript-topbar-left">
          <span className="vscript-brand">
            <FileCode2 size={14} />
            Visual Script
          </span>
          <span className="vscript-path" title={scriptPath}>
            {scriptPath}
            {dirty && <span className="vscript-dirty-dot"> *</span>}
          </span>
          <span className={`badge ${statusBadge.cls}`}>{statusBadge.label}</span>
          {compiling && <span className="muted" style={{ fontSize: 11 }}>Compiling…</span>}
        </div>

        <div className="vscript-topbar-right">
          <button
            type="button"
            disabled={busy || !brpClient}
            title="Compile visual graph to Rhai without saving"
            onClick={() => void runCompile(graph)}
          >
            <Cpu size={13} />
            Compile
          </button>
          <button
            type="button"
            className="primary"
            disabled={busy || !brpClient}
            title="Save .vscript.ron and compile .rhai (Ctrl+S)"
            onClick={() => void handleSave()}
          >
            <Save size={13} />
            Save &amp; Compile
          </button>
          <button
            type="button"
            disabled={!brpClient}
            title="Refresh live compile & PIE runtime diagnostics"
            onClick={() => void refreshDiagnostics()}
          >
            <RefreshCw size={12} />
            Refresh Diagnostics
          </button>
          <button
            type="button"
            title="Auto-arrange nodes left-to-right"
            onClick={() => {
              mutateGraph((prev) => autoLayoutGraph(prev));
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
            className={showCodePane ? "active-toggle" : ""}
            title="Toggle Generated Rhai preview pane"
            onClick={() => setShowCodePane((v) => !v)}
          >
            <Code2 size={13} />
            Rhai
          </button>
          <button
            type="button"
            className="ghost-btn"
            title="Close Visual Script tab"
            onClick={onClose}
          >
            <X size={14} />
            Close
          </button>
        </div>
      </div>

      {bannerError && (
        <div className="vscript-banner error" role="alert">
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
        <div className="vscript-banner info" role="status">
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
        <div className="vscript-loading">Loading visual script…</div>
      ) : (
        <div className="vscript-body">
          {/* Left Sidebar: Variables + Categorized Add Node Palette */}
          <aside className="vscript-sidebar">
            <section className="vscript-side-section">
              <div className="vscript-side-header">
                <span>Variables ({graph.variables.length})</span>
              </div>
              <div className="vscript-vars-body">
                {graph.variables.length === 0 ? (
                  <div className="muted" style={{ fontSize: 11 }}>
                    No graph variables yet. Add one below.
                  </div>
                ) : (
                  graph.variables.map((variable) => (
                    <div key={variable.name} className="vscript-var-card">
                      <div className="vscript-var-top">
                        <input
                          type="text"
                          className="text-input vscript-var-name"
                          aria-label={`Variable name ${variable.name}`}
                          defaultValue={variable.name}
                          onBlur={(e) => {
                            const nextName = e.target.value.trim();
                            if (
                              nextName &&
                              nextName !== variable.name &&
                              isValidIdentifier(nextName) &&
                              !graph.variables.some((v) => v.name === nextName)
                            ) {
                              mutateGraph((prev) =>
                                updateVariable(prev, variable.name, {
                                  ...variable,
                                  name: nextName,
                                }),
                              );
                            } else {
                              e.target.value = variable.name;
                            }
                          }}
                        />
                        <select
                          className="select-input vscript-var-type"
                          aria-label={`Variable type ${variable.name}`}
                          value={variable.var_type}
                          onChange={(e) => {
                            const nextType = e.target.value as VisualVarType;
                            mutateGraph((prev) =>
                              updateVariable(prev, variable.name, {
                                ...variable,
                                var_type: nextType,
                                initial: coerceLiteralType(variable.initial, nextType),
                              }),
                            );
                          }}
                        >
                          {VISUAL_VAR_TYPES.map((t) => (
                            <option key={t} value={t}>
                              {t}
                            </option>
                          ))}
                        </select>
                        <button
                          type="button"
                          className="ghost-btn icon-mini"
                          title={`Delete variable ${variable.name}`}
                          onClick={() =>
                            mutateGraph((prev) => removeVariable(prev, variable.name))
                          }
                        >
                          <Trash2 size={11} />
                        </button>
                      </div>
                      <div className="vscript-var-bottom">
                        <LiteralValueControl
                          value={variable.initial}
                          onChange={(initial) =>
                            mutateGraph((prev) =>
                              updateVariable(prev, variable.name, {
                                ...variable,
                                initial,
                              }),
                            )
                          }
                        />
                        <div className="vscript-var-actions">
                          <button
                            type="button"
                            title={`Spawn Get ${variable.name} node`}
                            onClick={() =>
                              handleSpawnNode("get_var", () => ({
                                type: "get_var",
                                name: variable.name,
                              }))
                            }
                          >
                            +Get
                          </button>
                          <button
                            type="button"
                            title={`Spawn Set ${variable.name} node`}
                            onClick={() =>
                              handleSpawnNode("set_var", () => ({
                                type: "set_var",
                                name: variable.name,
                                value: variable.initial,
                              }))
                            }
                          >
                            +Set
                          </button>
                        </div>
                      </div>
                    </div>
                  ))
                )}
              </div>
              <form
                className="vscript-var-add"
                onSubmit={(e) => {
                  e.preventDefault();
                  handleAddVariable();
                }}
              >
                <input
                  type="text"
                  className="text-input"
                  placeholder="New var..."
                  aria-label="New variable name"
                  value={newVarName}
                  onChange={(e) => {
                    setNewVarName(e.target.value);
                    if (varError) setVarError(null);
                  }}
                />
                <select
                  className="select-input"
                  aria-label="New variable type"
                  value={newVarType}
                  onChange={(e) => setNewVarType(e.target.value as VisualVarType)}
                >
                  {VISUAL_VAR_TYPES.map((t) => (
                    <option key={t} value={t}>
                      {t}
                    </option>
                  ))}
                </select>
                <button type="submit" className="primary" disabled={!newVarName.trim()}>
                  <Plus size={11} />
                </button>
              </form>
              {varError && (
                <div
                  className="script-prop-error"
                  style={{ padding: "3px 8px" }}
                  role="alert"
                >
                  {varError}
                </div>
              )}
            </section>

            <section className="vscript-side-section vscript-palette-section">
              <div className="vscript-side-header">
                <span>Add Node</span>
                <span className="muted">{NODE_SPEC_LIST.length}</span>
              </div>
              <div className="vscript-palette-search">
                <Search size={12} />
                <input
                  type="text"
                  className="text-input"
                  placeholder="Search nodes..."
                  value={paletteSearch}
                  onChange={(e) => setPaletteSearch(e.target.value)}
                />
              </div>
              <div className="vscript-palette-list">
                {filteredCategories.map(({ category, specs }) => {
                  const collapsed =
                    !paletteSearch.trim() && collapsedCats.has(category);
                  return (
                    <div key={category} className="vscript-palette-group">
                      <button
                        type="button"
                        className="vscript-palette-cat"
                        onClick={() =>
                          setCollapsedCats((prev) => {
                            const next = new Set(prev);
                            if (next.has(category)) next.delete(category);
                            else next.add(category);
                            return next;
                          })
                        }
                      >
                        <span style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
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
                        <div className="vscript-palette-items">
                          {specs.map((spec) => (
                            <button
                              key={spec.type}
                              type="button"
                              className="vscript-palette-btn"
                              title={spec.description}
                              onClick={() => handleSpawnNode(spec.type)}
                            >
                              <span
                                className="vscript-cat-dot"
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
                    No nodes match “{paletteSearch}”.
                  </div>
                )}
              </div>
            </section>
          </aside>

          {/* Center Interactive Graph Canvas + Diagnostics Strip */}
          <div className="vscript-center">
            <div
              ref={canvasRef}
              className={`vscript-canvas ${isPanning ? "panning" : ""} ${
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
                setZoom((z) => Math.max(0.45, Math.min(1.6, Number((z * factor).toFixed(3)))));
              }}
            >
              {pendingWire && (
                <div className="vscript-wiring-hint">
                  <span>
                    Wiring from <strong>{pendingWire.nodeId}.{pendingWire.pinName}</strong> — click a compatible {pendingWire.direction === "output" ? "input" : "output"} pin (Esc to cancel)
                  </span>
                </div>
              )}

              <div className="vscript-canvas-hud">
                <span>{graph.nodes.length} nodes</span>
                <span>·</span>
                <span>{graph.edges.length} wires</span>
                <span>·</span>
                <span>{Math.round(zoom * 100)}%</span>
                <span>·</span>
                <span>Drag background to pan · Click wire/input to disconnect</span>
              </div>

              <div
                className="vscript-world"
                style={{
                  transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})`,
                }}
              >
                {/* SVG Cubic Bezier Wires */}
                <svg className="vscript-wires-svg" aria-hidden="true">
                  {graph.edges.map((edge) => {
                    const p1 = pinPositions[`${edge.from_node}:output:${edge.from_pin}`];
                    const p2 = pinPositions[`${edge.to_node}:input:${edge.to_pin}`];
                    if (!p1 || !p2) return null;
                    const fromNode = graph.nodes.find((n) => n.id === edge.from_node);
                    const fromPin = fromNode
                      ? getNodeSpec(fromNode.kind.type).outputs.find(
                          (p) => p.name === edge.from_pin,
                        )
                      : undefined;
                    const resolvedKind: VisualPinKind =
                      fromNode && fromPin
                        ? resolvePinKind(graph, fromNode, fromPin)
                        : "any";
                    const isExec = resolvedKind === "exec";
                    const stroke = PIN_COLORS[resolvedKind];
                    const d = bezierPath(p1.x, p1.y, p2.x, p2.y);

                    return (
                      <g
                        key={edge.id}
                        className="vscript-wire-group"
                        onPointerDown={(e) => {
                          if (e.button === 1 || spaceHeldRef.current) return;
                          e.stopPropagation();
                          if (e.button === 0) {
                            mutateGraph((prev) => removeEdge(prev, edge.id));
                          }
                        }}
                      >
                        <path className="vscript-wire-hit" d={d}>
                          <title>
                            {edge.from_node}.{edge.from_pin} → {edge.to_node}.{edge.to_pin} (Click to disconnect)
                          </title>
                        </path>
                        <path
                          className="vscript-wire-visible"
                          d={d}
                          stroke={stroke}
                          strokeWidth={isExec ? 2.8 : 2.1}
                        />
                      </g>
                    );
                  })}

                  {pendingWire && (
                    <path
                      className="vscript-wire-draft"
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
                      stroke={PIN_COLORS[pendingWire.kind]}
                      strokeWidth={pendingWire.kind === "exec" ? 2.8 : 2.1}
                    />
                  )}
                </svg>

                {/* Graph Nodes */}
                {graph.nodes.map((node) => {
                  const spec = getNodeSpec(node.kind.type);
                  const nodeDiags = diagnosticsByNode.get(node.id) ?? [];
                  const hasErr = nodeDiags.some((d) => d.severity === "error");
                  const hasWarn = !hasErr && nodeDiags.length > 0;
                  const isSelected = selectedNodeId === node.id;

                  return (
                    <section
                      key={node.id}
                      className={`vscript-node ${isSelected ? "selected" : ""} ${
                        hasErr ? "has-error" : hasWarn ? "has-warning" : ""
                      }`}
                      style={{ left: node.x, top: node.y }}
                      onPointerDown={(e) => {
                        if (e.button === 1 || spaceHeldRef.current) return;
                        e.stopPropagation();
                        setSelectedNodeId(node.id);
                      }}
                    >
                      <header
                        className="vscript-node-header"
                        style={{ background: spec.headerColor }}
                        title={
                          nodeDiags.length > 0
                            ? nodeDiags.map((d) => `[${d.severity}] ${d.message}`).join("\n")
                            : spec.description
                        }
                        onPointerDown={(e) => handleNodeHeaderPointerDown(e, node)}
                      >
                        <span className="vscript-node-title">
                          <span className="truncate">{spec.label}</span>
                          <span className="vscript-node-id">#{node.id}</span>
                        </span>
                        <span className="vscript-node-header-right">
                          {nodeDiags.length > 0 && (
                            <span
                              className={`vscript-node-err-badge ${
                                hasErr ? "" : "warning"
                              }`}
                              title={nodeDiags.map((d) => d.message).join("\n")}
                            >
                              ! {nodeDiags.length}
                            </span>
                          )}
                          <button
                            type="button"
                            className="vscript-node-del"
                            aria-label={`Delete node ${node.id}`}
                            title="Delete node"
                            onPointerDown={(e) => {
                              if (e.button === 1 || spaceHeldRef.current) return;
                              e.stopPropagation();
                            }}
                            onClick={() => {
                              mutateGraph((prev) => removeNode(prev, node.id));
                              if (selectedNodeId === node.id) {
                                setSelectedNodeId(null);
                              }
                            }}
                          >
                            ×
                          </button>
                        </span>
                      </header>

                      <div className="vscript-node-body">
                        {(spec.inputs.length > 0 || spec.outputs.length > 0) && (
                          <div className="vscript-pins-columns">
                            <div className="vscript-pins-col inputs">
                              {spec.inputs.map((pin) => {
                                const resolved = resolvePinKind(graph, node, pin);
                                const connected = isInputPinConnected(
                                  graph,
                                  node.id,
                                  pin.name,
                                );
                                const isPending =
                                  pendingWire?.nodeId === node.id &&
                                  pendingWire?.pinName === pin.name &&
                                  pendingWire?.direction === "input";
                                return (
                                  <div key={pin.name} className="vscript-pin-row">
                                    <button
                                      type="button"
                                      data-pin-key={`${node.id}:input:${pin.name}`}
                                      data-node-id={node.id}
                                      data-pin-dir="input"
                                      data-pin-name={pin.name}
                                      className={`vscript-pin-btn ${
                                        resolved === "exec" ? "exec" : ""
                                      } ${connected ? "connected" : ""} ${
                                        isPending ? "pending" : ""
                                      }`}
                                      style={{ color: PIN_COLORS[resolved] }}
                                      title={
                                        connected
                                          ? `${pin.label} (${resolved}) — click to disconnect`
                                          : `${pin.label} (${resolved}) — drag or click to wire`
                                      }
                                      onPointerDown={(e) =>
                                        handlePinPointerDown(
                                          e,
                                          node.id,
                                          pin.name,
                                          "input",
                                          resolved,
                                        )
                                      }
                                    />
                                    <span
                                      className={`vscript-pin-label ${
                                        connected ? "connected" : ""
                                      }`}
                                    >
                                      {pin.label}
                                    </span>
                                  </div>
                                );
                              })}
                            </div>

                            <div className="vscript-pins-col outputs">
                              {spec.outputs.map((pin) => {
                                const resolved = resolvePinKind(graph, node, pin);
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
                                  <div key={pin.name} className="vscript-pin-row">
                                    <span
                                      className={`vscript-pin-label ${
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
                                      className={`vscript-pin-btn ${
                                        resolved === "exec" ? "exec" : ""
                                      } ${connected ? "connected" : ""} ${
                                        isPending ? "pending" : ""
                                      }`}
                                      style={{ color: PIN_COLORS[resolved] }}
                                      title={`${pin.label} (${resolved}) — drag or click to wire`}
                                      onPointerDown={(e) =>
                                        handlePinPointerDown(
                                          e,
                                          node.id,
                                          pin.name,
                                          "output",
                                          resolved,
                                        )
                                      }
                                    />
                                  </div>
                                );
                              })}
                            </div>
                          </div>
                        )}

                        <NodeInlineFields
                          graph={graph}
                          node={node}
                          audioPaths={audioPaths}
                          prefabPaths={prefabPaths}
                          onPatchKind={(nextKind) =>
                            mutateGraph((prev) =>
                              updateNode(prev, node.id, (n) => ({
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

            {/* Diagnostics Drawer */}
            {allDiagnostics.length > 0 && (
              <section className="vscript-diags-panel" aria-label="Visual script diagnostics">
                <div className="vscript-diags-header">
                  <span>
                    Diagnostics ({allDiagnostics.length})
                  </span>
                  <span className="muted" style={{ fontWeight: 400 }}>
                    Click an item to focus its node
                  </span>
                </div>
                <div className="vscript-diags-list">
                  {allDiagnostics.map((diag, idx) => (
                    <button
                      key={`${diag.node_id ?? "global"}-${diag.line ?? 0}-${idx}`}
                      type="button"
                      className={`vscript-diag-item ${diag.severity}`}
                      onClick={() => {
                        if (diag.node_id) {
                          focusNode(diag.node_id);
                        } else if (diag.line) {
                          const mapped = nodeForLine(lineToNode, diag.line);
                          if (mapped) focusNode(mapped);
                        }
                      }}
                    >
                      {diag.severity === "error" ? (
                        <AlertCircle size={13} style={{ flexShrink: 0 }} />
                      ) : (
                        <AlertTriangle size={13} style={{ flexShrink: 0 }} />
                      )}
                      {diag.node_id && (
                        <span className="vscript-diag-chip">#{diag.node_id}</span>
                      )}
                      {diag.line != null && (
                        <span className="vscript-diag-chip">
                          L{diag.line}
                          {diag.column != null ? `:${diag.column}` : ""}
                        </span>
                      )}
                      {diag.entity_name && (
                        <span className="vscript-diag-chip">{diag.entity_name}</span>
                      )}
                      <span>{diag.message}</span>
                    </button>
                  ))}
                </div>
              </section>
            )}
          </div>

          {/* Right Collapsible Generated Rhai Preview Pane */}
          {showCodePane && (
            <aside className="vscript-code-pane" aria-label="Generated Rhai preview">
              <div className="vscript-code-header">
                <span>Generated Rhai</span>
                <span className="muted">{codeLines.length} lines</span>
              </div>
              <div className="vscript-code-body">
                {codeLines.length === 0 ? (
                  <div className="vscript-code-empty">
                    Click <strong>Compile</strong> to generate Rhai preview.
                  </div>
                ) : (
                  codeLines.map((lineText, idx) => {
                    const lineNum = idx + 1;
                    const mappedNode = nodeForLine(lineToNode, lineNum);
                    const isHighlighted = highlightedLines.has(lineNum);
                    const lineDiags = diagnosticsByLine.get(lineNum) ?? [];
                    const hasLineErr = lineDiags.some((d) => d.severity === "error");
                    const hasLineWarn = !hasLineErr && lineDiags.length > 0;
                    return (
                      <div
                        key={lineNum}
                        ref={(el) => {
                          if (el) codeLineRefs.current.set(lineNum, el);
                          else codeLineRefs.current.delete(lineNum);
                        }}
                        className={`vscript-code-line ${mappedNode ? "mapped" : ""} ${
                          isHighlighted ? "highlighted" : ""
                        } ${hasLineErr ? "line-error" : hasLineWarn ? "line-warning" : ""}`}
                        title={
                          lineDiags.length > 0
                            ? lineDiags.map((d) => d.message).join("\n")
                            : mappedNode
                              ? `Mapped to node #${mappedNode} — click to select`
                              : undefined
                        }
                        onClick={() => {
                          if (mappedNode) {
                            focusNode(mappedNode);
                          }
                        }}
                      >
                        <span className="vscript-code-ln">{lineNum}</span>
                        <span className="vscript-code-text">{lineText || " "}</span>
                      </div>
                    );
                  })
                )}
              </div>
            </aside>
          )}
        </div>
      )}
    </div>
  );
}
