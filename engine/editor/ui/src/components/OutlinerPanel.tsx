import {
  memo,
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
  type DragEvent as ReactDragEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type Ref,
} from "react";
import {
  AudioWaveform,
  Box,
  ChevronDown,
  ChevronRight,
  Crosshair,
  Eye,
  EyeOff,
  FileCode2,
  FolderOpen,
  Grid2x2,
  Package,
  Pencil,
  Plus,
  Search,
  Sparkles,
  Trash2,
} from "lucide-react";
import type {
  EntityPresetKind,
  PrefabFileEntry,
  SceneTreeNode,
} from "../protocol/types";
import type { ContextMenuSection, ViewportRect } from "../lib/contextMenu";
import type { CreatableObjectKind } from "../lib/objectNaming";
import { focusEditorWindow } from "../lib/tauriBridge";
import { ContextMenu } from "./ContextMenu";

export interface OutlinerPanelHandle {
  moveSelection: (delta: 1 | -1) => void;
  selectFirst: () => void;
  selectLast: () => void;
  expandOrCollapseSelected: (expand: boolean) => void;
  startRenameSelected: () => void;
  toggleVisibilitySelected: () => void;
  deleteSelected: () => void;
  openAddMenu: () => void;
  focusSearch: () => void;
}

interface OutlinerPanelProps {
  ref?: Ref<OutlinerPanelHandle>;
  roots: SceneTreeNode[];
  selectedGuids: string[];
  prefabs: PrefabFileEntry[];
  connected: boolean;
  pieActive?: boolean;
  vimPanelFocused?: boolean;
  onFocusPanel?: () => void;
  onSelect: (guids: string[]) => void;
  onToggleVisibility: (node: SceneTreeNode) => void;
  onSpawnPreset: (preset: EntityPresetKind, parentGuid: string | null) => void;
  onSpawnPrefab: (path: string, parentGuid: string | null) => void;
  onBrowseSpawnPrefab: (parentGuid: string | null) => void;
  onRequestCreateObject?: (kind: CreatableObjectKind) => void;
  onRequestCreateTilemap?: () => void;
  onFocusEntity?: (guid: string) => void;
  onRename: (node: SceneTreeNode, newName: string) => void;
  onDelete: (node: SceneTreeNode) => void;
  onReparent: (guid: string, parentGuid: string | null) => void;
  onCollapse: () => void;
  onMenuOpenChange?: (open: boolean) => void;
}

interface PresetGroup {
  label: string;
  items: Array<{ kind: EntityPresetKind; label: string }>;
}

const PRESET_GROUPS: PresetGroup[] = [
  {
    label: "General",
    items: [{ kind: "empty", label: "Empty Entity" }],
  },
  {
    label: "3D",
    items: [
      { kind: "directional_light", label: "Directional Light" },
      { kind: "point_light", label: "Point Light" },
      { kind: "camera3d", label: "Camera 3D" },
      { kind: "vfx_emitter", label: "VFX Emitter" },
    ],
  },
  {
    label: "2D",
    items: [
      { kind: "sprite2d", label: "Sprite 2D" },
      { kind: "quad2d", label: "Quad 2D" },
      { kind: "circle2d", label: "Circle 2D" },
      { kind: "camera2d", label: "Camera 2D" },
      { kind: "point_light2d", label: "Point Light 2D" },
      { kind: "spot_light2d", label: "Spot Light 2D" },
      { kind: "directional_light2d", label: "Directional Light 2D" },
      { kind: "shadow_caster2d", label: "Shadow Caster 2D" },
    ],
  },
];

function findNode(roots: SceneTreeNode[], guid: string): SceneTreeNode | null {
  for (const node of roots) {
    if (node.guid === guid) {
      return node;
    }
    const found = findNode(node.children, guid);
    if (found) {
      return found;
    }
  }
  return null;
}

function subtreeContainsGuid(node: SceneTreeNode, guid: string): boolean {
  if (node.guid === guid) {
    return true;
  }
  return node.children.some((child) => subtreeContainsGuid(child, guid));
}

function isDescendant(
  roots: SceneTreeNode[],
  ancestorGuid: string,
  candidateGuid: string,
): boolean {
  const ancestor = findNode(roots, ancestorGuid);
  if (!ancestor) {
    return false;
  }
  return ancestor.children.some((child) => subtreeContainsGuid(child, candidateGuid));
}

function filterTree(nodes: SceneTreeNode[], query: string): SceneTreeNode[] {
  if (!query) {
    return nodes;
  }
  const needle = query.toLowerCase();
  const out: SceneTreeNode[] = [];
  for (const node of nodes) {
    const filteredChildren = filterTree(node.children, query);
    if (
      node.name.toLowerCase().includes(needle) ||
      filteredChildren.length > 0
    ) {
      out.push({
        ...node,
        children: filteredChildren,
      });
    }
  }
  return out;
}

function flattenVisibleTree(
  nodes: SceneTreeNode[],
  collapsedGuids: Set<string>,
  expandAll: boolean,
): SceneTreeNode[] {
  const out: SceneTreeNode[] = [];
  const visit = (list: SceneTreeNode[]) => {
    for (const node of list) {
      out.push(node);
      if (node.children.length > 0 && (expandAll || !collapsedGuids.has(node.guid))) {
        visit(node.children);
      }
    }
  };
  visit(nodes);
  return out;
}

function renderMenuIcon(icon?: string) {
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
    case "prefab":
      return <Package size={12} />;
    case "browse":
      return <FolderOpen size={12} />;
    case "rename":
      return <Pencil size={12} />;
    case "vis_on":
      return <Eye size={12} />;
    case "vis_off":
      return <EyeOff size={12} />;
    case "focus":
      return <Crosshair size={12} />;
    case "delete":
      return <Trash2 size={12} />;
    case "plus":
      return <Plus size={12} />;
    default:
      return null;
  }
}

interface OutlinerMenuState {
  mode: "add_button" | "context_empty" | "context_node";
  x: number;
  y: number;
  anchorRect?: ViewportRect;
  targetNode?: SceneTreeNode;
  autoFocusSearch?: boolean;
}

export const OutlinerPanel = memo(function OutlinerPanel({
  ref,
  roots,
  selectedGuids,
  prefabs,
  connected,
  pieActive = false,
  vimPanelFocused = false,
  onFocusPanel,
  onSelect,
  onToggleVisibility,
  onSpawnPreset,
  onSpawnPrefab,
  onBrowseSpawnPrefab,
  onRequestCreateObject,
  onRequestCreateTilemap,
  onFocusEntity,
  onRename,
  onDelete,
  onReparent,
  onCollapse,
  onMenuOpenChange,
}: OutlinerPanelProps) {
  const addButtonRef = useRef<HTMLButtonElement | null>(null);
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const treeRef = useRef<HTMLDivElement | null>(null);
  const [search, setSearch] = useState("");
  const [collapsedGuids, setCollapsedGuids] = useState<Set<string>>(
    () => new Set(),
  );
  const [menuState, setMenuState] = useState<OutlinerMenuState | null>(null);
  const [spawnUnderSelected, setSpawnUnderSelected] = useState(true);
  const [editingGuid, setEditingGuid] = useState<string | null>(null);
  const [editingDraft, setEditingDraft] = useState("");
  const [draggedNode, setDraggedNode] = useState<{
    guid: string;
    entityBits: number;
    hasParent: boolean;
  } | null>(null);
  const [dragOverGuid, setDragOverGuid] = useState<string | "ROOT" | null>(null);

  const selectedSet = useMemo(() => new Set(selectedGuids), [selectedGuids]);
  const normalizedSearch = search.trim();
  const visibleRoots = useMemo(
    () => filterTree(roots, normalizedSearch),
    [roots, normalizedSearch],
  );
  const flatVisible = useMemo(
    () => flattenVisibleTree(visibleRoots, collapsedGuids, normalizedSearch.length > 0),
    [visibleRoots, collapsedGuids, normalizedSearch],
  );

  useEffect(() => {
    if (selectedGuids.length === 0) return;
    const selectedEl = treeRef.current?.querySelector<HTMLElement>(".outliner-row.selected");
    selectedEl?.scrollIntoView({ block: "nearest" });
  }, [selectedGuids]);

  const setMenuOpen = useCallback(
    (next: OutlinerMenuState | null) => {
      setMenuState(next);
      onMenuOpenChange?.(next !== null);
    },
    [onMenuOpenChange],
  );

  const closeMenu = useCallback(() => {
    setMenuOpen(null);
  }, [setMenuOpen]);

  const openAddMenuAtButton = useCallback(
    (autoFocusSearch = false) => {
      if (!connected) return;
      const rect = addButtonRef.current?.getBoundingClientRect();
      const anchorRect: ViewportRect | undefined = rect
        ? {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
            width: rect.width,
            height: rect.height,
          }
        : undefined;
      setMenuOpen({
        mode: "add_button",
        x: rect ? rect.left : 24,
        y: rect ? rect.bottom + 4 : 80,
        anchorRect,
        autoFocusSearch,
      });
    },
    [connected, setMenuOpen],
  );

  function toggleExpand(guid: string) {
    setCollapsedGuids((prev) => {
      const next = new Set(prev);
      if (next.has(guid)) {
        next.delete(guid);
      } else {
        next.add(guid);
      }
      return next;
    });
  }

  const startRename = useCallback((node: SceneTreeNode) => {
    focusEditorWindow();
    setEditingGuid(node.guid);
    setEditingDraft(node.name);
  }, []);

  function commitRename(node: SceneTreeNode) {
    const trimmed = editingDraft.trim();
    setEditingGuid(null);
    if (trimmed.length > 0 && trimmed !== node.name) {
      onRename(node, trimmed);
    }
  }

  function cancelRename() {
    setEditingGuid(null);
  }

  useImperativeHandle(
    ref,
    () => ({
      moveSelection(delta) {
        if (flatVisible.length === 0) return;
        const currentIdx = selectedGuids.length
          ? flatVisible.findIndex((n) => n.guid === selectedGuids[0])
          : -1;
        const nextIdx =
          currentIdx < 0
            ? delta > 0
              ? 0
              : flatVisible.length - 1
            : Math.max(0, Math.min(flatVisible.length - 1, currentIdx + delta));
        onSelect([flatVisible[nextIdx].guid]);
      },
      selectFirst() {
        if (flatVisible.length > 0) {
          onSelect([flatVisible[0].guid]);
        }
      },
      selectLast() {
        if (flatVisible.length > 0) {
          onSelect([flatVisible[flatVisible.length - 1].guid]);
        }
      },
      expandOrCollapseSelected(expand) {
        const current = selectedGuids.length
          ? findNode(roots, selectedGuids[0])
          : null;
        if (!current) return;
        if (expand) {
          if (current.children.length > 0 && collapsedGuids.has(current.guid)) {
            setCollapsedGuids((prev) => {
              const next = new Set(prev);
              next.delete(current.guid);
              return next;
            });
          } else if (current.children.length > 0) {
            onSelect([current.children[0].guid]);
          }
        } else {
          if (current.children.length > 0 && !collapsedGuids.has(current.guid)) {
            setCollapsedGuids((prev) => {
              const next = new Set(prev);
              next.add(current.guid);
              return next;
            });
          } else if (current.parent_guid) {
            onSelect([current.parent_guid]);
          }
        }
      },
      startRenameSelected() {
        if (!connected || selectedGuids.length === 0) return;
        const node = findNode(roots, selectedGuids[0]);
        if (node) startRename(node);
      },
      toggleVisibilitySelected() {
        if (!connected || selectedGuids.length === 0) return;
        const node = findNode(roots, selectedGuids[0]);
        if (node) onToggleVisibility(node);
      },
      deleteSelected() {
        if (!connected || pieActive || selectedGuids.length === 0) return;
        const node = findNode(roots, selectedGuids[0]);
        if (node) onDelete(node);
      },
      openAddMenu() {
        openAddMenuAtButton(true);
      },
      focusSearch() {
        focusEditorWindow();
        searchInputRef.current?.focus({ preventScroll: true });
        searchInputRef.current?.select();
      },
    }),
    [
      flatVisible,
      selectedGuids,
      roots,
      collapsedGuids,
      connected,
      pieActive,
      onSelect,
      startRename,
      onToggleVisibility,
      onDelete,
      openAddMenuAtButton,
    ],
  );

  function handleContainerKeyDown(event: ReactKeyboardEvent<HTMLDivElement>) {
    if (editingGuid !== null || pieActive) {
      return;
    }
    if (event.key === "Delete" && selectedGuids.length > 0 && connected) {
      const target = findNode(roots, selectedGuids[0]);
      if (target) {
        event.preventDefault();
        onDelete(target);
      }
    }
  }

  function canDropOnNode(target: SceneTreeNode): boolean {
    if (!draggedNode) {
      return false;
    }
    if (draggedNode.guid === target.guid) {
      return false;
    }
    if (target.guid === findNode(roots, draggedNode.guid)?.parent_guid) {
      return false;
    }
    return !isDescendant(roots, draggedNode.guid, target.guid);
  }

  function handleRowDragStart(
    event: ReactDragEvent<HTMLDivElement>,
    node: SceneTreeNode,
  ) {
    event.dataTransfer.effectAllowed = "move";
    event.dataTransfer.setData("text/plain", node.guid);
    setDraggedNode({
      guid: node.guid,
      entityBits: node.entity_bits,
      hasParent: node.parent_guid !== null,
    });
  }

  function handleRowDragEnd() {
    setDraggedNode(null);
    setDragOverGuid(null);
  }

  function handleTreeContextMenu(event: ReactMouseEvent<HTMLDivElement>) {
    event.preventDefault();
    onFocusPanel?.();
    if (!connected) return;
    setMenuOpen({
      mode: "context_empty",
      x: event.clientX,
      y: event.clientY,
      autoFocusSearch: false,
    });
  }

  function handleRowContextMenu(
    event: ReactMouseEvent<HTMLDivElement>,
    node: SceneTreeNode,
  ) {
    event.preventDefault();
    event.stopPropagation();
    onFocusPanel?.();
    if (!selectedSet.has(node.guid)) {
      onSelect([node.guid]);
    }
    if (!connected) return;
    setMenuOpen({
      mode: "context_node",
      x: event.clientX,
      y: event.clientY,
      targetNode: node,
      autoFocusSearch: false,
    });
  }

  const menuSections = useMemo<ContextMenuSection[]>(() => {
    if (!menuState) {
      return [];
    }
    const sections: ContextMenuSection[] = [];
    const targetNode = menuState.targetNode ?? null;
    const parentGuidForSpawn =
      menuState.mode === "context_node" && targetNode
        ? targetNode.guid
        : spawnUnderSelected && selectedGuids.length > 0
          ? selectedGuids[0]
          : null;

    if (menuState.mode === "context_node" && targetNode) {
      const entityItems = [
        {
          id: "entity:rename",
          label: `Rename "${targetNode.name}"`,
          hint: "r",
          icon: "rename",
          disabled: !connected,
          onSelect: () => startRename(targetNode),
        },
        {
          id: "entity:vis",
          label: targetNode.visible ? "Hide Entity" : "Show Entity",
          hint: "za",
          icon: targetNode.visible ? "vis_off" : "vis_on",
          disabled: !connected,
          onSelect: () => onToggleVisibility(targetNode),
        },
        ...(onFocusEntity
          ? [
              {
                id: "entity:focus",
                label: "Focus Camera on Entity",
                hint: "f",
                icon: "focus",
                disabled: !connected,
                onSelect: () => onFocusEntity(targetNode.guid),
              },
            ]
          : []),
        ...(targetNode.parent_guid
          ? [
              {
                id: "entity:root",
                label: "Move to Scene Root",
                icon: "plus",
                disabled: !connected,
                onSelect: () => onReparent(targetNode.guid, null),
              },
            ]
          : []),
        {
          id: "entity:delete",
          label: "Delete Entity",
          hint: "dd",
          icon: "delete",
          danger: true,
          disabled: !connected || pieActive,
          onSelect: () => onDelete(targetNode),
        },
      ];
      sections.push({
        id: "entity_actions",
        label: `Entity · ${targetNode.name}`,
        items: entityItems,
      });
    }

    const createAssetItems = [];
    if (onRequestCreateObject) {
      createAssetItems.push(
        {
          id: "create:model",
          label: "New 3D Model (Blender .glb)",
          hint: "Space c m",
          keywords: "blender mesh glb 3d",
          icon: "model",
          onSelect: () => onRequestCreateObject("model"),
        },
        {
          id: "create:vfx",
          label: "New VFX Particle Effect",
          hint: "Space c v",
          keywords: "particles vfx.ron gpu",
          icon: "vfx",
          onSelect: () => onRequestCreateObject("vfx"),
        },
        {
          id: "create:audio",
          label: "New Audio DSP Graph",
          hint: "Space c a",
          keywords: "sound music firewheel agraph",
          icon: "audio",
          onSelect: () => onRequestCreateObject("audio_graph"),
        },
        {
          id: "create:script",
          label: "New Visual Script (.rhai)",
          hint: "Space c s",
          keywords: "code blueprint graph rhai",
          icon: "script",
          onSelect: () => onRequestCreateObject("visual_script"),
        },
      );
    }
    if (onRequestCreateTilemap && !pieActive) {
      createAssetItems.push({
        id: "create:tilemap",
        label: "New Tilemap",
        hint: "Space c t",
        keywords: "2d grid tiles",
        icon: "tilemap",
        onSelect: () => onRequestCreateTilemap(),
      });
    }
    if (createAssetItems.length > 0) {
      sections.push({
        id: "create_assets",
        label: "Create Asset",
        items: createAssetItems,
      });
    }

    const prefixLabel =
      menuState.mode === "context_node" && targetNode
        ? `Add Child · `
        : "Spawn Entity · ";
    for (const group of PRESET_GROUPS) {
      sections.push({
        id: `preset_${group.label}`,
        label: `${prefixLabel}${group.label}`,
        items: group.items.map((item) => ({
          id: `preset:${item.kind}`,
          label: item.label,
          keywords: `${group.label} ${item.kind} spawn entity`,
          icon: item.kind === "vfx_emitter" ? "vfx" : "plus",
          disabled: !connected,
          onSelect: () => onSpawnPreset(item.kind, parentGuidForSpawn),
        })),
      });
    }

    sections.push({
      id: "prefabs",
      label: menuState.mode === "context_node" ? "Spawn Child Prefab" : "Prefabs",
      items: [
        ...prefabs.map((prefab) => ({
          id: `prefab:${prefab.relative_path}`,
          label: prefab.name,
          hint: "Prefab",
          keywords: prefab.relative_path,
          icon: "prefab",
          disabled: !connected,
          onSelect: () => onSpawnPrefab(prefab.relative_path, parentGuidForSpawn),
        })),
        {
          id: "prefab:browse",
          label: "Browse .prefab.ron...",
          icon: "browse",
          disabled: !connected,
          onSelect: () => onBrowseSpawnPrefab(parentGuidForSpawn),
        },
      ],
    });

    return sections;
  }, [
    menuState,
    spawnUnderSelected,
    selectedGuids,
    connected,
    pieActive,
    prefabs,
    startRename,
    onToggleVisibility,
    onFocusEntity,
    onReparent,
    onDelete,
    onRequestCreateObject,
    onRequestCreateTilemap,
    onSpawnPreset,
    onSpawnPrefab,
    onBrowseSpawnPrefab,
  ]);

  function renderNode(node: SceneTreeNode, depth: number) {
    const hasChildren = node.children.length > 0;
    const isExpanded =
      normalizedSearch.length > 0 || !collapsedGuids.has(node.guid);
    const isSelected = selectedSet.has(node.guid);
    const isEditing = editingGuid === node.guid;
    const isDragTarget = dragOverGuid === node.guid;

    return (
      <div key={node.guid}>
        <div
          className={`outliner-row ${isSelected ? "selected" : ""} ${
            isDragTarget ? "drag-over" : ""
          } ${node.is_prefab_member ? "outliner-prefab" : ""} ${!node.visible ? "dimmed" : ""}`}
          style={{ paddingLeft: 6 + depth * 14 }}
          draggable={!isEditing && connected}
          onDragStart={(e) => handleRowDragStart(e, node)}
          onDragEnd={handleRowDragEnd}
          onDragOver={(e) => {
            if (canDropOnNode(node)) {
              e.preventDefault();
              e.dataTransfer.dropEffect = "move";
              if (dragOverGuid !== node.guid) {
                setDragOverGuid(node.guid);
              }
            }
          }}
          onDragLeave={() => {
            if (dragOverGuid === node.guid) {
              setDragOverGuid(null);
            }
          }}
          onDrop={(e) => {
            e.preventDefault();
            if (draggedNode && canDropOnNode(node)) {
              onReparent(draggedNode.guid, node.guid);
            }
            setDraggedNode(null);
            setDragOverGuid(null);
          }}
          onClick={(e) => {
            onFocusPanel?.();
            if (isEditing) {
              return;
            }
            if (e.ctrlKey || e.metaKey) {
              if (isSelected) {
                onSelect(selectedGuids.filter((g) => g !== node.guid));
              } else {
                onSelect([...selectedGuids, node.guid]);
              }
            } else {
              onSelect([node.guid]);
            }
          }}
          onContextMenu={(e) => handleRowContextMenu(e, node)}
          onDoubleClick={() => {
            if (connected) {
              startRename(node);
            }
          }}
        >
          <button
            type="button"
            className="outliner-chevron"
            disabled={!hasChildren}
            tabIndex={-1}
            onClick={(e) => {
              e.stopPropagation();
              if (hasChildren) {
                toggleExpand(node.guid);
              }
            }}
          >
            {hasChildren ? (
              isExpanded ? (
                <ChevronDown size={12} />
              ) : (
                <ChevronRight size={12} />
              )
            ) : (
              <span style={{ width: 12, display: "inline-block" }} />
            )}
          </button>

          {isEditing ? (
            <input
              type="text"
              className="text-input outliner-rename-input"
              value={editingDraft}
              autoFocus
              onClick={(e) => e.stopPropagation()}
              onPointerDown={() => focusEditorWindow()}
              onFocus={(e) => {
                focusEditorWindow();
                e.target.select();
              }}
              onChange={(e) => setEditingDraft(e.target.value)}
              onBlur={() => commitRename(node)}
              onKeyDown={(e) => {
                e.stopPropagation();
                if (e.key === "Enter") {
                  commitRename(node);
                } else if (e.key === "Escape") {
                  cancelRename();
                }
              }}
            />
          ) : (
            <span
              className="outliner-name"
              title={
                node.prefab_path
                  ? `${node.name} · Prefab: ${node.prefab_path}`
                  : node.name
              }
            >
              {node.prefab_path && (
                <Package
                  size={12}
                  style={{ marginRight: 5, verticalAlign: "-1px", flexShrink: 0 }}
                />
              )}
              {node.name}
            </span>
          )}

          <div className="outliner-row-actions">
            <button
              type="button"
              className="ghost-btn icon-mini"
              title="Rename entity"
              disabled={!connected}
              onClick={(e) => {
                e.stopPropagation();
                startRename(node);
              }}
            >
              <Pencil size={11} />
            </button>
            <button
              type="button"
              className="ghost-btn icon-mini"
              title={node.visible ? "Hide entity" : "Show entity"}
              disabled={!connected}
              onClick={(e) => {
                e.stopPropagation();
                onToggleVisibility(node);
              }}
            >
              {node.visible ? <Eye size={12} /> : <EyeOff size={12} />}
            </button>
            <button
              type="button"
              className="ghost-btn icon-mini"
              title="Delete entity"
              disabled={!connected}
              onClick={(e) => {
                e.stopPropagation();
                onDelete(node);
              }}
            >
              <Trash2 size={11} />
            </button>
          </div>
        </div>

        {hasChildren &&
          isExpanded &&
          node.children.map((child) => renderNode(child, depth + 1))}
      </div>
    );
  }

  return (
    <div
      className={`panel ${vimPanelFocused ? "vim-panel-focused" : ""}`}
      tabIndex={-1}
      onPointerDown={() => onFocusPanel?.()}
      onKeyDown={handleContainerKeyDown}
    >
      <div className="panel-header">
        <span>World Outliner</span>
        <div className="panel-actions">
          <button
            ref={addButtonRef}
            type="button"
            className={`ghost-btn ${menuState?.mode === "add_button" ? "active-toggle" : ""}`}
            disabled={!connected}
            title="Add Entity or Create Asset (or Right-Click in Outliner)"
            onClick={() => {
              if (menuState?.mode === "add_button") {
                closeMenu();
              } else {
                openAddMenuAtButton(false);
              }
            }}
          >
            <Plus size={13} />
            Add
          </button>

          <button
            type="button"
            className="ghost-btn"
            title="Collapse World Outliner"
            onClick={onCollapse}
          >
            ×
          </button>
        </div>
      </div>

      <div className="outliner-search-wrap">
        <Search size={13} className="muted" />
        <input
          ref={searchInputRef}
          type="text"
          className="outliner-search-input"
          value={search}
          placeholder="Search entities... (/)"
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
              if (
                flatVisible.length > 0 &&
                !flatVisible.some((node) => selectedSet.has(node.guid))
              ) {
                onSelect([flatVisible[0].guid]);
              }
              e.currentTarget.blur();
            } else if (e.key === "Escape") {
              e.stopPropagation();
              setSearch("");
              e.currentTarget.blur();
            }
          }}
        />
        {search && (
          <button
            type="button"
            className="ghost-btn"
            onClick={() => setSearch("")}
          >
            ×
          </button>
        )}
      </div>

      {draggedNode?.hasParent && (
        <div
          className={`outliner-root-drop ${
            dragOverGuid === "ROOT" ? "drag-over" : ""
          }`}
          onDragOver={(e) => {
            e.preventDefault();
            e.dataTransfer.dropEffect = "move";
            if (dragOverGuid !== "ROOT") {
              setDragOverGuid("ROOT");
            }
          }}
          onDragLeave={() => {
            if (dragOverGuid === "ROOT") {
              setDragOverGuid(null);
            }
          }}
          onDrop={(e) => {
            e.preventDefault();
            if (draggedNode) {
              onReparent(draggedNode.guid, null);
            }
            setDraggedNode(null);
            setDragOverGuid(null);
          }}
        >
          Drop here to Move to Scene Root
        </div>
      )}

      <div
        ref={treeRef}
        className="panel-body outliner-tree"
        onContextMenu={handleTreeContextMenu}
      >
        {visibleRoots.length === 0 ? (
          <div className="muted" style={{ padding: 6 }}>
            {roots.length === 0
              ? "Scene is empty. Click + Add or right-click to spawn an entity or create an asset."
              : "No entities match the search filter."}
          </div>
        ) : (
          visibleRoots.map((root) => renderNode(root, 0))
        )}
      </div>

      <ContextMenu
        open={menuState !== null}
        x={menuState?.x ?? 0}
        y={menuState?.y ?? 0}
        anchorRect={menuState?.anchorRect}
        triggerRef={menuState?.mode === "add_button" ? addButtonRef : undefined}
        alignRight={false}
        width={260}
        title={
          menuState?.mode === "context_node" && menuState.targetNode
            ? menuState.targetNode.name
            : "World Outliner"
        }
        searchable
        searchPlaceholder="Filter entities & assets..."
        autoFocusSearch={menuState?.autoFocusSearch ?? false}
        headerExtra={
          menuState?.mode !== "context_node" ? (
            <label className="checkbox-row">
              <input
                type="checkbox"
                checked={spawnUnderSelected && selectedGuids.length > 0}
                disabled={selectedGuids.length === 0}
                onChange={(e) => setSpawnUnderSelected(e.target.checked)}
              />
              <span>Spawn under selected</span>
            </label>
          ) : undefined
        }
        sections={menuSections}
        onClose={closeMenu}
        renderIcon={renderMenuIcon}
      />
    </div>
  );
});
