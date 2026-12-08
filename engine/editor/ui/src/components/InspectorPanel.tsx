import {
  lazy,
  memo,
  Suspense,
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
  type Ref,
} from "react";
import { focusEditorWindow } from "../lib/tauriBridge";
import {
  ChevronDown,
  ChevronRight,
  Package,
  PackagePlus,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Sparkles,
  Square,
  Trash2,
  Zap,
} from "lucide-react";
import {
  buildDefaultValueForType,
  getComponentBadgeCategory,
  isComputedRuntimeComponent,
  isHiddenEditorComponent,
  isProtectedComponent,
  shortComponentName,
  sortComponentPaths,
} from "../lib/schemaDefaults";
import type { BrpClient } from "../protocol/brpClient";
import {
  defaultMaterialGraph, MATERIAL_GRAPH, MESH_PRIMITIVE_2D, MESH_PRIMITIVE_3D, SPRITE_DESC,
  type MaterialDomain, type MaterialGraph,
} from "../lib/materialGraph";
import type {
  AssetRecord,
  BrpRegistrySchema,
  PieState,
  PrefabInstanceData,
  PrefabMemberData,
  SceneTreeNode,
} from "../protocol/types";
import { defaultAnimation, SPRITE_ANIMATION, type SpriteAnimation } from "../lib/spriteAnimation";
import { readAssetUuidValue, SchemaField, type SceneEntityOption } from "./SchemaField";
import { FLOATING_ORIGIN_TYPE } from "../lib/floatingOrigin";
import {
  hasNetworkComponent,
  NET_SESSION_TYPE,
  REPLICATED_TYPE,
} from "../lib/networkingMeta";
import {
  FOLIAGE_COMPONENT_TYPE,
  TERRAIN_COMPONENT_TYPE,
  type TerrainToolStatePayload,
} from "../lib/terrainFoliageMeta";
import { MODEL_ANIMATION, defaultModelGraph, type ModelAnimation } from "../lib/modelAnimation";

const MaterialGraphEditor = lazy(() =>
  import("./MaterialGraphEditor").then((m) => ({ default: m.MaterialGraphEditor })),
);
const SpriteAnimationEditor = lazy(() =>
  import("./SpriteAnimationEditor").then((m) => ({ default: m.SpriteAnimationEditor })),
);
const ModelAnimationEditor = lazy(() =>
  import("./ModelAnimationEditor").then((m) => ({ default: m.ModelAnimationEditor })),
);
const BehaviorDebugger = lazy(() =>
  import("./BehaviorDebugger").then((m) => ({ default: m.BehaviorDebugger })),
);
const FloatingOriginDebugger = lazy(() =>
  import("./FloatingOriginDebugger").then((m) => ({ default: m.FloatingOriginDebugger })),
);
const NetworkDebugger = lazy(() =>
  import("./NetworkDebugger").then((m) => ({ default: m.NetworkDebugger })),
);
const TerrainEditor = lazy(() =>
  import("./TerrainEditor").then((m) => ({ default: m.TerrainEditor })),
);
const FoliageEditor = lazy(() =>
  import("./FoliageEditor").then((m) => ({ default: m.FoliageEditor })),
);

const EMPTY_ASSETS: AssetRecord[] = [];
const EMPTY_ADDABLE: Array<{
  typePath: string;
  shortPath: string;
  badgeCategory: string | null;
  isEngineScene: boolean;
}> = [];

function isAbortError(err: unknown): boolean {
  return err instanceof Error && err.name === "AbortError";
}

function InspectorLazyCardFallback({ label }: { label: string }) {
  return (
    <section className="component-card">
      <div className="component-card-body muted">{label}</div>
    </section>
  );
}

export interface InspectorPanelHandle {
  moveFieldFocus: (delta: 1 | -1) => void;
  selectFirstField: () => void;
  selectLastField: () => void;
  activateFocusedField: () => void;
  openAddComponent: () => void;
}

interface InspectorPanelProps {
  ref?: Ref<InspectorPanelHandle>;
  selectedNode: SceneTreeNode | null;
  prefabRootNode: SceneTreeNode | null;
  selectedCount: number;
  brpClient: BrpClient | null;
  registrySchema: BrpRegistrySchema | null;
  assets?: AssetRecord[];
  sceneEntities?: SceneEntityOption[];
  inspectorRevision?: number;
  pieState?: PieState;
  onComponentChanged: (refreshTree: boolean) => void;
  onDeleteEntity: (node: SceneTreeNode) => void;
  onSaveAsPrefab: (node: SceneTreeNode) => void;
  onApplyPrefab: (node: SceneTreeNode) => void;
  onRevertPrefab: (node: SceneTreeNode) => void;
  onRevertPrefabComponent: (node: SceneTreeNode, typePath: string) => void;
  onEditVisualScript?: (assetUuid: string) => void;
  onEditAudioGraph?: (graphPath: string) => void;
  onEditVfx?: (vfxPath: string) => void;
  onTerrainToolChange?: (state: TerrainToolStatePayload) => void;
  onAssetsMutated?: () => void;
  onCollapse: () => void;
  vimPanelFocused?: boolean;
  onFocusPanel?: () => void;
  onMenuOpenChange?: (open: boolean) => void;
}

const PREFAB_INSTANCE_PATH = "engine_scene::prefab::PrefabInstance";
const PREFAB_MEMBER_PATH = "engine_scene::prefab::PrefabMember";

export const InspectorPanel = memo(function InspectorPanel({
  ref,
  selectedNode,
  prefabRootNode,
  selectedCount,
  brpClient,
  registrySchema,
  assets,
  sceneEntities,
  inspectorRevision = 0,
  pieState = "editing",
  onComponentChanged,
  onDeleteEntity,
  onSaveAsPrefab,
  onApplyPrefab,
  onRevertPrefab,
  onRevertPrefabComponent,
  onEditVisualScript,
  onEditAudioGraph,
  onEditVfx,
  onTerrainToolChange,
  onAssetsMutated,
  onCollapse,
  vimPanelFocused = false,
  onFocusPanel,
  onMenuOpenChange,
}: InspectorPanelProps) {
  const pieActive = pieState !== "editing";
  const resolvedAssets = assets ?? EMPTY_ASSETS;
  const selectedGuid = selectedNode?.guid ?? null;
  const selectedEntityBits = selectedNode?.entity_bits ?? null;
  const selectedIsPrefabMember = selectedNode?.is_prefab_member ?? false;
  const prefabRootEntityBits = prefabRootNode?.entity_bits ?? null;
  const selectedComponentsKey = selectedNode ? selectedNode.components.join("\0") : "";
  const materialDomains: MaterialDomain[] = [];
  if (selectedNode?.components.includes(MESH_PRIMITIVE_3D)) materialDomains.push("Pbr");
  if (selectedNode?.components.includes(SPRITE_DESC)) materialDomains.push("Sprite");
  else if (selectedNode?.components.includes(MESH_PRIMITIVE_2D)) materialDomains.push("Unlit", "Mask");
  const [showRuntime, setShowRuntime] = useState(false);
  const [collapsedCards, setCollapsedCards] = useState<Set<string>>(
    () => new Set(),
  );
  const [componentValues, setComponentValues] = useState<Record<string, unknown>>(
    {},
  );
  const [valuesRevision, setValuesRevision] = useState(0);
  const spriteDesc = componentValues["engine_scene::components::SpriteDesc"] as {texture?: unknown} | undefined;
  const textureUuid = readAssetUuidValue(spriteDesc?.texture);
  const settings = textureUuid ? assets?.find(asset => asset.uuid === textureUuid)?.import_settings : null;
  const atlas = settings?.kind === "image" ? settings.atlas_grid : null;
  const gltfUuid = readAssetUuidValue((componentValues["engine_scene::components::SceneGltfModel"] as {asset?: unknown} | undefined)?.asset);
  const [componentErrors, setComponentErrors] = useState<Record<string, string>>(
    {},
  );
  const [prefabInstance, setPrefabInstance] = useState<PrefabInstanceData | null>(
    null,
  );
  const [prefabMember, setPrefabMember] = useState<PrefabMemberData | null>(null);
  const [loading, setLoading] = useState(false);
  const [errorBanner, setErrorBanner] = useState<string | null>(null);
  const [addMenuOpen, setAddMenuOpen] = useState(false);
  const [addSearch, setAddSearch] = useState("");
  const [addActiveIdx, setAddActiveIdx] = useState(0);

  const fetchTokenRef = useRef(0);
  const inspectorToken = fetchTokenRef.current;
  const inspectorBodyRef = useRef<HTMLDivElement | null>(null);
  const addMenuAnchorRef = useRef<HTMLDivElement | null>(null);
  const addMenuListRef = useRef<HTMLDivElement | null>(null);
  const vimFieldIndexRef = useRef(-1);
  const vimHighlightedElRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    onMenuOpenChange?.(addMenuOpen);
    if (addMenuOpen) {
      setAddActiveIdx(0);
    }
  }, [addMenuOpen, onMenuOpenChange]);

  useEffect(() => {
    setAddActiveIdx(0);
  }, [addSearch]);

  useEffect(() => {
    if (!addMenuOpen) return;
    const activeBtn = addMenuListRef.current?.querySelector<HTMLElement>(
      ".preset-btn.active",
    );
    activeBtn?.scrollIntoView({ block: "nearest" });
  }, [addMenuOpen, addActiveIdx]);

  const clearVimFieldHighlight = useCallback(() => {
    if (vimHighlightedElRef.current) {
      vimHighlightedElRef.current.removeAttribute("data-vim-field-active");
      vimHighlightedElRef.current = null;
    }
  }, []);

  useEffect(() => {
    if (!vimPanelFocused) {
      clearVimFieldHighlight();
    }
  }, [vimPanelFocused, clearVimFieldHighlight]);

  useEffect(() => {
    clearVimFieldHighlight();
    vimFieldIndexRef.current = -1;
  }, [selectedNode?.guid, clearVimFieldHighlight]);
  const pendingTimersRef = useRef<
    Map<
      string,
      {
        timerId: number;
        guid: string;
        typePath: string;
        value: unknown;
        label: string;
        refreshTree: boolean;
      }
    >
  >(new Map());

  const flushPendingWrites = useCallback(async () => {
    const writes: Array<Promise<unknown>> = [];
    for (const [key, entry] of pendingTimersRef.current.entries()) {
      window.clearTimeout(entry.timerId);
      pendingTimersRef.current.delete(key);
      if (brpClient) {
        writes.push(
          brpClient.setComponent(
            entry.guid,
            entry.typePath,
            entry.value,
            `${entry.guid}:${entry.typePath}`,
            entry.label,
          ),
        );
      }
    }
    if (writes.length > 0) {
      await Promise.allSettled(writes);
    }
  }, [brpClient]);

  useEffect(() => {
    setAddMenuOpen(false);
    setAddSearch("");
    return () => {
      void flushPendingWrites();
    };
  }, [flushPendingWrites, selectedNode?.guid]);

  useEffect(() => {
    if (!addMenuOpen) {
      return;
    }

    const closeMenu = () => {
      setAddMenuOpen(false);
      setAddSearch("");
    };

    const handleOutsidePointerDown = (event: PointerEvent) => {
      if (
        addMenuAnchorRef.current &&
        event.target instanceof Node &&
        !addMenuAnchorRef.current.contains(event.target)
      ) {
        closeMenu();
      }
    };

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        closeMenu();
      }
    };

    const handleInspectorScroll = () => {
      closeMenu();
    };

    const handleWindowWheel = (event: WheelEvent) => {
      if (
        event.target instanceof Node &&
        addMenuListRef.current?.contains(event.target)
      ) {
        return;
      }
      closeMenu();
    };

    const handleAnyScroll = (event: Event) => {
      if (
        event.target === addMenuListRef.current ||
        (event.target instanceof Node &&
          addMenuListRef.current?.contains(event.target))
      ) {
        return;
      }
      closeMenu();
    };

    const inspectorBody = inspectorBodyRef.current;
    window.addEventListener("pointerdown", handleOutsidePointerDown, true);
    window.addEventListener("keydown", handleKeyDown);
    window.addEventListener("wheel", handleWindowWheel, {
      capture: true,
      passive: true,
    });
    window.addEventListener("scroll", handleAnyScroll, {
      capture: true,
      passive: true,
    });
    inspectorBody?.addEventListener("scroll", handleInspectorScroll, {
      passive: true,
    });

    return () => {
      window.removeEventListener("pointerdown", handleOutsidePointerDown, true);
      window.removeEventListener("keydown", handleKeyDown);
      window.removeEventListener("wheel", handleWindowWheel, true);
      window.removeEventListener("scroll", handleAnyScroll, true);
      inspectorBody?.removeEventListener("scroll", handleInspectorScroll);
    };
  }, [addMenuOpen]);

  const visibleComponentPaths = useMemo(() => {
    if (!selectedComponentsKey) {
      return [];
    }
    const base = selectedComponentsKey
      .split("\0")
      .filter((typePath) => !isHiddenEditorComponent(typePath));
    const filtered = showRuntime
      ? base
      : base.filter((typePath) => !isComputedRuntimeComponent(typePath));
    return sortComponentPaths(filtered);
  }, [selectedComponentsKey, showRuntime]);

  const visiblePathsKey = visibleComponentPaths.join("\0");

  const fetchPrefabMeta = useCallback(
    async (token: number, signal?: AbortSignal) => {
      if (
        selectedGuid === null ||
        selectedEntityBits === null ||
        !brpClient ||
        prefabRootEntityBits === null
      ) {
        if (fetchTokenRef.current === token) {
          setPrefabInstance(null);
          setPrefabMember(null);
        }
        return;
      }

      try {
        const [instRes, memberRes] = await Promise.all([
          brpClient.getComponents(
            prefabRootEntityBits,
            [PREFAB_INSTANCE_PATH],
            false,
            signal,
          ),
          selectedIsPrefabMember
            ? brpClient.getComponents(
                selectedEntityBits,
                [PREFAB_MEMBER_PATH],
                false,
                signal,
              )
            : Promise.resolve(null),
        ]);
        if (signal?.aborted || fetchTokenRef.current !== token) {
          return;
        }
        const instMap =
          (instRes as { components?: Record<string, unknown> })?.components ??
          (instRes as unknown as Record<string, unknown>);
        const memberMap = memberRes
          ? ((memberRes as { components?: Record<string, unknown> })?.components ??
            (memberRes as unknown as Record<string, unknown>))
          : null;
        setPrefabInstance(
          (instMap?.[PREFAB_INSTANCE_PATH] as PrefabInstanceData | undefined) ??
            null,
        );
        setPrefabMember(
          (memberMap?.[PREFAB_MEMBER_PATH] as PrefabMemberData | undefined) ??
            null,
        );
      } catch (err) {
        if (signal?.aborted || isAbortError(err)) {
          return;
        }
        if (fetchTokenRef.current === token) {
          setPrefabInstance(null);
          setPrefabMember(null);
        }
      }
    },
    [selectedGuid, selectedEntityBits, selectedIsPrefabMember, prefabRootEntityBits, brpClient],
  );

  const fetchComponentValues = useCallback(
    async (signal?: AbortSignal) => {
      if (
        selectedGuid === null ||
        selectedEntityBits === null ||
        !brpClient ||
        !visiblePathsKey
      ) {
        setComponentValues({});
        setComponentErrors({});
        setPrefabInstance(null);
        setPrefabMember(null);
        return;
      }

      const paths = visiblePathsKey.split("\0");
      const token = ++fetchTokenRef.current;
      setLoading(true);
      setErrorBanner(null);

      try {
        const [response] = await Promise.all([
          brpClient.getComponents(selectedEntityBits, paths, false, signal),
          fetchPrefabMeta(token, signal),
        ]);
        if (signal?.aborted || fetchTokenRef.current !== token) {
          return;
        }

        const raw = response as unknown as Record<string, unknown>;
        if ("components" in raw && raw.components && typeof raw.components === "object") {
          setComponentValues(raw.components as Record<string, unknown>);
          const errMap: Record<string, string> = {};
          if (raw.errors && typeof raw.errors === "object") {
            for (const [k, v] of Object.entries(raw.errors as Record<string, unknown>)) {
              if (v && typeof v === "object" && "message" in v) {
                errMap[k] = String((v as { message: unknown }).message);
              } else {
                errMap[k] = String(v);
              }
            }
          }
          setComponentErrors(errMap);
        } else {
          setComponentValues(raw);
          setComponentErrors({});
        }
        setValuesRevision((rev) => rev + 1);
      } catch (err) {
        if (signal?.aborted || isAbortError(err)) {
          return;
        }
        if (fetchTokenRef.current === token) {
          setErrorBanner(err instanceof Error ? err.message : String(err));
        }
      } finally {
        if (!signal?.aborted && fetchTokenRef.current === token) {
          setLoading(false);
        }
      }
    },
    [selectedGuid, selectedEntityBits, brpClient, visiblePathsKey, fetchPrefabMeta],
  );

  useEffect(() => {
    void inspectorRevision;
    const controller = new AbortController();
    void fetchComponentValues(controller.signal);
    return () => {
      controller.abort();
    };
  }, [fetchComponentValues, inspectorRevision]);

  const addableComponents = useMemo(() => {
    if (!addMenuOpen || !registrySchema || !selectedComponentsKey) {
      return EMPTY_ADDABLE;
    }
    const existingList = selectedComponentsKey.split("\0");
    const existing = new Set(existingList);
    const hasMaterialHost = existingList.some(
      (path) =>
        path === MESH_PRIMITIVE_2D ||
        path === MESH_PRIMITIVE_3D ||
        path === SPRITE_DESC,
    );
    const needle = addSearch.trim().toLowerCase();

    const items = Object.entries(registrySchema)
      .filter(([typePath, def]) => {
        if (existing.has(typePath) || isHiddenEditorComponent(typePath)) {
          return false;
        }
        const isComponent =
          def.componentInfo !== undefined ||
          Boolean(def.reflectTypes?.includes("Component"));
        if (!isComponent) {
          return false;
        }
        if (typePath === MATERIAL_GRAPH && !hasMaterialHost) {
          return false;
        }
        if (isComputedRuntimeComponent(typePath) && !needle) {
          return false;
        }
        if (typePath.includes("<") && !needle) {
          return false;
        }
        if (!needle) {
          return true;
        }
        const shortName = def.shortPath ?? typePath;
        return (
          shortName.toLowerCase().includes(needle) ||
          typePath.toLowerCase().includes(needle)
        );
      })
      .map(([typePath, def]) => {
        const badgeCategory = getComponentBadgeCategory(typePath);
        return {
          typePath,
          shortPath: def.shortPath ?? shortComponentName(typePath, registrySchema),
          badgeCategory,
          isEngineScene: badgeCategory !== null,
        };
      });

    items.sort((a, b) => {
      if (a.isEngineScene !== b.isEngineScene) {
        return a.isEngineScene ? -1 : 1;
      }
      return a.shortPath.localeCompare(b.shortPath);
    });
    return items.slice(0, 60);
  }, [addMenuOpen, registrySchema, selectedComponentsKey, addSearch]);

  async function previewEmitter(guid: string | null) {
    if (!brpClient) return;
    setErrorBanner(null);
    try {
      await flushPendingWrites();
      if (guid) await brpClient.call("engine.audio.preview_emitter", { guid });
      else await brpClient.call("engine.audio.preview", { uuid: null });
    } catch (error) {
      setErrorBanner(String(error));
    }
  }

  function handleFieldMutate(
    typePath: string,
    nextValue: unknown,
    immediate = false,
  ) {
    if (!selectedNode || !brpClient) {
      return;
    }

    const guid = selectedNode.guid;
    const title = shortComponentName(typePath, registrySchema);
    const mergeKey = `${guid}:${typePath}`;
    const label = `Edit ${title}`;
    const refreshTree =
      typePath === "bevy_ecs::name::Name" ||
      typePath === "bevy_camera::visibility::Visibility";

    setComponentValues((prev) => ({
      ...prev,
      [typePath]: nextValue,
    }));

    const existingPending = pendingTimersRef.current.get(mergeKey);
    if (existingPending) {
      window.clearTimeout(existingPending.timerId);
      pendingTimersRef.current.delete(mergeKey);
    }

    const executeWrite = async () => {
      try {
        await brpClient.setComponent(
          guid,
          typePath,
          nextValue,
          mergeKey,
          label,
        );
        if (prefabRootNode) {
          void fetchPrefabMeta(fetchTokenRef.current);
        }
        onComponentChanged(refreshTree);
      } catch (err) {
        setErrorBanner(err instanceof Error ? err.message : String(err));
      }
    };

    if (immediate) {
      void executeWrite();
      return;
    }

    const timerId = window.setTimeout(() => {
      pendingTimersRef.current.delete(mergeKey);
      void executeWrite();
    }, 90);

    pendingTimersRef.current.set(mergeKey, {
      timerId,
      guid,
      typePath,
      value: nextValue,
      label,
      refreshTree,
    });
  }

  async function handleAddComponent(typePath: string) {
    if (!selectedNode || !brpClient) {
      return;
    }
    setAddMenuOpen(false);
    setAddSearch("");
    setErrorBanner(null);
    const defaultValue = typePath === MATERIAL_GRAPH
      ? defaultMaterialGraph(materialDomains[0] ?? "Pbr")
      : typePath === MODEL_ANIMATION ? defaultModelGraph() : typePath === SPRITE_ANIMATION ? defaultAnimation() : buildDefaultValueForType(typePath, registrySchema);
    try {
      await brpClient.addComponent(selectedNode.guid, typePath, defaultValue);
      setComponentValues((prev) => ({
        ...prev,
        [typePath]: defaultValue,
      }));
      if (prefabRootNode) {
        void fetchPrefabMeta(fetchTokenRef.current);
      }
      onComponentChanged(true);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleRemoveComponent(typePath: string) {
    if (!selectedNode || !brpClient || isProtectedComponent(typePath)) {
      return;
    }
    setErrorBanner(null);
    try {
      await brpClient.removeComponent(selectedNode.guid, typePath);
      if (prefabRootNode) {
        void fetchPrefabMeta(fetchTokenRef.current);
      }
      onComponentChanged(true);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : String(err));
    }
  }

  function toggleCardCollapse(typePath: string) {
    setCollapsedCards((prev) => {
      const next = new Set(prev);
      if (next.has(typePath)) {
        next.delete(typePath);
      } else {
        next.add(typePath);
      }
      return next;
    });
  }

  const queryInspectorControls = useCallback((): HTMLElement[] => {
    const body = inspectorBodyRef.current;
    if (!body) return [];
    return Array.from(
      body.querySelectorAll<HTMLElement>(
        "input:not(:disabled), select:not(:disabled), textarea:not(:disabled), button:not(:disabled)",
      ),
    ).filter(
      (el) => el.offsetParent !== null && !el.closest(".add-component-popover"),
    );
  }, []);

  const highlightInspectorControl = useCallback(
    (idx: number) => {
      const controls = queryInspectorControls();
      if (controls.length === 0) {
        clearVimFieldHighlight();
        vimFieldIndexRef.current = -1;
        return;
      }
      const clamped = Math.max(0, Math.min(controls.length - 1, idx));
      const target = controls[clamped];
      if (vimHighlightedElRef.current && vimHighlightedElRef.current !== target) {
        vimHighlightedElRef.current.removeAttribute("data-vim-field-active");
      }
      target.setAttribute("data-vim-field-active", "true");
      vimHighlightedElRef.current = target;
      vimFieldIndexRef.current = clamped;
      target.scrollIntoView({ block: "nearest" });
    },
    [queryInspectorControls, clearVimFieldHighlight],
  );

  useImperativeHandle(
    ref,
    () => ({
      moveFieldFocus(delta) {
        const controls = queryInspectorControls();
        if (controls.length === 0) return;
        const current = vimFieldIndexRef.current;
        const nextIdx =
          current < 0 || current >= controls.length
            ? delta > 0
              ? 0
              : controls.length - 1
            : (current + delta + controls.length) % controls.length;
        highlightInspectorControl(nextIdx);
      },
      selectFirstField() {
        highlightInspectorControl(0);
      },
      selectLastField() {
        const controls = queryInspectorControls();
        if (controls.length > 0) {
          highlightInspectorControl(controls.length - 1);
        }
      },
      activateFocusedField() {
        const controls = queryInspectorControls();
        if (controls.length === 0) return;
        const idx =
          vimFieldIndexRef.current >= 0 && vimFieldIndexRef.current < controls.length
            ? vimFieldIndexRef.current
            : 0;
        highlightInspectorControl(idx);
        const target = controls[idx];
        focusEditorWindow();
        if (
          target instanceof HTMLButtonElement ||
          (target instanceof HTMLInputElement &&
            (target.type === "checkbox" || target.type === "radio"))
        ) {
          target.click();
          return;
        }
        target.focus({ preventScroll: false });
        if (
          target instanceof HTMLInputElement &&
          target.type !== "color" &&
          target.type !== "range" &&
          target.type !== "file"
        ) {
          target.select();
        }
      },
      openAddComponent() {
        if (!selectedNode || !registrySchema || !brpClient) return;
        focusEditorWindow();
        setAddMenuOpen(true);
      },
    }),
    [
      queryInspectorControls,
      highlightInspectorControl,
      selectedNode,
      registrySchema,
      brpClient,
    ],
  );

  return (
    <div
      className={`panel ${vimPanelFocused ? "vim-panel-focused" : ""}`}
      onPointerDown={() => onFocusPanel?.()}
    >
      <div className="panel-header">
        <span>Inspector</span>
        <div className="panel-actions">
          <button
            type="button"
            className={`ghost-btn ${showRuntime ? "active-toggle" : ""}`}
            title="Show internal runtime components"
            onClick={() => setShowRuntime((v) => !v)}
          >
            Runtime
          </button>
          <button
            type="button"
            className="ghost-btn"
            disabled={!selectedNode || !brpClient || loading}
            title="Refresh component values"
            onClick={() => void fetchComponentValues()}
          >
            <RefreshCw size={12} />
          </button>
          <button
            type="button"
            className="ghost-btn"
            title="Collapse Inspector"
            onClick={onCollapse}
          >
            ×
          </button>
        </div>
      </div>

      {pieActive && (
        <div
          className={`inspector-pie-banner ${pieState === "playing" ? "playing" : "paused"}`}
          role="status"
        >
          <strong>PIE {pieState === "playing" ? "Playing" : "Paused"}:</strong>{" "}
          Runtime component edits are temporary and revert on Stop.
        </div>
      )}

      {!selectedNode ? (
        <div className="panel-body center-empty">
          <div className="muted">
            Select an entity in the World Outliner to inspect its components.
          </div>
        </div>
      ) : (
        <div ref={inspectorBodyRef} className="panel-body inspector-body">
          {pieActive && brpClient && selectedNode.components.includes("engine_navigation::behavior::BehaviorTree") && (
            <Suspense fallback={<InspectorLazyCardFallback label="Loading behavior debugger…" />}>
              <BehaviorDebugger key={selectedNode.entity_bits} client={brpClient} entity={selectedNode.entity_bits} />
            </Suspense>
          )}
          {pieActive && brpClient && selectedNode.components.includes(FLOATING_ORIGIN_TYPE) && (
            <Suspense fallback={<InspectorLazyCardFallback label="Loading floating origin debugger…" />}>
              <FloatingOriginDebugger key={`origin-${selectedNode.entity_bits}`} client={brpClient} entity={selectedNode.entity_bits} />
            </Suspense>
          )}
          {brpClient && hasNetworkComponent(selectedNode.components) && (
            <Suspense fallback={<InspectorLazyCardFallback label="Loading network debugger…" />}>
              <NetworkDebugger
                key={`net-${selectedNode.guid}`}
                client={brpClient}
                pieActive={pieActive}
                netConfigUuid={readAssetUuidValue(
                  (componentValues[NET_SESSION_TYPE] as { net_config?: unknown } | undefined)?.net_config,
                )}
                entityGuid={
                  selectedNode.components.includes(REPLICATED_TYPE) ? selectedNode.guid : null
                }
              />
            </Suspense>
          )}
          {brpClient && selectedNode.components.includes(TERRAIN_COMPONENT_TYPE) && (
            <Suspense fallback={<InspectorLazyCardFallback label="Loading terrain editor…" />}>
              <TerrainEditor
                key={`terrain-${selectedNode.guid}`}
                client={brpClient}
                entityGuid={selectedNode.guid}
                assets={resolvedAssets}
                readOnly={pieActive}
                revision={inspectorRevision}
                onToolStateChange={onTerrainToolChange}
                onAssetsMutated={onAssetsMutated}
              />
            </Suspense>
          )}
          {brpClient && selectedNode.components.includes(FOLIAGE_COMPONENT_TYPE) && (
            <Suspense fallback={<InspectorLazyCardFallback label="Loading foliage editor…" />}>
              <FoliageEditor
                key={`foliage-${selectedNode.guid}`}
                client={brpClient}
                entityGuid={selectedNode.guid}
                assets={resolvedAssets}
                readOnly={pieActive}
                revision={inspectorRevision}
                onToolStateChange={onTerrainToolChange}
                onAssetsMutated={onAssetsMutated}
              />
            </Suspense>
          )}
          <div className="inspector-entity-card">
            <div className="inspector-entity-top">
              <strong className="inspector-entity-name">{selectedNode.name}</strong>
              <div className="panel-actions">
                {!prefabRootNode && (
                  <button
                    type="button"
                    className="ghost-btn icon-mini"
                    disabled={pieActive}
                    title={
                      pieActive
                        ? "Saving prefabs is disabled during Play-In-Editor"
                        : "Save subtree as .prefab.ron"
                    }
                    onClick={() => onSaveAsPrefab(selectedNode)}
                  >
                    <PackagePlus size={13} />
                  </button>
                )}
                <button
                  type="button"
                  className="ghost-btn icon-mini"
                  title="Delete entity"
                  onClick={() => onDeleteEntity(selectedNode)}
                >
                  <Trash2 size={13} />
                </button>
              </div>
            </div>
            {selectedCount > 1 && (
              <div className="muted inspector-meta">{selectedCount} selected</div>
            )}
          </div>

          {prefabRootNode && (
            <div className="prefab-banner">
              <div className="prefab-banner-header">
                <span className="prefab-banner-title">
                  <Package size={13} />
                  <span>
                    {prefabInstance?.prefab_path ??
                      prefabRootNode.prefab_path ??
                      "Prefab Instance"}
                  </span>
                </span>
                <span className="badge">
                  {Object.keys(prefabInstance?.overrides ?? {}).length} overrides
                </span>
              </div>
              <div className="prefab-banner-actions">
                <button
                  type="button"
                  className="primary"
                  disabled={!brpClient || pieActive}
                  title={
                    pieActive
                      ? "Applying changes to prefab assets is disabled during Play-In-Editor"
                      : "Write instance changes back to .prefab.ron and propagate to sibling instances"
                  }
                  onClick={() => onApplyPrefab(selectedNode)}
                >
                  Apply to Prefab
                </button>
                <button
                  type="button"
                  disabled={
                    !brpClient ||
                    Object.keys(prefabInstance?.overrides ?? {}).length === 0
                  }
                  title="Revert all overrides on this prefab instance back to template"
                  onClick={() => onRevertPrefab(selectedNode)}
                >
                  <RotateCcw size={12} /> Revert All
                </button>
              </div>
            </div>
          )}

          {errorBanner && <div className="badge crashed">{errorBanner}</div>}

          <div className="inspector-actions-bar">
            <div
              ref={addMenuAnchorRef}
              className="popover-anchor"
              style={{ width: "100%" }}
            >
              <button
                type="button"
                className="primary"
                style={{ width: "100%", justifyContent: "center" }}
                disabled={!registrySchema || !brpClient}
                onClick={() => setAddMenuOpen((open) => !open)}
              >
                <Plus size={13} />
                Add Component
              </button>

              {addMenuOpen && (
                <div className="popover-card add-component-popover">
                  <input
                    type="text"
                    className="text-input"
                    value={addSearch}
                    onPointerDown={() => focusEditorWindow()}
                    onFocus={() => focusEditorWindow()}
                    onChange={(e) => setAddSearch(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Escape") {
                        e.preventDefault();
                        e.stopPropagation();
                        setAddMenuOpen(false);
                        setAddSearch("");
                        return;
                      }
                      if (e.key === "ArrowDown" || (e.ctrlKey && e.code === "KeyN")) {
                        e.preventDefault();
                        if (addableComponents.length > 0) {
                          setAddActiveIdx((i) => (i + 1) % addableComponents.length);
                        }
                        return;
                      }
                      if (e.key === "ArrowUp" || (e.ctrlKey && e.code === "KeyP")) {
                        e.preventDefault();
                        if (addableComponents.length > 0) {
                          setAddActiveIdx(
                            (i) => (i - 1 + addableComponents.length) % addableComponents.length,
                          );
                        }
                        return;
                      }
                      if (e.key === "Enter" && addableComponents.length > 0) {
                        e.preventDefault();
                        const chosen =
                          addableComponents[
                            Math.max(0, Math.min(addActiveIdx, addableComponents.length - 1))
                          ];
                        if (chosen) {
                          void handleAddComponent(chosen.typePath);
                        }
                      }
                    }}
                    placeholder="Search component type..."
                    autoFocus
                  />
                  <div ref={addMenuListRef} className="add-component-list">
                    {addableComponents.length === 0 ? (
                      <div className="muted">No matching components</div>
                    ) : (
                      addableComponents.map((item, idx) => (
                        <button
                          key={item.typePath}
                          type="button"
                          className={`ghost-btn preset-btn ${
                            idx === addActiveIdx ? "active" : ""
                          }`}
                          title={item.typePath}
                          onMouseEnter={() => setAddActiveIdx(idx)}
                          onClick={() => void handleAddComponent(item.typePath)}
                        >
                          <span>{item.shortPath}</span>
                          {item.badgeCategory && (
                            <span
                              className={`badge badge-${item.badgeCategory.toLowerCase()}`}
                            >
                              {item.badgeCategory}
                            </span>
                          )}
                        </button>
                      ))
                    )}
                  </div>
                </div>
              )}
            </div>
          </div>

          {visibleComponentPaths.map((typePath) => {
            const collapsed = collapsedCards.has(typePath);
            const title = shortComponentName(typePath, registrySchema);
            const canRemove = !isProtectedComponent(typePath);
            const compErr = componentErrors[typePath];
            const hasValue = typePath in componentValues;

            const activeSourceGuid =
              prefabMember?.source_guid ?? prefabInstance?.root_source_guid ?? null;
            const overridesMap = prefabInstance?.overrides ?? {};
            const modifiedFields: string[] = [];
            if (activeSourceGuid) {
              const compKey = `${activeSourceGuid}::${typePath}`;
              if (compKey in overridesMap) {
                modifiedFields.push("entire component");
              } else {
                const fieldPrefix = `${compKey}::`;
                for (const ovKey of Object.keys(overridesMap)) {
                  if (ovKey.startsWith(fieldPrefix)) {
                    modifiedFields.push(ovKey.slice(fieldPrefix.length));
                  }
                }
              }
            }
            const isOverridden = modifiedFields.length > 0;

            return (
              <section
                key={typePath}
                className={`component-card ${isOverridden ? "prefab-override" : ""}`}
              >
                <div
                  className="component-card-header"
                  title={typePath}
                  onClick={() => toggleCardCollapse(typePath)}
                >
                  <span className="component-card-title">
                    {collapsed ? (
                      <ChevronRight size={13} />
                    ) : (
                      <ChevronDown size={13} />
                    )}
                    <span>{title}</span>
                    {isOverridden && (
                      <span
                        className="override-badge"
                        title={`Modified from prefab: ${modifiedFields.join(", ")}`}
                      >
                        Modified
                      </span>
                    )}
                  </span>

                  <div className="panel-actions">
                    {isOverridden && (
                      <button
                        type="button"
                        className="ghost-btn icon-mini"
                        title={`Revert ${title} to prefab template`}
                        onClick={(e) => {
                          e.stopPropagation();
                          onRevertPrefabComponent(selectedNode, typePath);
                        }}
                      >
                        <RotateCcw size={11} />
                      </button>
                    )}
                    {canRemove && (
                      <button
                        type="button"
                        className="ghost-btn icon-mini"
                        title={`Remove ${title}`}
                        onClick={(e) => {
                          e.stopPropagation();
                          void handleRemoveComponent(typePath);
                        }}
                      >
                        ×
                      </button>
                    )}
                  </div>
                </div>

                {!collapsed && (
                  <div className="component-card-body">
                    {typePath === "engine_audio::AudioEmitter" && brpClient && (
                      <div className="audio-preview-bar">
                        <button
                          type="button"
                          className="primary"
                          onClick={() => void previewEmitter(selectedNode.guid)}
                        >
                          <Play size={12} /> Preview emitter
                        </button>
                        <button
                          type="button"
                          onClick={() => void previewEmitter(null)}
                        >
                          <Square size={11} /> Stop
                        </button>
                      </div>
                    )}
                    {typePath === "engine_vfx::components::VfxEmitter" && brpClient && (
                      <div className="audio-preview-bar">
                        {onEditVfx && (
                          <button
                            type="button"
                            className="primary"
                            onClick={() => {
                              const raw = componentValues[typePath] as
                                | { effect_uuid?: unknown; effect_path?: unknown }
                                | undefined;
                              const uuid = readAssetUuidValue(raw?.effect_uuid);
                              const assetPath = uuid
                                ? assets?.find((a) => a.uuid === uuid)?.relative_path
                                : undefined;
                              const rawPath =
                                typeof raw?.effect_path === "string" && raw.effect_path.trim()
                                  ? raw.effect_path.trim()
                                  : undefined;
                              onEditVfx(assetPath ?? rawPath ?? "vfx/effect.vfx.ron");
                            }}
                          >
                            <Sparkles size={12} /> Edit VFX Effect
                          </button>
                        )}
                        <button
                          type="button"
                          onClick={() => {
                            void brpClient
                              .vfxBurst({ guid: selectedNode.guid })
                              .catch((err) => setErrorBanner(String(err)));
                          }}
                        >
                          <Zap size={11} /> Trigger Burst
                        </button>
                      </div>
                    )}
                    {compErr ? (
                      <div className="muted">
                        Read-only / not BRP-serializable: {compErr}
                      </div>
                    ) : !hasValue ? (
                      <div className="muted">
                        {loading ? "Loading component..." : "No serialized data"}
                      </div>
                    ) : typePath === MATERIAL_GRAPH && brpClient ? (
                      <Suspense fallback={<div className="muted">Loading material graph editor…</div>}>
                        <MaterialGraphEditor
                          key={`${selectedNode.guid}:${valuesRevision}`}
                          value={componentValues[typePath] as MaterialGraph}
                          assets={resolvedAssets}
                          domains={materialDomains}
                          readOnly={pieActive}
                          onApply={async value => {
                            await brpClient.setComponent(selectedNode.guid, typePath, value, undefined, "Edit Material Graph");
                            if (fetchTokenRef.current === inspectorToken) {
                              setComponentValues(prev => ({ ...prev, [typePath]: value }));
                              if (prefabRootNode) void fetchPrefabMeta(inspectorToken);
                            }
                            onComponentChanged(false);
                          }}
                        />
                      </Suspense>
                    ) : typePath === MODEL_ANIMATION && brpClient ? (
                      <Suspense fallback={<div className="muted">Loading animation editor…</div>}>
                        <ModelAnimationEditor
                          key={`${selectedNode.guid}:${gltfUuid}`}
                          value={componentValues[typePath] as ModelAnimation}
                          valueRevision={valuesRevision}
                          asset={resolvedAssets.find(a => a.uuid === gltfUuid)}
                          client={brpClient}
                          assets={resolvedAssets}
                          onApply={v => handleFieldMutate(typePath, v, true)}
                        />
                      </Suspense>
                    ) : typePath === SPRITE_ANIMATION ? (
                      <Suspense fallback={<div className="muted">Loading sprite animation editor…</div>}>
                        <SpriteAnimationEditor
                          key={`${selectedNode.guid}:${valuesRevision}`}
                          value={componentValues[typePath] as SpriteAnimation}
                          atlasSize={atlas ? atlas.columns * atlas.rows : null}
                          onApply={v => handleFieldMutate(typePath, v, true)}
                        />
                      </Suspense>
                    ) : (
                      <SchemaField
                        typePath={typePath}
                        value={componentValues[typePath]}
                        schema={registrySchema}
                        assets={assets}
                        sceneEntities={sceneEntities}
                        currentEntityGuid={selectedNode.guid}
                        onEditVisualScript={onEditVisualScript}
                        onEditAudioGraph={onEditAudioGraph}
                        onChange={(nextVal, immediate) =>
                          handleFieldMutate(typePath, nextVal, immediate)
                        }
                      />
                    )}
                  </div>
                )}
              </section>
            );
          })}
        </div>
      )}
    </div>
  );
});
