import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  clearEngineLogs,
  DEFAULT_ENGINE_STATUS,
  focusEditorWindow,
  getEngineLogs,
  getEngineStatus,
  isRunningInTauri,
  listSampleProjects,
  loadProjectMetadata,
  pickOpenPrefabFile,
  pickOpenSceneFile,
  pickSavePrefabFile,
  pickSaveSceneFile,
  restartEngineHost,
  startEngineHost,
  subscribeEngineLogBatch,
  subscribeEngineStatus,
  subscribeNativeDialogOpen,
  subscribeOsFileDrop,
  type EngineHostStatus,
  type EngineLogMessage,
  type ProjectSummary,
} from "./lib/tauriBridge";
import { BrpClient } from "./protocol/brpClient";
import { EditorIpcClient, type IpcConnectionState } from "./protocol/ipcClient";
import type {
  AssetRecord,
  AssetRegistrySnapshot,
  AudioGraphSaveResult,
  BrpRegistrySchema,
  DecodedViewportFrame,
  EntityPresetKind,
  GizmoStatePayload,
  HistoryStatePayload,
  PieStatePayload,
  PrefabFileEntry,
  SceneTreeNode,
  ViewportCameraMode,
  ViewportInputEvent,
  ViewportStatePayload,
  VfxSaveResult,
  VScriptSaveResult,
  WorldMode,
} from "./protocol/types";
import { ConsolePanel } from "./components/ConsolePanel";
import {
  ContentBrowserPanel,
  type ContentBrowserPanelHandle,
} from "./components/ContentBrowserPanel";
import {
  DEFAULT_LAYOUT_STATE,
  DockLayout,
  estimateInitialViewportSize,
  loadSavedLayout,
  persistLayout,
  type BottomDockTab,
  type DockLayoutState,
} from "./components/DockLayout";
import {
  InspectorPanel,
  type InspectorPanelHandle,
} from "./components/InspectorPanel";
import {
  OutlinerPanel,
  type OutlinerPanelHandle,
} from "./components/OutlinerPanel";
import {
  CreateObjectDialog,
  type CreateObjectRequest,
} from "./components/CreateObjectDialog";
import { VimOverlay } from "./components/VimOverlay";
import {
  buildCreatableObjectPath,
  type CreatableObjectKind,
} from "./lib/objectNaming";
import {
  mapFlyKeyToNavCode,
  normalizeVimKey,
  resolveLeaderChord,
  type EditorPanelId,
  type ParsedVimCommand,
  type VimMode,
} from "./lib/vimMode";
import { Toolbar } from "./components/Toolbar";
import { ProjectHub } from "./components/ProjectHub";
import { rememberProject } from "./lib/recentProjects";
import {
  canSwitchCameraDimension,
  normalizeWorldMode,
  resolveProjectDisplayName,
  resolveProjectWorldMode,
} from "./lib/projectMode";
import { ViewportPanel } from "./components/ViewportPanel";
import { ModelWorkspace } from "./components/ModelWorkspace";
import type { VisualScriptTabState } from "./components/VisualScriptEditor";
import type { AudioGraphTabState } from "./components/AudioGraphEditor";
import type { VfxTabState } from "./components/VfxEditor";
import { isAudioGraphPath } from "./lib/audioGraphMeta";
import { InspectorWidgets } from "./lib/inspectorWidgetsContext";
import { EMPTY_EXTENSIONS, isProjectQuery, type EditorExtensions } from "./lib/editorExtensions";
import {
  formatBrushBanner,
  isSameTerrainToolState,
  type TerrainToolStatePayload,
} from "./lib/terrainFoliageMeta";
import { metricsStore } from "./lib/metricsStore";
import { useModelTabs, type ModelTab } from "./lib/modelTabs";
import { invoke } from "@tauri-apps/api/core";

const VisualScriptEditor = lazy(() =>
  import("./components/VisualScriptEditor").then((m) => ({
    default: m.VisualScriptEditor,
  })),
);
const AudioGraphEditor = lazy(() =>
  import("./components/AudioGraphEditor").then((m) => ({
    default: m.AudioGraphEditor,
  })),
);
const VfxEditor = lazy(() =>
  import("./components/VfxEditor").then((m) => ({ default: m.VfxEditor })),
);
const TilemapEditor = lazy(() =>
  import("./components/TilemapEditor").then((m) => ({
    default: m.TilemapEditor,
  })),
);
const ProjectSettingsDialog = lazy(() =>
  import("./components/ProjectSettingsDialog").then((m) => ({
    default: m.ProjectSettingsDialog,
  })),
);
const BuildExportDialog = lazy(() =>
  import("./components/BuildExportDialog").then((m) => ({
    default: m.BuildExportDialog,
  })),
);
const ProfilerPanel = lazy(() =>
  import("./components/ProfilerPanel").then((m) => ({
    default: m.ProfilerPanel,
  })),
);
const ExtensionPanel = lazy(() =>
  import("./components/ExtensionPanel").then((m) => ({
    default: m.ExtensionPanel,
  })),
);

const EMPTY_ASSETS: AssetRecord[] = [];
const ASSETS_CHANGED_DEBOUNCE_MS = 120;
const INITIAL_TREE_FALLBACK_MS = 750;
const MUTATION_TREE_FALLBACK_MS = 180;

function isSameHostStatus(a: EngineHostStatus, b: EngineHostStatus): boolean {
  return (
    a.state === b.state &&
    a.project_dir === b.project_dir &&
    a.project_name === b.project_name &&
    a.brp_url === b.brp_url &&
    a.ipc_url === b.ipc_url &&
    a.brp_port === b.brp_port &&
    a.ipc_port === b.ipc_port &&
    a.pid === b.pid &&
    a.last_error === b.last_error
  );
}

const DEFAULT_VIEWPORT_STATE: ViewportStatePayload = {
  viewport_mode: "offscreen",
  camera_mode: "3d",
  width: 1280,
  height: 720,
};

const DEFAULT_GIZMO_STATE: GizmoStatePayload = {
  mode: "translate",
  space: "world",
  snap: {
    enabled: false,
    translate_step: 0.5,
    translate_step_2d: 16,
    rotate_step_degrees: 15,
    scale_step: 0.1,
  },
};

const DEFAULT_HISTORY_STATE: HistoryStatePayload = {
  can_undo: false,
  can_redo: false,
  undo_label: null,
  redo_label: null,
  undo_len: 0,
  redo_len: 0,
};

const DEFAULT_PIE_STATE: PieStatePayload = {
  state: "editing",
  fixed_steps: 0,
  frame_count: 0,
  elapsed_secs: 0,
  using_scene_camera: false,
};

function findNodeByGuid(
  nodes: SceneTreeNode[],
  guid: string,
): SceneTreeNode | null {
  for (const node of nodes) {
    if (node.guid === guid) {
      return node;
    }
    const found = findNodeByGuid(node.children, guid);
    if (found) {
      return found;
    }
  }
  return null;
}

function findPrefabRootForGuid(
  nodes: SceneTreeNode[],
  guid: string,
  nearestRoot: SceneTreeNode | null = null,
): SceneTreeNode | null {
  for (const node of nodes) {
    const activeRoot = node.prefab_path ? node : nearestRoot;
    if (node.guid === guid) {
      return activeRoot;
    }
    const found = findPrefabRootForGuid(node.children, guid, activeRoot);
    if (found !== undefined && found !== null) {
      return found;
    }
  }
  return null;
}

export type FrameSubscriber = (frame: DecodedViewportFrame) => void;

interface VisualScriptTab {
  id: string;
  initialScriptPath: string;
  initialAssetUuid: string | null;
  scriptPath: string;
  assetUuid: string | null;
  isNew: boolean;
  dirty: boolean;
  errorCount: number;
}

interface AudioGraphTab {
  id: string;
  initialGraphPath: string;
  graphPath: string;
  isNew: boolean;
  dirty: boolean;
  errorCount: number;
}

interface VfxTab {
  id: string;
  vfxPath: string;
  dirty: boolean;
  errorCount: number;
}

export function App() {
  const [samples, setSamples] = useState<ProjectSummary[]>([]);
  const samplesRef = useRef<ProjectSummary[]>(samples);
  samplesRef.current = samples;
  const [hubOpen, setHubOpen] = useState(isRunningInTauri);
  const [projectDialog, setProjectDialog] = useState<"settings" | "export" | "tilemap" | null>(null);
  const [tilemapUuid, setTilemapUuid] = useState<string | null>(null);
  const [samplesLoading, setSamplesLoading] = useState(isRunningInTauri);
  const [activeProject, setActiveProject] = useState<ProjectSummary | null>(null);
  const [welcomeProjectName, setWelcomeProjectName] = useState<string | null>(null);
  const [welcomeWorldMode, setWelcomeWorldMode] = useState<WorldMode | null>(null);
  const [hostStatus, setHostStatus] = useState<EngineHostStatus>(DEFAULT_ENGINE_STATUS);
  const [ipcState, setIpcState] = useState<IpcConnectionState>("disconnected");
  const ipcStateRef = useRef<IpcConnectionState>(ipcState);
  ipcStateRef.current = ipcState;
  const [layout, setLayout] = useState<DockLayoutState>(() => loadSavedLayout());
  const layoutRef = useRef<DockLayoutState>(layout);
  layoutRef.current = layout;

  const [registrySchema, setRegistrySchema] = useState<BrpRegistrySchema | null>(null);
  const [extensions, setExtensions] = useState(EMPTY_EXTENSIONS);
  const [hierarchy, setHierarchy] = useState<SceneTreeNode[]>([]);
  const [prefabs, setPrefabs] = useState<PrefabFileEntry[]>([]);
  const [assetSnapshot, setAssetSnapshot] = useState<AssetRegistrySnapshot | null>(null);
  const [activeAssetFolder, setActiveAssetFolder] = useState("");
  const [activeBottomTab, setActiveBottomTab] = useState<BottomDockTab>("content");
  const [selection, setSelection] = useState<string[]>([]);
  const [viewportState, setViewportState] = useState<ViewportStatePayload>(
    DEFAULT_VIEWPORT_STATE,
  );
  const [gizmoState, setGizmoState] = useState<GizmoStatePayload>(
    DEFAULT_GIZMO_STATE,
  );
  const [historyState, setHistoryState] = useState<HistoryStatePayload>(
    DEFAULT_HISTORY_STATE,
  );
  const [pieState, setPieState] = useState<PieStatePayload>(DEFAULT_PIE_STATE);
  const [pieBusy, setPieBusy] = useState(false);
  const [viewportFocusToken, setViewportFocusToken] = useState(0);
  const [inspectorRevision, setInspectorRevision] = useState(0);
  const [sceneName, setSceneName] = useState("Untitled Scene");
  const [scenePath, setScenePath] = useState<string | null>(null);
  const [sceneDirty, setSceneDirty] = useState(false);

  const [logs, setLogs] = useState<EngineLogMessage[]>([]);
  const [physicsDebug, setPhysicsDebug] = useState(false);
  const [busy, setBusy] = useState(false);
  const [bannerError, setBannerError] = useState<string | null>(null);
  const [nativeDialogOpen, setNativeDialogOpen] = useState(false);
  const [createObjectRequest, setCreateObjectRequest] = useState<CreateObjectRequest | null>(null);
  const [outlinerMenuOpen, setOutlinerMenuOpen] = useState(false);
  const [contentMenuOpen, setContentMenuOpen] = useState(false);
  const [inspectorMenuOpen, setInspectorMenuOpen] = useState(false);
  const [terrainToolState, setTerrainToolState] = useState<TerrainToolStatePayload | null>(null);

  const setHostStatusDedup = useCallback((next: EngineHostStatus) => {
    setHostStatus((prev) => (isSameHostStatus(prev, next) ? prev : next));
  }, []);

  const handleTerrainToolChange = useCallback(
    (next: TerrainToolStatePayload | null) => {
      setTerrainToolState((prev) => (isSameTerrainToolState(prev, next) ? prev : next));
    },
    [],
  );

  // Modal Vim / keyboard-only workflow state.
  const [vimMode, setVimMode] = useState<VimMode>("normal");
  const [activePanel, setActivePanel] = useState<EditorPanelId>("viewport");
  const [vimPendingKeys, setVimPendingKeys] = useState<string[]>([]);
  const [vimCommandOpen, setVimCommandOpen] = useState(false);
  const [vimCommandInitial, setVimCommandInitial] = useState("");
  const [vimHelpOpen, setVimHelpOpen] = useState(false);
  const [vimStatusMessage, setVimStatusMessage] = useState<string | null>(null);
  const vimStatusTimerRef = useRef<number | null>(null);
  const viewportRmbDownRef = useRef(false);
  const activeFlyNavCodesRef = useRef<Set<string>>(new Set());
  const zenSnapshotRef = useRef<DockLayoutState | null>(null);
  const outlinerRef = useRef<OutlinerPanelHandle | null>(null);
  const contentBrowserRef = useRef<ContentBrowserPanelHandle | null>(null);
  const inspectorRef = useRef<InspectorPanelHandle | null>(null);

  const models = useModelTabs(hostStatus.project_dir, setBannerError);
  const [scriptTabs, setScriptTabs] = useState<VisualScriptTab[]>([]);
  const scriptTabsRef = useRef(scriptTabs);
  scriptTabsRef.current = scriptTabs;
  const [activeScriptTabId, setActiveScriptTabId] = useState<string | null>(null);
  const nextScriptTabSeqRef = useRef(1);

  const [audioGraphTabs, setAudioGraphTabs] = useState<AudioGraphTab[]>([]);
  const audioGraphTabsRef = useRef(audioGraphTabs);
  audioGraphTabsRef.current = audioGraphTabs;
  const [activeAudioGraphTabId, setActiveAudioGraphTabId] = useState<string | null>(null);
  const nextAudioGraphTabSeqRef = useRef(1);

  const [vfxTabs, setVfxTabs] = useState<VfxTab[]>([]);
  const vfxTabsRef = useRef(vfxTabs);
  vfxTabsRef.current = vfxTabs;
  const [activeVfxTabId, setActiveVfxTabId] = useState<string | null>(null);
  const nextVfxTabSeqRef = useRef(1);

  useEffect(() => {
    if (
      activeScriptTabId !== null ||
      activeAudioGraphTabId !== null ||
      activeVfxTabId !== null
    ) {
      models.hideAll();
    }
  }, [activeScriptTabId, activeAudioGraphTabId, activeVfxTabId, models.hideAll]);

  useEffect(() => subscribeNativeDialogOpen(setNativeDialogOpen), []);

  const pieActive = pieState.state !== "editing";
  const pieActiveRef = useRef(pieActive);
  pieActiveRef.current = pieActive;
  const pieBusyRef = useRef(false);
  const suppressDirtyUntilRef = useRef(0);

  const markSceneDirtyIfEditing = useCallback(() => {
    if (!pieActiveRef.current && performance.now() >= suppressDirtyUntilRef.current) {
      setSceneDirty(true);
    }
  }, []);

  const frameListenersRef = useRef(new Set<FrameSubscriber>());

  const subscribeFrames = useCallback((listener: FrameSubscriber): (() => void) => {
    frameListenersRef.current.add(listener);
    return () => {
      frameListenersRef.current.delete(listener);
    };
  }, []);

  const pendingLogsRef = useRef<EngineLogMessage[]>([]);
  const logFlushRafRef = useRef<number | null>(null);

  const flushPendingLogs = useCallback(() => {
    logFlushRafRef.current = null;
    if (pendingLogsRef.current.length === 0) {
      return;
    }
    const batch = pendingLogsRef.current;
    pendingLogsRef.current = [];
    setLogs((prev) => {
      const combined = [...prev, ...batch];
      return combined.length > 500 ? combined.slice(-500) : combined;
    });
  }, []);

  const appendLogs = useCallback(
    (entries: EngineLogMessage[]) => {
      if (entries.length === 0) {
        return;
      }
      if (logFlushRafRef.current !== null) {
        window.cancelAnimationFrame(logFlushRafRef.current);
        logFlushRafRef.current = null;
      }
      const combinedBatch =
        pendingLogsRef.current.length > 0
          ? [...pendingLogsRef.current, ...entries]
          : entries;
      pendingLogsRef.current = [];
      setLogs((prev) => {
        const combined = [...prev, ...combinedBatch];
        return combined.length > 500 ? combined.slice(-500) : combined;
      });
    },
    [],
  );

  const appendLog = useCallback(
    (entry: EngineLogMessage) => {
      pendingLogsRef.current.push(entry);
      if (logFlushRafRef.current === null) {
        logFlushRafRef.current = window.requestAnimationFrame(flushPendingLogs);
      }
    },
    [flushPendingLogs],
  );

  useEffect(() => {
    return () => {
      if (logFlushRafRef.current !== null) {
        window.cancelAnimationFrame(logFlushRafRef.current);
        logFlushRafRef.current = null;
      }
      pendingLogsRef.current = [];
    };
  }, []);

  const updateLayout = useCallback(
    (next: DockLayoutState, options?: { transient?: boolean }) => {
      setLayout(next);
      if (!options?.transient) {
        persistLayout(next);
      }
    },
    [],
  );

  useEffect(() => {
    let active = true;
    const unlisteners: Array<() => void> = [];

    // Fetch sample projects independently so Recent Projects / Browse are immediately clickable.
    void listSampleProjects()
      .then((foundSamples) => {
        if (!active) return;
        setSamples(foundSamples);
      })
      .catch(() => {})
      .finally(() => {
        if (active) setSamplesLoading(false);
      });

    async function bootstrap() {
      const [initialStatus, initialLogs, unlistenStatus, unlistenLogs] =
        await Promise.all([
          getEngineStatus(),
          getEngineLogs(),
          subscribeEngineStatus((next) => {
            if (active) {
              setHostStatusDedup(next);
            }
          }),
          subscribeEngineLogBatch((entries) => {
            if (active) {
              appendLogs(entries);
            }
          }),
        ]);

      if (!active) {
        unlistenStatus();
        unlistenLogs();
        return;
      }

      unlisteners.push(unlistenStatus, unlistenLogs);
      setHostStatusDedup(initialStatus);
      if (initialLogs.length > 0) {
        setLogs(initialLogs.slice(-500));
      }

      if (initialStatus.state === "running") {
        setHubOpen(false);
      }

      if (initialStatus.project_dir) {
        const matched = samplesRef.current.find(
          (item) => item.root_dir === initialStatus.project_dir,
        );
        if (matched) {
          setActiveProject(matched);
        } else {
          try {
            const loaded = await loadProjectMetadata(initialStatus.project_dir);
            if (active) {
              setActiveProject(loaded);
            }
          } catch {
            // Keep existing status.
          }
        }
      }
    }

    void bootstrap().catch((err) => {
      if (active) setBannerError(err instanceof Error ? err.message : String(err));
    });

    return () => {
      active = false;
      for (const unlisten of unlisteners) {
        unlisten();
      }
    };
  }, [appendLogs, setHostStatusDedup]);

  const effectiveBrpUrl = useMemo(() => {
    if (hostStatus.state === "running" && hostStatus.brp_url) {
      return hostStatus.brp_url;
    }
    if (!isRunningInTauri()) {
      return "http://127.0.0.1:15702";
    }
    return null;
  }, [hostStatus.state, hostStatus.brp_url]);

  const effectiveIpcUrl = useMemo(() => {
    if (hostStatus.state === "running" && hostStatus.ipc_url) {
      return hostStatus.ipc_url;
    }
    if (!isRunningInTauri()) {
      return "ws://127.0.0.1:15704";
    }
    return null;
  }, [hostStatus.state, hostStatus.ipc_url]);

  const brpSessionKey = effectiveBrpUrl
    ? `${effectiveBrpUrl}:${hostStatus.pid ?? "dev"}`
    : null;

  const brpClient = useMemo(
    () =>
      effectiveBrpUrl && brpSessionKey
        ? new BrpClient(effectiveBrpUrl, brpSessionKey)
        : null,
    [effectiveBrpUrl, brpSessionKey],
  );

  const ipcClient = useMemo(
    () => (effectiveIpcUrl ? new EditorIpcClient(effectiveIpcUrl) : null),
    [effectiveIpcUrl],
  );

  // Refs for deduplicating asset list fetches & hierarchy fallback fetches across WS + BRP.
  const hierarchyVersionRef = useRef(0);
  const hierarchyReceivedForClientRef = useRef(false);
  const pieReceivedForClientRef = useRef(false);
  const treeFallbackTimerRef = useRef<number | null>(null);
  const treeFetchInFlightRef = useRef<Promise<void> | null>(null);

  const assetsFetchInFlightRef = useRef<Promise<AssetRegistrySnapshot | null> | null>(null);
  const assetsLoadedForClientRef = useRef(false);
  const assetsInitialHelloHandledRef = useRef(false);
  const assetsFetchedRevRef = useRef(-1);
  const assetsPendingRevRef = useRef<number | null>(null);
  const assetsDebounceTimerRef = useRef<number | null>(null);

  useEffect(() => {
    hierarchyReceivedForClientRef.current = false;
    pieReceivedForClientRef.current = false;
    assetsLoadedForClientRef.current = false;
    assetsInitialHelloHandledRef.current = false;
    assetsFetchedRevRef.current = -1;
    assetsPendingRevRef.current = null;
    if (assetsDebounceTimerRef.current !== null) {
      window.clearTimeout(assetsDebounceTimerRef.current);
      assetsDebounceTimerRef.current = null;
    }
    if (treeFallbackTimerRef.current !== null) {
      window.clearTimeout(treeFallbackTimerRef.current);
      treeFallbackTimerRef.current = null;
    }
  }, [brpClient]);

  useEffect(() => {
    return () => {
      if (assetsDebounceTimerRef.current !== null) {
        window.clearTimeout(assetsDebounceTimerRef.current);
        assetsDebounceTimerRef.current = null;
      }
      if (treeFallbackTimerRef.current !== null) {
        window.clearTimeout(treeFallbackTimerRef.current);
        treeFallbackTimerRef.current = null;
      }
    };
  }, []);

  const applyAssetSnapshot = useCallback((snapshot: AssetRegistrySnapshot) => {
    assetsLoadedForClientRef.current = true;
    setAssetSnapshot(snapshot);
  }, []);

  const refreshAssets = useCallback(
    async (targetRevision?: number): Promise<void> => {
      if (!brpClient) {
        return;
      }
      if (
        targetRevision !== undefined &&
        targetRevision <= assetsFetchedRevRef.current &&
        assetsLoadedForClientRef.current
      ) {
        return;
      }
      if (assetsFetchInFlightRef.current) {
        const nextPending =
          targetRevision !== undefined
            ? Math.max(assetsPendingRevRef.current ?? -1, targetRevision)
            : Math.max(assetsPendingRevRef.current ?? -1, assetsFetchedRevRef.current + 1);
        assetsPendingRevRef.current = nextPending;
        await assetsFetchInFlightRef.current;
        return;
      }

      const clientAtStart = brpClient;
      const requestedRev = targetRevision;
      let task: Promise<AssetRegistrySnapshot | null> | null = null;
      task = (async (): Promise<AssetRegistrySnapshot | null> => {
        try {
          const snap = await clientAtStart.listAssets();
          if (brpClient !== clientAtStart) {
            return null;
          }
          assetsLoadedForClientRef.current = true;
          if (requestedRev !== undefined) {
            assetsFetchedRevRef.current = Math.max(
              assetsFetchedRevRef.current,
              requestedRev,
            );
          }
          setAssetSnapshot(snap);
          return snap;
        } catch {
          // Ignored; next IPC welcome or reconnect syncs state.
          return null;
        } finally {
          if (assetsFetchInFlightRef.current === task) {
            assetsFetchInFlightRef.current = null;
          }
          const pending = assetsPendingRevRef.current;
          assetsPendingRevRef.current = null;
          if (
            pending !== null &&
            pending > assetsFetchedRevRef.current &&
            brpClient === clientAtStart
          ) {
            void refreshAssets(pending);
          }
        }
      })();
      assetsFetchInFlightRef.current = task;
      await task;
    },
    [brpClient],
  );

  const fetchWorldTreeSingleFlight = useCallback(async () => {
    if (!brpClient) {
      return;
    }
    if (treeFetchInFlightRef.current) {
      await treeFetchInFlightRef.current;
      return;
    }
    const clientAtStart = brpClient;
    let task: Promise<void> | null = null;
    task = (async () => {
      try {
        const tree = await clientAtStart.getWorldTree();
        if (brpClient === clientAtStart) {
          hierarchyReceivedForClientRef.current = true;
          hierarchyVersionRef.current += 1;
          setHierarchy(tree.roots);
          setSceneName(tree.scene_name);
          setScenePath(tree.scene_path);
        }
      } catch {
        // Hierarchy snapshot over WS will sync on next tick.
      } finally {
        if (treeFetchInFlightRef.current === task) {
          treeFetchInFlightRef.current = null;
        }
      }
    })();
    treeFetchInFlightRef.current = task;
    await task;
  }, [brpClient]);

  const syncWorldTreeAfterMutation = useCallback(() => {
    if (!brpClient) {
      return;
    }
    if (ipcStateRef.current !== "connected") {
      void fetchWorldTreeSingleFlight();
      return;
    }
    const versionAtMutation = hierarchyVersionRef.current;
    if (treeFallbackTimerRef.current !== null) {
      window.clearTimeout(treeFallbackTimerRef.current);
    }
    treeFallbackTimerRef.current = window.setTimeout(() => {
      treeFallbackTimerRef.current = null;
      if (hierarchyVersionRef.current === versionAtMutation) {
        void fetchWorldTreeSingleFlight();
      }
    }, MUTATION_TREE_FALLBACK_MS);
  }, [brpClient, fetchWorldTreeSingleFlight]);

  useEffect(() => {
    if (hostStatus.state === "stopped" || hostStatus.state === "crashed") {
      setPieState(DEFAULT_PIE_STATE);
      metricsStore.reset();
    }
  }, [hostStatus.state]);

  useEffect(() => {
    if (!ipcClient) {
      setIpcState("disconnected");
      setPieState(DEFAULT_PIE_STATE);
      metricsStore.reset();
      return;
    }

    const unsubs = [
      ipcClient.onConnectionState((nextState) => {
        setIpcState(nextState);
        if (nextState === "disconnected") {
          setPieState(DEFAULT_PIE_STATE);
          metricsStore.reset();
        }
      }),
      ipcClient.onWelcome((welcome) => {
        setWelcomeProjectName(welcome.project_name);
        setWelcomeWorldMode(welcome.world_mode);
        setSceneName(welcome.scene_name);
        setScenePath(welcome.scene_path);
        setSceneDirty(false);
        setViewportState((prev) => ({
          ...prev,
          viewport_mode: welcome.viewport_mode,
          camera_mode: welcome.camera_mode,
        }));
      }),
      ipcClient.onHierarchy((roots) => {
        hierarchyReceivedForClientRef.current = true;
        hierarchyVersionRef.current += 1;
        setHierarchy(roots);
      }),
      ipcClient.onSelection(setSelection),
      ipcClient.onViewportState(setViewportState),
      ipcClient.onGizmoState(setGizmoState),
      ipcClient.onHistoryState(setHistoryState),
      ipcClient.onPieState((next) => {
        pieReceivedForClientRef.current = true;
        const wasActive = pieActiveRef.current;
        const nextActive = next.state !== "editing";
        if (wasActive && !nextActive) {
          suppressDirtyUntilRef.current = performance.now() + 500;
        }
        pieActiveRef.current = nextActive;
        setPieState(next);
      }),
      ipcClient.onInspectorRefresh(() => {
        markSceneDirtyIfEditing();
        setInspectorRevision((rev) => rev + 1);
      }),
      ipcClient.onMetrics((next) => {
        metricsStore.setMetrics(next);
      }),
      ipcClient.onLog((entry) => {
        appendLog({
          timestamp_ms: Date.now(),
          level: entry.level,
          target: entry.target,
          message: entry.message,
        });
      }),
      ipcClient.onError((message) => {
        setBannerError(message);
        appendLog({
          timestamp_ms: Date.now(),
          level: "error",
          target: "ipc",
          message,
        });
      }),
      ipcClient.onFrame((frame) => {
        for (const listener of frameListenersRef.current) {
          listener(frame);
        }
      }),
    ];

    ipcClient.connect();

    return () => {
      for (const unsub of unsubs) {
        unsub();
      }
      ipcClient.disconnect();
    };
  }, [ipcClient, appendLog, markSceneDirtyIfEditing]);

  // Start BRP bootstrap as soon as `brpClient` exists (un-gated from WS `ipcState`).
  // Decouple heavy `getRegistrySchema()` from fast endpoints (`listPrefabs`, `listAssets`, `physics.debug`),
  // and omit redundant `getWorldTree` / `getPieState` since WS Hello already pushes both.
  useEffect(() => {
    if (!brpClient) {
      return;
    }

    let cancelled = false;
    const controller = new AbortController();

    // 1. Heavy schema fetch runs independently so it never head-of-line blocks prefabs/assets.
    void brpClient
      .getRegistrySchema({ signal: controller.signal })
      .then((schema) => {
        if (!cancelled) {
          setRegistrySchema(schema);
        }
      })
      .catch((err) => {
        if (!cancelled && !(err instanceof Error && err.name === "AbortError")) {
          appendLog({
            timestamp_ms: Date.now(),
            level: "warn",
            target: "brp",
            message: err instanceof Error ? err.message : String(err),
          });
        }
      });

    // 2. Fast metadata calls populate UI immediately in parallel.
    void brpClient
      .listPrefabs()
      .then((prefabList) => {
        if (!cancelled) {
          setPrefabs(prefabList.prefabs);
        }
      })
      .catch(() => {});

    void refreshAssets();

    void brpClient
      .call<{ enabled: boolean }>("engine.physics.debug", undefined, controller.signal)
      .then((debugState) => {
        if (!cancelled) {
          setPhysicsDebug(debugState.enabled);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setPhysicsDebug(false);
        }
      });

    // 3. Fallback for hierarchy / PIE state only if WS Hello didn't deliver them.
    const fallbackTimer = window.setTimeout(() => {
      if (cancelled) return;
      if (!hierarchyReceivedForClientRef.current) {
        void fetchWorldTreeSingleFlight();
      }
      if (!pieReceivedForClientRef.current) {
        void brpClient
          .getPieState()
          .then((currentPie) => {
            if (!cancelled && !pieReceivedForClientRef.current) {
              pieReceivedForClientRef.current = true;
              setPieState(currentPie);
            }
          })
          .catch(() => {});
      }
    }, INITIAL_TREE_FALLBACK_MS);

    return () => {
      cancelled = true;
      controller.abort();
      window.clearTimeout(fallbackTimer);
    };
  }, [brpClient, appendLog, refreshAssets, fetchWorldTreeSingleFlight]);

  useEffect(() => {
    let active = true;
    setExtensions(EMPTY_EXTENSIONS);
    if (brpClient) {
      void brpClient
        .call<EditorExtensions>("engine.extensions.list")
        .then((result) => {
          if (active && result?.tabs && result?.inspectors) setExtensions(result);
        })
        .catch(() => {
          /* Older hosts have no project contributions. */
        });
    }
    return () => {
      active = false;
    };
  }, [brpClient]);

  // Poll PIE telemetry lightly while Playing so elapsed time and fixed step counts stay live.
  useEffect(() => {
    if (!brpClient || ipcState !== "connected" || pieState.state !== "playing") {
      return;
    }
    let live = true;
    let inFlight = false;
    const interval = window.setInterval(() => {
      if (!live || inFlight) {
        return;
      }
      inFlight = true;
      void brpClient
        .getPieState()
        .then((next) => {
          if (live && !pieBusyRef.current) {
            pieActiveRef.current = next.state !== "editing";
            setPieState(next);
          }
        })
        .catch(() => {})
        .finally(() => {
          inFlight = false;
        });
    }, 250);
    return () => {
      live = false;
      window.clearInterval(interval);
    };
  }, [brpClient, ipcState, pieState.state]);

  const createModel = useCallback(
    async (path: string) => {
      if (!brpClient || !hostStatus.project_dir) {
        throw new Error("Start a project first");
      }
      await invoke("create_model", { path, project: hostStatus.project_dir });
      const snapshot = await brpClient.rescanAssets();
      applyAssetSnapshot(snapshot);
      const asset = snapshot.assets.find((a) => a.relative_path === path);
      if (!asset) {
        throw new Error(`Created ${path}, but it has not been indexed yet`);
      }
      setActiveScriptTabId(null);
      setActiveAudioGraphTabId(null);
      setActiveVfxTabId(null);
      await models.open(asset);
      return asset.uuid;
    },
    [brpClient, hostStatus.project_dir, models.open],
  );

  const handleOpenModel = useCallback(
    async (asset: AssetRecord) => {
      setActiveScriptTabId(null);
      setActiveAudioGraphTabId(null);
      setActiveVfxTabId(null);
      await models.open(asset);
    },
    [models.open],
  );

  const openVisualScript = useCallback(
    (opts: { scriptPath: string; assetUuid: string | null; isNew: boolean }) => {
      models.setActive(null);
      models.hideAll();
      setActiveAudioGraphTabId(null);
      setActiveVfxTabId(null);
      const existing = scriptTabsRef.current.find(
        (tab) =>
          (opts.assetUuid && tab.assetUuid === opts.assetUuid) ||
          (opts.scriptPath && tab.scriptPath === opts.scriptPath),
      );
      if (existing) {
        setActiveScriptTabId(existing.id);
        return;
      }
      const id = `vscript-${nextScriptTabSeqRef.current++}`;
      const nextTab: VisualScriptTab = {
        id,
        initialScriptPath: opts.scriptPath,
        initialAssetUuid: opts.assetUuid,
        scriptPath: opts.scriptPath,
        assetUuid: opts.assetUuid,
        isNew: opts.isNew,
        dirty: opts.isNew,
        errorCount: 0,
      };
      setScriptTabs((prev) => [...prev, nextTab]);
      setActiveScriptTabId(id);
    },
    [models.setActive, models.hideAll],
  );

  const handleCreateVisualScript = useCallback(
    (scriptPath: string) => {
      const existingAsset = assetSnapshot?.assets.find(
        (a) => a.relative_path === scriptPath,
      );
      openVisualScript({
        scriptPath,
        assetUuid: existingAsset?.uuid ?? null,
        isNew: !existingAsset,
      });
    },
    [assetSnapshot, openVisualScript],
  );

  const handleEditVisualScriptAsset = useCallback(
    (asset: AssetRecord) => {
      openVisualScript({
        scriptPath: asset.relative_path,
        assetUuid: asset.uuid,
        isNew: false,
      });
    },
    [openVisualScript],
  );

  const handleEditVisualScriptUuid = useCallback(
    (assetUuid: string) => {
      const asset = assetSnapshot?.assets.find((a) => a.uuid === assetUuid);
      openVisualScript({
        scriptPath: asset?.relative_path ?? "",
        assetUuid,
        isNew: false,
      });
    },
    [assetSnapshot, openVisualScript],
  );

  const handleSelectScriptTab = useCallback(
    (id: string | null) => {
      if (id !== null) {
        models.setActive(null);
        models.hideAll();
        setActiveAudioGraphTabId(null);
        setActiveVfxTabId(null);
      }
      setActiveScriptTabId(id);
    },
    [models.setActive, models.hideAll],
  );

  const handleCloseScriptTab = useCallback((id: string) => {
    setScriptTabs((prev) => prev.filter((tab) => tab.id !== id));
    setActiveScriptTabId((prev) => (prev === id ? null : prev));
  }, []);

  const openAudioGraph = useCallback(
    (opts: { graphPath: string; isNew: boolean }) => {
      models.setActive(null);
      models.hideAll();
      setActiveScriptTabId(null);
      setActiveVfxTabId(null);
      const existing = audioGraphTabsRef.current.find(
        (tab) => tab.graphPath === opts.graphPath,
      );
      if (existing) {
        setActiveAudioGraphTabId(existing.id);
        return;
      }
      const id = `agraph-${nextAudioGraphTabSeqRef.current++}`;
      const nextTab: AudioGraphTab = {
        id,
        initialGraphPath: opts.graphPath,
        graphPath: opts.graphPath,
        isNew: opts.isNew,
        dirty: opts.isNew,
        errorCount: 0,
      };
      setAudioGraphTabs((prev) => [...prev, nextTab]);
      setActiveAudioGraphTabId(id);
    },
    [models.setActive, models.hideAll],
  );

  const handleCreateAudioGraph = useCallback(
    (graphPath: string) => {
      const existingAsset = assetSnapshot?.assets.find(
        (a) => a.relative_path === graphPath,
      );
      openAudioGraph({
        graphPath,
        isNew: !existingAsset,
      });
    },
    [assetSnapshot, openAudioGraph],
  );

  const handleEditAudioGraphPath = useCallback(
    (graphPath: string) => {
      const normalized = graphPath.trim() || "audio/ambient_synth.agraph.ron";
      openAudioGraph({
        graphPath: normalized,
        isNew: false,
      });
    },
    [openAudioGraph],
  );

  const handleOpenDefaultAudioGraph = useCallback(() => {
    if (audioGraphTabsRef.current.length > 0) {
      const last = audioGraphTabsRef.current[audioGraphTabsRef.current.length - 1];
      models.setActive(null);
      models.hideAll();
      setActiveScriptTabId(null);
      setActiveVfxTabId(null);
      setActiveAudioGraphTabId(last.id);
      return;
    }
    const existing = assetSnapshot?.assets.find((a) =>
      isAudioGraphPath(a.relative_path),
    );
    openAudioGraph({
      graphPath: existing?.relative_path ?? "audio/ambient_synth.agraph.ron",
      isNew: false,
    });
  }, [assetSnapshot, models.setActive, models.hideAll, openAudioGraph]);

  const handleSelectAudioGraphTab = useCallback(
    (id: string | null) => {
      if (id !== null) {
        models.setActive(null);
        models.hideAll();
        setActiveScriptTabId(null);
        setActiveVfxTabId(null);
      }
      setActiveAudioGraphTabId(id);
    },
    [models.setActive, models.hideAll],
  );

  const handleCloseAudioGraphTab = useCallback((id: string) => {
    setAudioGraphTabs((prev) => prev.filter((tab) => tab.id !== id));
    setActiveAudioGraphTabId((prev) => (prev === id ? null : prev));
  }, []);

  const handleAudioGraphTabStateChange = useCallback(
    (id: string, state: AudioGraphTabState) => {
      setAudioGraphTabs((prev) => {
        let changed = false;
        const next = prev.map((tab) => {
          if (tab.id !== id) return tab;
          if (
            tab.dirty === state.dirty &&
            tab.errorCount === state.errorCount &&
            tab.graphPath === state.graphPath
          ) {
            return tab;
          }
          changed = true;
          return {
            ...tab,
            dirty: state.dirty,
            errorCount: state.errorCount,
            graphPath: state.graphPath,
          };
        });
        return changed ? next : prev;
      });
    },
    [],
  );

  const handleAudioGraphSaved = useCallback(
    async (id: string, res: AudioGraphSaveResult) => {
      setAudioGraphTabs((prev) =>
        prev.map((tab) =>
          tab.id === id
            ? {
                ...tab,
                isNew: false,
                dirty: false,
                graphPath: res.path || tab.graphPath,
              }
            : tab,
        ),
      );
      await refreshAssets();
      appendLog({
        timestamp_ms: Date.now(),
        level: "info",
        target: "audio_graph",
        message: `Saved audio DSP graph '${res.path}'`,
      });
    },
    [refreshAssets, appendLog],
  );

  const openVfx = useCallback(
    (vfxPath: string) => {
      models.setActive(null);
      models.hideAll();
      setActiveScriptTabId(null);
      setActiveAudioGraphTabId(null);
      const existing = vfxTabsRef.current.find((t) => t.vfxPath === vfxPath);
      if (existing) {
        setActiveVfxTabId(existing.id);
        return;
      }
      const id = `vfx-${nextVfxTabSeqRef.current++}`;
      setVfxTabs((prev) => [...prev, { id, vfxPath, dirty: false, errorCount: 0 }]);
      setActiveVfxTabId(id);
    },
    [models.setActive, models.hideAll],
  );

  const handleCreateVfx = useCallback(
    (vfxPath: string) => {
      openVfx(vfxPath);
    },
    [openVfx],
  );

  const handleEditVfxPath = useCallback(
    (vfxPath: string) => {
      openVfx(vfxPath.trim() || "vfx/sparks.vfx.ron");
    },
    [openVfx],
  );

  const handleSelectVfxTab = useCallback(
    (id: string | null) => {
      if (id !== null) {
        models.setActive(null);
        models.hideAll();
        setActiveScriptTabId(null);
        setActiveAudioGraphTabId(null);
      }
      setActiveVfxTabId(id);
    },
    [models.setActive, models.hideAll],
  );

  const handleCloseVfxTab = useCallback((id: string) => {
    setVfxTabs((prev) => prev.filter((tab) => tab.id !== id));
    setActiveVfxTabId((prev) => (prev === id ? null : prev));
  }, []);

  const handleVfxTabStateChange = useCallback((id: string, state: VfxTabState) => {
    setVfxTabs((prev) => {
      let changed = false;
      const next = prev.map((tab) => {
        if (tab.id !== id) return tab;
        if (
          tab.dirty === state.dirty &&
          tab.errorCount === state.errorCount &&
          tab.vfxPath === state.path
        ) {
          return tab;
        }
        changed = true;
        return {
          ...tab,
          dirty: state.dirty,
          errorCount: state.errorCount,
          vfxPath: state.path,
        };
      });
      return changed ? next : prev;
    });
  }, []);

  const handleVfxSaved = useCallback(
    async (id: string, res: VfxSaveResult) => {
      setVfxTabs((prev) =>
        prev.map((tab) =>
          tab.id === id ? { ...tab, dirty: false, vfxPath: res.path || tab.vfxPath } : tab,
        ),
      );
      await refreshAssets();
      appendLog({
        timestamp_ms: Date.now(),
        level: "info",
        target: "vfx",
        message: `Saved GPU VFX effect '${res.path}'`,
      });
    },
    [refreshAssets, appendLog],
  );

  const handleScriptTabStateChange = useCallback(
    (id: string, state: VisualScriptTabState) => {
      setScriptTabs((prev) => {
        let changed = false;
        const next = prev.map((tab) => {
          if (tab.id !== id) return tab;
          if (
            tab.dirty === state.dirty &&
            tab.errorCount === state.errorCount &&
            tab.scriptPath === state.scriptPath &&
            tab.assetUuid === state.assetUuid
          ) {
            return tab;
          }
          changed = true;
          return {
            ...tab,
            dirty: state.dirty,
            errorCount: state.errorCount,
            scriptPath: state.scriptPath,
            assetUuid: state.assetUuid,
          };
        });
        return changed ? next : prev;
      });
    },
    [],
  );

  const handleVisualScriptSaved = useCallback(
    async (id: string, res: VScriptSaveResult, meta?: { stillDirty?: boolean }) => {
      setScriptTabs((prev) =>
        prev.map((tab) =>
          tab.id === id
            ? {
                ...tab,
                isNew: false,
                dirty: meta?.stillDirty ? true : false,
                scriptPath: res.script_path || tab.scriptPath,
                assetUuid: res.asset_uuid ?? tab.assetUuid,
              }
            : tab,
        ),
      );
      await refreshAssets();
      appendLog({
        timestamp_ms: Date.now(),
        level: "info",
        target: "vscript",
        message: `Saved visual script '${res.script_path}' (${res.graph_path})`,
      });
    },
    [refreshAssets, appendLog],
  );

  const handleModelSaved = useCallback(
    async (tab: ModelTab) => {
      if (!brpClient) {
        return;
      }
      try {
        const snapshot = await brpClient.rescanAssets();
        applyAssetSnapshot(snapshot);
        appendLog({
          timestamp_ms: Date.now(),
          level: "info",
          target: "blender",
          message: `Published model '${tab.path}' and refreshed project assets`,
        });
      } catch (err) {
        appendLog({
          timestamp_ms: Date.now(),
          level: "warn",
          target: "blender",
          message: `Saved model '${tab.path}', but asset rescan failed: ${
            err instanceof Error ? err.message : String(err)
          }`,
        });
      }
    },
    [brpClient, applyAssetSnapshot, appendLog],
  );

  // Coalesce rapid `AssetsChanged` IPC events (120ms debounce + revision & single-flight guards)
  // and skip duplicate initial `hello` refreshes when BRP bootstrap already fetched or is fetching.
  useEffect(() => {
    if (!ipcClient || !brpClient) {
      return;
    }
    return ipcClient.onAssetsChanged((revision) => {
      if (!assetsInitialHelloHandledRef.current) {
        assetsInitialHelloHandledRef.current = true;
        if (assetsFetchInFlightRef.current !== null || assetsLoadedForClientRef.current) {
          assetsFetchedRevRef.current = Math.max(assetsFetchedRevRef.current, revision);
          return;
        }
      }
      if (revision <= assetsFetchedRevRef.current && assetsLoadedForClientRef.current) {
        return;
      }
      assetsPendingRevRef.current = Math.max(
        assetsPendingRevRef.current ?? -1,
        revision,
      );
      if (assetsDebounceTimerRef.current !== null) {
        window.clearTimeout(assetsDebounceTimerRef.current);
      }
      assetsDebounceTimerRef.current = window.setTimeout(() => {
        assetsDebounceTimerRef.current = null;
        const targetRev = assetsPendingRevRef.current ?? revision;
        assetsPendingRevRef.current = null;
        void refreshAssets(targetRev);
      }, ASSETS_CHANGED_DEBOUNCE_MS);
    });
  }, [ipcClient, brpClient, refreshAssets]);

  const handleImportAssetPaths = useCallback(
    async (paths: string[], targetFolder: string) => {
      if (!brpClient || paths.length === 0) {
        return;
      }
      try {
        const res = await brpClient.importAssets(paths, targetFolder);
        await refreshAssets();
        appendLog({
          timestamp_ms: Date.now(),
          level: "info",
          target: "assets",
          message: `Imported ${res.imported.length} asset(s) into assets/${targetFolder}`,
        });
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, refreshAssets, appendLog],
  );

  useEffect(() => {
    if (hubOpen || projectDialog || !brpClient || ipcState !== "connected") {
      return;
    }
    let unlisten: (() => void) | null = null;
    let cancelled = false;
    void subscribeOsFileDrop((paths) => {
      void handleImportAssetPaths(paths, activeAssetFolder);
    }).then((fn) => {
      if (cancelled) {
        fn();
      } else {
        unlisten = fn;
      }
    });
    return () => {
      cancelled = true;
      if (unlisten) {
        unlisten();
      }
    };
  }, [hubOpen, projectDialog, brpClient, ipcState, activeAssetFolder, handleImportAssetPaths]);

  const handleSpawnAssetInViewport = useCallback(
    async (asset: AssetRecord, vx?: number, vy?: number) => {
      if (!brpClient) {
        return;
      }
      models.setActive(null);
      setActiveScriptTabId(null);
      setActiveAudioGraphTabId(null);
      setActiveVfxTabId(null);
      try {
        const res = await brpClient.spawnAssetInViewport(
          asset.uuid,
          vx ?? viewportState.width * 0.5,
          vy ?? viewportState.height * 0.5,
        );
        markSceneDirtyIfEditing();
        setSelection([res.guid]);
        syncWorldTreeAfterMutation();
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [
      brpClient,
      viewportState.width,
      viewportState.height,
      models.setActive,
      markSceneDirtyIfEditing,
      syncWorldTreeAfterMutation,
    ],
  );

  const consoleAlertCount = useMemo(
    () => logs.filter((l) => l.level === "error" || l.level === "warn").length,
    [logs],
  );

  const handlePiePlay = useCallback(async () => {
    if (!brpClient || pieBusyRef.current) {
      return;
    }
    pieBusyRef.current = true;
    setPieBusy(true);
    setBannerError(null);
    models.setActive(null);
    setActiveScriptTabId(null);
    setActiveAudioGraphTabId(null);
    setActiveVfxTabId(null);
    try {
      const next = await brpClient.piePlay();
      setPieState(next);
      setViewportFocusToken((n) => n + 1);
    } catch (err) {
      setBannerError(err instanceof Error ? err.message : String(err));
    } finally {
      pieBusyRef.current = false;
      setPieBusy(false);
    }
  }, [brpClient, models.setActive]);

  const handlePiePause = useCallback(async () => {
    if (!brpClient || pieBusyRef.current) {
      return;
    }
    pieBusyRef.current = true;
    setPieBusy(true);
    setBannerError(null);
    try {
      const next = await brpClient.piePause();
      setPieState(next);
      setInspectorRevision((rev) => rev + 1);
    } catch (err) {
      setBannerError(err instanceof Error ? err.message : String(err));
    } finally {
      pieBusyRef.current = false;
      setPieBusy(false);
    }
  }, [brpClient]);

  const handlePieStep = useCallback(async () => {
    if (!brpClient || pieBusyRef.current) {
      return;
    }
    pieBusyRef.current = true;
    setPieBusy(true);
    setBannerError(null);
    models.setActive(null);
    setActiveScriptTabId(null);
    setActiveAudioGraphTabId(null);
    setActiveVfxTabId(null);
    try {
      const next = await brpClient.pieStep({ steps: 1 });
      setPieState(next);
      setViewportFocusToken((n) => n + 1);
      syncWorldTreeAfterMutation();
      setInspectorRevision((rev) => rev + 1);
    } catch (err) {
      setBannerError(err instanceof Error ? err.message : String(err));
    } finally {
      pieBusyRef.current = false;
      setPieBusy(false);
    }
  }, [brpClient, models.setActive, syncWorldTreeAfterMutation]);

  const handlePieStop = useCallback(async () => {
    if (!brpClient || pieBusyRef.current) {
      return;
    }
    pieBusyRef.current = true;
    setPieBusy(true);
    setBannerError(null);
    suppressDirtyUntilRef.current = performance.now() + 1000;
    try {
      const next = await brpClient.pieStop();
      suppressDirtyUntilRef.current = performance.now() + 500;
      pieActiveRef.current = next.state !== "editing";
      setPieState(next);
      syncWorldTreeAfterMutation();
      const history = await brpClient.getHistoryState().catch(() => null);
      if (history) {
        setHistoryState(history);
      }
      setInspectorRevision((rev) => rev + 1);
    } catch (err) {
      setBannerError(err instanceof Error ? err.message : String(err));
    } finally {
      pieBusyRef.current = false;
      setPieBusy(false);
    }
  }, [brpClient, syncWorldTreeAfterMutation]);

  const handleStartForProject = useCallback(
    async (projectDir: string, knownSummary?: ProjectSummary) => {
      if (hostStatus.state === "running" && projectDir === hostStatus.project_dir) {
        setHubOpen(false);
        return;
      }
      if (models.tabs.length && projectDir !== hostStatus.project_dir) {
        setBannerError("Save or close the model tabs before switching projects.");
        return;
      }
      if (scriptTabs.some((t) => t.dirty) && projectDir !== hostStatus.project_dir) {
        setBannerError("Save or close unsaved visual script tabs before switching projects.");
        return;
      }
      if (audioGraphTabs.some((t) => t.dirty) && projectDir !== hostStatus.project_dir) {
        setBannerError("Save or close unsaved audio graph tabs before switching projects.");
        return;
      }
      if (vfxTabs.some((t) => t.dirty) && projectDir !== hostStatus.project_dir) {
        setBannerError("Save or close unsaved VFX tabs before switching projects.");
        return;
      }
      if (hostStatus.state === "running" && sceneDirty) {
        setBannerError("Save the current scene before switching projects.");
        return;
      }

      const cachedSummary =
        knownSummary ??
        samplesRef.current.find(
          (item) => item.root_dir === projectDir && Array.isArray(item.scenes),
        );
      const estimatedViewport = estimateInitialViewportSize(
        layoutRef.current,
        window.innerWidth,
        window.innerHeight,
      );

      setBusy(true);
      setBannerError(null);
      setHubOpen(false);
      setViewportState((prev) => ({
        ...prev,
        width: estimatedViewport.width,
        height: estimatedViewport.height,
      }));
      setHostStatusDedup({
        ...DEFAULT_ENGINE_STATUS,
        state: "starting",
        project_dir: cachedSummary?.root_dir ?? projectDir,
        project_name: cachedSummary?.name ?? null,
      });
      if (cachedSummary) {
        setActiveProject(cachedSummary);
        setWelcomeProjectName(cachedSummary.name);
        setWelcomeWorldMode(normalizeWorldMode(cachedSummary.default_mode));
      }

      try {
        let loaded = cachedSummary;
        if (!loaded) {
          try {
            loaded = await loadProjectMetadata(projectDir);
          } catch (metaErr) {
            setHostStatusDedup(DEFAULT_ENGINE_STATUS);
            setHubOpen(true);
            throw metaErr;
          }
        }
        if (brpClient && pieActiveRef.current) await brpClient.pieStop();
        metricsStore.reset();
        setPieState(DEFAULT_PIE_STATE);
        setScriptTabs([]);
        setActiveScriptTabId(null);
        setAudioGraphTabs([]);
        setActiveAudioGraphTabId(null);
        setVfxTabs([]);
        setActiveVfxTabId(null);
        setSelection([]);
        setHierarchy([]);
        setAssetSnapshot(null);
        setActiveAssetFolder("");
        setRegistrySchema(null);
        setPhysicsDebug(false);
        setActiveProject(loaded);
        setWelcomeProjectName(loaded.name);
        setWelcomeWorldMode(normalizeWorldMode(loaded.default_mode));
        setHostStatusDedup({
          ...DEFAULT_ENGINE_STATUS,
          state: "starting",
          project_dir: loaded.root_dir,
          project_name: loaded.name,
        });
        rememberProject(loaded);
        const next = await startEngineHost(loaded.root_dir, {
          viewportWidth: estimatedViewport.width,
          viewportHeight: estimatedViewport.height,
        });
        setHostStatusDedup(next);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      } finally {
        setBusy(false);
      }
    },
    [
      models.tabs.length,
      scriptTabs,
      audioGraphTabs,
      vfxTabs,
      hostStatus.project_dir,
      hostStatus.state,
      sceneDirty,
      brpClient,
      setHostStatusDedup,
    ],
  );

  const handleNewScene = useCallback(
    async (name: string, worldMode: WorldMode) => {
      if (!brpClient) {
        return;
      }
      if (pieActiveRef.current) {
        setBannerError("Stop Play-In-Editor before creating a new scene.");
        return;
      }
      models.setActive(null);
      setActiveScriptTabId(null);
      setActiveAudioGraphTabId(null);
      setActiveVfxTabId(null);
      setBusy(true);
      setBannerError(null);
      try {
        const res = await brpClient.newScene({ name, world_mode: worldMode });
        setSceneName(res.name);
        setScenePath(res.path);
        setSceneDirty(false);
        syncWorldTreeAfterMutation();
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      } finally {
        setBusy(false);
      }
    },
    [brpClient, models.setActive, syncWorldTreeAfterMutation],
  );

  const handleOpenScene = useCallback(
    async (explicitPath?: string) => {
      if (!brpClient) {
        return;
      }
      if (pieActiveRef.current) {
        setBannerError("Stop Play-In-Editor before opening another scene.");
        return;
      }
      const picked =
        explicitPath ?? (await pickOpenSceneFile(activeProject?.scenes_dir));
      if (!picked) {
        return;
      }
      models.setActive(null);
      setActiveScriptTabId(null);
      setActiveAudioGraphTabId(null);
      setActiveVfxTabId(null);
      setBusy(true);
      setBannerError(null);
      try {
        const res = await brpClient.loadScene({ path: picked });
        setSceneName(res.name);
        setScenePath(res.path);
        setSceneDirty(false);
        syncWorldTreeAfterMutation();
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      } finally {
        setBusy(false);
      }
    },
    [brpClient, activeProject?.scenes_dir, models.setActive, syncWorldTreeAfterMutation],
  );

  const handleSaveSceneAs = useCallback(async () => {
    if (!brpClient || pieActiveRef.current) {
      return;
    }
    const defaultTarget =
      scenePath ??
      (activeProject ? `${activeProject.scenes_dir}/main.level.ron` : undefined);
    const picked = await pickSaveSceneFile(defaultTarget);
    if (!picked) {
      return;
    }
    setBusy(true);
    setBannerError(null);
    try {
      const res = await brpClient.saveScene({ path: picked, name: sceneName });
      setSceneName(res.name);
      setScenePath(res.path);
      setSceneDirty(false);
    } catch (err) {
      setBannerError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }, [brpClient, scenePath, sceneName, activeProject]);

  const handleSaveScene = useCallback(async () => {
    if (!brpClient || pieActiveRef.current) {
      return;
    }
    if (!scenePath) {
      await handleSaveSceneAs();
      return;
    }
    setBusy(true);
    setBannerError(null);
    try {
      const res = await brpClient.saveScene({ path: scenePath, name: sceneName });
      setSceneName(res.name);
      setScenePath(res.path);
      setSceneDirty(false);
    } catch (err) {
      setBannerError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }, [brpClient, scenePath, sceneName, handleSaveSceneAs]);

  const projectWorldMode = resolveProjectWorldMode(
    activeProject?.default_mode,
    welcomeWorldMode,
  );
  const isHybridProject = canSwitchCameraDimension(
    activeProject?.default_mode,
    welcomeWorldMode,
  );
  const projectDisplayName = resolveProjectDisplayName(
    activeProject?.name,
    hostStatus.project_name,
    welcomeProjectName,
  );

  const handleSetCameraMode = useCallback(
    (mode: ViewportCameraMode): boolean => {
      if (pieActiveRef.current || !isHybridProject) {
        return false;
      }
      ipcClient?.setCameraMode(mode);
      setViewportState((prev) => ({ ...prev, camera_mode: mode }));
      return true;
    },
    [ipcClient, isHybridProject],
  );

  const handleViewportInput = useCallback(
    (event: ViewportInputEvent) => {
      ipcClient?.sendViewportInput(event);
    },
    [ipcClient],
  );

  const handleToggleViewportMode = useCallback(() => {
    const nextMode =
      viewportState.viewport_mode === "offscreen" ? "native_window" : "offscreen";
    ipcClient?.setViewportMode(nextMode);
    setViewportState((prev) => ({ ...prev, viewport_mode: nextMode }));
  }, [ipcClient, viewportState.viewport_mode]);

  const handleChangeGizmoState = useCallback(
    (next: GizmoStatePayload) => {
      setGizmoState(next);
      ipcClient?.setGizmoState(next);
    },
    [ipcClient],
  );

  const handleSelectEntities = useCallback(
    (guids: string[]) => {
      setSelection(guids);
      ipcClient?.selectEntities(guids);
    },
    [ipcClient],
  );

  const handleToggleVisibility = useCallback(
    async (node: SceneTreeNode) => {
      if (!brpClient) {
        return;
      }
      setBannerError(null);
      try {
        await brpClient.setComponent(
          node.guid,
          "bevy_camera::visibility::Visibility",
          node.visible ? "Hidden" : "Inherited",
          undefined,
          node.visible ? "Hide Entity" : "Show Entity",
        );
        markSceneDirtyIfEditing();
        syncWorldTreeAfterMutation();
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, markSceneDirtyIfEditing, syncWorldTreeAfterMutation],
  );

  const handleSpawnPreset = useCallback(
    async (
      preset: EntityPresetKind,
      parentGuid: string | null,
      customName?: string | null,
    ) => {
      if (!brpClient) {
        return;
      }
      setBannerError(null);
      try {
        const res = await brpClient.spawnPreset({
          preset,
          parent_guid: parentGuid,
          name: customName ?? null,
        });
        setSelection([res.guid]);
        ipcClient?.selectEntities([res.guid]);
        markSceneDirtyIfEditing();
        syncWorldTreeAfterMutation();
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, ipcClient, markSceneDirtyIfEditing, syncWorldTreeAfterMutation],
  );

  const handleRenameEntity = useCallback(
    async (node: SceneTreeNode, newName: string) => {
      if (!brpClient) {
        return;
      }
      setBannerError(null);
      try {
        await brpClient.setComponent(
          node.guid,
          "bevy_ecs::name::Name",
          newName,
          undefined,
          "Rename Entity",
        );
        markSceneDirtyIfEditing();
        syncWorldTreeAfterMutation();
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, markSceneDirtyIfEditing, syncWorldTreeAfterMutation],
  );

  const handleDeleteEntity = useCallback(
    async (node: SceneTreeNode) => {
      if (!brpClient) {
        return;
      }
      setBannerError(null);
      try {
        const deleted = await brpClient.deleteEntity(node.guid);
        const deletedSet = new Set(deleted.deleted_guids);
        const nextSelection = selection.filter((g) => !deletedSet.has(g));
        setSelection(nextSelection);
        ipcClient?.selectEntities(nextSelection);
        markSceneDirtyIfEditing();
        syncWorldTreeAfterMutation();
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, ipcClient, selection, markSceneDirtyIfEditing, syncWorldTreeAfterMutation],
  );

  const handleReparentEntity = useCallback(
    async (guid: string, parentGuid: string | null) => {
      if (!brpClient) {
        return;
      }
      setBannerError(null);
      try {
        await brpClient.reparentEntity(guid, parentGuid);
        markSceneDirtyIfEditing();
        syncWorldTreeAfterMutation();
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, markSceneDirtyIfEditing, syncWorldTreeAfterMutation],
  );

  const handleUndo = useCallback(async () => {
    if (!brpClient || pieActiveRef.current) {
      return;
    }
    setBannerError(null);
    try {
      const res = await brpClient.undo();
      setHistoryState(res.state);
      if (res.applied) {
        markSceneDirtyIfEditing();
        syncWorldTreeAfterMutation();
        setInspectorRevision((rev) => rev + 1);
      }
    } catch (err) {
      setBannerError(err instanceof Error ? err.message : String(err));
    }
  }, [brpClient, markSceneDirtyIfEditing, syncWorldTreeAfterMutation]);

  const handleRedo = useCallback(async () => {
    if (!brpClient || pieActiveRef.current) {
      return;
    }
    setBannerError(null);
    try {
      const res = await brpClient.redo();
      setHistoryState(res.state);
      if (res.applied) {
        markSceneDirtyIfEditing();
        syncWorldTreeAfterMutation();
        setInspectorRevision((rev) => rev + 1);
      }
    } catch (err) {
      setBannerError(err instanceof Error ? err.message : String(err));
    }
  }, [brpClient, markSceneDirtyIfEditing, syncWorldTreeAfterMutation]);

  const handleSaveAsPrefab = useCallback(
    async (node: SceneTreeNode) => {
      if (!brpClient || pieActiveRef.current) {
        return;
      }
      const slug = node.name
        .trim()
        .toLowerCase()
        .replace(/[^a-z0-9_-]+/g, "_") || "entity";
      const defaultPath = activeProject
        ? `${activeProject.root_dir}/prefabs/${slug}.prefab.ron`
        : `prefabs/${slug}.prefab.ron`;

      let targetPath = isRunningInTauri()
        ? await pickSavePrefabFile(defaultPath)
        : window.prompt("Save prefab path (.prefab.ron):", defaultPath);
      if (!targetPath) {
        return;
      }

      setBannerError(null);
      try {
        await brpClient.savePrefab({
          root_guid: node.guid,
          path: targetPath,
          name: node.name,
        });
        markSceneDirtyIfEditing();
        syncWorldTreeAfterMutation();
        const prefabList = await brpClient.listPrefabs();
        setPrefabs(prefabList.prefabs);
        setInspectorRevision((rev) => rev + 1);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, activeProject, markSceneDirtyIfEditing, syncWorldTreeAfterMutation],
  );

  const handleSpawnPrefab = useCallback(
    async (path: string, parentGuid: string | null) => {
      if (!brpClient) {
        return;
      }
      setBannerError(null);
      try {
        const res = await brpClient.spawnPrefab({
          path,
          parent_guid: parentGuid,
        });
        setSelection([res.guid]);
        ipcClient?.selectEntities([res.guid]);
        markSceneDirtyIfEditing();
        syncWorldTreeAfterMutation();
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, ipcClient, markSceneDirtyIfEditing, syncWorldTreeAfterMutation],
  );

  const handleBrowseSpawnPrefab = useCallback(
    async (parentGuid: string | null) => {
      const defaultPath = activeProject?.root_dir;
      const picked = isRunningInTauri()
        ? await pickOpenPrefabFile(defaultPath)
        : window.prompt(
            "Open prefab path (.prefab.ron):",
            "prefabs/crate.prefab.ron",
          );
      if (picked) {
        await handleSpawnPrefab(picked, parentGuid);
      }
    },
    [activeProject, handleSpawnPrefab],
  );

  const handleApplyPrefab = useCallback(
    async (node: SceneTreeNode) => {
      if (!brpClient || pieActiveRef.current) {
        return;
      }
      setBannerError(null);
      try {
        await brpClient.applyPrefab(node.guid);
        markSceneDirtyIfEditing();
        syncWorldTreeAfterMutation();
        const prefabList = await brpClient.listPrefabs();
        setPrefabs(prefabList.prefabs);
        setInspectorRevision((rev) => rev + 1);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, markSceneDirtyIfEditing, syncWorldTreeAfterMutation],
  );

  const handleRevertPrefab = useCallback(
    async (node: SceneTreeNode) => {
      if (!brpClient) {
        return;
      }
      setBannerError(null);
      try {
        await brpClient.revertPrefab(node.guid, null);
        markSceneDirtyIfEditing();
        syncWorldTreeAfterMutation();
        setInspectorRevision((rev) => rev + 1);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, markSceneDirtyIfEditing, syncWorldTreeAfterMutation],
  );

  const handleRevertPrefabComponent = useCallback(
    async (node: SceneTreeNode, typePath: string) => {
      if (!brpClient) {
        return;
      }
      setBannerError(null);
      try {
        await brpClient.revertPrefab(node.guid, typePath);
        markSceneDirtyIfEditing();
        syncWorldTreeAfterMutation();
        setInspectorRevision((rev) => rev + 1);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, markSceneDirtyIfEditing, syncWorldTreeAfterMutation],
  );

  const handleRestartHost = useCallback(async () => {
    setBusy(true);
    setBannerError(null);
    if (brpClient && pieActiveRef.current) {
      await brpClient.pieStop().catch(() => {});
    }
    metricsStore.reset();
    setPieState(DEFAULT_PIE_STATE);
    try {
      const next = await restartEngineHost();
      setHostStatusDedup(next);
    } catch (err) {
      setBannerError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }, [brpClient, setHostStatusDedup]);

  const flashVimStatus = useCallback((message: string) => {
    setVimStatusMessage(message);
    if (vimStatusTimerRef.current !== null) {
      window.clearTimeout(vimStatusTimerRef.current);
    }
    vimStatusTimerRef.current = window.setTimeout(() => {
      vimStatusTimerRef.current = null;
      setVimStatusMessage(null);
    }, 2600);
  }, []);

  useEffect(() => {
    return () => {
      if (vimStatusTimerRef.current !== null) {
        window.clearTimeout(vimStatusTimerRef.current);
      }
    };
  }, []);

  const modelOccluded =
    nativeDialogOpen ||
    projectDialog !== null ||
    createObjectRequest !== null ||
    vimCommandOpen ||
    vimHelpOpen ||
    outlinerMenuOpen ||
    contentMenuOpen ||
    inspectorMenuOpen ||
    vimPendingKeys.length > 0 ||
    activeScriptTabId !== null ||
    activeAudioGraphTabId !== null ||
    activeVfxTabId !== null;

  // Reclaim native OS/X11 keyboard focus from embedded Blender whenever the user interacts
  // with any editor panel, button, menu, or text input outside the Blender native slot.
  useEffect(() => {
    if (models.tabs.length === 0) return;
    let lastNonInputFocusAt = 0;
    const isEditableTarget = (el: HTMLElement) =>
      el.tagName === "INPUT" ||
      el.tagName === "TEXTAREA" ||
      el.tagName === "SELECT" ||
      el.isContentEditable;

    const onPointerDown = (e: PointerEvent) => {
      if (!(e.target instanceof HTMLElement)) return;
      if (e.target.closest(".model-native-slot")) return;
      if (isEditableTarget(e.target)) {
        focusEditorWindow();
        return;
      }
      const now = performance.now();
      if (now - lastNonInputFocusAt >= 60) {
        lastNonInputFocusAt = now;
        focusEditorWindow();
      }
    };
    const onFocusIn = (e: FocusEvent) => {
      if (!(e.target instanceof HTMLElement)) return;
      if (isEditableTarget(e.target)) {
        focusEditorWindow();
      }
    };
    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("focusin", onFocusIn, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("focusin", onFocusIn, true);
    };
  }, [models.tabs.length]);

  // Whenever any overlay, dialog, menu, or palette occludes an active Blender tab,
  // reclaim OS/X11 focus immediately and once more after Blender's layout poll unmaps.
  useEffect(() => {
    if (!models.active || !modelOccluded) return;
    focusEditorWindow();
    const timer = window.setTimeout(() => {
      focusEditorWindow();
    }, 45);
    return () => {
      window.clearTimeout(timer);
    };
  }, [models.active, modelOccluded]);

  const releaseAllFlyNavKeys = useCallback(() => {
    if (activeFlyNavCodesRef.current.size === 0) return;
    const codes = Array.from(activeFlyNavCodesRef.current);
    activeFlyNavCodesRef.current.clear();
    const noMods = { shift: false, ctrl: false, alt: false, meta: false };
    for (const code of codes) {
      handleViewportInput({ kind: "key", code, pressed: false, modifiers: noMods });
    }
  }, [handleViewportInput]);

  const enterFlyMode = useCallback(() => {
    if (pieActiveRef.current) return;
    models.setActive(null);
    models.hideAll();
    setActiveScriptTabId(null);
    setActiveAudioGraphTabId(null);
    setActiveVfxTabId(null);
    setVimPendingKeys([]);
    setActivePanel("viewport");
    setVimMode("fly");
    setViewportFocusToken((n) => n + 1);
    flashVimStatus("FLY mode — WASD/QE move · HJKL/Arrows look · Esc Normal");
  }, [models.setActive, models.hideAll, flashVimStatus]);

  const exitFlyMode = useCallback(() => {
    releaseAllFlyNavKeys();
    setVimMode("normal");
    setVimPendingKeys([]);
  }, [releaseAllFlyNavKeys]);

  const openVimCommand = useCallback(
    (initialText = "") => {
      releaseAllFlyNavKeys();
      focusEditorWindow();
      setVimPendingKeys([]);
      setVimMode("command");
      setVimCommandInitial(initialText);
      setVimCommandOpen(true);
    },
    [releaseAllFlyNavKeys],
  );

  const closeVimCommand = useCallback(() => {
    setVimCommandOpen(false);
    setVimMode("normal");
    setVimPendingKeys([]);
  }, []);

  const openCreateObjectDialog = useCallback(
    (kind: CreatableObjectKind, folderOverride?: string, initialName?: string) => {
      releaseAllFlyNavKeys();
      focusEditorWindow();
      setVimPendingKeys([]);
      setVimMode("normal");
      if (kind === "model" && (!isRunningInTauri() || !hostStatus.project_dir)) {
        setBannerError("New Model requires the desktop editor with an active project.");
        return;
      }
      if (kind !== "model" && !brpClient) {
        setBannerError("Start a project first to create assets.");
        return;
      }
      setCreateObjectRequest({
        kind,
        folder: folderOverride ?? activeAssetFolder,
        initialName,
      });
    },
    [releaseAllFlyNavKeys, hostStatus.project_dir, brpClient, activeAssetFolder],
  );

  const handleSubmitCreateObject = useCallback(
    async (kind: CreatableObjectKind, relativePath: string) => {
      switch (kind) {
        case "model": {
          await createModel(relativePath);
          setCreateObjectRequest(null);
          flashVimStatus(`Created model assets/${relativePath}`);
          return;
        }
        case "vfx": {
          handleCreateVfx(relativePath);
          setCreateObjectRequest(null);
          flashVimStatus(`Created VFX assets/${relativePath}`);
          return;
        }
        case "audio_graph": {
          handleCreateAudioGraph(relativePath);
          setCreateObjectRequest(null);
          flashVimStatus(`Created Audio Graph assets/${relativePath}`);
          return;
        }
        case "visual_script": {
          handleCreateVisualScript(relativePath);
          setCreateObjectRequest(null);
          flashVimStatus(`Created Visual Script assets/${relativePath}`);
          return;
        }
        case "folder": {
          if (!brpClient) {
            throw new Error("Start a project first");
          }
          await brpClient.createAssetFolder(relativePath);
          await refreshAssets();
          setCreateObjectRequest(null);
          flashVimStatus(`Created folder assets/${relativePath}`);
          return;
        }
      }
    },
    [
      createModel,
      handleCreateVfx,
      handleCreateAudioGraph,
      handleCreateVisualScript,
      brpClient,
      refreshAssets,
      flashVimStatus,
    ],
  );

  const handleDirectNamedCreate = useCallback(
    async (kind: CreatableObjectKind, rawName?: string) => {
      if (!rawName || !rawName.trim()) {
        openCreateObjectDialog(kind);
        return;
      }
      const built = buildCreatableObjectPath(kind, rawName, activeAssetFolder);
      if (!built.ok) {
        openCreateObjectDialog(kind, activeAssetFolder, rawName);
        return;
      }
      try {
        await handleSubmitCreateObject(kind, built.relativePath);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [activeAssetFolder, openCreateObjectDialog, handleSubmitCreateObject],
  );

  const focusPanel = useCallback(
    (panel: EditorPanelId) => {
      if (panel !== "viewport" && document.activeElement instanceof HTMLElement) {
        document.activeElement.blur();
      }
      setActivePanel(panel);
      if (panel === "outliner" && layout.leftCollapsed) {
        updateLayout({ ...layout, leftCollapsed: false });
      } else if (panel === "inspector" && layout.rightCollapsed) {
        updateLayout({ ...layout, rightCollapsed: false });
      } else if (panel === "content" || panel === "console" || panel === "profiler") {
        setActiveBottomTab(panel);
        if (layout.bottomCollapsed) {
          updateLayout({ ...layout, bottomCollapsed: false });
        }
      } else if (panel === "viewport") {
        setViewportFocusToken((n) => n + 1);
      }
      flashVimStatus(`Panel: ${panel}`);
    },
    [layout, flashVimStatus],
  );

  const toggleZenLayout = useCallback(() => {
    const allCollapsed =
      layout.leftCollapsed && layout.rightCollapsed && layout.bottomCollapsed;
    if (allCollapsed && zenSnapshotRef.current) {
      updateLayout(zenSnapshotRef.current);
      zenSnapshotRef.current = null;
      flashVimStatus("Restored workspace panels");
    } else if (allCollapsed) {
      updateLayout(DEFAULT_LAYOUT_STATE);
      flashVimStatus("Restored default panels");
    } else {
      zenSnapshotRef.current = layout;
      updateLayout({
        ...layout,
        leftCollapsed: true,
        rightCollapsed: true,
        bottomCollapsed: true,
      });
      setActivePanel("viewport");
      flashVimStatus("Zen layout — Space z to restore");
    }
  }, [layout, flashVimStatus]);

  const handleFocusCamera = useCallback(
    async (explicitGuid?: string) => {
      if (!brpClient) return;
      try {
        const guid = explicitGuid ?? selection[0];
        await brpClient.focusCamera(guid ? { guid } : {});
        const node = guid ? findNodeByGuid(hierarchy, guid) : null;
        flashVimStatus(node ? `Focused camera on ${node.name}` : "Focused camera on scene origin");
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, selection, hierarchy, flashVimStatus],
  );

  const cycleWorkspaceTab = useCallback(
    (delta: 1 | -1) => {
      type TabEntry =
        | { kind: "viewport" }
        | { kind: "model"; token: string }
        | { kind: "script"; id: string }
        | { kind: "audio"; id: string }
        | { kind: "vfx"; id: string };
      const entries: TabEntry[] = [
        { kind: "viewport" },
        ...models.tabs.map((t): TabEntry => ({ kind: "model", token: t.token })),
        ...scriptTabs.map((t): TabEntry => ({ kind: "script", id: t.id })),
        ...audioGraphTabs.map((t): TabEntry => ({ kind: "audio", id: t.id })),
        ...vfxTabs.map((t): TabEntry => ({ kind: "vfx", id: t.id })),
      ];
      if (entries.length <= 1) return;
      const currentIdx = activeScriptTabId
        ? entries.findIndex((e) => e.kind === "script" && e.id === activeScriptTabId)
        : activeAudioGraphTabId
          ? entries.findIndex((e) => e.kind === "audio" && e.id === activeAudioGraphTabId)
          : activeVfxTabId
            ? entries.findIndex((e) => e.kind === "vfx" && e.id === activeVfxTabId)
            : models.active
              ? entries.findIndex((e) => e.kind === "model" && e.token === models.active)
              : 0;
      const next = entries[(Math.max(0, currentIdx) + delta + entries.length) % entries.length];
      if (next.kind === "viewport") {
        models.setActive(null);
        models.hideAll();
        setActiveScriptTabId(null);
        setActiveAudioGraphTabId(null);
        setActiveVfxTabId(null);
      } else if (next.kind === "model") {
        setActiveScriptTabId(null);
        setActiveAudioGraphTabId(null);
        setActiveVfxTabId(null);
        models.setActive(next.token);
      } else if (next.kind === "script") {
        handleSelectScriptTab(next.id);
      } else if (next.kind === "audio") {
        handleSelectAudioGraphTab(next.id);
      } else {
        handleSelectVfxTab(next.id);
      }
    },
    [
      models.tabs,
      models.active,
      models.setActive,
      models.hideAll,
      scriptTabs,
      audioGraphTabs,
      vfxTabs,
      activeScriptTabId,
      activeAudioGraphTabId,
      activeVfxTabId,
      handleSelectScriptTab,
      handleSelectAudioGraphTab,
      handleSelectVfxTab,
    ],
  );

  const closeActiveWorkspaceTab = useCallback(() => {
    if (activeScriptTabId) {
      handleCloseScriptTab(activeScriptTabId);
      flashVimStatus("Closed visual script tab");
    } else if (activeAudioGraphTabId) {
      handleCloseAudioGraphTab(activeAudioGraphTabId);
      flashVimStatus("Closed audio graph tab");
    } else if (activeVfxTabId) {
      handleCloseVfxTab(activeVfxTabId);
      flashVimStatus("Closed VFX tab");
    } else if (models.active) {
      void models.close(models.active);
      flashVimStatus("Closed Blender model tab");
    }
  }, [
    activeScriptTabId,
    activeAudioGraphTabId,
    activeVfxTabId,
    models.active,
    models.close,
    handleCloseScriptTab,
    handleCloseAudioGraphTab,
    handleCloseVfxTab,
    flashVimStatus,
  ]);

  const executeVimCommand = useCallback(
    (command: ParsedVimCommand) => {
      setVimPendingKeys([]);
      switch (command.kind) {
        case "create_model":
          void handleDirectNamedCreate("model", command.name);
          break;
        case "create_vfx":
          void handleDirectNamedCreate("vfx", command.name);
          break;
        case "create_audio":
          void handleDirectNamedCreate("audio_graph", command.name);
          break;
        case "create_script":
          void handleDirectNamedCreate("visual_script", command.name);
          break;
        case "create_folder":
          void handleDirectNamedCreate("folder", command.name);
          break;
        case "create_tilemap":
          if (brpClient && !pieActiveRef.current) {
            setTilemapUuid(null);
            setProjectDialog("tilemap");
          }
          break;
        case "spawn_preset":
          void handleSpawnPreset(command.preset, null, command.name ?? null);
          flashVimStatus(`Spawned ${command.name ?? command.preset}`);
          break;
        case "rename_entity": {
          const target = selection.length > 0 ? findNodeByGuid(hierarchy, selection[0]) : null;
          if (!target) {
            flashVimStatus("No entity selected to rename");
            break;
          }
          if (command.name) {
            void handleRenameEntity(target, command.name);
            flashVimStatus(`Renamed to ${command.name}`);
          } else {
            focusPanel("outliner");
            outlinerRef.current?.startRenameSelected();
          }
          break;
        }
        case "delete_selected": {
          const target = selection.length > 0 ? findNodeByGuid(hierarchy, selection[0]) : null;
          if (target && !pieActiveRef.current) {
            void handleDeleteEntity(target);
            flashVimStatus(`Deleted ${target.name}`);
          }
          break;
        }
        case "toggle_visibility": {
          const target = selection.length > 0 ? findNodeByGuid(hierarchy, selection[0]) : null;
          if (target) {
            void handleToggleVisibility(target);
          }
          break;
        }
        case "focus_camera":
          void handleFocusCamera();
          break;
        case "enter_fly":
          enterFlyMode();
          break;
        case "save_scene":
          void handleSaveScene();
          flashVimStatus("Saved scene");
          break;
        case "save_scene_as":
          void handleSaveSceneAs();
          break;
        case "undo":
          void handleUndo();
          flashVimStatus("Undo");
          break;
        case "redo":
          void handleRedo();
          flashVimStatus("Redo");
          break;
        case "pie_play":
          if (pieState.state !== "editing") {
            void handlePieStop();
          } else {
            void handlePiePlay();
          }
          break;
        case "pie_pause":
          if (pieState.state === "playing") void handlePiePause();
          break;
        case "pie_stop":
          if (pieState.state !== "editing") void handlePieStop();
          break;
        case "pie_step":
          void handlePieStep();
          break;
        case "camera_mode":
          if (handleSetCameraMode(command.mode)) {
            flashVimStatus(`Camera mode: ${command.mode.toUpperCase()}`);
          } else if (!pieActiveRef.current) {
            flashVimStatus("2D/3D switching is only available in Hybrid projects");
          }
          break;
        case "gizmo_mode":
          handleChangeGizmoState({ ...gizmoState, mode: command.mode });
          flashVimStatus(`Gizmo: ${command.mode}`);
          break;
        case "toggle_gizmo_space": {
          const nextSpace = gizmoState.space === "world" ? "local" : "world";
          handleChangeGizmoState({ ...gizmoState, space: nextSpace });
          flashVimStatus(`Gizmo space: ${nextSpace}`);
          break;
        }
        case "toggle_gizmo_snap":
          handleChangeGizmoState({
            ...gizmoState,
            snap: { ...gizmoState.snap, enabled: !gizmoState.snap.enabled },
          });
          flashVimStatus(`Gizmo snap: ${!gizmoState.snap.enabled ? "ON" : "OFF"}`);
          break;
        case "toggle_colliders":
          if (brpClient) {
            void brpClient
              .call<{ enabled: boolean }>("engine.physics.debug", { enabled: !physicsDebug })
              .then((res) => {
                setPhysicsDebug(res.enabled);
                flashVimStatus(`Physics colliders: ${res.enabled ? "ON" : "OFF"}`);
              })
              .catch((err) => setBannerError(err instanceof Error ? err.message : String(err)));
          }
          break;
        case "focus_panel":
          focusPanel(command.panel);
          break;
        case "toggle_zen":
          toggleZenLayout();
          break;
        case "tab_viewport":
          models.setActive(null);
          models.hideAll();
          setActiveScriptTabId(null);
          setActiveAudioGraphTabId(null);
          setActiveVfxTabId(null);
          setActivePanel("viewport");
          break;
        case "tab_next":
          cycleWorkspaceTab(1);
          break;
        case "tab_prev":
          cycleWorkspaceTab(-1);
          break;
        case "tab_close":
          closeActiveWorkspaceTab();
          break;
        case "open_add_menu":
          focusPanel("outliner");
          outlinerRef.current?.openAddMenu();
          break;
        case "open_help":
          setVimHelpOpen((open) => !open);
          break;
        case "unknown":
          flashVimStatus(`Unknown command: :${command.raw}`);
          break;
      }
    },
    [
      handleDirectNamedCreate,
      brpClient,
      handleSpawnPreset,
      flashVimStatus,
      selection,
      hierarchy,
      handleRenameEntity,
      focusPanel,
      handleDeleteEntity,
      handleToggleVisibility,
      handleFocusCamera,
      enterFlyMode,
      handleSaveScene,
      handleSaveSceneAs,
      handleUndo,
      handleRedo,
      pieState.state,
      handlePieStop,
      handlePiePlay,
      handlePiePause,
      handlePieStep,
      handleSetCameraMode,
      handleChangeGizmoState,
      gizmoState,
      physicsDebug,
      toggleZenLayout,
      models.setActive,
      models.hideAll,
      cycleWorkspaceTab,
      closeActiveWorkspaceTab,
    ],
  );

  // Release synthetic FLY keys and disarm stale terrain brush banner when PIE starts.
  useEffect(() => {
    if (pieActive && vimMode === "fly") {
      exitFlyMode();
    }
    if (pieActive) {
      setTerrainToolState(null);
    }
  }, [pieActive, vimMode, exitFlyMode]);

  useEffect(() => {
    const onBlur = () => {
      releaseAllFlyNavKeys();
      setVimPendingKeys([]);
    };
    window.addEventListener("blur", onBlur);
    return () => window.removeEventListener("blur", onBlur);
  }, [releaseAllFlyNavKeys]);

  useEffect(() => {
    const anyModalOpen =
      hubOpen ||
      projectDialog !== null ||
      createObjectRequest !== null ||
      vimCommandOpen ||
      vimHelpOpen ||
      outlinerMenuOpen ||
      contentMenuOpen ||
      inspectorMenuOpen;

    function onWindowKeyUp(event: KeyboardEvent) {
      if (vimMode !== "fly") return;
      const navCode = mapFlyKeyToNavCode(event.code);
      if (navCode && activeFlyNavCodesRef.current.has(navCode)) {
        activeFlyNavCodesRef.current.delete(navCode);
        handleViewportInput({
          kind: "key",
          code: navCode,
          pressed: false,
          modifiers: {
            shift: event.shiftKey,
            ctrl: event.ctrlKey,
            alt: event.altKey,
            meta: event.metaKey,
          },
        });
      }
    }

    function onWindowKeyDown(event: KeyboardEvent) {
      if (event.defaultPrevented || anyModalOpen) return;

      // Escape exits Play-In-Editor immediately from anywhere in the viewport or editor.
      if (
        pieState.state !== "editing" &&
        (event.key === "Escape" || event.code === "Escape") &&
        !event.ctrlKey &&
        !event.metaKey &&
        !event.altKey &&
        !busy &&
        brpClient &&
        (hostStatus.state === "running" || ipcState === "connected")
      ) {
        event.preventDefault();
        if (!event.repeat) {
          void handlePieStop();
        }
        return;
      }

      const target = event.target as HTMLElement | null;
      const tag = target?.tagName;
      const isTextInput =
        tag === "INPUT" ||
        tag === "TEXTAREA" ||
        tag === "SELECT" ||
        target?.isContentEditable === true;

      // In any text input, Escape blurs back to Vim NORMAL mode smoothly.
      if (isTextInput) {
        if (event.key === "Escape" && !event.ctrlKey && !event.metaKey && !event.altKey) {
          target?.blur();
          setVimPendingKeys([]);
        }
        return;
      }

      // PIE transport hotkeys (F5 Play/Resume, Shift+F5 Stop, F6 Pause, F10 Step).
      if (
        !busy &&
        !event.ctrlKey &&
        !event.metaKey &&
        !event.altKey &&
        brpClient &&
        (hostStatus.state === "running" || ipcState === "connected")
      ) {
        if (event.code === "F5") {
          event.preventDefault();
          if (event.repeat) return;
          if (event.shiftKey) {
            if (pieState.state !== "editing") {
              void handlePieStop();
            }
          } else if (pieState.state !== "playing") {
            void handlePiePlay();
          }
          return;
        }
        if (event.code === "F6" && !event.shiftKey) {
          event.preventDefault();
          if (!event.repeat && pieState.state === "playing") {
            void handlePiePause();
          }
          return;
        }
        if (event.code === "F10" && !event.shiftKey) {
          event.preventDefault();
          if (!event.repeat) {
            void handlePieStep();
          }
          return;
        }
      }

      const inAssetEditorTab =
        activeScriptTabId !== null ||
        activeAudioGraphTabId !== null ||
        activeVfxTabId !== null;

      if (
        !inAssetEditorTab &&
        !models.active &&
        (event.ctrlKey || event.metaKey) &&
        !event.altKey &&
        !event.shiftKey &&
        event.code === "KeyS"
      ) {
        event.preventDefault();
        if (!event.repeat && !pieActive) {
          void handleSaveScene();
        }
        return;
      }

      if (
        !inAssetEditorTab &&
        !models.active &&
        (event.ctrlKey || event.metaKey) &&
        !event.altKey
      ) {
        const activeBrushEntity =
          terrainToolState?.active && terrainToolState.target_entity
            ? terrainToolState.target_entity
            : null;
        if (event.code === "KeyZ") {
          event.preventDefault();
          if (pieActive) return;
          if (activeBrushEntity && brpClient) {
            const action =
              terrainToolState?.target === "terrain"
                ? event.shiftKey
                  ? brpClient.terrainRedo(activeBrushEntity)
                  : brpClient.terrainUndo(activeBrushEntity)
                : event.shiftKey
                  ? brpClient.foliageRedo(activeBrushEntity)
                  : brpClient.foliageUndo(activeBrushEntity);
            void action.then(() => setInspectorRevision((n) => n + 1)).catch(() => {});
            return;
          }
          if (event.shiftKey) {
            void handleRedo();
          } else {
            void handleUndo();
          }
          return;
        }
        if (event.code === "KeyY" || event.code === "KeyR") {
          event.preventDefault();
          if (pieActive) return;
          if (activeBrushEntity && brpClient && event.code === "KeyY") {
            const action =
              terrainToolState?.target === "terrain"
                ? brpClient.terrainRedo(activeBrushEntity)
                : brpClient.foliageRedo(activeBrushEntity);
            void action.then(() => setInspectorRevision((n) => n + 1)).catch(() => {});
            return;
          }
          void handleRedo();
          return;
        }
      }

      if (pieActive) {
        if (event.key === "Delete") {
          event.preventDefault();
        }
        return;
      }

      // Never interfere with active RMB+WASD mouse fly in the viewport.
      if (viewportRmbDownRef.current) {
        return;
      }

      // Keyboard-only Vim FLY mode (smooth WASD/QE + HJKL/Arrows look, no mouse needed).
      if (vimMode === "fly") {
        const key = normalizeVimKey(event);
        if (key === "Escape") {
          event.preventDefault();
          exitFlyMode();
          return;
        }
        if (key === ":" && !event.ctrlKey && !event.metaKey && !event.altKey) {
          event.preventDefault();
          openVimCommand("");
          return;
        }
        if (key === "Space" && !event.ctrlKey && !event.metaKey && !event.altKey) {
          event.preventDefault();
          exitFlyMode();
          setVimPendingKeys(["Space"]);
          return;
        }
        if (key === "?" && !event.ctrlKey && !event.metaKey && !event.altKey) {
          event.preventDefault();
          exitFlyMode();
          setVimHelpOpen(true);
          return;
        }
        if (key === "f" && !event.ctrlKey && !event.metaKey && !event.altKey) {
          event.preventDefault();
          if (!event.repeat) void handleFocusCamera();
          return;
        }
        const navCode = mapFlyKeyToNavCode(event.code);
        if (navCode) {
          event.preventDefault();
          if (event.repeat) return;
          if (
            navCode !== "NavSpeedUp" &&
            navCode !== "NavSpeedDown" &&
            navCode !== "NavReset"
          ) {
            activeFlyNavCodesRef.current.add(navCode);
          }
          handleViewportInput({
            kind: "key",
            code: navCode,
            pressed: true,
            modifiers: {
              shift: event.shiftKey,
              ctrl: event.ctrlKey,
              alt: event.altKey,
              meta: event.metaKey,
            },
          });
        }
        return;
      }

      // Ctrl+w window/panel navigation prefix (works from any panel).
      if (event.ctrlKey && !event.metaKey && !event.altKey && event.code === "KeyW") {
        event.preventDefault();
        setVimPendingKeys(["Ctrl+w"]);
        return;
      }

      if (event.ctrlKey || event.metaKey || event.altKey) {
        return;
      }

      // Ignore standalone modifier key presses.
      if (
        event.key === "Shift" ||
        event.key === "Control" ||
        event.key === "Alt" ||
        event.key === "Meta"
      ) {
        return;
      }

      const key = normalizeVimKey(event);

      // Cancel any pending chord or active viewport brush on Escape.
      if (key === "Escape") {
        if (vimPendingKeys.length > 0) {
          event.preventDefault();
          setVimPendingKeys([]);
        } else if (terrainToolState?.active) {
          event.preventDefault();
          setTerrainToolState(null);
          void brpClient?.terrainToolState({ target: "off", target_entity: null }).catch(() => {});
          setInspectorRevision((n) => n + 1);
        }
        return;
      }

      // Resolve pending multi-key Vim chords.
      if (vimPendingKeys.length > 0) {
        event.preventDefault();
        const lead = vimPendingKeys[0];

        if (lead === "Space") {
          if (vimPendingKeys.length === 1 && key === "Space") {
            openVimCommand("");
            return;
          }
          const nextSeq = [...vimPendingKeys.slice(1), key];
          const resolved = resolveLeaderChord(nextSeq);
          if (resolved.kind === "matched") {
            executeVimCommand(resolved.command);
          } else if (resolved.kind === "prefix") {
            setVimPendingKeys(["Space", ...nextSeq]);
          } else {
            setVimPendingKeys([]);
            flashVimStatus(`No chord: Space ${nextSeq.join(" ")}`);
          }
          return;
        }

        if (lead === "Ctrl+w") {
          setVimPendingKeys([]);
          if (key === "h" || key === "ArrowLeft") focusPanel("outliner");
          else if (key === "l" || key === "ArrowRight") focusPanel("inspector");
          else if (key === "k" || key === "ArrowUp") focusPanel("viewport");
          else if (key === "j" || key === "ArrowDown") focusPanel("content");
          else if (key === "w") {
            const order: EditorPanelId[] = ["outliner", "viewport", "inspector", "content"];
            const next = order[(order.indexOf(activePanel) + 1) % order.length];
            focusPanel(next);
          } else if (key === "c") {
            closeActiveWorkspaceTab();
          } else if (key === "o") {
            toggleZenLayout();
          }
          return;
        }

        if (lead === "g") {
          setVimPendingKeys([]);
          if (key === "t") {
            cycleWorkspaceTab(1);
          } else if (key === "T") {
            cycleWorkspaceTab(-1);
          } else if (key === "g") {
            if (activePanel === "outliner") outlinerRef.current?.selectFirst();
            else if (activePanel === "content") contentBrowserRef.current?.selectFirst();
            else if (activePanel === "inspector") inspectorRef.current?.selectFirstField();
          }
          return;
        }

        if (lead === "d") {
          setVimPendingKeys([]);
          if (key === "d") {
            if (activePanel === "outliner") outlinerRef.current?.deleteSelected();
            else if (activePanel === "content") contentBrowserRef.current?.deleteSelected();
            else if (activePanel === "viewport") executeVimCommand({ kind: "delete_selected" });
          }
          return;
        }

        if (lead === "z") {
          setVimPendingKeys([]);
          if (key === "a") {
            outlinerRef.current?.toggleVisibilitySelected();
          }
          return;
        }

        setVimPendingKeys([]);
        return;
      }

      // Global Vim triggers (work across panels & tabs).
      if (key === ":") {
        event.preventDefault();
        openVimCommand("");
        return;
      }
      if (key === "?") {
        event.preventDefault();
        setVimHelpOpen(true);
        return;
      }
      if (key === "Space") {
        // Preserve Space+drag canvas panning inside active Visual Script / Audio Graph tabs.
        if (
          activePanel === "viewport" &&
          (activeScriptTabId !== null || activeAudioGraphTabId !== null)
        ) {
          return;
        }
        event.preventDefault();
        setVimPendingKeys(["Space"]);
        return;
      }
      if (key === "g") {
        event.preventDefault();
        setVimPendingKeys(["g"]);
        return;
      }
      if (key >= "1" && key <= "6") {
        const panelMap: Record<string, EditorPanelId> = {
          "1": "outliner",
          "2": "viewport",
          "3": "inspector",
          "4": "content",
          "5": "console",
          "6": "profiler",
        };
        event.preventDefault();
        focusPanel(panelMap[key]);
        return;
      }

      // If a graph/VFX/Blender tab is active and focused in the center pane, don't hijack single-letter keys.
      if ((inAssetEditorTab || models.active) && activePanel === "viewport") {
        return;
      }

      if (key === "u") {
        event.preventDefault();
        void handleUndo();
        flashVimStatus("Undo");
        return;
      }

      if (activePanel === "outliner") {
        if (key === "j" || key === "ArrowDown") {
          event.preventDefault();
          outlinerRef.current?.moveSelection(1);
        } else if (key === "k" || key === "ArrowUp") {
          event.preventDefault();
          outlinerRef.current?.moveSelection(-1);
        } else if (key === "G") {
          event.preventDefault();
          outlinerRef.current?.selectLast();
        } else if (key === "l" || key === "ArrowRight") {
          event.preventDefault();
          outlinerRef.current?.expandOrCollapseSelected(true);
        } else if (key === "h" || key === "ArrowLeft") {
          event.preventDefault();
          outlinerRef.current?.expandOrCollapseSelected(false);
        } else if (key === "r" || key === "Enter") {
          event.preventDefault();
          outlinerRef.current?.startRenameSelected();
        } else if (key === "a" || key === "o") {
          event.preventDefault();
          outlinerRef.current?.openAddMenu();
        } else if (key === "d") {
          event.preventDefault();
          setVimPendingKeys(["d"]);
        } else if (key === "z") {
          event.preventDefault();
          setVimPendingKeys(["z"]);
        } else if (key === "f") {
          event.preventDefault();
          void handleFocusCamera();
        } else if (key === "/") {
          event.preventDefault();
          outlinerRef.current?.focusSearch();
        }
        return;
      }

      if (activePanel === "content") {
        if (key === "j" || key === "ArrowDown") {
          event.preventDefault();
          contentBrowserRef.current?.moveSelection("down");
        } else if (key === "k" || key === "ArrowUp") {
          event.preventDefault();
          contentBrowserRef.current?.moveSelection("up");
        } else if (key === "h" || key === "ArrowLeft") {
          event.preventDefault();
          contentBrowserRef.current?.moveSelection("left");
        } else if (key === "l" || key === "ArrowRight") {
          event.preventDefault();
          contentBrowserRef.current?.moveSelection("right");
        } else if (key === "G") {
          event.preventDefault();
          contentBrowserRef.current?.selectLast();
        } else if (key === "Enter") {
          event.preventDefault();
          contentBrowserRef.current?.activateSelected();
        } else if (key === "-" || key === "Backspace") {
          event.preventDefault();
          contentBrowserRef.current?.goParentFolder();
        } else if (key === "a" || key === "o") {
          event.preventDefault();
          contentBrowserRef.current?.openCreateMenu();
        } else if (key === "s") {
          event.preventDefault();
          contentBrowserRef.current?.spawnSelected();
        } else if (key === "r") {
          event.preventDefault();
          contentBrowserRef.current?.focusRenameSelected();
        } else if (key === "d") {
          event.preventDefault();
          setVimPendingKeys(["d"]);
        } else if (key === "/") {
          event.preventDefault();
          contentBrowserRef.current?.focusSearch();
        }
        return;
      }

      if (activePanel === "inspector") {
        if (key === "j" || key === "ArrowDown") {
          event.preventDefault();
          inspectorRef.current?.moveFieldFocus(1);
        } else if (key === "k" || key === "ArrowUp") {
          event.preventDefault();
          inspectorRef.current?.moveFieldFocus(-1);
        } else if (key === "G") {
          event.preventDefault();
          inspectorRef.current?.selectLastField();
        } else if (key === "Enter") {
          event.preventDefault();
          inspectorRef.current?.activateFocusedField();
        } else if (key === "a") {
          event.preventDefault();
          inspectorRef.current?.openAddComponent();
        }
        return;
      }

      // Viewport panel NORMAL mode actions.
      if (key === "v" || key === "i") {
        event.preventDefault();
        enterFlyMode();
        return;
      }
      if (key === "f") {
        event.preventDefault();
        void handleFocusCamera();
        return;
      }
      if (key === "x") {
        event.preventDefault();
        executeVimCommand({ kind: "toggle_gizmo_space" });
        return;
      }
      if (key === "d") {
        event.preventDefault();
        setVimPendingKeys(["d"]);
        return;
      }

      // Preserve W/E/R gizmo mode shortcuts when viewport is active (not canvas RMB fly).
      if (tag !== "CANVAS") {
        const nextMode =
          event.code === "KeyW"
            ? "translate"
            : event.code === "KeyE"
              ? "rotate"
              : event.code === "KeyR"
                ? "scale"
                : null;
        if (nextMode) {
          event.preventDefault();
          handleChangeGizmoState({ ...gizmoState, mode: nextMode });
        }
      }
    }

    window.addEventListener("keydown", onWindowKeyDown);
    window.addEventListener("keyup", onWindowKeyUp);
    return () => {
      window.removeEventListener("keydown", onWindowKeyDown);
      window.removeEventListener("keyup", onWindowKeyUp);
    };
  }, [
    models.active,
    activeScriptTabId,
    activeAudioGraphTabId,
    activeVfxTabId,
    hubOpen,
    projectDialog,
    createObjectRequest,
    vimCommandOpen,
    vimHelpOpen,
    outlinerMenuOpen,
    contentMenuOpen,
    inspectorMenuOpen,
    busy,
    brpClient,
    hostStatus.state,
    ipcState,
    pieState.state,
    pieActive,
    terrainToolState,
    vimMode,
    vimPendingKeys,
    activePanel,
    handlePiePlay,
    handlePiePause,
    handlePieStep,
    handlePieStop,
    handleSaveScene,
    handleUndo,
    handleRedo,
    handleChangeGizmoState,
    handleViewportInput,
    handleFocusCamera,
    gizmoState,
    enterFlyMode,
    exitFlyMode,
    openVimCommand,
    executeVimCommand,
    focusPanel,
    toggleZenLayout,
    cycleWorkspaceTab,
    closeActiveWorkspaceTab,
    flashVimStatus,
  ]);

  const selectedNode = useMemo(
    () =>
      selection.length > 0 ? findNodeByGuid(hierarchy, selection[0]) : null,
    [hierarchy, selection],
  );

  const selectedPrefabRootNode = useMemo(
    () =>
      selectedNode?.is_prefab_member
        ? findPrefabRootForGuid(hierarchy, selectedNode.guid)
        : null,
    [hierarchy, selectedNode],
  );

  const sceneEntities = useMemo(() => {
    const out: Array<{ guid: string; name: string }> = [];
    const visit = (nodes: SceneTreeNode[]) => {
      for (const n of nodes) {
        out.push({ guid: n.guid, name: n.name });
        if (n.children.length > 0) {
          visit(n.children);
        }
      }
    };
    visit(hierarchy);
    return out;
  }, [hierarchy]);

  const handleTogglePhysicsDebug = useCallback(
    async (enabled: boolean) => {
      if (!brpClient) {
        return;
      }
      const next = await brpClient.call<{ enabled: boolean }>(
        "engine.physics.debug",
        { enabled },
      );
      setPhysicsDebug(next.enabled);
    },
    [brpClient],
  );

  const handleComponentChanged = useCallback(
    (refreshTree: boolean) => {
      markSceneDirtyIfEditing();
      if (refreshTree && brpClient) {
        syncWorldTreeAfterMutation();
      }
    },
    [brpClient, markSceneDirtyIfEditing, syncWorldTreeAfterMutation],
  );

  // Pause offscreen viewport GPU readback & WS frame streaming whenever the viewport tab is hidden.
  const viewportVisible =
    !hubOpen &&
    !(models.active && models.tabs.some((t) => t.token === models.active)) &&
    !(activeScriptTabId && scriptTabs.some((t) => t.id === activeScriptTabId)) &&
    !(activeAudioGraphTabId && audioGraphTabs.some((t) => t.id === activeAudioGraphTabId)) &&
    !(activeVfxTabId && vfxTabs.some((t) => t.id === activeVfxTabId));

  useEffect(() => {
    if (!ipcClient) {
      return;
    }
    ipcClient.setViewportPaused(!viewportVisible);
  }, [ipcClient, ipcState, viewportVisible]);

  const resolvedAssets = assetSnapshot?.assets ?? EMPTY_ASSETS;

  const openModelIds = useMemo(
    () => models.tabs.map((t) => t.uuid),
    [models.tabs],
  );

  const openScriptIds = useMemo(
    () =>
      scriptTabs
        .map((t) => t.assetUuid)
        .filter((uuid): uuid is string => Boolean(uuid)),
    [scriptTabs],
  );

  const openAudioGraphPaths = useMemo(
    () => audioGraphTabs.map((t) => t.graphPath),
    [audioGraphTabs],
  );

  const openVfxPaths = useMemo(() => vfxTabs.map((t) => t.vfxPath), [vfxTabs]);

  const imageAssets = useMemo(
    () => resolvedAssets.filter((a) => a.kind === "image"),
    [resolvedAssets],
  );

  const projectTabs = useMemo(
    () =>
      Object.keys(extensions.tabs)
        .filter(isProjectQuery)
        .map((id) => ({ id, title: extensions.tabs[id].title })),
    [extensions.tabs],
  );

  // Stabilized callbacks so React.memo panels do not re-render on unrelated App state changes.
  const focusOutliner = useCallback(() => setActivePanel("outliner"), []);
  const focusViewport = useCallback(() => setActivePanel("viewport"), []);
  const focusContent = useCallback(() => setActivePanel("content"), []);
  const focusInspector = useCallback(() => setActivePanel("inspector"), []);

  const collapseLeft = useCallback(() => {
    updateLayout({ ...layoutRef.current, leftCollapsed: true });
  }, [updateLayout]);
  const collapseRight = useCallback(() => {
    updateLayout({ ...layoutRef.current, rightCollapsed: true });
  }, [updateLayout]);
  const collapseBottom = useCallback(() => {
    updateLayout({ ...layoutRef.current, bottomCollapsed: true });
  }, [updateLayout]);
  const handleResetLayout = useCallback(() => {
    updateLayout(DEFAULT_LAYOUT_STATE);
  }, [updateLayout]);

  const handleBrowseProject = useCallback(() => {
    setBannerError(null);
    setHubOpen(true);
  }, []);
  const handleOpenSettingsDialog = useCallback(() => setProjectDialog("settings"), []);
  const handleOpenExportDialog = useCallback(() => setProjectDialog("export"), []);
  const handleCloseProjectDialog = useCallback(() => setProjectDialog(null), []);
  const handleBackFromHub = useCallback(() => setHubOpen(false), []);

  const handleNewSceneAction = useCallback(
    (name: string, worldMode: WorldMode) => {
      void handleNewScene(name, worldMode);
    },
    [handleNewScene],
  );
  const handleOpenSceneAction = useCallback(
    (path?: string) => {
      void handleOpenScene(path);
    },
    [handleOpenScene],
  );
  const handleSaveSceneAction = useCallback(() => {
    void handleSaveScene();
  }, [handleSaveScene]);
  const handleSaveSceneAsAction = useCallback(() => {
    void handleSaveSceneAs();
  }, [handleSaveSceneAs]);
  const handleUndoAction = useCallback(() => {
    void handleUndo();
  }, [handleUndo]);
  const handleRedoAction = useCallback(() => {
    void handleRedo();
  }, [handleRedo]);
  const handlePiePlayAction = useCallback(() => {
    void handlePiePlay();
  }, [handlePiePlay]);
  const handlePiePauseAction = useCallback(() => {
    void handlePiePause();
  }, [handlePiePause]);
  const handlePieStepAction = useCallback(() => {
    void handlePieStep();
  }, [handlePieStep]);
  const handlePieStopAction = useCallback(() => {
    void handlePieStop();
  }, [handlePieStop]);
  const handleStartActiveHost = useCallback(() => {
    if (activeProject) {
      void handleStartForProject(activeProject.root_dir, activeProject);
    }
  }, [activeProject, handleStartForProject]);
  const handleRestartHostAction = useCallback(() => {
    void handleRestartHost();
  }, [handleRestartHost]);

  const handleToggleVisibilityAction = useCallback(
    (node: SceneTreeNode) => {
      void handleToggleVisibility(node);
    },
    [handleToggleVisibility],
  );
  const handleSpawnPresetAction = useCallback(
    (preset: EntityPresetKind, parentGuid: string | null) => {
      void handleSpawnPreset(preset, parentGuid);
    },
    [handleSpawnPreset],
  );
  const handleSpawnPrefabAction = useCallback(
    (path: string, parentGuid: string | null) => {
      void handleSpawnPrefab(path, parentGuid);
    },
    [handleSpawnPrefab],
  );
  const handleBrowseSpawnPrefabAction = useCallback(
    (parentGuid: string | null) => {
      void handleBrowseSpawnPrefab(parentGuid);
    },
    [handleBrowseSpawnPrefab],
  );
  const handleRequestCreateObjectFromOutliner = useCallback(
    (kind: CreatableObjectKind) => {
      openCreateObjectDialog(kind);
    },
    [openCreateObjectDialog],
  );
  const handleRequestCreateObjectFromBrowser = useCallback(
    (kind: CreatableObjectKind, folder: string) => {
      openCreateObjectDialog(kind, folder);
    },
    [openCreateObjectDialog],
  );
  const handleOpenNewTilemap = useCallback(() => {
    setTilemapUuid(null);
    setProjectDialog("tilemap");
  }, []);
  const handleEditTilemapByUuid = useCallback((uuid: string | null) => {
    setTilemapUuid(uuid);
    setProjectDialog("tilemap");
  }, []);
  const handleFocusCameraAction = useCallback(
    (guid: string) => {
      void handleFocusCamera(guid);
    },
    [handleFocusCamera],
  );
  const handleRenameEntityAction = useCallback(
    (node: SceneTreeNode, newName: string) => {
      void handleRenameEntity(node, newName);
    },
    [handleRenameEntity],
  );
  const handleDeleteEntityAction = useCallback(
    (node: SceneTreeNode) => {
      void handleDeleteEntity(node);
    },
    [handleDeleteEntity],
  );
  const handleReparentEntityAction = useCallback(
    (guid: string, parentGuid: string | null) => {
      void handleReparentEntity(guid, parentGuid);
    },
    [handleReparentEntity],
  );
  const handleExitTerrainBrush = useCallback(() => {
    setTerrainToolState(null);
    void brpClient?.terrainToolState({ target: "off", target_entity: null }).catch(() => {});
  }, [brpClient]);
  const handleRightButtonChange = useCallback((down: boolean) => {
    viewportRmbDownRef.current = down;
  }, []);
  const handleViewportTogglePhysicsDebug = useCallback(
    (enabled: boolean) => {
      void handleTogglePhysicsDebug(enabled).catch((err) =>
        setBannerError(err instanceof Error ? err.message : String(err)),
      );
    },
    [handleTogglePhysicsDebug],
  );
  const handleDropAssetInViewport = useCallback(
    (asset: AssetRecord, vx: number, vy: number) => {
      void handleSpawnAssetInViewport(asset, vx, vy);
    },
    [handleSpawnAssetInViewport],
  );
  const handleSpawnAssetAtCenter = useCallback(
    (asset: AssetRecord) => {
      void handleSpawnAssetInViewport(asset);
    },
    [handleSpawnAssetInViewport],
  );
  const handleClearLogs = useCallback(() => {
    pendingLogsRef.current = [];
    if (logFlushRafRef.current !== null) {
      window.cancelAnimationFrame(logFlushRafRef.current);
      logFlushRafRef.current = null;
    }
    setLogs([]);
    void clearEngineLogs();
  }, []);
  const handleSaveAsPrefabAction = useCallback(
    (node: SceneTreeNode) => {
      void handleSaveAsPrefab(node);
    },
    [handleSaveAsPrefab],
  );
  const handleApplyPrefabAction = useCallback(
    (node: SceneTreeNode) => {
      void handleApplyPrefab(node);
    },
    [handleApplyPrefab],
  );
  const handleRevertPrefabAction = useCallback(
    (node: SceneTreeNode) => {
      void handleRevertPrefab(node);
    },
    [handleRevertPrefab],
  );
  const handleRevertPrefabComponentAction = useCallback(
    (node: SceneTreeNode, typePath: string) => {
      void handleRevertPrefabComponent(node, typePath);
    },
    [handleRevertPrefabComponent],
  );
  const handleAssetsMutatedAction = useCallback(() => {
    void refreshAssets();
  }, [refreshAssets]);

  const terrainBrushBanner = useMemo(
    () => (pieActive ? null : formatBrushBanner(terrainToolState)),
    [pieActive, terrainToolState],
  );

  if (hubOpen) {
    return (
      <ProjectHub
        samples={samples}
        samplesLoading={samplesLoading}
        busy={busy}
        error={bannerError}
        onOpen={handleStartForProject}
        onBack={activeProject ? handleBackFromHub : undefined}
      />
    );
  }

  return (
    <div className="editor-shell">
      <Toolbar
        brpClient={brpClient}
        projectKey={`${hostStatus.project_dir ?? ""}:${hostStatus.pid ?? ""}`}
        projectDisplayName={projectDisplayName}
        projectWorldMode={projectWorldMode}
        isHybridProject={isHybridProject}
        physicsDebug={physicsDebug}
        activeProject={activeProject}
        hostStatus={hostStatus}
        ipcState={ipcState}
        sceneName={sceneName}
        sceneDirty={sceneDirty}
        cameraMode={viewportState.camera_mode}
        historyState={historyState}
        pieState={pieState}
        pieBusy={pieBusy}
        busy={busy}
        onBrowseProject={handleBrowseProject}
        onProjectSettings={handleOpenSettingsDialog}
        onBuildExport={handleOpenExportDialog}
        onNewScene={handleNewSceneAction}
        onOpenScene={handleOpenSceneAction}
        onSaveScene={handleSaveSceneAction}
        onSaveSceneAs={handleSaveSceneAsAction}
        onUndo={handleUndoAction}
        onRedo={handleRedoAction}
        onPiePlay={handlePiePlayAction}
        onPiePause={handlePiePauseAction}
        onPieStep={handlePieStepAction}
        onPieStop={handlePieStopAction}
        onSetCameraMode={handleSetCameraMode}
        onTogglePhysicsDebug={handleTogglePhysicsDebug}
        onOpenAudioGraphEditor={brpClient ? handleOpenDefaultAudioGraph : undefined}
        onStartHost={handleStartActiveHost}
        onRestartHost={handleRestartHostAction}
        onResetLayout={handleResetLayout}
      />

      {projectDialog === "tilemap" && brpClient && (
        <Suspense fallback={null}>
          <TilemapEditor
            key={`${hostStatus.pid}:${tilemapUuid}`}
            uuid={tilemapUuid}
            client={brpClient}
            assets={resolvedAssets}
            folder={activeAssetFolder}
            close={handleCloseProjectDialog}
          />
        </Suspense>
      )}
      {projectDialog === "export" && activeProject && (
        <Suspense fallback={null}>
          <BuildExportDialog
            key={activeProject.root_dir}
            project={activeProject}
            sceneDirty={sceneDirty}
            onClose={handleCloseProjectDialog}
          />
        </Suspense>
      )}
      {projectDialog === "settings" && activeProject && (
        <Suspense fallback={null}>
          <ProjectSettingsDialog
            key={activeProject.root_dir}
            project={activeProject}
            mappings={resolvedAssets
              .map((a) => a.relative_path)
              .filter((p) => p.endsWith(".input.ron"))}
            onClose={handleCloseProjectDialog}
            onSaved={({ default_mode, startup_scene }) => {
              const updated = { ...activeProject, default_mode, startup_scene };
              setActiveProject(updated);
              setSamples((prev) =>
                prev.map((p) => (p.root_dir === updated.root_dir ? updated : p)),
              );
              if (default_mode === "2d" && viewportState.camera_mode !== "2d") {
                ipcClient?.setCameraMode("2d");
                setViewportState((prev) => ({ ...prev, camera_mode: "2d" }));
              } else if (default_mode === "3d" && viewportState.camera_mode !== "3d") {
                ipcClient?.setCameraMode("3d");
                setViewportState((prev) => ({ ...prev, camera_mode: "3d" }));
              }
              setProjectDialog(null);
              appendLog({
                timestamp_ms: Date.now(),
                level: "info",
                target: "project",
                message: "Saved project settings for the next launch.",
              });
            }}
          />
        </Suspense>
      )}

      {bannerError && (
        <div className="error-strip">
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

      <DockLayout
        layout={layout}
        onChange={updateLayout}
        left={
          <OutlinerPanel
            ref={outlinerRef}
            roots={hierarchy}
            selectedGuids={selection}
            prefabs={prefabs}
            connected={ipcState === "connected" || brpClient !== null}
            pieActive={pieActive}
            vimPanelFocused={activePanel === "outliner"}
            onFocusPanel={focusOutliner}
            onSelect={handleSelectEntities}
            onToggleVisibility={handleToggleVisibilityAction}
            onSpawnPreset={handleSpawnPresetAction}
            onSpawnPrefab={handleSpawnPrefabAction}
            onBrowseSpawnPrefab={handleBrowseSpawnPrefabAction}
            onRequestCreateObject={handleRequestCreateObjectFromOutliner}
            onRequestCreateTilemap={
              brpClient && !pieActive ? handleOpenNewTilemap : undefined
            }
            onFocusEntity={handleFocusCameraAction}
            onRename={handleRenameEntityAction}
            onDelete={handleDeleteEntityAction}
            onReparent={handleReparentEntityAction}
            onCollapse={collapseLeft}
            onMenuOpenChange={setOutlinerMenuOpen}
          />
        }
        center={
          <ModelWorkspace
            tabs={models.tabs}
            active={models.active}
            scriptTabs={scriptTabs}
            activeScriptTabId={activeScriptTabId}
            audioGraphTabs={audioGraphTabs}
            activeAudioGraphTabId={activeAudioGraphTabId}
            vfxTabs={vfxTabs}
            activeVfxTabId={activeVfxTabId}
            occluded={modelOccluded}
            allowFocus={activePanel === "viewport"}
            select={models.setActive}
            close={models.close}
            selectScriptTab={handleSelectScriptTab}
            closeScriptTab={handleCloseScriptTab}
            selectAudioGraphTab={handleSelectAudioGraphTab}
            closeAudioGraphTab={handleCloseAudioGraphTab}
            selectVfxTab={handleSelectVfxTab}
            closeVfxTab={handleCloseVfxTab}
            onModelSaved={handleModelSaved}
            scriptContent={scriptTabs.map((tab) => (
              <Suspense
                key={tab.id}
                fallback={
                  tab.id === activeScriptTabId ? (
                    <div className="empty-state">Loading Visual Script Editor…</div>
                  ) : null
                }
              >
                <VisualScriptEditor
                  active={tab.id === activeScriptTabId}
                  occluded={
                    nativeDialogOpen ||
                    projectDialog !== null ||
                    createObjectRequest !== null ||
                    vimCommandOpen ||
                    vimHelpOpen
                  }
                  brpClient={brpClient}
                  initialScriptPath={tab.initialScriptPath}
                  initialAssetUuid={tab.initialAssetUuid}
                  isNewScript={tab.isNew}
                  pieActive={pieActive}
                  assets={resolvedAssets}
                  onStateChange={(state) => handleScriptTabStateChange(tab.id, state)}
                  onSaved={(res, meta) => handleVisualScriptSaved(tab.id, res, meta)}
                  onClose={() => handleCloseScriptTab(tab.id)}
                />
              </Suspense>
            ))}
            audioGraphContent={audioGraphTabs.map((tab) => (
              <Suspense
                key={tab.id}
                fallback={
                  tab.id === activeAudioGraphTabId ? (
                    <div className="empty-state">Loading Audio Graph Editor…</div>
                  ) : null
                }
              >
                <AudioGraphEditor
                  active={tab.id === activeAudioGraphTabId}
                  occluded={
                    nativeDialogOpen ||
                    projectDialog !== null ||
                    createObjectRequest !== null ||
                    vimCommandOpen ||
                    vimHelpOpen
                  }
                  brpClient={brpClient}
                  initialGraphPath={tab.initialGraphPath}
                  isNewGraph={tab.isNew}
                  pieActive={pieActive}
                  assets={resolvedAssets}
                  onStateChange={(state) => handleAudioGraphTabStateChange(tab.id, state)}
                  onSaved={(res) => handleAudioGraphSaved(tab.id, res)}
                  onClose={() => handleCloseAudioGraphTab(tab.id)}
                />
              </Suspense>
            ))}
            vfxContent={vfxTabs.map((tab) => (
              <Suspense
                key={tab.id}
                fallback={
                  tab.id === activeVfxTabId ? (
                    <div className="empty-state">Loading VFX Editor…</div>
                  ) : null
                }
              >
                <VfxEditor
                  active={tab.id === activeVfxTabId}
                  occluded={
                    nativeDialogOpen ||
                    projectDialog !== null ||
                    createObjectRequest !== null ||
                    vimCommandOpen ||
                    vimHelpOpen
                  }
                  path={tab.vfxPath}
                  brpClient={brpClient}
                  imageAssets={imageAssets}
                  onStateChange={(state) => handleVfxTabStateChange(tab.id, state)}
                  onSaved={(res) => void handleVfxSaved(tab.id, res)}
                />
              </Suspense>
            ))}
          >
            <ViewportPanel
              sceneName={sceneName}
              projectName={projectDisplayName}
              hostState={hostStatus.state}
              brpClient={brpClient}
              viewportMode={viewportState.viewport_mode}
              cameraMode={viewportState.camera_mode}
              width={viewportState.width}
              height={viewportState.height}
              ipcState={ipcState}
              gizmoState={gizmoState}
              pieState={pieState}
              focusRequestToken={viewportFocusToken}
              physicsDebug={physicsDebug}
              assets={resolvedAssets}
              vimFlyMode={vimMode === "fly"}
              vimPanelFocused={activePanel === "viewport"}
              terrainBrushBanner={terrainBrushBanner}
              onExitTerrainBrush={handleExitTerrainBrush}
              onFocusPanel={focusViewport}
              onRightButtonChange={handleRightButtonChange}
              subscribeFrames={subscribeFrames}
              onViewportInput={handleViewportInput}
              onToggleViewportMode={handleToggleViewportMode}
              onTogglePhysicsDebug={handleViewportTogglePhysicsDebug}
              onChangeGizmoState={handleChangeGizmoState}
              onDropAsset={handleDropAssetInViewport}
            />
          </ModelWorkspace>
        }
        activeBottomTab={isProjectQuery(activeBottomTab) && !extensions.tabs[activeBottomTab] ? "content" : activeBottomTab}
        projectTabs={projectTabs}
        projectPanel={
          isProjectQuery(activeBottomTab) && extensions.tabs[activeBottomTab] && brpClient ? (
            <Suspense fallback={<div className="empty-state">Loading Extension Panel…</div>}>
              <ExtensionPanel
                key={`${hostStatus.pid}:${activeBottomTab}`}
                client={brpClient}
                method={activeBottomTab}
                tab={extensions.tabs[activeBottomTab]}
              />
            </Suspense>
          ) : null
        }
        bottomProfiler={
          <Suspense fallback={<div className="empty-state">Loading Profiler…</div>}>
            <ProfilerPanel key={hostStatus.pid ?? "offline"} client={brpClient} />
          </Suspense>
        }
        onChangeBottomTab={setActiveBottomTab}
        consoleBadgeCount={consoleAlertCount}
        bottomContentBrowser={
          <ContentBrowserPanel
            ref={contentBrowserRef}
            onEditTilemap={brpClient && !pieActive ? handleEditTilemapByUuid : undefined}
            onRequestCreateObject={handleRequestCreateObjectFromBrowser}
            canCreateModel={isRunningInTauri() && Boolean(hostStatus.project_dir)}
            canCreateVfx={Boolean(brpClient)}
            canCreateAudioGraph={Boolean(brpClient)}
            canCreateVisualScript={Boolean(brpClient)}
            onOpenModel={isRunningInTauri() && hostStatus.project_dir ? handleOpenModel : undefined}
            openModelIds={openModelIds}
            onEditVisualScript={brpClient ? handleEditVisualScriptAsset : undefined}
            openScriptIds={openScriptIds}
            onEditAudioGraph={brpClient ? handleEditAudioGraphPath : undefined}
            openAudioGraphPaths={openAudioGraphPaths}
            onEditVfx={brpClient ? handleEditVfxPath : undefined}
            openVfxPaths={openVfxPaths}
            snapshot={assetSnapshot}
            currentFolder={activeAssetFolder}
            onChangeFolder={setActiveAssetFolder}
            brpClient={brpClient}
            onImportPaths={handleImportAssetPaths}
            onRefreshAssets={refreshAssets}
            onApplyAssetSnapshot={applyAssetSnapshot}
            onOpenScenePath={handleOpenSceneAction}
            onSpawnAssetAtCenter={handleSpawnAssetAtCenter}
            vimPanelFocused={activePanel === "content"}
            onFocusPanel={focusContent}
            onMenuOpenChange={setContentMenuOpen}
          />
        }
        bottomConsole={
          <ConsolePanel
            logs={logs}
            onClear={handleClearLogs}
            onCollapse={collapseBottom}
          />
        }
        right={
          <InspectorWidgets.Provider value={extensions.inspectors}>
          <InspectorPanel
            ref={inspectorRef}
            selectedNode={selectedNode}
            prefabRootNode={selectedPrefabRootNode}
            selectedCount={selection.length}
            brpClient={brpClient}
            registrySchema={registrySchema}
            assets={resolvedAssets}
            sceneEntities={sceneEntities}
            inspectorRevision={inspectorRevision}
            pieState={pieState.state}
            onComponentChanged={handleComponentChanged}
            onDeleteEntity={handleDeleteEntityAction}
            onSaveAsPrefab={handleSaveAsPrefabAction}
            onApplyPrefab={handleApplyPrefabAction}
            onRevertPrefab={handleRevertPrefabAction}
            onRevertPrefabComponent={handleRevertPrefabComponentAction}
            onEditVisualScript={brpClient ? handleEditVisualScriptUuid : undefined}
            onEditAudioGraph={brpClient ? handleEditAudioGraphPath : undefined}
            onEditVfx={brpClient ? handleEditVfxPath : undefined}
            onTerrainToolChange={handleTerrainToolChange}
            onAssetsMutated={handleAssetsMutatedAction}
            onCollapse={collapseRight}
            vimPanelFocused={activePanel === "inspector"}
            onFocusPanel={focusInspector}
            onMenuOpenChange={setInspectorMenuOpen}
          />
          </InspectorWidgets.Provider>
        }
      />

      <CreateObjectDialog
        request={createObjectRequest}
        onCancel={() => setCreateObjectRequest(null)}
        onSubmit={handleSubmitCreateObject}
      />

      <VimOverlay
        mode={vimMode}
        activePanel={activePanel}
        pieActive={pieActive}
        cameraMode={viewportState.camera_mode}
        canSwitchCameraMode={isHybridProject}
        pendingKeys={vimPendingKeys}
        statusMessage={vimStatusMessage}
        commandOpen={vimCommandOpen}
        initialCommandText={vimCommandInitial}
        helpOpen={vimHelpOpen}
        onEnterFly={enterFlyMode}
        onExitToNormal={exitFlyMode}
        onOpenCommand={openVimCommand}
        onCloseCommand={closeVimCommand}
        onExecuteCommand={executeVimCommand}
        onAdvancePendingKey={(key) => setVimPendingKeys((prev) => [...prev, key])}
        onCancelPendingKeys={() => setVimPendingKeys([])}
        onToggleHelp={() => setVimHelpOpen((open) => !open)}
        onSelectPanel={focusPanel}
      />
    </div>
  );
}
