import {
  memo,
  useCallback,
  useDeferredValue,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
  type DragEvent as ReactDragEvent,
  type MouseEvent as ReactMouseEvent,
  type Ref,
} from "react";
import {
  AudioWaveform,
  Box,
  Check,
  ChevronRight,
  Copy,
  FileCode2,
  Film,
  Folder,
  FolderPlus,
  Grid2x2,
  Image as ImageIcon,
  LayoutGrid,
  List,
  Mountain,
  Music2,
  Network,
  Package,
  Pencil,
  Play,
  RefreshCw,
  Search,
  Sparkles,
  Square,
  Trash2,
  Trees,
  Upload,
} from "lucide-react";
import {
  ASSET_DRAG_MIME,
  clearDraggedAsset,
  setDraggedAsset,
} from "../lib/assetDrag";
import { focusEditorWindow, pickImportAssetFiles } from "../lib/tauriBridge";
import { isEditableModel } from "../lib/modelTabs";
import { isAudioGraphPath } from "../lib/audioGraphMeta";
import { isVfxPath } from "../lib/vfxMeta";
import { sharedThumbnailCache, ThumbnailLruCache } from "../lib/thumbnailCache";
import type { ContextMenuSection } from "../lib/contextMenu";
import type { CreatableObjectKind } from "../lib/objectNaming";
import { ContextMenu } from "./ContextMenu";
import { BrpRpcError, type BrpClient } from "../protocol/brpClient";
import type {
  AssetImportSettings,
  AssetKind,
  AssetRecord,
  AssetRegistrySnapshot,
  TextureFilterMode,
} from "../protocol/types";

export interface ContentBrowserPanelHandle {
  moveSelection: (dir: "left" | "right" | "up" | "down") => void;
  selectFirst: () => void;
  selectLast: () => void;
  activateSelected: () => void;
  goParentFolder: () => void;
  spawnSelected: () => void;
  focusRenameSelected: () => void;
  deleteSelected: () => void;
  openCreateMenu: () => void;
  focusSearch: () => void;
}

interface ContentBrowserPanelProps {
  ref?: Ref<ContentBrowserPanelHandle>;
  onEditTilemap?: (uuid: string | null) => void;
  onRequestCreateObject?: (kind: CreatableObjectKind, folder: string) => void;
  canCreateModel?: boolean;
  canCreateVfx?: boolean;
  canCreateAudioGraph?: boolean;
  canCreateVisualScript?: boolean;
  onOpenModel?: (asset: AssetRecord) => Promise<void>;
  openModelIds: string[];
  onEditVisualScript?: (asset: AssetRecord) => void;
  openScriptIds?: string[];
  onEditAudioGraph?: (graphPath: string) => void;
  openAudioGraphPaths?: string[];
  onEditVfx?: (vfxPath: string) => void;
  openVfxPaths?: string[];
  snapshot: AssetRegistrySnapshot | null;
  currentFolder: string;
  onChangeFolder: (folder: string) => void;
  brpClient: BrpClient | null;
  onImportPaths: (paths: string[], folder: string) => Promise<void>;
  onRefreshAssets: () => Promise<void>;
  onApplyAssetSnapshot?: (snapshot: AssetRegistrySnapshot) => void;
  onOpenScenePath?: (scenePath: string) => void;
  onSpawnAssetAtCenter?: (asset: AssetRecord) => void;
  vimPanelFocused?: boolean;
  onFocusPanel?: () => void;
  onMenuOpenChange?: (open: boolean) => void;
}

const KIND_FILTERS: Array<{ id: AssetKind | "all"; label: string }> = [
  { id: "all", label: "All" },
  { id: "image", label: "Images" },
  { id: "gltf_model", label: "3D glTF" },
  { id: "tilemap", label: "Tilemaps" },
  { id: "prefab", label: "Prefabs" },
  { id: "scene", label: "Scenes" },
  { id: "script", label: "Scripts" },
  { id: "audio", label: "Audio" },
  { id: "vfx", label: "VFX" },
  { id: "nav_mesh", label: "Navigation" },
  { id: "behavior_tree", label: "Behavior Trees" },
  { id: "world_partition", label: "World Partitions" },
  { id: "terrain", label: "Terrains" },
  { id: "foliage", label: "Foliage" },
  { id: "net_config", label: "Net Profiles" },
];

function formatBytes(bytes: number): string {
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  if (bytes < 1024 * 1024) {
    return `${(bytes / 1024).toFixed(1)} KB`;
  }
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

function directParentFolder(relPath: string): string {
  const idx = relPath.lastIndexOf("/");
  return idx >= 0 ? relPath.slice(0, idx) : "";
}

function renderKindIcon(kind: AssetKind, size = 18) {
  switch (kind) {
    case "image":
      return <ImageIcon size={size} className="cb-kind-icon kind-image" />;
    case "gltf_model":
      return <Box size={size} className="cb-kind-icon kind-gltf" />;
    case "tilemap":
    case "nav_mesh":
    case "behavior_tree":
    case "world_partition":
      return <Grid2x2 size={size} className="cb-kind-icon kind-tilemap" />;
    case "prefab":
      return <Package size={size} className="cb-kind-icon kind-prefab" />;
    case "scene":
      return <Film size={size} className="cb-kind-icon kind-scene" />;
    case "script":
      return <FileCode2 size={size} className="cb-kind-icon kind-script" />;
    case "material":
      return <Sparkles size={size} className="cb-kind-icon kind-material" />;
    case "audio":
      return <Music2 size={size} className="cb-kind-icon kind-audio" />;
    case "vfx":
      return <Sparkles size={size} className="cb-kind-icon kind-vfx" />;
    case "terrain":
      return <Mountain size={size} className="cb-kind-icon kind-terrain" />;
    case "foliage":
      return <Trees size={size} className="cb-kind-icon kind-foliage" />;
    case "net_config":
      return <Network size={size} className="cb-kind-icon kind-image" />;
    case "unknown":
      return <Box size={size} className="cb-kind-icon" />;
  }
}

function kindShortLabel(kind: AssetKind): string {
  switch (kind) {
    case "image":
      return "IMG";
    case "gltf_model":
      return "glTF";
    case "tilemap":
      return "TILE";
    case "nav_mesh":
      return "NAV";
    case "behavior_tree":
      return "TREE";
    case "world_partition":
      return "GRID";
    case "prefab":
      return "PREFAB";
    case "scene":
      return "SCENE";
    case "script":
      return "SCRIPT";
    case "material":
      return "MAT";
    case "audio":
      return "AUDIO";
    case "vfx":
      return "VFX";
    case "terrain":
      return "TERRAIN";
    case "foliage":
      return "FOLIAGE";
    case "net_config":
      return "NET";
    case "unknown":
      return "FILE";
  }
}

function renderCbMenuIcon(icon?: string) {
  switch (icon) {
    case "model":
      return <Box size={13} className="cb-kind-icon kind-gltf" />;
    case "vfx":
      return <Sparkles size={13} className="cb-kind-icon kind-vfx" />;
    case "audio":
      return <AudioWaveform size={13} className="cb-kind-icon kind-agraph" />;
    case "script":
      return <FileCode2 size={13} className="cb-kind-icon kind-script" />;
    case "tilemap":
      return <Grid2x2 size={13} className="cb-kind-icon kind-tilemap" />;
    case "terrain":
      return <Mountain size={13} className="cb-kind-icon kind-terrain" />;
    case "foliage":
      return <Trees size={13} className="cb-kind-icon kind-foliage" />;
    case "net_config":
      return <Network size={13} className="cb-kind-icon kind-image" />;
    case "folder":
      return <FolderPlus size={13} className="cb-folder-glyph" />;
    case "open_folder":
      return <Folder size={13} className="cb-folder-glyph" />;
    case "import":
      return <Upload size={13} />;
    case "rescan":
      return <RefreshCw size={13} />;
    case "open":
      return <Play size={12} />;
    case "rename":
      return <Pencil size={12} />;
    case "copy":
      return <Copy size={12} />;
    case "delete":
      return <Trash2 size={12} />;
    default:
      return null;
  }
}

interface CbContextMenuState {
  x: number;
  y: number;
  targetFolder: string;
  asset?: AssetRecord;
  clickedFolderPath?: string;
  autoFocusSearch?: boolean;
}

const EMPTY_STRINGS: string[] = [];
const THUMBNAIL_BATCH_SIZE = 24;

export const ContentBrowserPanel = memo(function ContentBrowserPanel({
  ref,
  onEditTilemap,
  onRequestCreateObject,
  canCreateModel = false,
  canCreateVfx = false,
  canCreateAudioGraph = false,
  canCreateVisualScript = false,
  onOpenModel,
  openModelIds,
  onEditVisualScript,
  openScriptIds = EMPTY_STRINGS,
  onEditAudioGraph,
  openAudioGraphPaths = EMPTY_STRINGS,
  onEditVfx,
  openVfxPaths = EMPTY_STRINGS,
  snapshot,
  currentFolder,
  onChangeFolder,
  brpClient,
  onImportPaths,
  onRefreshAssets,
  onApplyAssetSnapshot,
  onOpenScenePath,
  onSpawnAssetAtCenter,
  vimPanelFocused = false,
  onFocusPanel,
  onMenuOpenChange,
}: ContentBrowserPanelProps) {
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const renameInputRef = useRef<HTMLInputElement | null>(null);
  const mainAreaRef = useRef<HTMLDivElement | null>(null);
  const gridRef = useRef<HTMLDivElement | null>(null);
  const [search, setSearch] = useState("");
  const deferredSearch = useDeferredValue(search);
  const [kindFilter, setKindFilter] = useState<AssetKind | "all">("all");
  const [viewMode, setViewMode] = useState<"grid" | "list">("grid");
  const [selectedUuid, setSelectedUuid] = useState<string | null>(null);
  const [selectedFolderPath, setSelectedFolderPath] = useState<string | null>(null);
  const projectRoot = snapshot?.root_dir ?? "";
  const [thumbnails, setThumbnails] = useState<Record<string, string>>(() => {
    sharedThumbnailCache.syncProjectRoot(snapshot?.root_dir ?? null);
    return sharedThumbnailCache.toRecord();
  });
  const inFlightThumbKeysRef = useRef<Set<string>>(new Set());
  const [cbMenu, setCbMenu] = useState<CbContextMenuState | null>(null);

  const [renamePath, setRenamePath] = useState("");
  const [tagsDraft, setTagsDraft] = useState("");
  const [settingsDraft, setSettingsDraft] = useState<AssetImportSettings | null>(
    null,
  );
  const [blockedDependents, setBlockedDependents] = useState<string[] | null>(
    null,
  );
  const [actionError, setActionError] = useState<string | null>(null);
  const [busyAction, setBusyAction] = useState(false);
  const [copiedPath, setCopiedPath] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const setContextMenuState = useCallback(
    (next: CbContextMenuState | null) => {
      setCbMenu(next);
      onMenuOpenChange?.(next !== null);
    },
    [onMenuOpenChange],
  );

  const closeContextMenu = useCallback(() => {
    setContextMenuState(null);
  }, [setContextMenuState]);

  const selectedAsset = useMemo(
    () =>
      snapshot?.assets.find((asset) => asset.uuid === selectedUuid) ?? null,
    [snapshot, selectedUuid],
  );

  const previewAudio = useCallback(
    async (uuid: string | null) => {
      if (!brpClient) return;
      setBusyAction(true);
      setActionError(null);
      try {
        await brpClient.call("engine.audio.preview", { uuid });
      } catch (error) {
        setActionError(String(error));
      } finally {
        setBusyAction(false);
      }
    },
    [brpClient],
  );

  function selectAsset(asset: AssetRecord) {
    setSelectedFolderPath(null);
    setSelectedUuid(asset.uuid);
  }

  function selectFolderCard(relativePath: string) {
    setSelectedUuid(null);
    setSelectedFolderPath(relativePath);
  }

  const activateAsset = useCallback(
    (asset: AssetRecord) => {
      if (asset.kind === "vfx" || isVfxPath(asset.relative_path)) {
        onEditVfx?.(asset.relative_path);
        return;
      }
      if (isAudioGraphPath(asset.relative_path)) {
        onEditAudioGraph?.(asset.relative_path);
        return;
      }
      if (onOpenModel && isEditableModel(asset)) {
        void onOpenModel(asset).catch((err) =>
          setActionError(err instanceof Error ? err.message : String(err)),
        );
        return;
      }
      if (asset.kind === "script") {
        if (onEditVisualScript) {
          onEditVisualScript(asset);
        }
        return;
      }
      if (asset.kind === "tilemap" && onEditTilemap) {
        onEditTilemap(asset.uuid);
        return;
      }
      if (asset.kind === "scene" && onOpenScenePath && snapshot) {
        onOpenScenePath(`${snapshot.root_dir}/${asset.relative_path}`);
      } else if (asset.kind === "audio") {
        void previewAudio(asset.uuid);
      } else {
        onSpawnAssetAtCenter?.(asset);
      }
    },
    [
      onEditVfx,
      onEditAudioGraph,
      onOpenModel,
      onEditVisualScript,
      onEditTilemap,
      onOpenScenePath,
      snapshot,
      previewAudio,
      onSpawnAssetAtCenter,
    ],
  );

  // Close context menu and sync shared thumbnail cache when switching or stopping projects.
  useEffect(() => {
    setContextMenuState(null);
    setSelectedFolderPath(null);
    const root = snapshot?.root_dir ?? null;
    if (sharedThumbnailCache.syncProjectRoot(root)) {
      inFlightThumbKeysRef.current.clear();
      setThumbnails({});
    }
  }, [snapshot?.root_dir, setContextMenuState]);

  // Sync details editor drafts when selecting a different asset or updated revision.
  useEffect(() => {
    setBlockedDependents(null);
    setActionError(null);
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = null;
    }
    setCopiedPath(false);
    if (!selectedAsset) {
      setRenamePath("");
      setTagsDraft("");
      setSettingsDraft(null);
      return;
    }
    setRenamePath(selectedAsset.relative_path);
    setTagsDraft(selectedAsset.tags.join(", "));
    setSettingsDraft(structuredClone(selectedAsset.import_settings));
  }, [selectedAsset]);

  // Direct subfolders inside `currentFolder` (when no search/kind filter narrows globally).
  const visibleSubfolders = useMemo(() => {
    if (!snapshot) {
      return [];
    }
    const q = deferredSearch.trim().toLowerCase();
    return snapshot.folders.filter((folder) => {
      if (directParentFolder(folder.relative_path) !== currentFolder) {
        return false;
      }
      if (q && !folder.name.toLowerCase().includes(q)) {
        return false;
      }
      return true;
    });
  }, [snapshot, currentFolder, deferredSearch]);

  const visibleAssets = useMemo(() => {
    if (!snapshot) {
      return [];
    }
    const q = deferredSearch.trim().toLowerCase();
    const globalFilterActive = q.length > 0 || kindFilter !== "all";
    return snapshot.assets.filter((asset) => {
      if (kindFilter !== "all") {
        const matchesAudioGraph =
          kindFilter === "audio" && isAudioGraphPath(asset.relative_path);
        if (asset.kind !== kindFilter && !matchesAudioGraph) {
          return false;
        }
      }
      if (!globalFilterActive) {
        if (directParentFolder(asset.relative_path) !== currentFolder) {
          return false;
        }
      } else if (
        currentFolder &&
        !asset.relative_path.startsWith(`${currentFolder}/`)
      ) {
        return false;
      }
      if (q) {
        const hay = `${asset.name} ${asset.relative_path} ${asset.tags.join(" ")}`.toLowerCase();
        if (!hay.includes(q)) {
          return false;
        }
      }
      return true;
    });
  }, [snapshot, currentFolder, kindFilter, deferredSearch]);

  // Batch-fetch PNG thumbnails for visible assets that actually support thumbnails.
  // Never depend on `thumbnails` state so completing a batch never cancels or restarts this effect.
  useEffect(() => {
    if (!brpClient || visibleAssets.length === 0) {
      return;
    }

    const missing = visibleAssets.filter((asset) => {
      if (!asset.has_thumbnail || isAudioGraphPath(asset.relative_path)) {
        return false;
      }
      const cacheKey = ThumbnailLruCache.makeKey(
        projectRoot,
        asset.uuid,
        asset.source_hash,
      );
      return (
        !sharedThumbnailCache.has(cacheKey) &&
        !inFlightThumbKeysRef.current.has(cacheKey)
      );
    });
    if (missing.length === 0) {
      return;
    }

    let cancelled = false;
    const controller = new AbortController();

    const fetchBatches = async () => {
      for (let start = 0; start < missing.length; start += THUMBNAIL_BATCH_SIZE) {
        if (cancelled) {
          return;
        }
        const batch = missing.slice(start, start + THUMBNAIL_BATCH_SIZE);
        const batchKeys = batch.map((asset) =>
          ThumbnailLruCache.makeKey(projectRoot, asset.uuid, asset.source_hash),
        );
        for (const key of batchKeys) {
          inFlightThumbKeysRef.current.add(key);
        }
        try {
          const response = await brpClient.getAssetThumbnails(
            batch.map((asset) => asset.uuid),
            controller.signal,
          );
          if (cancelled) {
            return;
          }
          const updates: Record<string, string> = {};
          let hasUpdates = false;
          for (let idx = 0; idx < batch.length; idx += 1) {
            const asset = batch[idx]!;
            const entry = response[asset.uuid];
            if (entry?.ready && entry.data_url) {
              const cacheKey = batchKeys[idx]!;
              sharedThumbnailCache.set(cacheKey, entry.data_url);
              updates[cacheKey] = entry.data_url;
              hasUpdates = true;
            }
          }
          if (hasUpdates) {
            setThumbnails((prev) => ({ ...prev, ...updates }));
          }
        } catch {
          // Non-fatal; next AssetsChanged or folder revisit will retry.
        } finally {
          for (const key of batchKeys) {
            inFlightThumbKeysRef.current.delete(key);
          }
        }
      }
    };

    void fetchBatches();
    return () => {
      cancelled = true;
      controller.abort();
    };
  }, [brpClient, visibleAssets, projectRoot]);

  const breadcrumbs = useMemo(() => {
    if (!currentFolder) {
      return [];
    }
    const parts = currentFolder.split("/").filter(Boolean);
    return parts.map((name, idx) => ({
      name,
      path: parts.slice(0, idx + 1).join("/"),
    }));
  }, [currentFolder]);

  const handleImportClick = useCallback(
    async (folderOverride?: string) => {
      try {
        const files = await pickImportAssetFiles();
        if (files.length > 0) {
          await onImportPaths(files, folderOverride ?? currentFolder);
        }
      } catch (err) {
        setActionError(err instanceof Error ? err.message : String(err));
      }
    },
    [currentFolder, onImportPaths],
  );

  const handleMoveRename = useCallback(async () => {
    if (!brpClient || !selectedAsset) {
      return;
    }
    const target = renamePath.trim();
    if (!target || target === selectedAsset.relative_path) {
      return;
    }
    setBusyAction(true);
    setActionError(null);
    try {
      await brpClient.moveAsset(selectedAsset.uuid, target);
      await onRefreshAssets();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(false);
    }
  }, [brpClient, onRefreshAssets, renamePath, selectedAsset]);

  const handleDelete = useCallback(
    async (force: boolean, explicitAsset?: AssetRecord) => {
      const target = explicitAsset ?? selectedAsset;
      if (!brpClient || !target) {
        return;
      }
      setBusyAction(true);
      setActionError(null);
      try {
        await brpClient.deleteAsset(target.uuid, force);
        setBlockedDependents(null);
        setSelectedUuid((prev) => (prev === target.uuid ? null : prev));
        await onRefreshAssets();
      } catch (err) {
        if (
          err instanceof BrpRpcError &&
          err.data &&
          typeof err.data === "object" &&
          "blocked_by_dependents" in err.data &&
          Array.isArray((err.data as { blocked_by_dependents?: unknown }).blocked_by_dependents)
        ) {
          const deps = (err.data as { blocked_by_dependents: unknown[] })
            .blocked_by_dependents
            .filter((d): d is string => typeof d === "string");
          setBlockedDependents(deps);
        } else {
          setActionError(err instanceof Error ? err.message : String(err));
        }
      } finally {
        setBusyAction(false);
      }
    },
    [brpClient, onRefreshAssets, selectedAsset],
  );

  const handleSaveSettings = useCallback(async () => {
    if (!brpClient || !selectedAsset || !settingsDraft) {
      return;
    }
    const tags = tagsDraft
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    setBusyAction(true);
    setActionError(null);
    try {
      await brpClient.updateAssetSettings(selectedAsset.uuid, settingsDraft, tags);
      await onRefreshAssets();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(false);
    }
  }, [brpClient, onRefreshAssets, selectedAsset, settingsDraft, tagsDraft]);

  const handleAssetDragStart = (
    e: ReactDragEvent<HTMLElement>,
    asset: AssetRecord,
  ) => {
    setDraggedAsset(asset);
    e.dataTransfer.effectAllowed = "copy";
    try {
      e.dataTransfer.setData(ASSET_DRAG_MIME, JSON.stringify(asset));
      e.dataTransfer.setData("text/plain", asset.uuid);
    } catch {
      // Fallback relies on `setDraggedAsset`.
    }
  };

  const unifiedItems = useMemo(() => {
    const out: Array<
      | { kind: "folder"; path: string; name: string }
      | { kind: "asset"; asset: AssetRecord }
    > = [];
    for (const folder of visibleSubfolders) {
      out.push({ kind: "folder", path: folder.relative_path, name: folder.name });
    }
    for (const asset of visibleAssets) {
      out.push({ kind: "asset", asset });
    }
    return out;
  }, [visibleSubfolders, visibleAssets]);

  const getGridColumnCount = useCallback((): number => {
    if (viewMode !== "grid") return 1;
    const el = gridRef.current;
    if (!el) return 4;
    const width = el.clientWidth;
    if (width <= 0) return 4;
    // Grid uses repeat(auto-fill, minmax(96px, 1fr)) with 8px gap.
    return Math.max(1, Math.floor((width + 8) / 104));
  }, [viewMode]);

  const selectUnifiedIndex = useCallback(
    (idx: number) => {
      const item = unifiedItems[idx];
      if (!item) return;
      if (item.kind === "folder") {
        setSelectedUuid(null);
        setSelectedFolderPath(item.path);
      } else {
        setSelectedFolderPath(null);
        setSelectedUuid(item.asset.uuid);
      }
    },
    [unifiedItems],
  );

  useEffect(() => {
    if (!selectedUuid && selectedFolderPath === null) return;
    const activeEl = mainAreaRef.current?.querySelector<HTMLElement>(
      ".cb-card.selected, .cb-list-row.selected",
    );
    activeEl?.scrollIntoView({ block: "nearest" });
  }, [selectedUuid, selectedFolderPath]);

  const openContextMenuAt = useCallback(
    (
      x: number,
      y: number,
      targetFolder: string,
      opts?: { asset?: AssetRecord; clickedFolderPath?: string; autoFocusSearch?: boolean },
    ) => {
      onFocusPanel?.();
      setContextMenuState({
        x,
        y,
        targetFolder,
        asset: opts?.asset,
        clickedFolderPath: opts?.clickedFolderPath,
        autoFocusSearch: opts?.autoFocusSearch ?? false,
      });
    },
    [onFocusPanel, setContextMenuState],
  );

  useImperativeHandle(
    ref,
    () => ({
      moveSelection(dir) {
        if (unifiedItems.length === 0) return;
        const currentIdx = unifiedItems.findIndex((item) =>
          item.kind === "folder"
            ? item.path === selectedFolderPath
            : item.asset.uuid === selectedUuid,
        );
        const cols = getGridColumnCount();
        let nextIdx: number;
        if (currentIdx < 0) {
          nextIdx = 0;
        } else if (viewMode === "list") {
          const step = dir === "down" || dir === "right" ? 1 : -1;
          nextIdx = Math.max(0, Math.min(unifiedItems.length - 1, currentIdx + step));
        } else {
          const delta =
            dir === "right" ? 1 : dir === "left" ? -1 : dir === "down" ? cols : -cols;
          nextIdx = Math.max(0, Math.min(unifiedItems.length - 1, currentIdx + delta));
        }
        selectUnifiedIndex(nextIdx);
      },
      selectFirst() {
        if (unifiedItems.length > 0) selectUnifiedIndex(0);
      },
      selectLast() {
        if (unifiedItems.length > 0) selectUnifiedIndex(unifiedItems.length - 1);
      },
      activateSelected() {
        if (selectedFolderPath !== null) {
          onChangeFolder(selectedFolderPath);
          setSelectedFolderPath(null);
          return;
        }
        if (selectedAsset) {
          activateAsset(selectedAsset);
        }
      },
      goParentFolder() {
        if (!currentFolder) return;
        const parent = directParentFolder(currentFolder);
        onChangeFolder(parent);
        setSelectedFolderPath(null);
      },
      spawnSelected() {
        if (selectedAsset && onSpawnAssetAtCenter) {
          onSpawnAssetAtCenter(selectedAsset);
        }
      },
      focusRenameSelected() {
        if (!selectedAsset) return;
        focusEditorWindow();
        window.requestAnimationFrame(() => {
          renameInputRef.current?.focus({ preventScroll: true });
          renameInputRef.current?.select();
        });
      },
      deleteSelected() {
        if (!selectedAsset || busyAction || openModelIds.includes(selectedAsset.uuid)) {
          return;
        }
        void handleDelete(false);
      },
      openCreateMenu() {
        const rect = mainAreaRef.current?.getBoundingClientRect();
        const x = rect ? rect.left + 24 : 320;
        const y = rect ? rect.top + 24 : 420;
        openContextMenuAt(x, y, currentFolder, { autoFocusSearch: true });
      },
      focusSearch() {
        focusEditorWindow();
        searchInputRef.current?.focus({ preventScroll: true });
        searchInputRef.current?.select();
      },
    }),
    [
      unifiedItems,
      selectedFolderPath,
      selectedUuid,
      getGridColumnCount,
      viewMode,
      selectUnifiedIndex,
      selectedAsset,
      onChangeFolder,
      activateAsset,
      currentFolder,
      onSpawnAssetAtCenter,
      busyAction,
      openModelIds,
      handleDelete,
      openContextMenuAt,
    ],
  );

  const contextMenuSections = useMemo<ContextMenuSection[]>(() => {
    if (!cbMenu) return [];
    const sections: ContextMenuSection[] = [];
    const targetFolder = cbMenu.targetFolder;
    const folderLabel = targetFolder ? `assets/${targetFolder}` : "assets/";

    if (cbMenu.asset) {
      const asset = cbMenu.asset;
      const isOpenModel = openModelIds.includes(asset.uuid);
      const isVfx = asset.kind === "vfx" || isVfxPath(asset.relative_path);
      const isAgraph = isAudioGraphPath(asset.relative_path);
      const openLabel = isVfx
        ? "Edit VFX Effect"
        : isAgraph
          ? "Edit Audio DSP Graph"
          : isEditableModel(asset)
            ? isOpenModel
              ? "Focus Blender Tab"
              : "Edit in Blender"
            : asset.kind === "script"
              ? "Edit Visual Graph"
              : asset.kind === "tilemap"
                ? "Edit Tilemap"
                : asset.kind === "scene"
                  ? "Open Scene"
                  : asset.kind === "audio"
                    ? "Preview Audio"
                    : "Spawn in Scene";

      const assetItems = [
        {
          id: "asset:open",
          label: openLabel,
          hint: "Enter",
          icon: "open",
          onSelect: () => activateAsset(asset),
        },
        ...(onSpawnAssetAtCenter &&
        (isEditableModel(asset) ||
          isVfx ||
          asset.kind === "prefab" ||
          asset.kind === "image" ||
          asset.kind === "tilemap")
          ? [
              {
                id: "asset:spawn",
                label: "Spawn in Scene",
                hint: "s",
                icon: "model",
                onSelect: () => onSpawnAssetAtCenter(asset),
              },
            ]
          : []),
        {
          id: "asset:rename",
          label: "Rename / Move...",
          hint: "r",
          icon: "rename",
          disabled: isOpenModel,
          onSelect: () => {
            selectAsset(asset);
            focusEditorWindow();
            window.requestAnimationFrame(() => {
              renameInputRef.current?.focus({ preventScroll: true });
              renameInputRef.current?.select();
            });
          },
        },
        {
          id: "asset:copy",
          label: "Copy Relative Path",
          icon: "copy",
          onSelect: () => {
            if (navigator.clipboard?.writeText) {
              void navigator.clipboard.writeText(asset.relative_path).catch(() => {});
            }
          },
        },
        {
          id: "asset:delete",
          label: "Delete Asset",
          hint: "dd",
          icon: "delete",
          danger: true,
          disabled: busyAction || isOpenModel,
          onSelect: () => {
            selectAsset(asset);
            void handleDelete(false, asset);
          },
        },
      ];
      sections.push({
        id: "asset_actions",
        label: asset.name,
        items: assetItems,
      });
    } else if (cbMenu.clickedFolderPath !== undefined) {
      const folderPath = cbMenu.clickedFolderPath;
      sections.push({
        id: "folder_actions",
        label: folderPath || "assets/",
        items: [
          {
            id: "folder:open",
            label: "Open Folder",
            hint: "Enter",
            icon: "open_folder",
            onSelect: () => onChangeFolder(folderPath),
          },
        ],
      });
    }

    const createItems = [];
    if (onRequestCreateObject) {
      createItems.push(
        {
          id: "create:model",
          label: "3D Model (Blender .glb)",
          hint: "Space c m",
          keywords: "new model glb blender 3d mesh",
          icon: "model",
          disabled: !canCreateModel || !snapshot || busyAction,
          onSelect: () => onRequestCreateObject("model", targetFolder),
        },
        {
          id: "create:vfx",
          label: "VFX Particle Effect (.vfx.ron)",
          hint: "Space c v",
          keywords: "new vfx particles gpu effect",
          icon: "vfx",
          disabled: !canCreateVfx || !snapshot || busyAction,
          onSelect: () => onRequestCreateObject("vfx", targetFolder),
        },
        {
          id: "create:audio",
          label: "Audio DSP Graph (.agraph.ron)",
          hint: "Space c a",
          keywords: "new audio sound dsp music firewheel",
          icon: "audio",
          disabled: !canCreateAudioGraph || !snapshot || busyAction,
          onSelect: () => onRequestCreateObject("audio_graph", targetFolder),
        },
        {
          id: "create:script",
          label: "Visual Script (.rhai)",
          hint: "Space c s",
          keywords: "new visual script code blueprint graph",
          icon: "script",
          disabled: !canCreateVisualScript || !snapshot || busyAction,
          onSelect: () => onRequestCreateObject("visual_script", targetFolder),
        },
      );
    }
    if (onEditTilemap) {
      createItems.push({
        id: "create:tilemap",
        label: "Tilemap (2D Grid)",
        hint: "Space c t",
        keywords: "new tilemap 2d tiles",
        icon: "tilemap",
        disabled: !snapshot || busyAction,
        onSelect: () => {
          if (targetFolder !== currentFolder) {
            onChangeFolder(targetFolder);
          }
          onEditTilemap(null);
        },
      });
    }
    if (brpClient) {
      createItems.push(
        {
          id: "create:terrain",
          label: "Terrain (.terrain.ron)",
          keywords: "new terrain heightfield landscape hills",
          icon: "terrain",
          disabled: !snapshot || busyAction,
          onSelect: () => {
            const prefix = targetFolder ? `${targetFolder}/` : "terrain/";
            const stamp = Date.now().toString(36).slice(-4);
            void brpClient
              .terrainCreate({
                relative_path: `${prefix}terrain_${stamp}.terrain.ron`,
                rows: 33,
                columns: 33,
                size: [48, 48],
                rolling_hills_amplitude: 3.5,
                spawn_entity: true,
              })
              .then(() => onRefreshAssets())
              .catch((err) => setActionError(String(err)));
          },
        },
        {
          id: "create:foliage",
          label: "Foliage (.foliage.ron)",
          keywords: "new foliage vegetation grass trees scatter",
          icon: "foliage",
          disabled: !snapshot || busyAction,
          onSelect: () => {
            const prefix = targetFolder ? `${targetFolder}/` : "terrain/";
            const stamp = Date.now().toString(36).slice(-4);
            void brpClient
              .foliageCreate({
                relative_path: `${prefix}foliage_${stamp}.foliage.ron`,
                spawn_entity: true,
              })
              .then(() => onRefreshAssets())
              .catch((err) => setActionError(String(err)));
          },
        },
        {
          id: "create:net_config",
          label: "Network Profile (.net.ron)",
          keywords: "new network multiplayer replication rpc prediction",
          icon: "net_config",
          disabled: !snapshot || busyAction,
          onSelect: () => {
            const prefix = targetFolder ? `${targetFolder}/` : "net/";
            const stamp = Date.now().toString(36).slice(-4);
            void brpClient
              .netAssetCreate({
                path: `${prefix}profile_${stamp}.net.ron`,
                name: `Network Profile ${stamp}`,
              })
              .then(() => onRefreshAssets())
              .catch((err) => setActionError(String(err)));
          },
        },
      );
    }
    if (onRequestCreateObject) {
      createItems.push({
        id: "create:folder",
        label: "New Folder",
        hint: "Space c f",
        keywords: "mkdir directory",
        icon: "folder",
        disabled: !brpClient || busyAction,
        onSelect: () => onRequestCreateObject("folder", targetFolder),
      });
    }

    if (createItems.length > 0) {
      sections.push({
        id: "create_basic_asset",
        label: `Create Asset in ${folderLabel}`,
        items: createItems,
      });
    }

    sections.push({
      id: "content_tools",
      label: "Import & Sync",
      items: [
        {
          id: "tool:import",
          label: "Import Asset(s)...",
          icon: "import",
          disabled: !brpClient || busyAction,
          onSelect: () => void handleImportClick(targetFolder),
        },
        {
          id: "tool:rescan",
          label: "Rescan Project Assets",
          icon: "rescan",
          disabled: !brpClient || busyAction,
          onSelect: () =>
            void brpClient?.rescanAssets().then((nextSnapshot) => {
              if (onApplyAssetSnapshot) {
                onApplyAssetSnapshot(nextSnapshot);
              } else {
                void onRefreshAssets();
              }
            }),
        },
      ],
    });

    return sections;
  }, [
    cbMenu,
    openModelIds,
    activateAsset,
    onSpawnAssetAtCenter,
    busyAction,
    handleDelete,
    onChangeFolder,
    onRequestCreateObject,
    canCreateModel,
    canCreateVfx,
    canCreateAudioGraph,
    canCreateVisualScript,
    snapshot,
    onEditTilemap,
    currentFolder,
    brpClient,
    handleImportClick,
    onRefreshAssets,
    onApplyAssetSnapshot,
  ]);

  function handleBackgroundContextMenu(event: ReactMouseEvent<HTMLDivElement>) {
    event.preventDefault();
    openContextMenuAt(event.clientX, event.clientY, currentFolder);
  }

  return (
    <div
      className={`content-browser-root ${vimPanelFocused ? "vim-panel-focused" : ""}`}
      onPointerDown={() => onFocusPanel?.()}
    >
      <div className="cb-toolbar">
        <div className="cb-breadcrumbs">
          <button
            type="button"
            className={`cb-crumb ${currentFolder === "" ? "active" : ""}`}
            onClick={() => onChangeFolder("")}
          >
            assets
          </button>
          {breadcrumbs.map((crumb) => (
            <span key={crumb.path} className="cb-crumb-sep">
              <ChevronRight size={12} />
              <button
                type="button"
                className={`cb-crumb ${currentFolder === crumb.path ? "active" : ""}`}
                onClick={() => onChangeFolder(crumb.path)}
              >
                {crumb.name}
              </button>
            </span>
          ))}
        </div>

        <div className="cb-search-box">
          <Search size={12} />
          <input
            ref={searchInputRef}
            type="text"
            className="text-input cb-search-input"
            placeholder="Filter assets... (/)"
            value={search}
            onPointerDown={() => focusEditorWindow()}
            onFocus={() => {
              focusEditorWindow();
              onFocusPanel?.();
            }}
            onChange={(e) => setSearch(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                e.stopPropagation();
                const hasVisibleSelection = unifiedItems.some((item) =>
                  item.kind === "folder"
                    ? item.path === selectedFolderPath
                    : item.asset.uuid === selectedUuid,
                );
                if (!hasVisibleSelection && unifiedItems.length > 0) {
                  selectUnifiedIndex(0);
                }
                e.currentTarget.blur();
              } else if (e.key === "Escape") {
                e.stopPropagation();
                setSearch("");
                e.currentTarget.blur();
              }
            }}
          />
        </div>

        <div className="cb-kind-pills">
          {KIND_FILTERS.map((f) => (
            <button
              key={f.id}
              type="button"
              className={`cb-pill ${kindFilter === f.id ? "active" : ""}`}
              onClick={() => setKindFilter(f.id)}
            >
              {f.label}
            </button>
          ))}
        </div>

        <div className="cb-actions">
          <button
            type="button"
            className="ghost-btn"
            disabled={!brpClient || busyAction}
            onClick={() => void handleImportClick()}
            title="Import PNG/glTF/RON/Rhai/Audio files into current folder (Right-click browser to create assets)"
          >
            <Upload size={13} />
            Import
          </button>
          <button
            type="button"
            className="icon-btn"
            disabled={!brpClient || busyAction}
            onClick={() =>
              void brpClient?.rescanAssets().then((nextSnapshot) => {
                if (onApplyAssetSnapshot) {
                  onApplyAssetSnapshot(nextSnapshot);
                } else {
                  void onRefreshAssets();
                }
              })
            }
            title="Rescan project assets"
          >
            <RefreshCw size={13} />
          </button>
          <button
            type="button"
            className="icon-btn"
            onClick={() => setViewMode((m) => (m === "grid" ? "list" : "grid"))}
            title="Toggle Grid/List view"
          >
            {viewMode === "grid" ? <List size={13} /> : <LayoutGrid size={13} />}
          </button>
        </div>
      </div>

      {actionError && (
        <div className="cb-error-bar">
          <span>{actionError}</span>
          <button
            type="button"
            className="ghost-btn"
            onClick={() => setActionError(null)}
          >
            Dismiss
          </button>
        </div>
      )}

      <div className="cb-body">
        {/* Left folder tree */}
        <div
          className="cb-folder-tree"
          onContextMenu={(e) => {
            e.preventDefault();
            openContextMenuAt(e.clientX, e.clientY, currentFolder);
          }}
        >
          <button
            type="button"
            className={`cb-tree-item ${currentFolder === "" ? "selected" : ""}`}
            onClick={() => onChangeFolder("")}
            onContextMenu={(e) => {
              e.preventDefault();
              e.stopPropagation();
              openContextMenuAt(e.clientX, e.clientY, "", { clickedFolderPath: "" });
            }}
          >
            <Folder size={13} />
            <span>assets/</span>
          </button>
          {(snapshot?.folders ?? []).map((folder) => {
            const depth = folder.relative_path.split("/").length - 1;
            return (
              <button
                key={folder.relative_path}
                type="button"
                className={`cb-tree-item ${currentFolder === folder.relative_path ? "selected" : ""}`}
                style={{ paddingLeft: `${12 + depth * 12}px` }}
                onClick={() => onChangeFolder(folder.relative_path)}
                onContextMenu={(e) => {
                  e.preventDefault();
                  e.stopPropagation();
                  openContextMenuAt(e.clientX, e.clientY, folder.relative_path, {
                    clickedFolderPath: folder.relative_path,
                  });
                }}
              >
                <Folder size={13} />
                <span className="truncate">{folder.name}</span>
              </button>
            );
          })}
        </div>

        {/* Center grid/list */}
        <div
          ref={mainAreaRef}
          className="cb-main-area"
          onContextMenu={handleBackgroundContextMenu}
        >
          {!snapshot ? (
            <div className="empty-state">
              Start an engine project to browse project assets.
            </div>
          ) : visibleSubfolders.length === 0 && visibleAssets.length === 0 ? (
            <div className="empty-state">
              Empty folder. Right-click to create assets (Model, VFX, Audio, Script, Folder...) or drop files to import.
            </div>
          ) : viewMode === "grid" ? (
            <div ref={gridRef} className="cb-grid">
              {visibleSubfolders.map((folder) => (
                <div
                  key={`dir:${folder.relative_path}`}
                  className={`cb-card cb-folder-card ${
                    selectedFolderPath === folder.relative_path ? "selected" : ""
                  }`}
                  onClick={() => selectFolderCard(folder.relative_path)}
                  onDoubleClick={() => onChangeFolder(folder.relative_path)}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    selectFolderCard(folder.relative_path);
                    openContextMenuAt(e.clientX, e.clientY, folder.relative_path, {
                      clickedFolderPath: folder.relative_path,
                    });
                  }}
                  title={`Open folder '${folder.relative_path}' (Right-click for actions)`}
                >
                  <div className="cb-thumb-box">
                    <Folder size={34} className="cb-folder-glyph" />
                  </div>
                  <div className="cb-card-name truncate">{folder.name}</div>
                  <div className="cb-card-sub">FOLDER</div>
                </div>
              ))}

              {visibleAssets.map((asset) => {
                const thumbKey = ThumbnailLruCache.makeKey(
                  projectRoot,
                  asset.uuid,
                  asset.source_hash,
                );
                const thumbUrl = thumbnails[thumbKey] ?? sharedThumbnailCache.get(thumbKey);
                const isSelected = asset.uuid === selectedUuid;
                const isAudioGraph = isAudioGraphPath(asset.relative_path);
                const isOpenModel = openModelIds.includes(asset.uuid);
                const isOpenScript = openScriptIds.includes(asset.uuid);
                const isOpenAudioGraph =
                  isAudioGraph && openAudioGraphPaths.includes(asset.relative_path);
                const isVfxAsset = asset.kind === "vfx" || isVfxPath(asset.relative_path);
                const isOpenVfx = isVfxAsset && openVfxPaths.includes(asset.relative_path);
                const modelHint =
                  isVfxAsset && onEditVfx
                    ? "Double-click to edit VFX effect · "
                    : isAudioGraph && onEditAudioGraph
                    ? "Double-click to edit audio DSP graph · "
                    : isEditableModel(asset) && onOpenModel
                      ? "Double-click to edit in Blender · "
                      : asset.kind === "script" && onEditVisualScript
                        ? "Double-click to edit visual graph · "
                        : "";
                const dragHint =
                  asset.kind === "script"
                    ? "Drag to a ScriptComponent slot in Inspector"
                    : isAudioGraph
                      ? "Open in Audio Graph Editor or reference in AudioGraphEmitter"
                      : "Drag to Viewport or Inspector";
                return (
                  <div
                    key={asset.uuid}
                    className={`cb-card ${isSelected ? "selected" : ""} ${
                      isOpenModel || isOpenScript || isOpenAudioGraph || isOpenVfx ? "cb-card-open" : ""
                    }`}
                    draggable
                    onDragStart={(e) => handleAssetDragStart(e, asset)}
                    onDragEnd={() => clearDraggedAsset()}
                    onClick={() => selectAsset(asset)}
                    onDoubleClick={() => activateAsset(asset)}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      e.stopPropagation();
                      selectAsset(asset);
                      openContextMenuAt(e.clientX, e.clientY, currentFolder, { asset });
                    }}
                    title={`${asset.relative_path}\nUUID: ${asset.uuid}\n${modelHint}${dragHint}`}
                  >
                    <div className="cb-thumb-box">
                      {isAudioGraph ? (
                        <AudioWaveform size={32} className="cb-kind-icon kind-agraph" />
                      ) : thumbUrl ? (
                        <img
                          src={thumbUrl}
                          alt={asset.name}
                          className="cb-thumb-img"
                          loading="lazy"
                          decoding="async"
                          draggable={false}
                        />
                      ) : (
                        renderKindIcon(asset.kind, 32)
                      )}
                      {isOpenModel && (
                        <span className="cb-model-open-badge" title="Open in Blender tab">
                          BLENDER
                        </span>
                      )}
                      {isOpenScript && (
                        <span className="cb-model-open-badge" title="Open in Visual Script tab">
                          GRAPH
                        </span>
                      )}
                      {isOpenAudioGraph && (
                        <span className="cb-model-open-badge" title="Open in Audio DSP Graph tab">
                          DSP
                        </span>
                      )}
                      {isOpenVfx && (
                        <span className="cb-model-open-badge" title="Open in VFX Editor tab">
                          VFX
                        </span>
                      )}
                      <span
                        className={`cb-badge ${
                          isAudioGraph
                            ? "cb-badge-agraph"
                            : asset.kind === "script"
                              ? "cb-badge-script"
                              : ""
                        }`}
                      >
                        {isAudioGraph ? "DSP" : kindShortLabel(asset.kind)}
                      </span>
                    </div>
                    <div className="cb-card-name truncate">{asset.name}</div>
                    <div className="cb-card-sub truncate">
                      {formatBytes(asset.file_size)}
                    </div>
                  </div>
                );
              })}
            </div>
          ) : (
            <div className="cb-list">
              {visibleSubfolders.map((folder) => (
                <div
                  key={`dir:${folder.relative_path}`}
                  className={`cb-list-row ${
                    selectedFolderPath === folder.relative_path ? "selected" : ""
                  }`}
                  onClick={() => selectFolderCard(folder.relative_path)}
                  onDoubleClick={() => onChangeFolder(folder.relative_path)}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    selectFolderCard(folder.relative_path);
                    openContextMenuAt(e.clientX, e.clientY, folder.relative_path, {
                      clickedFolderPath: folder.relative_path,
                    });
                  }}
                >
                  <Folder size={14} />
                  <span className="cb-list-name">{folder.name}</span>
                  <span className="muted">FOLDER</span>
                </div>
              ))}
              {visibleAssets.map((asset) => {
                const isAudioGraph = isAudioGraphPath(asset.relative_path);
                const isOpenModel = openModelIds.includes(asset.uuid);
                const isOpenAudioGraph =
                  isAudioGraph && openAudioGraphPaths.includes(asset.relative_path);
                return (
                  <div
                    key={asset.uuid}
                    className={`cb-list-row ${asset.uuid === selectedUuid ? "selected" : ""}`}
                    draggable
                    onDragStart={(e) => handleAssetDragStart(e, asset)}
                    onDragEnd={() => clearDraggedAsset()}
                    onClick={() => selectAsset(asset)}
                    onDoubleClick={() => activateAsset(asset)}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      e.stopPropagation();
                      selectAsset(asset);
                      openContextMenuAt(e.clientX, e.clientY, currentFolder, { asset });
                    }}
                  >
                    {isAudioGraph ? (
                      <AudioWaveform size={14} className="cb-kind-icon kind-agraph" />
                    ) : (
                      renderKindIcon(asset.kind, 14)
                    )}
                    <span className="cb-list-name truncate">{asset.relative_path}</span>
                    {isOpenModel && <span className="cb-model-open-pill">BLENDER</span>}
                    {isOpenAudioGraph && <span className="cb-model-open-pill">DSP</span>}
                    <span className="muted">{isAudioGraph ? "DSP" : kindShortLabel(asset.kind)}</span>
                    <span className="muted">{formatBytes(asset.file_size)}</span>
                  </div>
                );
              })}
            </div>
          )}
        </div>

        {/* Right asset details & import settings */}
        {selectedAsset && (
        <div className="cb-details">
            <div className="cb-details-header">
              <div className="cb-details-title">
                {isAudioGraphPath(selectedAsset.relative_path) ? (
                  <AudioWaveform size={15} className="cb-kind-icon kind-agraph" />
                ) : (
                  renderKindIcon(selectedAsset.kind, 15)
                )}
                <span className="truncate">{selectedAsset.name}</span>
              </div>
              <button
                type="button"
                className="ghost-btn danger"
                disabled={busyAction || openModelIds.includes(selectedAsset.uuid)}
                onClick={() => void handleDelete(false)}
                title={
                  openModelIds.includes(selectedAsset.uuid)
                    ? "Close the Blender model tab before deleting"
                    : "Safe Delete asset and .b9meta"
                }
              >
                <Trash2 size={12} />
                Delete
              </button>
            </div>

            {selectedAsset.kind === "tilemap" && onEditTilemap && <button onClick={() => onEditTilemap(selectedAsset.uuid)}>Edit tilemap</button>}
            {isEditableModel(selectedAsset) && (onOpenModel || onSpawnAssetAtCenter) && (
              <div className="model-details-bar">
                {onOpenModel && (
                  <button
                    type="button"
                    className="primary"
                    disabled={busyAction}
                    onClick={() =>
                      void onOpenModel(selectedAsset).catch((err) =>
                        setActionError(err instanceof Error ? err.message : String(err)),
                      )
                    }
                  >
                    <Box size={12} />
                    {openModelIds.includes(selectedAsset.uuid)
                      ? "Focus Blender tab"
                      : "Edit in Blender"}
                  </button>
                )}
                {onSpawnAssetAtCenter && (
                  <button
                    type="button"
                    disabled={busyAction}
                    onClick={() => onSpawnAssetAtCenter(selectedAsset)}
                  >
                    Spawn in scene
                  </button>
                )}
              </div>
            )}

            {selectedAsset.kind === "script" && (
              <div className="script-details-card">
                <div className="script-details-top">
                  <span className="badge badge-script">Rhai Script</span>
                  <button
                    type="button"
                    className="ghost-btn"
                    title="Copy relative script path"
                    onClick={() => {
                      if (navigator.clipboard?.writeText) {
                        void navigator.clipboard
                          .writeText(selectedAsset.relative_path)
                          .then(() => {
                            setCopiedPath(true);
                            if (copyTimerRef.current !== null) {
                              window.clearTimeout(copyTimerRef.current);
                            }
                            copyTimerRef.current = window.setTimeout(() => {
                              copyTimerRef.current = null;
                              setCopiedPath(false);
                            }, 1500);
                          })
                          .catch(() => {});
                      }
                    }}
                  >
                    {copiedPath ? <Check size={12} /> : <Copy size={12} />}
                    {copiedPath ? "Copied" : "Copy path"}
                  </button>
                </div>
                {onEditVisualScript && (
                  <div className="model-details-bar">
                    <button
                      type="button"
                      className="primary"
                      disabled={busyAction}
                      onClick={() => onEditVisualScript(selectedAsset)}
                    >
                      <FileCode2 size={12} />
                      Edit Visual Graph
                    </button>
                  </div>
                )}
                <div className="muted">
                  Double-click or click <strong>Edit Visual Graph</strong> to open the node editor, or drag onto a <code>ScriptComponent</code> slot in the Inspector.
                </div>
              </div>
            )}

            {(selectedAsset.kind === "vfx" || isVfxPath(selectedAsset.relative_path)) && (
              <div className="agraph-details-card">
                <div className="script-details-top">
                  <span className="badge">GPU VFX Particle Effect</span>
                </div>
                <div className="model-details-bar">
                  {onEditVfx && (
                    <button
                      type="button"
                      className="primary"
                      disabled={busyAction}
                      onClick={() => onEditVfx(selectedAsset.relative_path)}
                    >
                      <Sparkles size={12} />
                      Edit VFX Effect
                    </button>
                  )}
                  {onSpawnAssetAtCenter && (
                    <button
                      type="button"
                      disabled={busyAction}
                      onClick={() => onSpawnAssetAtCenter(selectedAsset)}
                    >
                      Spawn Emitter
                    </button>
                  )}
                </div>
                <div className="muted">
                  Double-click to edit emitters, lifetime curves, and GPU collisions, or drag onto the Viewport to spawn a <code>VfxEmitter</code>.
                </div>
              </div>
            )}

            {isAudioGraphPath(selectedAsset.relative_path) && (
              <div className="agraph-details-card">
                <div className="script-details-top">
                  <span className="badge badge-audio">Audio DSP Graph</span>
                  <button
                    type="button"
                    className="ghost-btn"
                    title="Copy relative audio graph path"
                    onClick={() => {
                      if (navigator.clipboard?.writeText) {
                        void navigator.clipboard
                          .writeText(selectedAsset.relative_path)
                          .then(() => {
                            setCopiedPath(true);
                            if (copyTimerRef.current !== null) {
                              window.clearTimeout(copyTimerRef.current);
                            }
                            copyTimerRef.current = window.setTimeout(() => {
                              copyTimerRef.current = null;
                              setCopiedPath(false);
                            }, 1500);
                          })
                          .catch(() => {});
                      }
                    }}
                  >
                    {copiedPath ? <Check size={12} /> : <Copy size={12} />}
                    {copiedPath ? "Copied" : "Copy path"}
                  </button>
                </div>
                {onEditAudioGraph && (
                  <div className="model-details-bar">
                    <button
                      type="button"
                      className="primary"
                      disabled={busyAction}
                      onClick={() => onEditAudioGraph(selectedAsset.relative_path)}
                    >
                      <AudioWaveform size={12} />
                      Edit Audio Graph
                    </button>
                  </div>
                )}
                <div className="muted">
                  Double-click or click <strong>Edit Audio Graph</strong> to design DSP nodes and live gameplay parameters.
                </div>
              </div>
            )}

            {selectedAsset.kind === "audio" && !isAudioGraphPath(selectedAsset.relative_path) && (
              <div className="audio-preview-bar">
                <button
                  type="button"
                  className="primary"
                  disabled={busyAction}
                  onClick={() => void previewAudio(selectedAsset.uuid)}
                >
                  <Play size={12} /> Play preview
                </button>
                <button
                  type="button"
                  disabled={busyAction}
                  onClick={() => void previewAudio(null)}
                >
                  <Square size={11} /> Stop
                </button>
              </div>
            )}

            {blockedDependents && (
              <div className="cb-delete-warning">
                <div className="cb-delete-title">
                  Referenced by {blockedDependents.length} dependent(s):
                </div>
                <ul className="cb-dep-list">
                  {blockedDependents.map((dep) => (
                    <li key={dep} className="truncate">
                      {dep}
                    </li>
                  ))}
                </ul>
                <div className="cb-delete-actions">
                  <button
                    type="button"
                    className="ghost-btn"
                    onClick={() => setBlockedDependents(null)}
                  >
                    Cancel
                  </button>
                  <button
                    type="button"
                    className="primary-btn danger"
                    disabled={busyAction}
                    onClick={() => void handleDelete(true)}
                  >
                    Force Delete
                  </button>
                </div>
              </div>
            )}

            <div className="cb-meta-kv">
              <span className="muted">UUID</span>
              <code className="cb-mono truncate" title={selectedAsset.uuid}>
                {selectedAsset.uuid}
              </code>
              <span className="muted">BLAKE3</span>
              <span className="cb-mono">
                {selectedAsset.source_hash.slice(0, 14)}…
              </span>
              <span className="muted">Links</span>
              <span>
                {selectedAsset.dependencies.length} deps ·{" "}
                {selectedAsset.dependents.length} refs
              </span>
            </div>

            <div className="cb-field-group">
              <label className="muted">Relative Path / Rename</label>
              <div className="cb-inline-bar compact">
                <input
                  ref={renameInputRef}
                  type="text"
                  className="text-input"
                  value={renamePath}
                  onPointerDown={() => focusEditorWindow()}
                  onFocus={() => focusEditorWindow()}
                  onChange={(e) => setRenamePath(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      void handleMoveRename();
                    } else if (e.key === "Escape") {
                      e.stopPropagation();
                      e.currentTarget.blur();
                    }
                  }}
                />
                <button
                  type="button"
                  className="ghost-btn"
                  disabled={
                    busyAction ||
                    openModelIds.includes(selectedAsset.uuid) ||
                    !renamePath.trim() ||
                    renamePath.trim() === selectedAsset.relative_path
                  }
                  title={
                    openModelIds.includes(selectedAsset.uuid)
                      ? "Close the Blender model tab before moving or renaming"
                      : "Move or rename asset"
                  }
                  onClick={() => void handleMoveRename()}
                >
                  Move
                </button>
              </div>
            </div>

            {selectedAsset.sub_assets.length > 0 && (
              <div className="cb-field-group">
                <label className="muted">
                  Sub-Assets ({selectedAsset.sub_assets.length})
                </label>
                <div className="cb-subassets">
                  {selectedAsset.sub_assets.map((sub) => (
                    <span
                      key={sub.label}
                      className="cb-subasset-chip"
                      title={sub.label}
                    >
                      {sub.kind}: {sub.name}
                    </span>
                  ))}
                </div>
              </div>
            )}

            {settingsDraft && (
              <div className="cb-field-group">
                <label className="muted">Import Settings</label>

                {settingsDraft.kind === "image" && (
                  <div className="cb-settings-grid">
                    <label className="cb-check">
                      <input
                        type="checkbox"
                        checked={settingsDraft.srgb}
                        onChange={(e) =>
                          setSettingsDraft({
                            ...settingsDraft,
                            srgb: e.target.checked,
                          })
                        }
                      />
                      sRGB
                    </label>
                    <div className="prop-row">
                      <span className="prop-label">Filter</span>
                      <select
                        className="select-input prop-control"
                        value={settingsDraft.filter_mode}
                        onChange={(e) =>
                          setSettingsDraft({
                            ...settingsDraft,
                            filter_mode: e.target.value as TextureFilterMode,
                          })
                        }
                      >
                        <option value="linear">Linear</option>
                        <option value="nearest">Nearest</option>
                      </select>
                    </div>
                    <label className="cb-check">
                      <input
                        type="checkbox"
                        checked={settingsDraft.atlas_grid !== null}
                        onChange={(e) =>
                          setSettingsDraft({
                            ...settingsDraft,
                            atlas_grid: e.target.checked
                              ? {
                                  tile_size: [32, 32],
                                  columns: 2,
                                  rows: 2,
                                  padding: [0, 0],
                                  offset: [0, 0],
                                }
                              : null,
                          })
                        }
                      />
                      Atlas Grid
                    </label>
                    {settingsDraft.atlas_grid && (
                      <div className="cb-atlas-inputs">
                        <input
                          type="number"
                          className="num-input"
                          value={settingsDraft.atlas_grid.tile_size[0]}
                          title="Tile Width"
                          onChange={(e) =>
                            setSettingsDraft({
                              ...settingsDraft,
                              atlas_grid: {
                                ...settingsDraft.atlas_grid!,
                                tile_size: [
                                  Math.max(1, Number(e.target.value) || 1),
                                  settingsDraft.atlas_grid!.tile_size[1],
                                ],
                              },
                            })
                          }
                        />
                        <input
                          type="number"
                          className="num-input"
                          value={settingsDraft.atlas_grid.tile_size[1]}
                          title="Tile Height"
                          onChange={(e) =>
                            setSettingsDraft({
                              ...settingsDraft,
                              atlas_grid: {
                                ...settingsDraft.atlas_grid!,
                                tile_size: [
                                  settingsDraft.atlas_grid!.tile_size[0],
                                  Math.max(1, Number(e.target.value) || 1),
                                ],
                              },
                            })
                          }
                        />
                        <input
                          type="number"
                          className="num-input"
                          value={settingsDraft.atlas_grid.columns}
                          title="Columns"
                          onChange={(e) =>
                            setSettingsDraft({
                              ...settingsDraft,
                              atlas_grid: {
                                ...settingsDraft.atlas_grid!,
                                columns: Math.max(1, Number(e.target.value) || 1),
                              },
                            })
                          }
                        />
                        <input
                          type="number"
                          className="num-input"
                          value={settingsDraft.atlas_grid.rows}
                          title="Rows"
                          onChange={(e) =>
                            setSettingsDraft({
                              ...settingsDraft,
                              atlas_grid: {
                                ...settingsDraft.atlas_grid!,
                                rows: Math.max(1, Number(e.target.value) || 1),
                              },
                            })
                          }
                        />
                      </div>
                    )}
                  </div>
                )}

                {settingsDraft.kind === "gltf" && (
                  <div className="cb-settings-grid">
                    <div className="prop-row">
                      <span className="prop-label">Scale</span>
                      <input
                        type="number"
                        step="0.1"
                        className="num-input"
                        value={settingsDraft.scale}
                        onChange={(e) =>
                          setSettingsDraft({
                            ...settingsDraft,
                            scale: Number(e.target.value) || 1.0,
                          })
                        }
                      />
                    </div>
                    <label className="cb-check">
                      <input
                        type="checkbox"
                        checked={settingsDraft.load_meshes}
                        onChange={(e) =>
                          setSettingsDraft({
                            ...settingsDraft,
                            load_meshes: e.target.checked,
                          })
                        }
                      />
                      Meshes
                    </label>
                    <label className="cb-check">
                      <input
                        type="checkbox"
                        checked={settingsDraft.load_materials}
                        onChange={(e) =>
                          setSettingsDraft({
                            ...settingsDraft,
                            load_materials: e.target.checked,
                          })
                        }
                      />
                      Materials
                    </label>
                    <label className="cb-check">
                      <input
                        type="checkbox"
                        checked={settingsDraft.load_lights}
                        onChange={(e) =>
                          setSettingsDraft({
                            ...settingsDraft,
                            load_lights: e.target.checked,
                          })
                        }
                      />
                      Lights
                    </label>
                    <label className="cb-check">
                      <input
                        type="checkbox"
                        checked={settingsDraft.load_animations}
                        onChange={(e) =>
                          setSettingsDraft({
                            ...settingsDraft,
                            load_animations: e.target.checked,
                          })
                        }
                      />
                      Animations
                    </label>
                  </div>
                )}

                {settingsDraft.kind === "tilemap" && (
                  <div className="cb-settings-grid">
                    <div className="prop-row">
                      <span className="prop-label">PPU Scale</span>
                      <input
                        type="number"
                        step="0.1"
                        className="num-input"
                        value={settingsDraft.pixels_per_unit}
                        onChange={(e) =>
                          setSettingsDraft({
                            ...settingsDraft,
                            pixels_per_unit: Number(e.target.value) || 1.0,
                          })
                        }
                      />
                    </div>
                  </div>
                )}

                <label className="muted">Tags (comma separated)</label>
                <div className="cb-inline-bar compact">
                  <input
                    type="text"
                    className="text-input"
                    value={tagsDraft}
                    onPointerDown={() => focusEditorWindow()}
                    onFocus={() => focusEditorWindow()}
                    onChange={(e) => setTagsDraft(e.target.value)}
                  />
                  <button
                    type="button"
                    className="primary-btn"
                    disabled={busyAction}
                    onClick={() => void handleSaveSettings()}
                  >
                    Apply
                  </button>
                </div>
              </div>
            )}
          </div>
        )}
      </div>

      <ContextMenu
        open={cbMenu !== null}
        x={cbMenu?.x ?? 0}
        y={cbMenu?.y ?? 0}
        width={265}
        title={cbMenu?.asset ? cbMenu.asset.name : "Content Browser"}
        searchable
        searchPlaceholder="Search assets & actions..."
        autoFocusSearch={cbMenu?.autoFocusSearch ?? false}
        sections={contextMenuSections}
        onClose={closeContextMenu}
        renderIcon={renderCbMenuIcon}
      />
    </div>
  );
});
