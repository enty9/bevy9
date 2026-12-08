import {
  memo,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type FormEvent,
} from "react";
import {
  FilePlus2,
  FolderOpen,
  LayoutGrid,
  Package,
  Pause,
  Play,
  Redo2,
  RotateCw,
  Save,
  SaveAll,
  Settings,
  Square,
  StepForward,
  Undo2,
} from "lucide-react";
import { isRunningInTauri, type EngineHostStatus, type ProjectSummary } from "../lib/tauriBridge";
import { metricsStore } from "../lib/metricsStore";
import type { IpcConnectionState } from "../protocol/ipcClient";
import type { BrpClient } from "../protocol/brpClient";
import { GameplayControls } from "./GameplayControls";
import type {
  HistoryStatePayload,
  PieStatePayload,
  ViewportCameraMode,
  WorldMode,
} from "../protocol/types";

function ToolbarMetricsPill() {
  const metrics = useSyncExternalStore(
    metricsStore.subscribe,
    metricsStore.getSnapshot,
  );
  return (
    <span className="metric-pill" title="Viewport FPS / Scene entities">
      {metrics.fps > 0 ? `${metrics.fps.toFixed(0)} FPS` : "-- FPS"} ·{" "}
      {metrics.scene_entity_count}
    </span>
  );
}

interface ToolbarProps {
  brpClient: BrpClient | null;
  projectKey: string;
  projectDisplayName: string;
  projectWorldMode: WorldMode | null;
  isHybridProject: boolean;
  physicsDebug: boolean;
  activeProject: ProjectSummary | null;
  hostStatus: EngineHostStatus;
  ipcState: IpcConnectionState;
  sceneName: string;
  sceneDirty: boolean;
  cameraMode: ViewportCameraMode;
  historyState: HistoryStatePayload;
  pieState: PieStatePayload;
  pieBusy: boolean;
  busy: boolean;
  onBrowseProject: () => void;
  onProjectSettings: () => void;
  onBuildExport: () => void;
  onNewScene: (name: string, worldMode: WorldMode) => void;
  onOpenScene: (explicitPath?: string) => void;
  onSaveScene: () => void;
  onSaveSceneAs: () => void;
  onUndo: () => void;
  onRedo: () => void;
  onPiePlay: () => void;
  onPiePause: () => void;
  onPieStep: () => void;
  onPieStop: () => void;
  onSetCameraMode: (mode: ViewportCameraMode) => void;
  onTogglePhysicsDebug: (enabled: boolean) => Promise<void>;
  onOpenAudioGraphEditor?: () => void;
  onStartHost: () => void;
  onRestartHost: () => void;
  onResetLayout: () => void;
}

export const Toolbar = memo(function Toolbar({
  brpClient,
  projectKey,
  projectDisplayName,
  projectWorldMode,
  isHybridProject,
  physicsDebug,
  activeProject,
  hostStatus,
  ipcState,
  sceneName,
  sceneDirty,
  cameraMode,
  historyState,
  pieState,
  pieBusy,
  busy,
  onBrowseProject,
  onProjectSettings,
  onBuildExport,
  onNewScene,
  onOpenScene,
  onSaveScene,
  onSaveSceneAs,
  onUndo,
  onRedo,
  onPiePlay,
  onPiePause,
  onPieStep,
  onPieStop,
  onSetCameraMode,
  onTogglePhysicsDebug,
  onOpenAudioGraphEditor,
  onStartHost,
  onRestartHost,
  onResetLayout,
}: ToolbarProps) {
  const [newPopoverOpen, setNewPopoverOpen] = useState(false);
  const [newSceneName, setNewSceneName] = useState("Untitled Scene");
  const [newWorldMode, setNewWorldMode] = useState<WorldMode>("3d");
  const newMenuRef = useRef<HTMLDivElement>(null);

  const pieActive = pieState.state !== "editing";
  const isPlaying = pieState.state === "playing";
  const isPaused = pieState.state === "paused";

  useEffect(() => {
    if (pieActive) {
      setNewPopoverOpen(false);
    }
  }, [pieActive]);

  useEffect(() => {
    if (!newPopoverOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (
        event.target instanceof Node &&
        !newMenuRef.current?.contains(event.target)
      ) {
        setNewPopoverOpen(false);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setNewPopoverOpen(false);
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [newPopoverOpen]);

  const hostRunning = hostStatus.state === "running" || ipcState === "connected";
  const connectionLabel =
    ipcState === "connected"
      ? "Connected"
      : hostStatus.state === "starting" || ipcState === "connecting"
        ? "Connecting"
        : hostStatus.state === "crashed"
          ? "Crashed"
          : "Stopped";

  const connectionClass =
    ipcState === "connected"
      ? "running"
      : hostStatus.state === "crashed"
        ? "crashed"
        : hostStatus.state === "starting" || ipcState === "connecting"
          ? "starting"
          : "stopped";

  function handleCreateSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmed = newSceneName.trim() || "Untitled Scene";
    setNewPopoverOpen(false);
    const effectiveMode: WorldMode = isHybridProject
      ? newWorldMode
      : (projectWorldMode ?? (cameraMode === "2d" ? "2d" : "3d"));
    onNewScene(trimmed, effectiveMode);
  }

  return (
    <header className="toolbar">
      <div className="toolbar-section">
        <div className="brand">
          <span className="brand-dot" />
          <span>Bevy9</span>
        </div>

        <span
          className="toolbar-project-name"
          title={
            activeProject
              ? `${activeProject.name} (${activeProject.root_dir})`
              : projectDisplayName
          }
        >
          {projectDisplayName}
        </span>

        <button
          type="button"
          disabled={busy || pieActive || !isRunningInTauri()}
          title="Open Project Hub"
          onClick={onBrowseProject}
        >
          <FolderOpen size={14} />
          Project
        </button>
        <button type="button" title="Project Settings" aria-label="Project Settings"
          disabled={!activeProject || busy || pieActive || pieBusy || !isRunningInTauri()} onClick={onProjectSettings}>
          <Settings size={14} />
        </button>
        <button type="button" title="Build & Export" aria-label="Build & Export"
          disabled={!activeProject || busy || pieActive || pieBusy || !isRunningInTauri()} onClick={onBuildExport}>
          <Package size={14} />
        </button>

        <div className="toolbar-divider" />

        <div className="popover-anchor" ref={newMenuRef}>
          <button
            type="button"
            disabled={busy || !hostRunning || pieActive}
            title={
              pieActive
                ? "New scene is disabled during Play-In-Editor (stop PIE first)"
                : "Create new scene"
            }
            onClick={() => {
              setNewWorldMode(
                isHybridProject
                  ? cameraMode === "2d"
                    ? "2d"
                    : "3d"
                  : (projectWorldMode ?? (cameraMode === "2d" ? "2d" : "3d")),
              );
              setNewPopoverOpen((open) => !open);
            }}
          >
            <FilePlus2 size={14} />
            New
          </button>

          {newPopoverOpen && (
            <form className="popover-card" onSubmit={handleCreateSubmit}>
              <div className="popover-title">New Scene</div>
              <input
                type="text"
                className="text-input"
                value={newSceneName}
                onChange={(e) => setNewSceneName(e.target.value)}
                placeholder="Scene name"
                autoFocus
              />
              {isHybridProject && (
                <div className="segmented">
                  {(["3d", "2d", "hybrid"] as const).map((mode) => (
                    <button
                      key={mode}
                      type="button"
                      className={`seg-btn ${newWorldMode === mode ? "active" : ""}`}
                      onClick={() => setNewWorldMode(mode)}
                    >
                      {mode.toUpperCase()}
                    </button>
                  ))}
                </div>
              )}
              <div className="popover-actions">
                <button
                  type="button"
                  onClick={() => setNewPopoverOpen(false)}
                >
                  Cancel
                </button>
                <button type="submit" className="primary">
                  Create
                </button>
              </div>
            </form>
          )}
        </div>

        <button
          type="button"
          disabled={busy || !hostRunning || pieActive}
          title={
            pieActive
              ? "Open scene is disabled during Play-In-Editor (stop PIE first)"
              : "Open .level.ron scene file"
          }
          onClick={() => onOpenScene()}
        >
          <FolderOpen size={14} />
          Open
        </button>

        <button
          type="button"
          className="primary"
          disabled={busy || !hostRunning || pieActive}
          title={
            pieActive
              ? "Save scene is disabled during Play-In-Editor (stop PIE first)"
              : "Save active scene (Ctrl+S)"
          }
          onClick={onSaveScene}
        >
          <Save size={14} />
          Save
        </button>

        <button
          type="button"
          disabled={busy || !hostRunning || pieActive}
          title={
            pieActive
              ? "Save As is disabled during Play-In-Editor (stop PIE first)"
              : "Save active scene to a new .level.ron file"
          }
          aria-label="Save As"
          onClick={onSaveSceneAs}
        >
          <SaveAll size={14} />
        </button>

        <div className="toolbar-divider" />

        <button
          type="button"
          disabled={busy || !hostRunning || pieActive || !historyState.can_undo}
          title={
            pieActive
              ? "Undo is disabled during Play-In-Editor (stop PIE first)"
              : historyState.undo_label
                ? `Undo: ${historyState.undo_label} (Ctrl+Z)`
                : "Undo (Ctrl+Z)"
          }
          aria-label="Undo"
          onClick={onUndo}
        >
          <Undo2 size={14} />
        </button>

        <button
          type="button"
          disabled={busy || !hostRunning || pieActive || !historyState.can_redo}
          title={
            pieActive
              ? "Redo is disabled during Play-In-Editor (stop PIE first)"
              : historyState.redo_label
                ? `Redo: ${historyState.redo_label} (Ctrl+Y)`
                : "Redo (Ctrl+Shift+Z / Ctrl+Y)"
          }
          aria-label="Redo"
          onClick={onRedo}
        >
          <Redo2 size={14} />
        </button>
      </div>

      <div
        className={`toolbar-section pie-transport ${isPlaying ? "playing" : isPaused ? "paused" : ""}`}
        role="group"
        aria-label="Play-In-Editor controls"
      >
        <button
          type="button"
          className={`pie-btn pie-play ${isPlaying ? "active" : ""}`}
          disabled={!hostRunning || busy || pieBusy || isPlaying}
          title={
            isPaused
              ? "Resume Play-In-Editor (F5)"
              : isPlaying
                ? "Play-In-Editor is running"
                : "Play scene in editor (F5)"
          }
          onClick={onPiePlay}
        >
          <Play size={13} />
          {isPaused ? "Resume" : "Play"}
        </button>
        <button
          type="button"
          className={`pie-btn pie-pause ${isPaused ? "active" : ""}`}
          disabled={!hostRunning || busy || pieBusy || !isPlaying}
          title="Pause Play-In-Editor (F6)"
          aria-label="Pause"
          onClick={onPiePause}
        >
          <Pause size={13} />
        </button>
        <button
          type="button"
          className="pie-btn pie-step"
          disabled={!hostRunning || busy || pieBusy}
          title="Step one fixed simulation tick (F10)"
          aria-label="Step"
          onClick={onPieStep}
        >
          <StepForward size={13} />
        </button>
        <button
          type="button"
          className={`pie-btn pie-stop ${pieActive ? "armed" : ""}`}
          disabled={!hostRunning || busy || pieBusy || !pieActive}
          title="Stop Play-In-Editor and restore scene (Esc / Shift+F5)"
          aria-label="Stop"
          onClick={onPieStop}
        >
          <Square size={12} />
        </button>
      </div>

      <div className="toolbar-section toolbar-right">
        <span className="scene-label" title={sceneName}>
          {sceneName}
          {sceneDirty ? " *" : ""}
        </span>

        {isHybridProject && (
          <div
            className="segmented"
            title={
              pieActive
                ? "Camera mode toggle is disabled during Play-In-Editor"
                : "Editor viewport camera mode"
            }
          >
            <button
              type="button"
              className={`seg-btn ${cameraMode === "3d" ? "active" : ""}`}
              disabled={!hostRunning || pieActive}
              onClick={() => onSetCameraMode("3d")}
            >
              3D
            </button>
            <button
              type="button"
              className={`seg-btn ${cameraMode === "2d" ? "active" : ""}`}
              disabled={!hostRunning || pieActive}
              onClick={() => onSetCameraMode("2d")}
            >
              2D
            </button>
          </div>
        )}

        <div className="toolbar-divider" />

        {hostRunning && brpClient && (
          <GameplayControls
            key={projectKey}
            client={brpClient}
            physicsDebug={physicsDebug}
            onTogglePhysicsDebug={onTogglePhysicsDebug}
            onOpenAudioGraphEditor={onOpenAudioGraphEditor}
          />
        )}
        <span className={`badge ${connectionClass}`} title={`Engine Host: ${connectionLabel}`}>
          {connectionLabel}
        </span>
        <ToolbarMetricsPill />

        {hostStatus.state === "stopped" || hostStatus.state === "crashed" ? (
          <button
            type="button"
            className="primary"
            disabled={busy || !activeProject}
            onClick={onStartHost}
          >
            <Play size={13} />
            Start
          </button>
        ) : (
          <button
            type="button"
            disabled={busy}
            title="Restart Engine Host"
            aria-label="Restart Engine Host"
            onClick={onRestartHost}
          >
            <RotateCw size={13} />
          </button>
        )}

        <button
          type="button"
          title="Reset docking panels to default sizes"
          aria-label="Reset Layout"
          onClick={onResetLayout}
        >
          <LayoutGrid size={13} />
        </button>
      </div>
    </header>
  );
});
