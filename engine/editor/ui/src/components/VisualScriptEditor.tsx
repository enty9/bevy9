import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import {
  AlertCircle,
  AlertTriangle,
  ArrowLeft,
  ArrowRight,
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
import type {
  AssetRecord,
  VScriptDecompileResult,
  VScriptSaveResult,
} from "../protocol/types";
import {
  addEdge,
  addNode,
  addVariable,
  applyNewlineAutoIndent,
  applyQueuedGraphMutations,
  applyTabIndent,
  autoLayoutGraph,
  classifyBeforeInputEditKind,
  coerceLiteralType,
  createStarterGraph,
  createTextHistory,
  defaultLiteralForType,
  disconnectInputPin,
  getNodeSpec,
  isInputPinConnected,
  isValidIdentifier,
  lineNumberAtOffset,
  linesForNode,
  matchesShortcutKey,
  NODE_SPEC_LIST,
  nodeForLine,
  offsetForLine,
  PIN_COLORS,
  preserveNodePositions,
  pushTextHistory,
  redoTextHistory,
  removeEdge,
  removeNode,
  removeVariable,
  resolveDiagnosticNodeId,
  resolvePinKind,
  undoTextHistory,
  updateNode,
  updateNodePosition,
  updateTextHistorySelection,
  updateVariable,
  validateVisualGraph,
  VISUAL_BINARY_OPS,
  VISUAL_NODE_CATEGORIES,
  VISUAL_VAR_TYPES,
  type NodePositionOverride,
  type QueuedGraphMutation,
  type TextHistoryState,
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
  onSaved?: (
    result: VScriptSaveResult,
    meta?: { stillDirty?: boolean },
  ) => Promise<void> | void;
  onClose: () => void;
}

interface Point {
  x: number;
  y: number;
}

interface PendingWire {
  nodeId: string;
  nodeType: VisualNodeType;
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

type LiteralUpdater = (current: VisualLiteral) => VisualLiteral;

type NodeKindPatcher = <T extends VisualNodeType>(
  expectedType: T,
  updater: (
    current: Extract<VisualNodeKind, { type: T }>,
    liveGraph: VisualScriptGraph,
  ) => VisualNodeKind | null,
) => void;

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
  onChange: (updater: LiteralUpdater) => void;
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
            onChange={(e) => {
              const nextType = e.target.value as VisualVarType;
              onChange((cur) => coerceLiteralType(cur, nextType));
            }}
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
              onChange={(e) => {
                const checked = e.target.checked;
                onChange(() => ({ type: "bool", value: checked }));
              }}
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
            onChange={(e) => {
              const raw = e.target.value;
              onChange((cur) => ({
                type: "int",
                value: parseNumberOrZero(raw, cur.type === "int" ? cur.value : 0, true),
              }));
            }}
          />
        )}

        {value.type === "float" && (
          <input
            type="number"
            step="any"
            className="vscript-field-input"
            value={value.value}
            onChange={(e) => {
              const raw = e.target.value;
              onChange((cur) => ({
                type: "float",
                value: parseNumberOrZero(raw, cur.type === "float" ? cur.value : 0, false),
              }));
            }}
          />
        )}

        {value.type === "string" && (
          <input
            type="text"
            className="vscript-field-input"
            value={value.value}
            onChange={(e) => {
              const raw = e.target.value;
              onChange(() => ({ type: "string", value: raw }));
            }}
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
                const raw = e.target.value;
                onChange((cur) => {
                  const next: [number, number] =
                    cur.type === "vec2" ? [cur.value[0], cur.value[1]] : [0, 0];
                  next[idx] = parseNumberOrZero(raw, next[idx]);
                  return { type: "vec2", value: next };
                });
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
                const raw = e.target.value;
                onChange((cur) => {
                  const next: [number, number, number] =
                    cur.type === "vec3"
                      ? [cur.value[0], cur.value[1], cur.value[2]]
                      : [0, 0, 0];
                  next[idx] = parseNumberOrZero(raw, next[idx]);
                  return { type: "vec3", value: next };
                });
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
  onPatchKind: NodeKindPatcher;
}) {
  const kind = node.kind;
  const wired = (pin: string) => isInputPinConnected(graph, node.id, pin);

  const numRow = (
    label: string,
    val: number,
    onRawSet: (raw: string) => void,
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
          onChange={(e) => onRawSet(e.target.value)}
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
        (raw) =>
          onPatchKind("for_range", (cur) => ({
            ...cur,
            start: parseNumberOrZero(raw, cur.start, true),
          })),
        "start",
        true,
      );
      const e = numRow(
        "End",
        kind.end,
        (raw) =>
          onPatchKind("for_range", (cur) => ({
            ...cur,
            end: parseNumberOrZero(raw, cur.end, true),
          })),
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
            onChange={(e) => {
              const nextName = e.target.value;
              onPatchKind("get_var", (cur) => ({ ...cur, name: nextName }));
            }}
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
                onPatchKind("set_var", (cur, liveGraph) => {
                  const matched = liveGraph.variables.find((v) => v.name === nextName);
                  return {
                    ...cur,
                    name: nextName,
                    value: matched
                      ? coerceLiteralType(cur.value, matched.var_type)
                      : cur.value,
                  };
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
                onChange={(updateLit) =>
                  onPatchKind("set_var", (cur) => ({
                    ...cur,
                    value: updateLit(cur.value),
                  }))
                }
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
          {textRow("Prop", kind.name, (name) =>
            onPatchKind("get_prop", (cur) => ({ ...cur, name })),
          )}
          <div className="vscript-field-row">
            <span className="vscript-field-label">Default</span>
            <LiteralValueControl
              value={kind.default_value}
              allowTypeChange
              onChange={(updateLit) =>
                onPatchKind("get_prop", (cur) => ({
                  ...cur,
                  default_value: updateLit(cur.default_value),
                }))
              }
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
            onChange={(updateLit) =>
              onPatchKind("literal", (cur) => ({
                ...cur,
                value: updateLit(cur.value),
              }))
            }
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
              onChange={(e) => {
                const op = e.target.value as VisualBinaryOp;
                onPatchKind("binary_op", (cur) => ({ ...cur, op }));
              }}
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
                onChange={(updateLit) =>
                  onPatchKind("binary_op", (cur) => ({
                    ...cur,
                    a: updateLit(cur.a),
                  }))
                }
              />
            </div>
          )}
          {!wired("b") && (
            <div className="vscript-field-row">
              <span className="vscript-field-label">B</span>
              <LiteralValueControl
                value={kind.b}
                allowTypeChange
                onChange={(updateLit) =>
                  onPatchKind("binary_op", (cur) => ({
                    ...cur,
                    b: updateLit(cur.b),
                  }))
                }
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
                onChange={(e) => {
                  const checked = e.target.checked;
                  onPatchKind("not", (cur) => ({ ...cur, value: checked }));
                }}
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
      const nodeType = kind.type;
      const rx = numRow(
        "X",
        kind.x,
        (raw) =>
          onPatchKind(nodeType, (cur) => ({
            ...cur,
            x: parseNumberOrZero(raw, cur.x),
          })),
        "x",
      );
      const ry = numRow(
        "Y",
        kind.y,
        (raw) =>
          onPatchKind(nodeType, (cur) => ({
            ...cur,
            y: parseNumberOrZero(raw, cur.y),
          })),
        "y",
      );
      if (rx || ry) content = <>{rx}{ry}</>;
      break;
    }

    case "make_vec3":
    case "apply_impulse_3d":
    case "move_character_3d": {
      const nodeType = kind.type;
      const rx = numRow(
        "X",
        kind.x,
        (raw) =>
          onPatchKind(nodeType, (cur) => ({
            ...cur,
            x: parseNumberOrZero(raw, cur.x),
          })),
        "x",
      );
      const ry = numRow(
        "Y",
        kind.y,
        (raw) =>
          onPatchKind(nodeType, (cur) => ({
            ...cur,
            y: parseNumberOrZero(raw, cur.y),
          })),
        "y",
      );
      const rz = numRow(
        "Z",
        kind.z,
        (raw) =>
          onPatchKind(nodeType, (cur) => ({
            ...cur,
            z: parseNumberOrZero(raw, cur.z),
          })),
        "z",
      );
      if (rx || ry || rz) content = <>{rx}{ry}{rz}</>;
      break;
    }

    case "translate": {
      if (!wired("delta")) {
        const rx = numRow(
          "X",
          kind.x,
          (raw) =>
            onPatchKind("translate", (cur) => ({
              ...cur,
              x: parseNumberOrZero(raw, cur.x),
            })),
          "x",
        );
        const ry = numRow(
          "Y",
          kind.y,
          (raw) =>
            onPatchKind("translate", (cur) => ({
              ...cur,
              y: parseNumberOrZero(raw, cur.y),
            })),
          "y",
        );
        const rz = numRow(
          "Z",
          kind.z,
          (raw) =>
            onPatchKind("translate", (cur) => ({
              ...cur,
              z: parseNumberOrZero(raw, cur.z),
            })),
          "z",
        );
        if (rx || ry || rz) content = <>{rx}{ry}{rz}</>;
      }
      break;
    }

    case "set_position": {
      if (!wired("pos")) {
        const rx = numRow(
          "X",
          kind.x,
          (raw) =>
            onPatchKind("set_position", (cur) => ({
              ...cur,
              x: parseNumberOrZero(raw, cur.x),
            })),
          "x",
        );
        const ry = numRow(
          "Y",
          kind.y,
          (raw) =>
            onPatchKind("set_position", (cur) => ({
              ...cur,
              y: parseNumberOrZero(raw, cur.y),
            })),
          "y",
        );
        const rz = numRow(
          "Z",
          kind.z,
          (raw) =>
            onPatchKind("set_position", (cur) => ({
              ...cur,
              z: parseNumberOrZero(raw, cur.z),
            })),
          "z",
        );
        if (rx || ry || rz) content = <>{rx}{ry}{rz}</>;
      }
      break;
    }

    case "rotate_y":
      content = numRow(
        "Radians",
        kind.radians,
        (raw) =>
          onPatchKind("rotate_y", (cur) => ({
            ...cur,
            radians: parseNumberOrZero(raw, cur.radians),
          })),
        "radians",
      );
      break;

    case "get_field":
      content = (
        <>
          {textRow("Comp", kind.component, (component) =>
            onPatchKind("get_field", (cur) => ({ ...cur, component })),
          )}
          {textRow("Field", kind.field, (field) =>
            onPatchKind("get_field", (cur) => ({ ...cur, field })),
          )}
        </>
      );
      break;

    case "set_field":
      content = (
        <>
          {textRow("Comp", kind.component, (component) =>
            onPatchKind("set_field", (cur) => ({ ...cur, component })),
          )}
          {textRow("Field", kind.field, (field) =>
            onPatchKind("set_field", (cur) => ({ ...cur, field })),
          )}
          {!wired("value") && (
            <div className="vscript-field-row">
              <span className="vscript-field-label">Value</span>
              <LiteralValueControl
                value={kind.value}
                allowTypeChange
                onChange={(updateLit) =>
                  onPatchKind("set_field", (cur) => ({
                    ...cur,
                    value: updateLit(cur.value),
                  }))
                }
              />
            </div>
          )}
        </>
      );
      break;

    case "input_pressed":
    case "input_just_pressed":
    case "input_axis_1d":
    case "input_axis_2d": {
      const nodeType = kind.type;
      content = textRow("Action", kind.action, (action) =>
        onPatchKind(nodeType, (cur) => ({ ...cur, action })),
      );
      break;
    }

    case "raycast_3d": {
      const originRow = !wired("origin") ? (
        <div className="vscript-field-row">
          <span className="vscript-field-label">Origin</span>
          <div className="vscript-vec-inputs">
            <input
              type="number"
              step="any"
              title="Origin X"
              value={kind.ox}
              onChange={(e) => {
                const raw = e.target.value;
                onPatchKind("raycast_3d", (cur) => ({
                  ...cur,
                  ox: parseNumberOrZero(raw, cur.ox),
                }));
              }}
            />
            <input
              type="number"
              step="any"
              title="Origin Y"
              value={kind.oy}
              onChange={(e) => {
                const raw = e.target.value;
                onPatchKind("raycast_3d", (cur) => ({
                  ...cur,
                  oy: parseNumberOrZero(raw, cur.oy),
                }));
              }}
            />
            <input
              type="number"
              step="any"
              title="Origin Z"
              value={kind.oz}
              onChange={(e) => {
                const raw = e.target.value;
                onPatchKind("raycast_3d", (cur) => ({
                  ...cur,
                  oz: parseNumberOrZero(raw, cur.oz),
                }));
              }}
            />
          </div>
        </div>
      ) : null;
      const dirRow = !wired("direction") ? (
        <div className="vscript-field-row">
          <span className="vscript-field-label">Dir</span>
          <div className="vscript-vec-inputs">
            <input
              type="number"
              step="any"
              title="Direction X"
              value={kind.dx}
              onChange={(e) => {
                const raw = e.target.value;
                onPatchKind("raycast_3d", (cur) => ({
                  ...cur,
                  dx: parseNumberOrZero(raw, cur.dx),
                }));
              }}
            />
            <input
              type="number"
              step="any"
              title="Direction Y"
              value={kind.dy}
              onChange={(e) => {
                const raw = e.target.value;
                onPatchKind("raycast_3d", (cur) => ({
                  ...cur,
                  dy: parseNumberOrZero(raw, cur.dy),
                }));
              }}
            />
            <input
              type="number"
              step="any"
              title="Direction Z"
              value={kind.dz}
              onChange={(e) => {
                const raw = e.target.value;
                onPatchKind("raycast_3d", (cur) => ({
                  ...cur,
                  dz: parseNumberOrZero(raw, cur.dz),
                }));
              }}
            />
          </div>
        </div>
      ) : null;
      const distRow = numRow(
        "Max Dist",
        kind.max_distance,
        (raw) =>
          onPatchKind("raycast_3d", (cur) => ({
            ...cur,
            max_distance: parseNumberOrZero(raw, cur.max_distance),
          })),
        "max_distance",
      );
      if (originRow || dirRow || distRow) {
        content = (
          <>
            {originRow}
            {dirRow}
            {distRow}
          </>
        );
      }
      break;
    }

    case "play_audio":
      content = textRow(
        "Clip",
        kind.clip,
        (clip) => onPatchKind("play_audio", (cur) => ({ ...cur, clip })),
        "clip",
        audioPaths.length > 0 ? "vscript-audio-datalist" : undefined,
      );
      break;

    case "play_sprite_animation":
    case "play_model_animation": {
      const nodeType = kind.type;
      content = textRow(
        "State",
        kind.state,
        (state) => onPatchKind(nodeType, (cur) => ({ ...cur, state })),
        "state",
      );
      break;
    }

    case "emit_event":
      content = (
        <>
          {textRow("Name", kind.name, (name) =>
            onPatchKind("emit_event", (cur) => ({ ...cur, name })),
          )}
          {textRow(
            "Payload",
            kind.payload,
            (payload) => onPatchKind("emit_event", (cur) => ({ ...cur, payload })),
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
            (path) => onPatchKind("spawn_prefab", (cur) => ({ ...cur, path })),
            undefined,
            prefabPaths.length > 0 ? "vscript-prefab-datalist" : undefined,
          )}
          {numRow(
            "X",
            kind.x,
            (raw) =>
              onPatchKind("spawn_prefab", (cur) => ({
                ...cur,
                x: parseNumberOrZero(raw, cur.x),
              })),
            "x",
          )}
          {numRow(
            "Y",
            kind.y,
            (raw) =>
              onPatchKind("spawn_prefab", (cur) => ({
                ...cur,
                y: parseNumberOrZero(raw, cur.y),
              })),
            "y",
          )}
          {numRow(
            "Z",
            kind.z,
            (raw) =>
              onPatchKind("spawn_prefab", (cur) => ({
                ...cur,
                z: parseNumberOrZero(raw, cur.z),
              })),
            "z",
          )}
        </>
      );
      break;

    case "log":
      content = textRow(
        "Message",
        kind.message,
        (message) => onPatchKind("log", (cur) => ({ ...cur, message })),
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
  const [loadError, setLoadError] = useState<string | null>(null);
  const [reloadSeq, setReloadSeq] = useState(0);
  const [hasGraphOnDisk, setHasGraphOnDisk] = useState(!isNewScript);
  const [dirty, setDirty] = useState(isNewScript);
  const [busy, setBusy] = useState(false);
  const [compiling, setCompiling] = useState(false);
  const [bannerError, setBannerError] = useState<string | null>(null);
  const [infoNote, setInfoNote] = useState<string | null>(
    isNewScript ? "New visual script — click Save & Compile (Ctrl+S) to create it." : null,
  );

  const [rhaiSource, setRhaiSource] = useState("");
  const [codeRev, setCodeRev] = useState(0);
  const [selectionApplyRev, setSelectionApplyRev] = useState(0);
  const [editOrigin, setEditOrigin] = useState<"graph" | "code">("graph");
  const [syncState, setSyncState] = useState<"synced" | "syncing" | "error">("synced");
  const [cursorLine, setCursorLine] = useState<number | null>(null);
  const [codePaneWidth, setCodePaneWidth] = useState(390);
  const [isResizingCodePane, setIsResizingCodePane] = useState(false);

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

  const initKey = `${initialAssetUuid ?? ""}::${initialScriptPath}`;

  const canvasRef = useRef<HTMLDivElement | null>(null);
  const codeTextareaRef = useRef<HTMLTextAreaElement | null>(null);
  const codeGutterTrackRef = useRef<HTMLDivElement | null>(null);
  const codeBackdropTrackRef = useRef<HTMLDivElement | null>(null);
  const brpClientRef = useRef(brpClient);
  brpClientRef.current = brpClient;
  const busyRef = useRef(busy);
  busyRef.current = busy;
  const panRef = useRef(pan);
  panRef.current = pan;
  const zoomRef = useRef(zoom);
  zoomRef.current = zoom;
  const graphRef = useRef(graph);
  graphRef.current = graph;
  const loadedRef = useRef(loaded);
  loadedRef.current = loaded;
  const rhaiSourceRef = useRef(rhaiSource);
  rhaiSourceRef.current = rhaiSource;
  const lineToNodeRef = useRef(lineToNode);
  lineToNodeRef.current = lineToNode;
  const showCodePaneRef = useRef(showCodePane);
  showCodePaneRef.current = showCodePane;
  const editOriginRef = useRef<"graph" | "code">(editOrigin);
  editOriginRef.current = editOrigin;
  const spaceHeldRef = useRef(false);
  const spawnOffsetRef = useRef(0);
  const syncEpochRef = useRef(0);
  const flushEpochRef = useRef<number | null>(null);
  const pendingFlushMutationsRef = useRef<QueuedGraphMutation[]>([]);
  const lastSyncedCodeRef = useRef<string | null>(null);
  const initializedKeyRef = useRef<string | null>(null);
  const prevBrpClientRef = useRef<BrpClient | null>(brpClient);
  const codeHistoryRef = useRef<TextHistoryState>(createTextHistory(""));
  const historyInitializedRef = useRef(false);
  const pendingBeforeInputRef = useRef<{
    inputType: string;
    preStart: number;
    preEnd: number;
  } | null>(null);
  const isComposingRef = useRef(false);
  const compositionPreSelectionRef = useRef<{ start: number; end: number } | null>(null);
  const lastCodeScrollTopRef = useRef(0);
  const wasCodeVisibleRef = useRef(false);
  const pendingSelectionRef = useRef<{
    start: number;
    end: number;
    ensureVisible?: boolean;
  } | null>(null);
  const isDraggingNodeRef = useRef(false);
  const pendingDecompileAfterDragRef = useRef(false);
  const positionRevRef = useRef(0);
  const positionOverridesRef = useRef<Map<string, NodePositionOverride>>(new Map());
  const mountedRef = useRef(true);
  const onStateChangeRef = useRef(onStateChange);
  onStateChangeRef.current = onStateChange;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      isDraggingNodeRef.current = false;
      pendingDecompileAfterDragRef.current = false;
      flushEpochRef.current = null;
      pendingFlushMutationsRef.current.length = 0;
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

  const bumpSyncEpoch = useCallback((): number => {
    flushEpochRef.current = null;
    if (pendingFlushMutationsRef.current.length > 0) {
      const dropped = pendingFlushMutationsRef.current.splice(0);
      for (const item of dropped) {
        item.onRejected?.();
      }
    }
    syncEpochRef.current += 1;
    return syncEpochRef.current;
  }, []);

  const resetCodeHistory = useCallback((text: string, initialized: boolean) => {
    codeHistoryRef.current = createTextHistory(text, 0, 0);
    historyInitializedRef.current = initialized;
    pendingBeforeInputRef.current = null;
    isComposingRef.current = false;
    compositionPreSelectionRef.current = null;
  }, []);

  const recordExternalCodeUpdate = useCallback((nextText: string) => {
    if (!historyInitializedRef.current) {
      codeHistoryRef.current = createTextHistory(nextText, 0, 0);
      historyInitializedRef.current = true;
      return;
    }
    const ta = codeTextareaRef.current;
    const activeInTextarea = Boolean(ta && document.activeElement === ta);
    const curStart = Math.min(
      activeInTextarea
        ? (ta?.selectionStart ?? 0)
        : codeHistoryRef.current.present.selectionStart,
      nextText.length,
    );
    const curEnd = Math.min(
      activeInTextarea
        ? (ta?.selectionEnd ?? curStart)
        : codeHistoryRef.current.present.selectionEnd,
      nextText.length,
    );
    codeHistoryRef.current = pushTextHistory(
      codeHistoryRef.current,
      {
        text: nextText,
        selectionStart: curStart,
        selectionEnd: Math.max(curStart, curEnd),
      },
      "external",
    );
  }, []);

  const applyLineToNode = useCallback((nextMap: Record<string, string>) => {
    lineToNodeRef.current = nextMap;
    setLineToNode(nextMap);
  }, []);

  const applyPreservedPositions = useCallback(
    (targetGraph: VisualScriptGraph): VisualScriptGraph => {
      if (positionOverridesRef.current.size === 0) {
        return targetGraph;
      }
      const next = preserveNodePositions(targetGraph, positionOverridesRef.current);
      // Prune overrides for nodes that no longer exist or changed kind after decompilation.
      const nodeTypes = new Map(targetGraph.nodes.map((n) => [n.id, n.kind.type]));
      for (const [nodeId, override] of positionOverridesRef.current.entries()) {
        const liveType = nodeTypes.get(nodeId);
        if (
          liveType === undefined ||
          (override.nodeType !== undefined && override.nodeType !== liveType)
        ) {
          positionOverridesRef.current.delete(nodeId);
        }
      }
      return next;
    },
    [],
  );

  const runCompile = useCallback(
    async (targetGraph: VisualScriptGraph, explicitEpoch?: number) => {
      if (!brpClient) {
        const localDiags = validateVisualGraph(targetGraph);
        setCompileDiagnostics(localDiags);
        lastSyncedCodeRef.current = null;
        setCompiling(false);
        setSyncState(localDiags.some((d) => d.severity === "error") ? "error" : "synced");
        return;
      }
      const epoch = explicitEpoch ?? bumpSyncEpoch();
      editOriginRef.current = "graph";
      setEditOrigin("graph");
      setCompiling(true);
      setSyncState("syncing");
      try {
        const res = await brpClient.vscriptCompile({ graph: targetGraph });
        if (!mountedRef.current || syncEpochRef.current !== epoch) return;
        const nextSource = res.rhai_source ?? "";
        // Never wipe the user's code pane when pre-codegen graph validation fails with empty source.
        if (res.ok || nextSource.length > 0) {
          rhaiSourceRef.current = nextSource;
          setRhaiSource(nextSource);
          applyLineToNode(res.line_to_node ?? {});
          recordExternalCodeUpdate(nextSource);
        }
        setCompileDiagnostics(res.diagnostics ?? []);
        lastSyncedCodeRef.current = res.ok ? nextSource : null;
        setSyncState(res.ok ? "synced" : "error");
        setBannerError(null);
      } catch (err) {
        if (!mountedRef.current || syncEpochRef.current !== epoch) return;
        setCompileDiagnostics(validateVisualGraph(targetGraph));
        lastSyncedCodeRef.current = null;
        setSyncState("error");
        setBannerError(`Compile request failed: ${errorMessage(err)}`);
      } finally {
        if (mountedRef.current && syncEpochRef.current === epoch) {
          setCompiling(false);
        }
      }
    },
    [applyLineToNode, brpClient, bumpSyncEpoch, recordExternalCodeUpdate],
  );

  const applyGraphMutation = useCallback(
    (
      updater: (prev: VisualScriptGraph) => VisualScriptGraph | null,
      onApplied?: (next: VisualScriptGraph) => void,
      onRejected?: () => void,
    ) => {
      if (!loadedRef.current) {
        onRejected?.();
        return;
      }
      const hasUnsyncedCode =
        editOriginRef.current === "code" &&
        lastSyncedCodeRef.current !== rhaiSourceRef.current;

      if (hasUnsyncedCode && !brpClient) {
        onRejected?.();
        setSyncState("error");
        setBannerError(
          "Engine host is disconnected — reconnect to sync Rhai code before editing the graph.",
        );
        return;
      }

      if (!hasUnsyncedCode) {
        const next = updater(graphRef.current);
        if (!next) {
          onRejected?.();
          return;
        }
        bumpSyncEpoch();
        setCompiling(false);
        editOriginRef.current = "graph";
        setEditOrigin("graph");
        lastSyncedCodeRef.current = null;
        graphRef.current = next;
        setGraph(next);
        setDirty(true);
        setGraphRev((r) => r + 1);
        onApplied?.(next);
        return;
      }

      // Queue onto an already in-flight flush so rapid concurrent graph edits are all applied
      // sequentially once the single `vscriptDecompile` resolves.
      if (flushEpochRef.current !== null && flushEpochRef.current === syncEpochRef.current) {
        pendingFlushMutationsRef.current.push({ updater, onApplied, onRejected });
        return;
      }

      // Flush pending Rhai code edits into the graph first so rapid Code -> Graph switching
      // never silently overwrites the user's typed code with a stale graph.
      const epoch = bumpSyncEpoch();
      flushEpochRef.current = epoch;
      pendingFlushMutationsRef.current.push({ updater, onApplied, onRejected });
      const pendingSource = rhaiSourceRef.current;
      const existingGraph = graphRef.current;
      setCompiling(true);
      setSyncState("syncing");
      void (async () => {
        try {
          const decompiled = await brpClient!.vscriptDecompile({
            rhai_source: pendingSource,
            existing_graph: existingGraph,
          });
          if (!mountedRef.current || syncEpochRef.current !== epoch) return;
          flushEpochRef.current = null;
          const queued = pendingFlushMutationsRef.current.splice(0);
          setCompileDiagnostics(decompiled.diagnostics ?? []);
          if (!decompiled.ok) {
            // Preserve the last valid lineToNode map aligned with the displayed graph.
            for (const item of queued) {
              item.onRejected?.();
            }
            lastSyncedCodeRef.current = null;
            setSyncState("error");
            setCompiling(false);
            setBannerError(
              "Rhai code has unsynced errors — fix highlighted lines or click 'Code →' to reset code from the current graph before editing nodes.",
            );
            return;
          }
          const resolvedGraph = applyPreservedPositions(decompiled.graph);
          lastSyncedCodeRef.current = pendingSource;
          applyLineToNode(decompiled.line_to_node ?? {});
          const folded = applyQueuedGraphMutations(resolvedGraph, queued);
          for (const cb of folded.rejectedCallbacks) {
            cb();
          }
          if (!folded.mutated) {
            graphRef.current = resolvedGraph;
            setGraph(resolvedGraph);
            setSelectedNodeId((cur) =>
              cur && resolvedGraph.nodes.some((n) => n.id === cur) ? cur : null,
            );
            setSyncState("synced");
            setCompiling(false);
            return;
          }
          graphRef.current = folded.graph;
          setGraph(folded.graph);
          editOriginRef.current = "graph";
          setEditOrigin("graph");
          lastSyncedCodeRef.current = null;
          setDirty(true);
          for (const cb of folded.appliedCallbacks) {
            cb();
          }
          void runCompile(folded.graph, epoch);
        } catch (err) {
          if (!mountedRef.current || syncEpochRef.current !== epoch) return;
          flushEpochRef.current = null;
          const queued = pendingFlushMutationsRef.current.splice(0);
          for (const item of queued) {
            item.onRejected?.();
          }
          setSyncState("error");
          setCompiling(false);
          setBannerError(`Rhai parse request failed: ${errorMessage(err)}`);
        }
      })();
    },
    [applyLineToNode, applyPreservedPositions, brpClient, bumpSyncEpoch, runCompile],
  );

  const commitCodeEdit = useCallback(
    (nextText: string, caretOffset?: number) => {
      bumpSyncEpoch();
      setCompiling(false);
      editOriginRef.current = "code";
      setEditOrigin("code");
      rhaiSourceRef.current = nextText;
      setRhaiSource(nextText);
      if (caretOffset !== undefined) {
        setCursorLine(lineNumberAtOffset(nextText, caretOffset));
      }
      setDirty(true);
      setCodeRev((r) => r + 1);
    },
    [bumpSyncEpoch],
  );

  const runDecompile = useCallback(
    async (
      sourceText: string,
      existingGraph: VisualScriptGraph | null,
      explicitEpoch?: number,
      replaceOnError = false,
    ): Promise<VScriptDecompileResult | null> => {
      if (!brpClient) {
        setCompiling(false);
        setSyncState("error");
        setBannerError("Engine host is disconnected — cannot sync Rhai code to graph.");
        return null;
      }
      const epoch = explicitEpoch ?? bumpSyncEpoch();
      editOriginRef.current = "code";
      setEditOrigin("code");
      setCompiling(true);
      setSyncState("syncing");
      try {
        const res = await brpClient.vscriptDecompile({
          rhai_source: sourceText,
          existing_graph: existingGraph,
        });
        if (!mountedRef.current || syncEpochRef.current !== epoch) return null;
        if (isDraggingNodeRef.current) {
          // Do not replace canvas nodes mid-drag; re-run once the user releases the node.
          pendingDecompileAfterDragRef.current = true;
          return null;
        }
        setCompileDiagnostics(res.diagnostics ?? []);
        setBannerError(null);
        if (res.ok || replaceOnError) {
          const resolvedGraph = applyPreservedPositions(res.graph);
          graphRef.current = resolvedGraph;
          setGraph(resolvedGraph);
          applyLineToNode(res.line_to_node ?? {});
          if (res.ok) {
            lastSyncedCodeRef.current = sourceText;
            const ta = codeTextareaRef.current;
            if (ta && document.activeElement === ta) {
              const ln = lineNumberAtOffset(ta.value, ta.selectionStart);
              const mapped = nodeForLine(res.line_to_node, ln);
              if (mapped && resolvedGraph.nodes.some((n) => n.id === mapped)) {
                setSelectedNodeId(mapped);
              }
            }
          } else {
            lastSyncedCodeRef.current = null;
          }
        } else {
          // Keep the last valid graph and its matching lineToNode mapping intact.
          lastSyncedCodeRef.current = null;
        }
        setSyncState(res.ok ? "synced" : "error");
        return res;
      } catch (err) {
        if (!mountedRef.current || syncEpochRef.current !== epoch) return null;
        setSyncState("error");
        setBannerError(`Rhai parse request failed: ${errorMessage(err)}`);
        return null;
      } finally {
        if (mountedRef.current && syncEpochRef.current === epoch) {
          setCompiling(false);
        }
      }
    },
    [applyLineToNode, applyPreservedPositions, brpClient, bumpSyncEpoch],
  );

  const runDecompileRef = useRef(runDecompile);
  runDecompileRef.current = runDecompile;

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

  // Initial load from disk (or starter graph for new scripts).
  // Once initialized for this script identity, do not reset edited/saved code or graphs
  // on host reconnect or when `isNewScript` transitions to false after saving.
  useEffect(() => {
    let live = true;
    const prevClient = prevBrpClientRef.current;
    prevBrpClientRef.current = brpClient;
    const brpClientChanged = prevClient !== brpClient;

    async function init() {
      if (initializedKeyRef.current === initKey) {
        if (brpClientChanged && brpClient) {
          if (
            editOriginRef.current === "code" &&
            lastSyncedCodeRef.current !== rhaiSourceRef.current
          ) {
            void runDecompile(rhaiSourceRef.current, graphRef.current);
          } else if (
            editOriginRef.current === "graph" &&
            lastSyncedCodeRef.current === null
          ) {
            void runCompile(graphRef.current);
          }
        }
        return;
      }

      bumpSyncEpoch();
      positionOverridesRef.current.clear();
      positionRevRef.current += 1;

      if (isNewScript) {
        initializedKeyRef.current = initKey;
        const starter = createStarterGraph();
        graphRef.current = starter;
        rhaiSourceRef.current = "";
        applyLineToNode({});
        lastSyncedCodeRef.current = null;
        editOriginRef.current = "graph";
        resetCodeHistory("", false);
        setBusy(false);
        setEditOrigin("graph");
        setGraph(starter);
        setRhaiSource("");
        setLoadError(null);
        setLoaded(true);
        if (brpClient) {
          await runCompile(starter);
        } else {
          setCompileDiagnostics(validateVisualGraph(starter));
        }
        return;
      }

      if (!brpClient) {
        const msg =
          "Engine host is disconnected — reconnect to load this visual script.";
        setBusy(false);
        setLoaded(false);
        setLoadError(msg);
        setBannerError(null);
        return;
      }

      setLoaded(false);
      setBusy(true);
      setLoadError(null);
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

        const runtimeDiags =
          diagRes?.diagnostics ??
          (!loadRes.has_graph ? (loadRes.diagnostics ?? []) : []);
        const runtimeKeys = new Set(
          runtimeDiags.map(
            (d) => `${d.severity}|${d.node_id ?? ""}|${d.line ?? ""}|${d.message}`,
          ),
        );

        setScriptPath(loadRes.script_path || initialScriptPath);
        setAssetUuid(loadRes.asset_uuid ?? initialAssetUuid);
        setHasGraphOnDisk(loadRes.has_graph);
        setRuntimeDiagnostics(runtimeDiags);

        if (loadRes.has_graph) {
          const initialCompileDiags = (loadRes.diagnostics ?? []).filter(
            (d) =>
              d.entity_name == null &&
              !runtimeKeys.has(
                `${d.severity}|${d.node_id ?? ""}|${d.line ?? ""}|${d.message}`,
              ),
          );
          const hasInitialErr = initialCompileDiags.some((d) => d.severity === "error");
          const loadedSource = loadRes.rhai_source ?? "";
          initializedKeyRef.current = initKey;
          graphRef.current = loadRes.graph;
          rhaiSourceRef.current = loadedSource;
          lastSyncedCodeRef.current = hasInitialErr ? null : loadedSource;
          editOriginRef.current = "graph";
          resetCodeHistory(loadedSource, true);
          setEditOrigin("graph");
          setGraph(loadRes.graph);
          setRhaiSource(loadedSource);
          applyLineToNode(loadRes.line_to_node ?? {});
          setCompileDiagnostics(initialCompileDiags);
          setSyncState(hasInitialErr ? "error" : "synced");
          setDirty(false);
          setInfoNote(null);
          setLoadError(null);
          setLoaded(true);
        } else if ((loadRes.rhai_source ?? "").trim().length > 0) {
          // Existing .rhai script without a companion .vscript.ron: reconstruct its visual graph!
          const diskSource = loadRes.rhai_source;
          const decompiled = await brpClient.vscriptDecompile({
            rhai_source: diskSource,
            existing_graph: null,
          });
          if (!live || !mountedRef.current) return;
          initializedKeyRef.current = initKey;
          rhaiSourceRef.current = diskSource;
          graphRef.current = decompiled.graph;
          editOriginRef.current = "code";
          resetCodeHistory(diskSource, true);
          setEditOrigin("code");
          setRhaiSource(diskSource);
          setGraph(decompiled.graph);
          applyLineToNode(decompiled.line_to_node ?? {});
          setCompileDiagnostics(decompiled.diagnostics ?? []);
          lastSyncedCodeRef.current = decompiled.ok ? diskSource : null;
          setSyncState(decompiled.ok ? "synced" : "error");
          setDirty(false);
          setInfoNote(
            decompiled.ok
              ? "Reconstructed visual graph from existing .rhai script — Save & Compile to create companion .vscript.ron."
              : "Loaded existing .rhai script (some constructs are outside the visual node set — see Diagnostics).",
          );
          setLoadError(null);
          setLoaded(true);
        } else {
          const starter = createStarterGraph();
          initializedKeyRef.current = initKey;
          graphRef.current = starter;
          rhaiSourceRef.current = "";
          lastSyncedCodeRef.current = null;
          editOriginRef.current = "graph";
          resetCodeHistory("", false);
          setEditOrigin("graph");
          setGraph(starter);
          setRhaiSource("");
          applyLineToNode({});
          setCompileDiagnostics([]);
          setDirty(true);
          setInfoNote(
            "No .vscript.ron graph existed for this script yet. Loaded a starter graph — Save & Compile to save.",
          );
          setLoadError(null);
          setLoaded(true);
          void runCompile(starter);
        }
      } catch (err) {
        if (!live || !mountedRef.current) return;
        const msg = `Failed to load visual script: ${errorMessage(err)}`;
        setLoaded(false);
        setLoadError(msg);
        setBannerError(null);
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
  }, [
    applyLineToNode,
    brpClient,
    bumpSyncEpoch,
    initKey,
    initialAssetUuid,
    initialScriptPath,
    isNewScript,
    reloadSeq,
    resetCodeHistory,
    runCompile,
    runDecompile,
  ]);

  // Debounced live compile on graph edits (Graph -> Rhai)
  useEffect(() => {
    if (!loaded || graphRev === 0 || editOriginRef.current !== "graph") return;
    const epoch = syncEpochRef.current;
    const timer = window.setTimeout(() => {
      if (syncEpochRef.current !== epoch || editOriginRef.current !== "graph") return;
      void runCompile(graphRef.current, epoch);
    }, 300);
    return () => window.clearTimeout(timer);
  }, [graphRev, loaded, runCompile]);

  // Debounced live decompile on code edits (Rhai -> Graph)
  useEffect(() => {
    if (!loaded || codeRev === 0 || editOriginRef.current !== "code") return;
    const epoch = syncEpochRef.current;
    const timer = window.setTimeout(() => {
      if (syncEpochRef.current !== epoch || editOriginRef.current !== "code") return;
      if (isDraggingNodeRef.current) {
        pendingDecompileAfterDragRef.current = true;
        return;
      }
      void runDecompile(rhaiSourceRef.current, graphRef.current, epoch);
    }, 300);
    return () => window.clearTimeout(timer);
  }, [codeRev, loaded, runDecompile]);

  // Refresh diagnostics when switching back to tab or when PIE state changes
  useEffect(() => {
    if (!loaded || !brpClient) return;
    if (active || pieActive) {
      void refreshDiagnostics();
    }
  }, [active, pieActive, loaded, brpClient, refreshDiagnostics]);

  // Poll live PIE runtime diagnostics while PIE is active and this tab is visible
  useEffect(() => {
    if (!loaded || !brpClient || !pieActive || !active) return;
    const interval = window.setInterval(() => {
      void refreshDiagnostics();
    }, 900);
    return () => window.clearInterval(interval);
  }, [loaded, brpClient, pieActive, active, refreshDiagnostics]);

  const handleSave = useCallback(async () => {
    if (!brpClient || busy || !loaded) return;
    setBusy(true);
    setBannerError(null);
    const saveEpoch = bumpSyncEpoch();
    try {
      let graphToSave = graphRef.current;
      if (
        editOriginRef.current === "code" &&
        lastSyncedCodeRef.current !== rhaiSourceRef.current
      ) {
        const decompiled = await brpClient.vscriptDecompile({
          rhai_source: rhaiSourceRef.current,
          existing_graph: graphRef.current,
        });
        if (!mountedRef.current || syncEpochRef.current !== saveEpoch) return;
        setCompileDiagnostics(decompiled.diagnostics ?? []);
        if (!decompiled.ok) {
          // Keep last valid lineToNode aligned with the displayed graph.
          lastSyncedCodeRef.current = null;
          setSyncState("error");
          setBannerError(
            "Save blocked due to Rhai code errors. Fix highlighted lines and try again.",
          );
          return;
        }
        const resolvedGraph = applyPreservedPositions(decompiled.graph);
        lastSyncedCodeRef.current = rhaiSourceRef.current;
        applyLineToNode(decompiled.line_to_node ?? {});
        graphToSave = resolvedGraph;
        graphRef.current = resolvedGraph;
        setGraph(resolvedGraph);
      }

      const res = await brpClient.vscriptSave({
        asset_uuid: assetUuid,
        script_path: scriptPath,
        graph: graphToSave,
      });
      if (!mountedRef.current) return;
      const superseded = syncEpochRef.current !== saveEpoch;
      if (superseded) {
        // User made a newer edit while save was in flight: preserve their newer edits and dirty flag,
        // while still recording persisted identity/disk status and notifying App tabs.
        if (res.saved) {
          initializedKeyRef.current = initKey;
          setAssetUuid(res.asset_uuid ?? assetUuid);
          setScriptPath(res.script_path || scriptPath);
          setHasGraphOnDisk(true);
          setInfoNote(null);
          await onSaved?.(res, { stillDirty: true });
          void refreshDiagnostics();
        }
        return;
      }

      const savedSource = res.rhai_source ?? "";
      if (res.saved || savedSource.length > 0) {
        rhaiSourceRef.current = savedSource;
        setRhaiSource(savedSource);
        applyLineToNode(res.line_to_node ?? {});
        recordExternalCodeUpdate(savedSource);
      }
      setCompileDiagnostics(res.diagnostics ?? []);
      if (res.saved) {
        initializedKeyRef.current = initKey;
        lastSyncedCodeRef.current = savedSource;
        editOriginRef.current = "graph";
        setEditOrigin("graph");
        setSyncState("synced");
        setAssetUuid(res.asset_uuid ?? assetUuid);
        setScriptPath(res.script_path || scriptPath);
        setHasGraphOnDisk(true);
        setDirty(false);
        setInfoNote(null);
        await onSaved?.(res, { stillDirty: false });
        void refreshDiagnostics();
      } else {
        lastSyncedCodeRef.current = null;
        setSyncState("error");
        setBannerError(
          "Save blocked due to compile/validation errors. Fix highlighted nodes and try again.",
        );
      }
    } catch (err) {
      if (mountedRef.current) {
        setSyncState("error");
        setBannerError(`Save failed: ${errorMessage(err)}`);
      }
    } finally {
      if (mountedRef.current) {
        setBusy(false);
      }
    }
  }, [
    applyLineToNode,
    applyPreservedPositions,
    assetUuid,
    brpClient,
    bumpSyncEpoch,
    busy,
    initKey,
    loaded,
    onSaved,
    recordExternalCodeUpdate,
    refreshDiagnostics,
    scriptPath,
  ]);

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

  const graphNodeIdSet = useMemo(
    () => new Set(graph.nodes.map((n) => n.id)),
    [graph.nodes],
  );

  const diagnosticsByNode = useMemo(() => {
    const map = new Map<string, VisualDiagnostic[]>();
    for (const d of allDiagnostics) {
      const resolvedNodeId = resolveDiagnosticNodeId(d, lineToNode, graphNodeIdSet);
      if (!resolvedNodeId) continue;
      const list = map.get(resolvedNodeId) ?? [];
      list.push(d);
      map.set(resolvedNodeId, list);
    }
    return map;
  }, [allDiagnostics, graphNodeIdSet, lineToNode]);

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

  const CODE_LINE_HEIGHT = 19;
  const CODE_TOP_PAD = 8;

  const syncCodeScroll = useCallback(() => {
    const ta = codeTextareaRef.current;
    if (!ta) return;
    if (ta.clientHeight > 0) {
      lastCodeScrollTopRef.current = ta.scrollTop;
    }
    const shift = `translate3d(0, ${-ta.scrollTop}px, 0)`;
    if (codeGutterTrackRef.current) {
      codeGutterTrackRef.current.style.transform = shift;
    }
    if (codeBackdropTrackRef.current) {
      codeBackdropTrackRef.current.style.transform = shift;
    }
  }, []);

  useLayoutEffect(() => {
    const visible = active && loaded && showCodePane;
    const wasVisible = wasCodeVisibleRef.current;
    wasCodeVisibleRef.current = visible;
    if (!visible) return;
    const ta = codeTextareaRef.current;
    if (!wasVisible && ta && lastCodeScrollTopRef.current > 0 && ta.scrollTop === 0) {
      ta.scrollTop = lastCodeScrollTopRef.current;
    }
    syncCodeScroll();
    const rafId = window.requestAnimationFrame(() => {
      const curTa = codeTextareaRef.current;
      if (!wasVisible && curTa && lastCodeScrollTopRef.current > 0 && curTa.scrollTop === 0) {
        curTa.scrollTop = lastCodeScrollTopRef.current;
      }
      syncCodeScroll();
    });
    return () => window.cancelAnimationFrame(rafId);
  }, [active, loaded, showCodePane, rhaiSource, codePaneWidth, syncCodeScroll]);

  useLayoutEffect(() => {
    const pending = pendingSelectionRef.current;
    const ta = codeTextareaRef.current;
    if (!pending || !ta) return;
    pendingSelectionRef.current = null;
    const clampedStart = Math.max(0, Math.min(pending.start, ta.value.length));
    const clampedEnd = Math.max(clampedStart, Math.min(pending.end, ta.value.length));
    ta.setSelectionRange(clampedStart, clampedEnd);
    if (pending.ensureVisible && ta.clientHeight > 0) {
      const caretLine = lineNumberAtOffset(ta.value, clampedStart);
      const lineTop = CODE_TOP_PAD + (caretLine - 1) * CODE_LINE_HEIGHT;
      const lineBottom = lineTop + CODE_LINE_HEIGHT + 8;
      if (lineBottom > ta.scrollTop + ta.clientHeight) {
        ta.scrollTop = Math.max(0, lineBottom - ta.clientHeight);
      } else if (lineTop < ta.scrollTop) {
        ta.scrollTop = Math.max(0, lineTop - CODE_TOP_PAD);
      }
    }
    syncCodeScroll();
  }, [rhaiSource, selectionApplyRev, syncCodeScroll]);

  const scrollCodeToLine = useCallback(
    (line: number, focusCaret = false) => {
      const ta = codeTextareaRef.current;
      if (!ta) return;
      const lineTop = CODE_TOP_PAD + (line - 1) * CODE_LINE_HEIGHT;
      const lineBottom = lineTop + CODE_LINE_HEIGHT;
      if (
        ta.clientHeight > 0 &&
        (lineTop < ta.scrollTop || lineBottom > ta.scrollTop + ta.clientHeight)
      ) {
        ta.scrollTop = Math.max(0, lineTop - ta.clientHeight * 0.35);
        syncCodeScroll();
      }
      if (focusCaret) {
        const offset = offsetForLine(ta.value, line);
        ta.focus();
        ta.setSelectionRange(offset, offset);
        if (ta.value === codeHistoryRef.current.present.text) {
          codeHistoryRef.current = updateTextHistorySelection(
            codeHistoryRef.current,
            offset,
            offset,
          );
        }
        setCursorLine(line);
      }
    },
    [syncCodeScroll],
  );

  const selectNodeFromGraph = useCallback(
    (nodeId: string | null) => {
      setSelectedNodeId(nodeId);
      if (!nodeId || !showCodePaneRef.current) return;
      const lines = linesForNode(lineToNodeRef.current, nodeId);
      if (lines.length > 0) {
        scrollCodeToLine(lines[0], false);
      }
    },
    [scrollCodeToLine],
  );

  const handleCodeCursorUpdate = useCallback(() => {
    const ta = codeTextareaRef.current;
    if (!ta) return;
    if (pendingSelectionRef.current !== null || ta.value !== rhaiSourceRef.current) {
      return;
    }
    if (ta.value === codeHistoryRef.current.present.text) {
      codeHistoryRef.current = updateTextHistorySelection(
        codeHistoryRef.current,
        ta.selectionStart ?? 0,
        ta.selectionEnd ?? 0,
      );
    }
    const ln = lineNumberAtOffset(ta.value, ta.selectionStart);
    setCursorLine(ln);
    const mapped = nodeForLine(lineToNodeRef.current, ln);
    if (mapped && graphRef.current.nodes.some((n) => n.id === mapped)) {
      setSelectedNodeId(mapped);
    }
  }, []);

  const performCodeUndo = useCallback(() => {
    pendingBeforeInputRef.current = null;
    isComposingRef.current = false;
    compositionPreSelectionRef.current = null;
    const { state, changed } = undoTextHistory(codeHistoryRef.current);
    if (!changed) return;
    codeHistoryRef.current = state;
    historyInitializedRef.current = true;
    const { text, selectionStart, selectionEnd } = state.present;
    pendingSelectionRef.current = {
      start: selectionStart,
      end: selectionEnd,
      ensureVisible: true,
    };
    setSelectionApplyRev((r) => r + 1);
    commitCodeEdit(text, selectionStart);
  }, [commitCodeEdit]);

  const performCodeRedo = useCallback(() => {
    pendingBeforeInputRef.current = null;
    isComposingRef.current = false;
    compositionPreSelectionRef.current = null;
    const { state, changed } = redoTextHistory(codeHistoryRef.current);
    if (!changed) return;
    codeHistoryRef.current = state;
    historyInitializedRef.current = true;
    const { text, selectionStart, selectionEnd } = state.present;
    pendingSelectionRef.current = {
      start: selectionStart,
      end: selectionEnd,
      ensureVisible: true,
    };
    setSelectionApplyRev((r) => r + 1);
    commitCodeEdit(text, selectionStart);
  }, [commitCodeEdit]);

  // Attach a real native DOM `beforeinput` listener (React's synthetic `onBeforeInput` only
  // wraps keypress/textInput/paste/compositionend and never fires for DOM `beforeinput` such as
  // WebKitGTK context-menu `historyUndo`/`historyRedo`, Backspace, Delete, or Cut).
  useEffect(() => {
    if (!loaded || !showCodePane) return;
    const ta = codeTextareaRef.current;
    if (!ta) return;

    const onBeforeInput = (ev: Event) => {
      const inputEv = ev as InputEvent;
      const inputType = inputEv.inputType ?? "";
      if (inputType === "historyUndo") {
        ev.preventDefault();
        performCodeUndo();
        return;
      }
      if (inputType === "historyRedo") {
        ev.preventDefault();
        performCodeRedo();
        return;
      }
      pendingBeforeInputRef.current = {
        inputType,
        preStart: ta.selectionStart ?? 0,
        preEnd: ta.selectionEnd ?? 0,
      };
    };

    ta.addEventListener("beforeinput", onBeforeInput);
    return () => {
      ta.removeEventListener("beforeinput", onBeforeInput);
    };
  }, [loaded, showCodePane, performCodeRedo, performCodeUndo]);

  const handleCodeKeyDown = useCallback(
    (e: ReactKeyboardEvent<HTMLTextAreaElement>) => {
      if (e.nativeEvent.isComposing || isComposingRef.current) return;
      const ta = e.currentTarget;
      const hasPrimaryMod = (e.ctrlKey || e.metaKey) && !e.altKey;
      const isKeyZ = matchesShortcutKey(e.key, e.code, "z", "KeyZ");
      const isKeyY = matchesShortcutKey(e.key, e.code, "y", "KeyY");

      if (hasPrimaryMod && isKeyZ) {
        e.preventDefault();
        e.stopPropagation();
        if (e.shiftKey) {
          performCodeRedo();
        } else {
          performCodeUndo();
        }
        return;
      }

      if (hasPrimaryMod && !e.shiftKey && isKeyY) {
        e.preventDefault();
        e.stopPropagation();
        performCodeRedo();
        return;
      }

      if (hasPrimaryMod && e.key === "Enter") {
        e.preventDefault();
        if (!e.repeat && !busyRef.current) {
          void runDecompile(rhaiSourceRef.current, graphRef.current);
        }
        return;
      }

      // Read live text + selection from refs when a React commit from a rapid prior keypress
      // has not yet flushed to `ta.value`, preventing key-repeat from dropping edits.
      const readLiveSourceAndSelection = () => {
        const liveText = rhaiSourceRef.current;
        const pendingSel = pendingSelectionRef.current;
        if (pendingSel !== null || ta.value !== liveText) {
          return {
            text: liveText,
            preStart: pendingSel?.start ?? codeHistoryRef.current.present.selectionStart,
            preEnd: pendingSel?.end ?? codeHistoryRef.current.present.selectionEnd,
          };
        }
        const start = ta.selectionStart ?? 0;
        const end = ta.selectionEnd ?? start;
        return { text: ta.value, preStart: start, preEnd: end };
      };

      if (e.key === "Tab" && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault();
        const { text, preStart, preEnd } = readLiveSourceAndSelection();
        const edit = applyTabIndent(text, preStart, preEnd, e.shiftKey);
        if (
          edit.text === text &&
          edit.selectionStart === preStart &&
          edit.selectionEnd === preEnd
        ) {
          return;
        }
        codeHistoryRef.current = pushTextHistory(
          codeHistoryRef.current,
          {
            text: edit.text,
            selectionStart: edit.selectionStart,
            selectionEnd: edit.selectionEnd,
          },
          "discrete",
          { preEditSelection: { start: preStart, end: preEnd } },
        );
        historyInitializedRef.current = true;
        pendingSelectionRef.current = {
          start: edit.selectionStart,
          end: edit.selectionEnd,
          ensureVisible: true,
        };
        setSelectionApplyRev((r) => r + 1);
        commitCodeEdit(edit.text, edit.selectionStart);
        return;
      }

      if (e.key === "Enter" && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault();
        const { text, preStart, preEnd } = readLiveSourceAndSelection();
        const edit = applyNewlineAutoIndent(text, preStart, preEnd);
        codeHistoryRef.current = pushTextHistory(
          codeHistoryRef.current,
          {
            text: edit.text,
            selectionStart: edit.selectionStart,
            selectionEnd: edit.selectionEnd,
          },
          "discrete",
          { preEditSelection: { start: preStart, end: preEnd } },
        );
        historyInitializedRef.current = true;
        pendingSelectionRef.current = {
          start: edit.selectionStart,
          end: edit.selectionEnd,
          ensureVisible: true,
        };
        setSelectionApplyRev((r) => r + 1);
        commitCodeEdit(edit.text, edit.selectionStart);
      }
    },
    [commitCodeEdit, performCodeRedo, performCodeUndo, runDecompile],
  );

  const handleCodePaneResizeStart = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const startX = e.clientX;
    const startWidth = codePaneWidth;
    setIsResizingCodePane(true);

    const onMove = (ev: PointerEvent) => {
      const dx = startX - ev.clientX;
      const next = Math.max(260, Math.min(720, Math.round(startWidth + dx)));
      setCodePaneWidth(next);
    };
    const onUp = () => {
      setIsResizingCodePane(false);
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  };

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
      if (
        (e.ctrlKey || e.metaKey) &&
        !e.altKey &&
        !e.shiftKey &&
        matchesShortcutKey(e.key, e.code, "s", "KeyS")
      ) {
        e.preventDefault();
        e.stopPropagation();
        if (!e.repeat && loadedRef.current) {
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

      if ((e.key === "Delete" || e.key === "Backspace") && loadedRef.current && selectedNodeId) {
        e.preventDefault();
        e.stopPropagation();
        const idToRemove = selectedNodeId;
        const expectedType = graphRef.current.nodes.find((n) => n.id === idToRemove)?.kind.type;
        applyGraphMutation(
          (prev) => {
            const target = prev.nodes.find((n) => n.id === idToRemove);
            if (!target || (expectedType && target.kind.type !== expectedType)) {
              return null;
            }
            positionOverridesRef.current.delete(idToRemove);
            return removeNode(prev, idToRemove);
          },
          () => setSelectedNodeId((cur) => (cur === idToRemove ? null : cur)),
        );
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
  }, [active, occluded, pendingWire, selectedNodeId, applyGraphMutation]);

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
  }, [active, loaded, graph, showCodePane, codePaneWidth, measurePins]);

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
      customizer?: (
        kind: VisualNodeKind,
        liveGraph: VisualScriptGraph,
      ) => VisualNodeKind | null,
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
      applyGraphMutation(
        (prev) => {
          const res = addNode(prev, type, centerWorldX, centerWorldY);
          if (customizer) {
            const nextKind = customizer(res.node.kind, prev);
            if (!nextKind) {
              return null;
            }
            createdId = res.node.id;
            return updateNode(res.graph, res.node.id, (n) => ({
              ...n,
              kind: nextKind,
            }));
          }
          createdId = res.node.id;
          return res.graph;
        },
        () => {
          if (createdId) {
            selectNodeFromGraph(createdId);
          }
        },
      );
    },
    [applyGraphMutation, selectNodeFromGraph],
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
        if (!mountedRef.current) {
          onUp();
          return;
        }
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
        window.removeEventListener("pointercancel", onUp);
        if (!moved && isBackground && e.button === 0 && mountedRef.current) {
          setSelectedNodeId(null);
          setPendingWire(null);
        }
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
      window.addEventListener("pointercancel", onUp);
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
    selectNodeFromGraph(node.id);
    isDraggingNodeRef.current = true;
    const startClientX = e.clientX;
    const startClientY = e.clientY;
    const nodeId = node.id;
    const latestNode = graphRef.current.nodes.find((n) => n.id === nodeId);
    const draggedNodeType = latestNode?.kind.type ?? node.kind.type;
    const originX = latestNode?.x ?? node.x;
    const originY = latestNode?.y ?? node.y;
    let moved = false;
    let ended = false;

    const onMove = (ev: PointerEvent) => {
      if (!mountedRef.current) {
        onEnd();
        return;
      }
      const dx = (ev.clientX - startClientX) / zoomRef.current;
      const dy = (ev.clientY - startClientY) / zoomRef.current;
      if (Math.hypot(dx, dy) > 2) {
        moved = true;
      }
      if (!moved) return;
      const nextX = Math.round(originX + dx);
      const nextY = Math.round(originY + dy);
      positionRevRef.current += 1;
      positionOverridesRef.current.set(nodeId, {
        x: nextX,
        y: nextY,
        nodeType: draggedNodeType,
      });
      setGraph((prev) => {
        const next = updateNodePosition(prev, nodeId, nextX, nextY);
        graphRef.current = next;
        return next;
      });
    };

    const onEnd = () => {
      if (ended) return;
      ended = true;
      isDraggingNodeRef.current = false;
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onEnd);
      window.removeEventListener("pointercancel", onEnd);
      if (!mountedRef.current) return;
      if (moved) {
        setDirty(true);
      }
      if (pendingDecompileAfterDragRef.current) {
        pendingDecompileAfterDragRef.current = false;
        if (
          brpClientRef.current &&
          editOriginRef.current === "code" &&
          lastSyncedCodeRef.current !== rhaiSourceRef.current
        ) {
          void runDecompileRef.current(rhaiSourceRef.current, graphRef.current);
        } else {
          setSyncState((prev) =>
            prev === "syncing"
              ? lastSyncedCodeRef.current === rhaiSourceRef.current
                ? "synced"
                : "error"
              : prev,
          );
        }
      }
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onEnd);
    window.addEventListener("pointercancel", onEnd);
  };

  // Attempt to connect two pins (in either direction)
  const commitConnection = useCallback(
    (
      a: {
        nodeId: string;
        nodeType?: VisualNodeType;
        pinName: string;
        direction: "input" | "output";
      },
      b: {
        nodeId: string;
        nodeType?: VisualNodeType;
        pinName: string;
        direction: "input" | "output";
      },
    ) => {
      if (a.direction === b.direction) {
        setBannerError("Connect an output pin to an input pin.");
        return;
      }
      const from = a.direction === "output" ? a : b;
      const to = a.direction === "input" ? a : b;
      applyGraphMutation((prev) => {
        const fromNode = prev.nodes.find((n) => n.id === from.nodeId);
        const toNode = prev.nodes.find((n) => n.id === to.nodeId);
        if (!fromNode || !toNode) {
          setBannerError("Source or target node was removed by Rhai code — wire skipped.");
          return null;
        }
        if (
          (from.nodeType && fromNode.kind.type !== from.nodeType) ||
          (to.nodeType && toNode.kind.type !== to.nodeType)
        ) {
          setBannerError("Source or target node changed type in Rhai code — wire skipped.");
          return null;
        }
        const res = addEdge(prev, from.nodeId, from.pinName, to.nodeId, to.pinName);
        if (res.error) {
          setBannerError(res.error);
          return null;
        }
        setBannerError(null);
        return res.graph === prev ? null : res.graph;
      });
    },
    [applyGraphMutation],
  );

  // Pin click-to-wire / drag-to-wire / click-input-to-disconnect
  const handlePinPointerDown = (
    e: ReactPointerEvent<HTMLButtonElement>,
    nodeId: string,
    nodeType: VisualNodeType,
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
        commitConnection(pendingWire, { nodeId, nodeType, pinName, direction });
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
      nodeType,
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
      window.removeEventListener("pointercancel", onUp);

      if (dragged) {
        const hit = document
          .elementFromPoint(ev.clientX, ev.clientY)
          ?.closest<HTMLElement>("[data-pin-key]");
        const hitNodeId = hit?.dataset.nodeId;
        const hitNodeType = hit?.dataset.nodeType as VisualNodeType | undefined;
        const hitDir = hit?.dataset.pinDir;
        const hitPinName = hit?.dataset.pinName;
        if (
          hitNodeId &&
          (hitDir === "input" || hitDir === "output") &&
          hitPinName &&
          hitDir !== direction
        ) {
          commitConnection(
            { nodeId, nodeType, pinName, direction },
            {
              nodeId: hitNodeId,
              nodeType: hitNodeType,
              pinName: hitPinName,
              direction: hitDir,
            },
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
        applyGraphMutation((prev) => {
          const targetNode = prev.nodes.find((n) => n.id === nodeId);
          if (!targetNode || targetNode.kind.type !== nodeType) {
            setBannerError(
              `Node #${nodeId} changed or was removed by Rhai code — disconnect skipped.`,
            );
            return null;
          }
          if (!isInputPinConnected(prev, nodeId, pinName)) {
            return null;
          }
          return disconnectInputPin(prev, nodeId, pinName);
        });
        setPendingWire(null);
        return;
      }

      setPendingWire((prev) => (prev ? { ...prev, dragging: false } : null));
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  };

  // Add variable handler
  const handleAddVariable = () => {
    const trimmed = newVarName.trim();
    if (!isValidIdentifier(trimmed)) {
      setVarError("Use letters, digits, '_' starting with a letter or '_'.");
      return;
    }
    setVarError(null);
    const variable: VisualVariable = {
      name: trimmed,
      var_type: newVarType,
      initial: defaultLiteralForType(newVarType),
    };
    applyGraphMutation(
      (prev) => {
        if (prev.variables.some((v) => v.name === trimmed)) {
          setVarError(`Variable '${trimmed}' already exists.`);
          return null;
        }
        return addVariable(prev, variable);
      },
      () => setNewVarName(""),
    );
  };

  // Auto-layout nodes cleanly while respecting any pending/in-flight Rhai -> Graph sync
  const handleAutoLayout = useCallback(() => {
    if (!loaded || busy) return;
    const applyLayout = (baseGraph: VisualScriptGraph) => {
      positionOverridesRef.current.clear();
      positionRevRef.current += 1;
      const next = autoLayoutGraph(baseGraph);
      graphRef.current = next;
      setGraph(next);
      setDirty(true);
      setPan({ x: 24, y: 24 });
      setZoom(1);
    };

    const hasUnsyncedCode = Boolean(
      brpClient &&
        editOriginRef.current === "code" &&
        lastSyncedCodeRef.current !== rhaiSourceRef.current,
    );

    if (!hasUnsyncedCode) {
      if (editOriginRef.current === "code") {
        // Cancel any in-flight vscriptDecompile so it cannot overwrite the auto-layout positions.
        bumpSyncEpoch();
        setCompiling(false);
        setSyncState((prev) =>
          prev === "syncing"
            ? lastSyncedCodeRef.current === rhaiSourceRef.current
              ? "synced"
              : "error"
            : prev,
        );
      }
      applyLayout(graphRef.current);
      return;
    }

    const epoch = bumpSyncEpoch();
    const startPositionRev = positionRevRef.current;
    const pendingSource = rhaiSourceRef.current;
    const existingGraph = graphRef.current;
    setCompiling(true);
    setSyncState("syncing");
    void (async () => {
      try {
        const decompiled = await brpClient!.vscriptDecompile({
          rhai_source: pendingSource,
          existing_graph: existingGraph,
        });
        if (!mountedRef.current || syncEpochRef.current !== epoch) return;
        if (isDraggingNodeRef.current) {
          pendingDecompileAfterDragRef.current = true;
          return;
        }
        setCompileDiagnostics(decompiled.diagnostics ?? []);
        if (!decompiled.ok) {
          lastSyncedCodeRef.current = null;
          setSyncState("error");
          setBannerError(
            "Rhai code has unsynced errors — arranged the current graph. Fix highlighted lines to sync code changes.",
          );
          if (positionRevRef.current === startPositionRev) {
            applyLayout(graphRef.current);
          }
          return;
        }
        lastSyncedCodeRef.current = pendingSource;
        applyLineToNode(decompiled.line_to_node ?? {});
        setBannerError(null);
        setSyncState("synced");
        if (positionRevRef.current !== startPositionRev) {
          const resolvedGraph = applyPreservedPositions(decompiled.graph);
          graphRef.current = resolvedGraph;
          setGraph(resolvedGraph);
        } else {
          applyLayout(decompiled.graph);
        }
        setSelectedNodeId((cur) =>
          cur && decompiled.graph.nodes.some((n) => n.id === cur) ? cur : null,
        );
      } catch (err) {
        if (!mountedRef.current || syncEpochRef.current !== epoch) return;
        setSyncState("error");
        setBannerError(`Rhai parse request failed: ${errorMessage(err)}`);
      } finally {
        if (mountedRef.current && syncEpochRef.current === epoch) {
          setCompiling(false);
        }
      }
    })();
  }, [applyLineToNode, applyPreservedPositions, brpClient, bumpSyncEpoch, busy, loaded]);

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
    () => rhaiSource.split("\n"),
    [rhaiSource],
  );

  const statusBadge = !loaded
    ? loadError
      ? { cls: "crashed", label: "Load Error" }
      : { cls: "starting", label: "Loading…" }
    : busy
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
          {compiling && (
            <span className="muted" style={{ fontSize: 11 }}>
              {editOrigin === "code" ? "Syncing to graph…" : "Compiling…"}
            </span>
          )}
        </div>

        <div className="vscript-topbar-right">
          <button
            type="button"
            disabled={!loaded || busy || !brpClient}
            title={
              editOrigin === "code"
                ? "Parse Rhai code into visual graph without saving (Ctrl+Enter)"
                : "Compile visual graph to Rhai without saving"
            }
            onClick={() => {
              if (editOrigin === "code") {
                void runDecompile(rhaiSourceRef.current, graphRef.current);
              } else {
                void runCompile(graphRef.current);
              }
            }}
          >
            <Cpu size={13} />
            {editOrigin === "code" ? "Sync Graph" : "Compile"}
          </button>
          <button
            type="button"
            className="primary"
            disabled={!loaded || busy || !brpClient}
            title="Save .vscript.ron and compile .rhai (Ctrl+S)"
            onClick={() => void handleSave()}
          >
            <Save size={13} />
            Save &amp; Compile
          </button>
          <button
            type="button"
            disabled={!loaded || !brpClient}
            title="Refresh live compile & PIE runtime diagnostics"
            onClick={() => void refreshDiagnostics()}
          >
            <RefreshCw size={12} />
            Refresh Diagnostics
          </button>
          <button
            type="button"
            disabled={!loaded || busy}
            title="Auto-arrange nodes left-to-right"
            onClick={handleAutoLayout}
          >
            <LayoutGrid size={12} />
            Auto-Layout
          </button>
          <button
            type="button"
            disabled={!loaded}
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
            disabled={!loaded}
            className={showCodePane ? "active-toggle" : ""}
            title="Toggle bidirectional Rhai code editor pane"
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

      {bannerError && (loaded || !loadError) && (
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
        <div className="vscript-loading">
          {busy || !loadError ? (
            <span>Loading visual script…</span>
          ) : (
            <div className="vscript-load-error-card" role="alert">
              <AlertCircle size={20} className="vscript-load-error-icon" />
              <strong>Could not load visual script</strong>
              <p className="muted">
                {loadError}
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
                  graph.variables.map((variable) => {
                    const varName = variable.name;
                    return (
                      <div key={varName} className="vscript-var-card">
                        <div className="vscript-var-top">
                          <input
                            type="text"
                            className="text-input vscript-var-name"
                            aria-label={`Variable name ${varName}`}
                            defaultValue={varName}
                            onBlur={(e) => {
                              const inputEl = e.currentTarget;
                              const nextName = inputEl.value.trim();
                              if (
                                !nextName ||
                                nextName === varName ||
                                !isValidIdentifier(nextName)
                              ) {
                                inputEl.value = varName;
                                return;
                              }
                              applyGraphMutation(
                                (prev) => {
                                  const current = prev.variables.find(
                                    (v) => v.name === varName,
                                  );
                                  if (!current) {
                                    setBannerError(
                                      `Variable '${varName}' was changed or removed by Rhai code.`,
                                    );
                                    return null;
                                  }
                                  if (prev.variables.some((v) => v.name === nextName)) {
                                    setVarError(`Variable '${nextName}' already exists.`);
                                    return null;
                                  }
                                  setVarError(null);
                                  return updateVariable(prev, varName, {
                                    ...current,
                                    name: nextName,
                                  });
                                },
                                undefined,
                                () => {
                                  if (inputEl.isConnected) {
                                    inputEl.value = varName;
                                  }
                                },
                              );
                            }}
                          />
                          <select
                            className="select-input vscript-var-type"
                            aria-label={`Variable type ${varName}`}
                            value={variable.var_type}
                            onChange={(e) => {
                              const nextType = e.target.value as VisualVarType;
                              applyGraphMutation((prev) => {
                                const current = prev.variables.find(
                                  (v) => v.name === varName,
                                );
                                if (!current) {
                                  setBannerError(
                                    `Variable '${varName}' was changed or removed by Rhai code.`,
                                  );
                                  return null;
                                }
                                return updateVariable(prev, varName, {
                                  ...current,
                                  var_type: nextType,
                                  initial: coerceLiteralType(current.initial, nextType),
                                });
                              });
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
                            title={`Delete variable ${varName}`}
                            onClick={() =>
                              applyGraphMutation((prev) => {
                                if (!prev.variables.some((v) => v.name === varName)) {
                                  return null;
                                }
                                return removeVariable(prev, varName);
                              })
                            }
                          >
                            <Trash2 size={11} />
                          </button>
                        </div>
                        <div className="vscript-var-bottom">
                          <LiteralValueControl
                            value={variable.initial}
                            onChange={(updateLit) =>
                              applyGraphMutation((prev) => {
                                const current = prev.variables.find(
                                  (v) => v.name === varName,
                                );
                                if (!current) {
                                  setBannerError(
                                    `Variable '${varName}' was changed or removed by Rhai code.`,
                                  );
                                  return null;
                                }
                                return updateVariable(prev, varName, {
                                  ...current,
                                  initial: coerceLiteralType(
                                    updateLit(current.initial),
                                    current.var_type,
                                  ),
                                });
                              })
                            }
                          />
                          <div className="vscript-var-actions">
                            <button
                              type="button"
                              title={`Spawn Get ${varName} node`}
                              onClick={() =>
                                handleSpawnNode("get_var", (_kind, liveGraph) => {
                                  const liveVar = liveGraph.variables.find(
                                    (v) => v.name === varName,
                                  );
                                  if (!liveVar) {
                                    setBannerError(
                                      `Variable '${varName}' was changed or removed by Rhai code.`,
                                    );
                                    return null;
                                  }
                                  return {
                                    type: "get_var",
                                    name: liveVar.name,
                                  };
                                })
                              }
                            >
                              +Get
                            </button>
                            <button
                              type="button"
                              title={`Spawn Set ${varName} node`}
                              onClick={() =>
                                handleSpawnNode("set_var", (_kind, liveGraph) => {
                                  const liveVar = liveGraph.variables.find(
                                    (v) => v.name === varName,
                                  );
                                  if (!liveVar) {
                                    setBannerError(
                                      `Variable '${varName}' was changed or removed by Rhai code.`,
                                    );
                                    return null;
                                  }
                                  return {
                                    type: "set_var",
                                    name: liveVar.name,
                                    value: liveVar.initial,
                                  };
                                })
                              }
                            >
                              +Set
                            </button>
                          </div>
                        </div>
                      </div>
                    );
                  })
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
                    const {
                      from_node: fromNodeId,
                      from_pin: fromPinName,
                      to_node: toNodeId,
                      to_pin: toPinName,
                    } = edge;

                    return (
                      <g
                        key={edge.id}
                        className="vscript-wire-group"
                        onPointerDown={(e) => {
                          if (e.button === 1 || spaceHeldRef.current) return;
                          e.stopPropagation();
                          if (e.button === 0) {
                            applyGraphMutation((prev) => {
                              const matched = prev.edges.find(
                                (item) =>
                                  item.from_node === fromNodeId &&
                                  item.from_pin === fromPinName &&
                                  item.to_node === toNodeId &&
                                  item.to_pin === toPinName,
                              );
                              if (!matched) {
                                return null;
                              }
                              return removeEdge(prev, matched.id);
                            });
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
                  const nodeId = node.id;
                  const nodeType = node.kind.type;

                  return (
                    <section
                      key={nodeId}
                      className={`vscript-node ${isSelected ? "selected" : ""} ${
                        hasErr ? "has-error" : hasWarn ? "has-warning" : ""
                      }`}
                      style={{ left: node.x, top: node.y }}
                      onPointerDown={(e) => {
                        if (e.button === 1 || spaceHeldRef.current) return;
                        e.stopPropagation();
                        selectNodeFromGraph(nodeId);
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
                          <span className="vscript-node-id">#{nodeId}</span>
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
                            aria-label={`Delete node ${nodeId}`}
                            title="Delete node"
                            onPointerDown={(e) => {
                              if (e.button === 1 || spaceHeldRef.current) return;
                              e.stopPropagation();
                            }}
                            onClick={() => {
                              applyGraphMutation(
                                (prev) => {
                                  const target = prev.nodes.find((n) => n.id === nodeId);
                                  if (!target || target.kind.type !== nodeType) {
                                    return null;
                                  }
                                  positionOverridesRef.current.delete(nodeId);
                                  return removeNode(prev, nodeId);
                                },
                                () =>
                                  setSelectedNodeId((cur) =>
                                    cur === nodeId ? null : cur,
                                  ),
                              );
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
                                  nodeId,
                                  pin.name,
                                );
                                const isPending =
                                  pendingWire?.nodeId === nodeId &&
                                  pendingWire?.pinName === pin.name &&
                                  pendingWire?.direction === "input";
                                return (
                                  <div key={pin.name} className="vscript-pin-row">
                                    <button
                                      type="button"
                                      data-pin-key={`${nodeId}:input:${pin.name}`}
                                      data-node-id={nodeId}
                                      data-node-type={nodeType}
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
                                          nodeId,
                                          nodeType,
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
                                    e.from_node === nodeId &&
                                    e.from_pin === pin.name,
                                );
                                const isPending =
                                  pendingWire?.nodeId === nodeId &&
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
                                      data-pin-key={`${nodeId}:output:${pin.name}`}
                                      data-node-id={nodeId}
                                      data-node-type={nodeType}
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
                                          nodeId,
                                          nodeType,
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
                          onPatchKind={(expectedType, patcher) =>
                            applyGraphMutation((prev) => {
                              const existing = prev.nodes.find((n) => n.id === nodeId);
                              if (!existing || existing.kind.type !== expectedType) {
                                setBannerError(
                                  `Node #${nodeId} changed or was removed by Rhai code — edit skipped.`,
                                );
                                return null;
                              }
                              const nextKind = patcher(
                                existing.kind as Extract<
                                  VisualNodeKind,
                                  { type: typeof expectedType }
                                >,
                                prev,
                              );
                              if (!nextKind) {
                                return null;
                              }
                              return updateNode(prev, nodeId, (n) => ({
                                ...n,
                                kind: nextKind,
                              }));
                            })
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
                    Click an item to jump to node or code line
                  </span>
                </div>
                <div className="vscript-diags-list">
                  {allDiagnostics.map((diag, idx) => (
                    <button
                      key={`${diag.node_id ?? "global"}-${diag.line ?? 0}-${idx}`}
                      type="button"
                      className={`vscript-diag-item ${diag.severity}`}
                      onClick={() => {
                        const liveNodeIds = new Set(graphRef.current.nodes.map((n) => n.id));
                        const existingNode = resolveDiagnosticNodeId(
                          diag,
                          lineToNodeRef.current,
                          liveNodeIds,
                        );
                        if (existingNode) {
                          focusNode(existingNode);
                        }
                        if (diag.line != null) {
                          setShowCodePane(true);
                          const targetLine = diag.line;
                          window.requestAnimationFrame(() => {
                            scrollCodeToLine(targetLine, !existingNode);
                          });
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

          {/* Right Collapsible Bidirectional Rhai Code Editor Pane */}
          {showCodePane && (
            <>
              <div
                className={`vscript-code-splitter ${isResizingCodePane ? "dragging" : ""}`}
                role="separator"
                aria-orientation="vertical"
                aria-label="Resize Rhai code editor"
                onPointerDown={handleCodePaneResizeStart}
              />
              <aside
                className="vscript-code-pane"
                style={{ width: codePaneWidth }}
                aria-label="Rhai code editor"
              >
                <div className="vscript-code-header">
                  <div className="vscript-code-header-left">
                    <span>Rhai Code</span>
                    <span
                      className={`vscript-sync-pill ${syncState}`}
                      title={
                        syncState === "synced"
                          ? "Graph and Rhai code are synchronized"
                          : syncState === "syncing"
                            ? "Synchronizing graph and Rhai code…"
                            : "Fix diagnostics to synchronize graph and Rhai code"
                      }
                    >
                      {syncState === "synced"
                        ? "↔ Synced"
                        : syncState === "syncing"
                          ? "Syncing…"
                          : "Out of sync"}
                    </span>
                  </div>
                  <div className="vscript-code-header-actions">
                    <button
                      type="button"
                      className="vscript-code-mini-btn"
                      disabled={busy || !brpClient}
                      title="Parse Rhai code into visual graph immediately (Ctrl+Enter)"
                      onClick={() =>
                        void runDecompile(rhaiSourceRef.current, graphRef.current)
                      }
                    >
                      <ArrowLeft size={11} />
                      Graph
                    </button>
                    <button
                      type="button"
                      className="vscript-code-mini-btn"
                      disabled={busy || !brpClient}
                      title="Regenerate canonical Rhai code from the current visual graph"
                      onClick={() => void runCompile(graphRef.current)}
                    >
                      Code
                      <ArrowRight size={11} />
                    </button>
                    <span className="muted vscript-code-linecount">
                      {codeLines.length}L
                    </span>
                  </div>
                </div>

                <div className="vscript-code-editor-shell">
                  {/* Line-number gutter (click a mapped line number to focus its graph node) */}
                  <div className="vscript-code-gutter" aria-hidden="true">
                    <div ref={codeGutterTrackRef} className="vscript-code-gutter-inner">
                      {codeLines.map((_, idx) => {
                        const lineNum = idx + 1;
                        const rawMappedNode = nodeForLine(lineToNode, lineNum);
                        const mappedNode =
                          rawMappedNode && graphNodeIdSet.has(rawMappedNode)
                            ? rawMappedNode
                            : null;
                        const isHighlighted = highlightedLines.has(lineNum);
                        const isCursor = cursorLine === lineNum;
                        const lineDiags = diagnosticsByLine.get(lineNum) ?? [];
                        const hasLineErr = lineDiags.some((d) => d.severity === "error");
                        const hasLineWarn = !hasLineErr && lineDiags.length > 0;
                        return (
                          <button
                            key={lineNum}
                            type="button"
                            tabIndex={-1}
                            className={`vscript-gutter-ln ${mappedNode ? "mapped" : ""} ${
                              isHighlighted ? "highlighted" : ""
                            } ${isCursor ? "cursor" : ""} ${
                              hasLineErr ? "line-error" : hasLineWarn ? "line-warning" : ""
                            }`}
                            title={
                              lineDiags.length > 0
                                ? lineDiags.map((d) => d.message).join("\n")
                                : mappedNode
                                  ? `Line ${lineNum} → node #${mappedNode} (click to focus)`
                                  : `Line ${lineNum}`
                            }
                            onClick={() => {
                              if (
                                mappedNode &&
                                graphRef.current.nodes.some((n) => n.id === mappedNode)
                              ) {
                                focusNode(mappedNode);
                              }
                              scrollCodeToLine(lineNum, true);
                            }}
                          >
                            {lineNum}
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  {/* Backdrop line highlights + live editable Rhai textarea */}
                  <div className="vscript-code-surface">
                    <div className="vscript-code-backdrop" aria-hidden="true">
                      <div ref={codeBackdropTrackRef} className="vscript-code-backdrop-inner">
                        {codeLines.map((_, idx) => {
                          const lineNum = idx + 1;
                          const isHighlighted = highlightedLines.has(lineNum);
                          const isCursor = cursorLine === lineNum;
                          const lineDiags = diagnosticsByLine.get(lineNum) ?? [];
                          const hasLineErr = lineDiags.some((d) => d.severity === "error");
                          const hasLineWarn = !hasLineErr && lineDiags.length > 0;
                          return (
                            <div
                              key={lineNum}
                              className={`vscript-backdrop-line ${
                                isHighlighted ? "highlighted" : ""
                              } ${isCursor ? "cursor" : ""} ${
                                hasLineErr ? "line-error" : hasLineWarn ? "line-warning" : ""
                              }`}
                            />
                          );
                        })}
                      </div>
                    </div>
                    <textarea
                      ref={codeTextareaRef}
                      className="vscript-code-textarea"
                      aria-label="Rhai script code"
                      spellCheck={false}
                      autoCapitalize="off"
                      autoCorrect="off"
                      wrap="off"
                      placeholder={"// Write Rhai code here — the graph updates live!\nlet speed = 1.5;\n\nfn on_update(dt) {\n    transform.rotate_y(dt * speed);\n}"}
                      value={rhaiSource}
                      onCompositionStart={(e) => {
                        const ta = e.currentTarget;
                        isComposingRef.current = true;
                        compositionPreSelectionRef.current = {
                          start: ta.selectionStart ?? 0,
                          end: ta.selectionEnd ?? 0,
                        };
                      }}
                      onCompositionEnd={(e) => {
                        const ta = e.currentTarget;
                        isComposingRef.current = false;
                        const preSel = compositionPreSelectionRef.current ?? undefined;
                        compositionPreSelectionRef.current = null;
                        pendingBeforeInputRef.current = null;
                        const nextText = ta.value;
                        const selStart = ta.selectionStart ?? nextText.length;
                        const selEnd = ta.selectionEnd ?? selStart;
                        if (nextText !== codeHistoryRef.current.present.text) {
                          codeHistoryRef.current = pushTextHistory(
                            codeHistoryRef.current,
                            {
                              text: nextText,
                              selectionStart: selStart,
                              selectionEnd: selEnd,
                            },
                            "discrete",
                            preSel ? { preEditSelection: preSel } : undefined,
                          );
                          historyInitializedRef.current = true;
                        }
                        if (nextText !== rhaiSourceRef.current) {
                          commitCodeEdit(nextText, selStart);
                        }
                      }}
                      onChange={(e) => {
                        const ta = e.currentTarget;
                        const nextText = ta.value;
                        const selStart = ta.selectionStart ?? nextText.length;
                        const selEnd = ta.selectionEnd ?? selStart;
                        if (isComposingRef.current) {
                          commitCodeEdit(nextText, selStart);
                          return;
                        }
                        const before = pendingBeforeInputRef.current;
                        pendingBeforeInputRef.current = null;
                        const editKind = classifyBeforeInputEditKind(before?.inputType ?? "");
                        const preEditSelection = before
                          ? { start: before.preStart, end: before.preEnd }
                          : undefined;
                        codeHistoryRef.current = pushTextHistory(
                          codeHistoryRef.current,
                          {
                            text: nextText,
                            selectionStart: selStart,
                            selectionEnd: selEnd,
                          },
                          editKind,
                          preEditSelection ? { preEditSelection } : undefined,
                        );
                        historyInitializedRef.current = true;
                        commitCodeEdit(nextText, selStart);
                      }}
                      onScroll={syncCodeScroll}
                      onKeyDown={handleCodeKeyDown}
                      onClick={handleCodeCursorUpdate}
                      onKeyUp={handleCodeCursorUpdate}
                      onSelect={handleCodeCursorUpdate}
                    />
                  </div>
                </div>

                <div className="vscript-code-footer">
                  <span>Live sync: Graph ↔ Rhai</span>
                  <span>Tab indent · Ctrl+Z undo · Ctrl+Enter sync · Ctrl+S save</span>
                </div>
              </aside>
            </>
          )}
        </div>
      )}
    </div>
  );
}
