import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  clearEngineLogs,
  DEFAULT_ENGINE_STATUS,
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
  subscribeEngineLogs,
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
  FrameMetrics,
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
import { ContentBrowserPanel } from "./components/ContentBrowserPanel";
import {
  DEFAULT_LAYOUT_STATE,
  DockLayout,
  loadSavedLayout,
  persistLayout,
  type BottomDockTab,
  type DockLayoutState,
} from "./components/DockLayout";
import { InspectorPanel } from "./components/InspectorPanel";
import { OutlinerPanel } from "./components/OutlinerPanel";
import { Toolbar } from "./components/Toolbar";
import { ProjectHub } from "./components/ProjectHub";
import { ProjectSettingsDialog } from "./components/ProjectSettingsDialog";
import { BuildExportDialog } from "./components/BuildExportDialog";
import { TilemapEditor } from "./components/TilemapEditor";
import { rememberProject } from "./lib/recentProjects";
import { ViewportPanel } from "./components/ViewportPanel";
import { ModelWorkspace } from "./components/ModelWorkspace";
import { VisualScriptEditor, type VisualScriptTabState } from "./components/VisualScriptEditor";
import { AudioGraphEditor, type AudioGraphTabState } from "./components/AudioGraphEditor";
import { VfxEditor, type VfxTabState } from "./components/VfxEditor";
import { isAudioGraphPath } from "./lib/audioGraph";
import { ProfilerPanel } from "./components/ProfilerPanel";
import { ExtensionPanel, InspectorWidgets } from "./components/ExtensionPanel";
import { EMPTY_EXTENSIONS, isProjectQuery, type EditorExtensions } from "./lib/editorExtensions";
import { useModelTabs, type ModelTab } from "./lib/modelTabs";
import { invoke } from "@tauri-apps/api/core";

const DEFAULT_METRICS: FrameMetrics = {
  fps: 0,
  frame_time_ms: 0,
  entity_count: 0,
  scene_entity_count: 0,
};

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
  const [hubOpen, setHubOpen] = useState(isRunningInTauri);
  const [projectDialog, setProjectDialog] = useState<"settings" | "export" | "tilemap" | null>(null);
  const [tilemapUuid, setTilemapUuid] = useState<string | null>(null);
  const [bootstrapping, setBootstrapping] = useState(isRunningInTauri);
  const [activeProject, setActiveProject] = useState<ProjectSummary | null>(null);
  const [hostStatus, setHostStatus] = useState<EngineHostStatus>(DEFAULT_ENGINE_STATUS);
  const [ipcState, setIpcState] = useState<IpcConnectionState>("disconnected");
  const [layout, setLayout] = useState<DockLayoutState>(() => loadSavedLayout());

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
  const [metrics, setMetrics] = useState<FrameMetrics>(DEFAULT_METRICS);
  const [sceneName, setSceneName] = useState("Untitled Scene");
  const [scenePath, setScenePath] = useState<string | null>(null);
  const [sceneDirty, setSceneDirty] = useState(false);

  const [logs, setLogs] = useState<EngineLogMessage[]>([]);
  const [physicsDebug, setPhysicsDebug] = useState(false);
  const [busy, setBusy] = useState(false);
  const [bannerError, setBannerError] = useState<string | null>(null);
  const [nativeDialogOpen, setNativeDialogOpen] = useState(false);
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

  const appendLog = useCallback((entry: EngineLogMessage) => {
    setLogs((prev) => [...prev.slice(-499), entry]);
  }, []);

  function updateLayout(next: DockLayoutState) {
    setLayout(next);
    persistLayout(next);
  }

  useEffect(() => {
    let active = true;
    const unlisteners: Array<() => void> = [];

    async function bootstrap() {
      const [foundSamples, initialStatus, initialLogs] = await Promise.all([
        listSampleProjects(),
        getEngineStatus(),
        getEngineLogs(),
      ]);

      if (!active) {
        return;
      }

      setSamples(foundSamples);
      setHostStatus(initialStatus);
      setLogs(initialLogs);

      if (initialStatus.project_dir) {
        const matched = foundSamples.find(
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

      unlisteners.push(
        await subscribeEngineStatus((next) => {
          if (active) {
            setHostStatus(next);
          }
        }),
      );
      unlisteners.push(
        await subscribeEngineLogs((entry) => {
          if (active) {
            appendLog(entry);
          }
        }),
      );

      if (active && initialStatus.state === "running") {
        setHubOpen(false);
      }
    }

    void bootstrap().catch((err) => {
      if (active) setBannerError(err instanceof Error ? err.message : String(err));
    }).finally(() => {
      if (active) setBootstrapping(false);
    });

    return () => {
      active = false;
      for (const unlisten of unlisteners) {
        unlisten();
      }
    };
  }, [appendLog]);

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

  const brpClient = useMemo(
    () => (effectiveBrpUrl ? new BrpClient(effectiveBrpUrl) : null),
    [effectiveBrpUrl],
  );

  const ipcClient = useMemo(
    () => (effectiveIpcUrl ? new EditorIpcClient(effectiveIpcUrl) : null),
    [effectiveIpcUrl],
  );

  useEffect(() => {
    if (hostStatus.state === "stopped" || hostStatus.state === "crashed") {
      setPieState(DEFAULT_PIE_STATE);
    }
  }, [hostStatus.state]);

  useEffect(() => {
    if (!ipcClient) {
      setIpcState("disconnected");
      setPieState(DEFAULT_PIE_STATE);
      return;
    }

    const unsubs = [
      ipcClient.onConnectionState((nextState) => {
        setIpcState(nextState);
        if (nextState === "disconnected") {
          setPieState(DEFAULT_PIE_STATE);
        }
      }),
      ipcClient.onWelcome((welcome) => {
        setSceneName(welcome.scene_name);
        setScenePath(welcome.scene_path);
        setSceneDirty(false);
        setViewportState((prev) => ({
          ...prev,
          viewport_mode: welcome.viewport_mode,
          camera_mode: welcome.camera_mode,
        }));
      }),
      ipcClient.onHierarchy(setHierarchy),
      ipcClient.onSelection(setSelection),
      ipcClient.onViewportState(setViewportState),
      ipcClient.onGizmoState(setGizmoState),
      ipcClient.onHistoryState(setHistoryState),
      ipcClient.onPieState((next) => {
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
      ipcClient.onMetrics(setMetrics),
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

  useEffect(() => {
    if (!brpClient || ipcState !== "connected") {
      return;
    }

    let cancelled = false;
    async function syncSchemaAndTree() {
      if (!brpClient) {
        return;
      }
      try {
        const [schema, tree, prefabList, assetsSnap, debugState, currentPie] =
          await Promise.all([
            brpClient.getRegistrySchema(),
            brpClient.getWorldTree(),
            brpClient.listPrefabs(),
            brpClient.listAssets(),
            brpClient
              .call<{ enabled: boolean }>("engine.physics.debug")
              .catch(() => ({ enabled: false })),
            brpClient.getPieState().catch(() => DEFAULT_PIE_STATE),
          ]);
        if (cancelled) {
          return;
        }
        setRegistrySchema(schema);
        setHierarchy(tree.roots);
        setPrefabs(prefabList.prefabs);
        setAssetSnapshot(assetsSnap);
        setPhysicsDebug(debugState.enabled);
        setPieState(currentPie);
        setSceneName(tree.scene_name);
        setScenePath(tree.scene_path);
      } catch (err) {
        if (!cancelled) {
          appendLog({
            timestamp_ms: Date.now(),
            level: "warn",
            target: "brp",
            message: err instanceof Error ? err.message : String(err),
          });
        }
      }
    }

    void syncSchemaAndTree();

    return () => {
      cancelled = true;
    };
  }, [brpClient, ipcState, appendLog]);

  useEffect(() => {
    let active = true;
    setExtensions(EMPTY_EXTENSIONS);
    if (brpClient && ipcState === "connected") {
      void brpClient.call<EditorExtensions>("engine.extensions.list").then(result => {
        if (active && result?.tabs && result?.inspectors) setExtensions(result);
      }).catch(() => { /* Older hosts have no project contributions. */ });
    }
    return () => { active = false; };
  }, [brpClient, ipcState, hostStatus.pid]);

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

  const refreshAssets = useCallback(async () => {
    if (!brpClient) {
      return;
    }
    try {
      const snap = await brpClient.listAssets();
      setAssetSnapshot(snap);
    } catch {
      // Ignored; next IPC welcome or reconnect syncs state.
    }
  }, [brpClient]);

  const createModel = useCallback(
    async (path: string) => {
      if (!brpClient || !hostStatus.project_dir) {
        throw new Error("Start a project first");
      }
      await invoke("create_model", { path, project: hostStatus.project_dir });
      const snapshot = await brpClient.rescanAssets();
      setAssetSnapshot(snapshot);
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
        setAssetSnapshot(snapshot);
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
    [brpClient, appendLog],
  );

  useEffect(() => {
    if (!ipcClient || !brpClient) {
      return;
    }
    return ipcClient.onAssetsChanged(() => {
      void refreshAssets();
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
        const tree = await brpClient.getWorldTree();
        setHierarchy(tree.roots);
        setSelection([res.guid]);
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
      const tree = await brpClient.getWorldTree().catch(() => null);
      if (tree) {
        setHierarchy(tree.roots);
      }
      setInspectorRevision((rev) => rev + 1);
    } catch (err) {
      setBannerError(err instanceof Error ? err.message : String(err));
    } finally {
      pieBusyRef.current = false;
      setPieBusy(false);
    }
  }, [brpClient, models.setActive]);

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
      const [tree, history] = await Promise.all([
        brpClient.getWorldTree().catch(() => null),
        brpClient.getHistoryState().catch(() => null),
      ]);
      if (tree) {
        setHierarchy(tree.roots);
      }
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
  }, [brpClient]);

  const handleStartForProject = useCallback(async (projectDir: string) => {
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
    setBusy(true);
    setBannerError(null);
    try {
      const loaded = await loadProjectMetadata(projectDir);
      if (brpClient && pieActiveRef.current) await brpClient.pieStop();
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
      const next = await startEngineHost(loaded.root_dir);
      setActiveProject(loaded);
      setHostStatus(next);
      rememberProject(loaded);
      setHubOpen(false);
    } catch (err) {
      setBannerError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }, [models.tabs.length, scriptTabs, audioGraphTabs, vfxTabs, hostStatus.project_dir, hostStatus.state, sceneDirty, brpClient]);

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
        const tree = await brpClient.getWorldTree();
        setHierarchy(tree.roots);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      } finally {
        setBusy(false);
      }
    },
    [brpClient, models.setActive],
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
        const tree = await brpClient.getWorldTree();
        setHierarchy(tree.roots);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      } finally {
        setBusy(false);
      }
    },
    [brpClient, activeProject?.scenes_dir, models.setActive],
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

  const handleSetCameraMode = useCallback(
    (mode: ViewportCameraMode) => {
      if (pieActiveRef.current) {
        return;
      }
      ipcClient?.setCameraMode(mode);
      setViewportState((prev) => ({ ...prev, camera_mode: mode }));
    },
    [ipcClient],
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
        const tree = await brpClient.getWorldTree();
        setHierarchy(tree.roots);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, markSceneDirtyIfEditing],
  );

  const handleSpawnPreset = useCallback(
    async (preset: EntityPresetKind, parentGuid: string | null) => {
      if (!brpClient) {
        return;
      }
      setBannerError(null);
      try {
        const res = await brpClient.spawnPreset({
          preset,
          parent_guid: parentGuid,
        });
        setSelection([res.guid]);
        ipcClient?.selectEntities([res.guid]);
        markSceneDirtyIfEditing();
        const tree = await brpClient.getWorldTree();
        setHierarchy(tree.roots);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, ipcClient, markSceneDirtyIfEditing],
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
        const tree = await brpClient.getWorldTree();
        setHierarchy(tree.roots);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, markSceneDirtyIfEditing],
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
        const tree = await brpClient.getWorldTree();
        setHierarchy(tree.roots);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, ipcClient, selection, markSceneDirtyIfEditing],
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
        const tree = await brpClient.getWorldTree();
        setHierarchy(tree.roots);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, markSceneDirtyIfEditing],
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
        const tree = await brpClient.getWorldTree();
        setHierarchy(tree.roots);
        setInspectorRevision((rev) => rev + 1);
      }
    } catch (err) {
      setBannerError(err instanceof Error ? err.message : String(err));
    }
  }, [brpClient, markSceneDirtyIfEditing]);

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
        const tree = await brpClient.getWorldTree();
        setHierarchy(tree.roots);
        setInspectorRevision((rev) => rev + 1);
      }
    } catch (err) {
      setBannerError(err instanceof Error ? err.message : String(err));
    }
  }, [brpClient, markSceneDirtyIfEditing]);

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
        const [tree, prefabList] = await Promise.all([
          brpClient.getWorldTree(),
          brpClient.listPrefabs(),
        ]);
        setHierarchy(tree.roots);
        setPrefabs(prefabList.prefabs);
        setInspectorRevision((rev) => rev + 1);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, activeProject, markSceneDirtyIfEditing],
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
        const tree = await brpClient.getWorldTree();
        setHierarchy(tree.roots);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, ipcClient, markSceneDirtyIfEditing],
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
        const [tree, prefabList] = await Promise.all([
          brpClient.getWorldTree(),
          brpClient.listPrefabs(),
        ]);
        setHierarchy(tree.roots);
        setPrefabs(prefabList.prefabs);
        setInspectorRevision((rev) => rev + 1);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, markSceneDirtyIfEditing],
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
        const tree = await brpClient.getWorldTree();
        setHierarchy(tree.roots);
        setInspectorRevision((rev) => rev + 1);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, markSceneDirtyIfEditing],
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
        const tree = await brpClient.getWorldTree();
        setHierarchy(tree.roots);
        setInspectorRevision((rev) => rev + 1);
      } catch (err) {
        setBannerError(err instanceof Error ? err.message : String(err));
      }
    },
    [brpClient, markSceneDirtyIfEditing],
  );

  const handleRestartHost = useCallback(async () => {
    setBusy(true);
    setBannerError(null);
    if (brpClient && pieActiveRef.current) {
      await brpClient.pieStop().catch(() => {});
    }
    setPieState(DEFAULT_PIE_STATE);
    try {
      const next = await restartEngineHost();
      setHostStatus(next);
    } catch (err) {
      setBannerError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }, [brpClient]);

  useEffect(() => {
    function onWindowKeyDown(event: KeyboardEvent) {
      if (event.defaultPrevented || models.active || hubOpen || projectDialog) return;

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

      // PIE transport hotkeys (F5 Play/Resume, Shift+F5 Stop, F6 Pause, F10 Step).
      if (
        !isTextInput &&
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

      if (
        activeScriptTabId !== null ||
        activeAudioGraphTabId !== null ||
        activeVfxTabId !== null
      ) {
        return;
      }

      if (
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

      if ((event.ctrlKey || event.metaKey) && !event.altKey && !isTextInput) {
        if (event.code === "KeyZ") {
          event.preventDefault();
          if (pieActive) {
            return;
          }
          if (event.shiftKey) {
            void handleRedo();
          } else {
            void handleUndo();
          }
          return;
        }
        if (event.code === "KeyY") {
          event.preventDefault();
          if (pieActive) {
            return;
          }
          void handleRedo();
          return;
        }
      }

      if (pieActive && !isTextInput && event.key === "Delete") {
        event.preventDefault();
        return;
      }

      if (
        pieActive ||
        isTextInput ||
        tag === "CANVAS" ||
        event.ctrlKey ||
        event.metaKey ||
        event.altKey
      ) {
        return;
      }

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
    window.addEventListener("keydown", onWindowKeyDown);
    return () => {
      window.removeEventListener("keydown", onWindowKeyDown);
    };
  }, [
    models.active,
    activeScriptTabId,
    activeAudioGraphTabId,
    activeVfxTabId,
    hubOpen,
    projectDialog,
    busy,
    brpClient,
    hostStatus.state,
    ipcState,
    pieState.state,
    pieActive,
    handlePiePlay,
    handlePiePause,
    handlePieStep,
    handlePieStop,
    handleSaveScene,
    handleUndo,
    handleRedo,
    handleChangeGizmoState,
    gizmoState,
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
    async (refreshTree: boolean) => {
      markSceneDirtyIfEditing();
      if (refreshTree && brpClient) {
        try {
          const tree = await brpClient.getWorldTree();
          setHierarchy(tree.roots);
        } catch {
          // Hierarchy snapshot over WS will sync on next tick.
        }
      }
    },
    [brpClient, markSceneDirtyIfEditing],
  );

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
    () => (assetSnapshot?.assets ?? []).filter((a) => a.kind === "image"),
    [assetSnapshot],
  );

  if (hubOpen) {
    return <ProjectHub samples={samples} busy={busy || bootstrapping} error={bannerError}
      onOpen={handleStartForProject} onBack={activeProject ? () => setHubOpen(false) : undefined} />;
  }

  return (
    <div className="editor-shell">
      <Toolbar
        brpClient={brpClient}
        projectKey={`${hostStatus.project_dir ?? ""}:${hostStatus.pid ?? ""}`}
        physicsDebug={physicsDebug}
        samples={samples}
        activeProject={activeProject}
        hostStatus={hostStatus}
        ipcState={ipcState}
        sceneName={sceneName}
        sceneDirty={sceneDirty}
        cameraMode={viewportState.camera_mode}
        historyState={historyState}
        pieState={pieState}
        pieBusy={pieBusy}
        metrics={metrics}
        busy={busy}
        onSelectProject={(dir) => void handleStartForProject(dir)}
        onBrowseProject={() => { setBannerError(null); setHubOpen(true); }}
        onProjectSettings={() => setProjectDialog("settings")}
        onBuildExport={() => setProjectDialog("export")}
        onNewScene={(name, worldMode) => void handleNewScene(name, worldMode)}
        onOpenScene={(path) => void handleOpenScene(path)}
        onSaveScene={() => void handleSaveScene()}
        onSaveSceneAs={() => void handleSaveSceneAs()}
        onUndo={() => void handleUndo()}
        onRedo={() => void handleRedo()}
        onPiePlay={() => void handlePiePlay()}
        onPiePause={() => void handlePiePause()}
        onPieStep={() => void handlePieStep()}
        onPieStop={() => void handlePieStop()}
        onSetCameraMode={handleSetCameraMode}
        onTogglePhysicsDebug={handleTogglePhysicsDebug}
        onOpenAudioGraphEditor={brpClient ? handleOpenDefaultAudioGraph : undefined}
        onStartHost={() =>
          activeProject && void handleStartForProject(activeProject.root_dir)
        }
        onRestartHost={() => void handleRestartHost()}
        onResetLayout={() => updateLayout(DEFAULT_LAYOUT_STATE)}
      />

      {projectDialog === "tilemap" && brpClient && <TilemapEditor key={`${hostStatus.pid}:${tilemapUuid}`} uuid={tilemapUuid}
        client={brpClient} assets={assetSnapshot?.assets ?? []} folder={activeAssetFolder} close={() => setProjectDialog(null)} />}
      {projectDialog === "export" && activeProject && <BuildExportDialog key={activeProject.root_dir} project={activeProject}
        sceneDirty={sceneDirty} onClose={() => setProjectDialog(null)} />}
      {projectDialog === "settings" && activeProject && <ProjectSettingsDialog key={activeProject.root_dir} project={activeProject}
        mappings={(assetSnapshot?.assets ?? []).map((a) => a.relative_path).filter((p) => p.endsWith(".input.ron"))}
        onClose={() => setProjectDialog(null)} onSaved={({ default_mode, startup_scene }) => {
          const updated = { ...activeProject, default_mode, startup_scene };
          setActiveProject(updated);
          setSamples((prev) => prev.map((p) => p.root_dir === updated.root_dir ? updated : p));
          setProjectDialog(null);
          appendLog({ timestamp_ms: Date.now(), level: "info", target: "project", message: "Saved project settings for the next launch." });
        }} />}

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
            roots={hierarchy}
            selectedGuids={selection}
            prefabs={prefabs}
            connected={ipcState === "connected" || brpClient !== null}
            pieActive={pieActive}
            onSelect={handleSelectEntities}
            onToggleVisibility={(node) => void handleToggleVisibility(node)}
            onSpawnPreset={(preset, parentGuid) =>
              void handleSpawnPreset(preset, parentGuid)
            }
            onSpawnPrefab={(path, parentGuid) =>
              void handleSpawnPrefab(path, parentGuid)
            }
            onBrowseSpawnPrefab={(parentGuid) =>
              void handleBrowseSpawnPrefab(parentGuid)
            }
            onRename={(node, newName) => void handleRenameEntity(node, newName)}
            onDelete={(node) => void handleDeleteEntity(node)}
            onReparent={(guid, parentGuid) =>
              void handleReparentEntity(guid, parentGuid)
            }
            onCollapse={() => updateLayout({ ...layout, leftCollapsed: true })}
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
            occluded={
              nativeDialogOpen ||
              projectDialog !== null ||
              activeScriptTabId !== null ||
              activeAudioGraphTabId !== null ||
              activeVfxTabId !== null
            }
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
              <VisualScriptEditor
                key={tab.id}
                active={tab.id === activeScriptTabId}
                occluded={nativeDialogOpen || projectDialog !== null}
                brpClient={brpClient}
                initialScriptPath={tab.initialScriptPath}
                initialAssetUuid={tab.initialAssetUuid}
                isNewScript={tab.isNew}
                pieActive={pieActive}
                assets={assetSnapshot?.assets ?? []}
                onStateChange={(state) => handleScriptTabStateChange(tab.id, state)}
                onSaved={(res, meta) => handleVisualScriptSaved(tab.id, res, meta)}
                onClose={() => handleCloseScriptTab(tab.id)}
              />
            ))}
            audioGraphContent={audioGraphTabs.map((tab) => (
              <AudioGraphEditor
                key={tab.id}
                active={tab.id === activeAudioGraphTabId}
                occluded={nativeDialogOpen || projectDialog !== null}
                brpClient={brpClient}
                initialGraphPath={tab.initialGraphPath}
                isNewGraph={tab.isNew}
                pieActive={pieActive}
                assets={assetSnapshot?.assets ?? []}
                onStateChange={(state) => handleAudioGraphTabStateChange(tab.id, state)}
                onSaved={(res) => handleAudioGraphSaved(tab.id, res)}
                onClose={() => handleCloseAudioGraphTab(tab.id)}
              />
            ))}
            vfxContent={vfxTabs.map((tab) => (
              <VfxEditor
                key={tab.id}
                active={tab.id === activeVfxTabId}
                occluded={nativeDialogOpen || projectDialog !== null}
                path={tab.vfxPath}
                brpClient={brpClient}
                imageAssets={imageAssets}
                onStateChange={(state) => handleVfxTabStateChange(tab.id, state)}
                onSaved={(res) => void handleVfxSaved(tab.id, res)}
              />
            ))}
          >
            <ViewportPanel
              sceneName={sceneName}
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
              assets={assetSnapshot?.assets ?? []}
              subscribeFrames={subscribeFrames}
              onViewportInput={handleViewportInput}
              onToggleViewportMode={handleToggleViewportMode}
              onTogglePhysicsDebug={(enabled) =>
                void handleTogglePhysicsDebug(enabled).catch((err) =>
                  setBannerError(err instanceof Error ? err.message : String(err)),
                )
              }
              onChangeGizmoState={handleChangeGizmoState}
              onDropAsset={(asset, vx, vy) =>
                void handleSpawnAssetInViewport(asset, vx, vy)
              }
            />
          </ModelWorkspace>
        }
        activeBottomTab={isProjectQuery(activeBottomTab) && !extensions.tabs[activeBottomTab] ? "content" : activeBottomTab}
        projectTabs={Object.keys(extensions.tabs).filter(isProjectQuery).map(id => ({ id, title: extensions.tabs[id].title }))}
        projectPanel={isProjectQuery(activeBottomTab) && extensions.tabs[activeBottomTab] && brpClient ?
          <ExtensionPanel key={`${hostStatus.pid}:${activeBottomTab}`} client={brpClient} method={activeBottomTab} tab={extensions.tabs[activeBottomTab]} /> : null}
        bottomProfiler={<ProfilerPanel key={hostStatus.pid ?? "offline"} client={brpClient} />}
        onChangeBottomTab={setActiveBottomTab}
        consoleBadgeCount={consoleAlertCount}
        bottomContentBrowser={
          <ContentBrowserPanel
            onEditTilemap={brpClient && !pieActive ? uuid => { setTilemapUuid(uuid); setProjectDialog("tilemap"); } : undefined}
            onCreateModel={isRunningInTauri() && hostStatus.project_dir ? createModel : undefined}
            onOpenModel={isRunningInTauri() && hostStatus.project_dir ? handleOpenModel : undefined}
            openModelIds={openModelIds}
            onCreateVisualScript={brpClient ? handleCreateVisualScript : undefined}
            onEditVisualScript={brpClient ? handleEditVisualScriptAsset : undefined}
            openScriptIds={openScriptIds}
            onCreateAudioGraph={brpClient ? handleCreateAudioGraph : undefined}
            onEditAudioGraph={brpClient ? handleEditAudioGraphPath : undefined}
            openAudioGraphPaths={openAudioGraphPaths}
            onCreateVfx={brpClient ? handleCreateVfx : undefined}
            onEditVfx={brpClient ? handleEditVfxPath : undefined}
            openVfxPaths={openVfxPaths}
            snapshot={assetSnapshot}
            currentFolder={activeAssetFolder}
            onChangeFolder={setActiveAssetFolder}
            brpClient={brpClient}
            onImportPaths={handleImportAssetPaths}
            onRefreshAssets={refreshAssets}
            onOpenScenePath={(path) => void handleOpenScene(path)}
            onSpawnAssetAtCenter={(asset) =>
              void handleSpawnAssetInViewport(asset)
            }
          />
        }
        bottomConsole={
          <ConsolePanel
            logs={logs}
            onClear={() => {
              setLogs([]);
              void clearEngineLogs();
            }}
            onCollapse={() => updateLayout({ ...layout, bottomCollapsed: true })}
          />
        }
        right={
          <InspectorWidgets.Provider value={extensions.inspectors}>
          <InspectorPanel
            selectedNode={selectedNode}
            prefabRootNode={selectedPrefabRootNode}
            selectedCount={selection.length}
            brpClient={brpClient}
            registrySchema={registrySchema}
            assets={assetSnapshot?.assets ?? []}
            sceneEntities={sceneEntities}
            inspectorRevision={inspectorRevision}
            pieState={pieState.state}
            onComponentChanged={(refreshTree) =>
              void handleComponentChanged(refreshTree)
            }
            onDeleteEntity={(node) => void handleDeleteEntity(node)}
            onSaveAsPrefab={(node) => void handleSaveAsPrefab(node)}
            onApplyPrefab={(node) => void handleApplyPrefab(node)}
            onRevertPrefab={(node) => void handleRevertPrefab(node)}
            onRevertPrefabComponent={(node, typePath) =>
              void handleRevertPrefabComponent(node, typePath)
            }
            onEditVisualScript={brpClient ? handleEditVisualScriptUuid : undefined}
            onEditAudioGraph={brpClient ? handleEditAudioGraphPath : undefined}
            onEditVfx={brpClient ? handleEditVfxPath : undefined}
            onCollapse={() => updateLayout({ ...layout, rightCollapsed: true })}
          />
          </InspectorWidgets.Provider>
        }
      />
    </div>
  );
}
