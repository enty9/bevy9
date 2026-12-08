import {
  memo,
  useEffect,
  useRef,
  useState,
  type DragEvent as ReactDragEvent,
  type FocusEvent as ReactFocusEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import {
  Box,
  Camera,
  ChevronDown,
  ExternalLink,
  Magnet,
  Maximize2,
  Monitor,
  Move,
  RotateCw,
} from "lucide-react";
import {
  clearDraggedAsset,
  isAssetDragActive,
  readDraggedAssetFromEvent,
} from "../lib/assetDrag";
import type { IpcConnectionState } from "../protocol/ipcClient";
import type { BrpClient } from "../protocol/brpClient";
import type { EngineHostState } from "../lib/tauriBridge";
import { RenderViewportControls } from "./RenderViewportControls";
import type {
  AssetRecord,
  DecodedViewportFrame,
  GizmoMode,
  GizmoSnapConfig,
  GizmoStatePayload,
  InputModifiers,
  PieStatePayload,
  PointerButtonCode,
  ViewportCameraMode,
  ViewportInputEvent,
  ViewportMode,
} from "../protocol/types";

export type FrameSubscriber = (listener: (frame: DecodedViewportFrame) => void) => () => void;

interface ViewportPanelProps {
  sceneName: string;
  projectName?: string;
  hostState?: EngineHostState;
  brpClient: BrpClient | null;
  viewportMode: ViewportMode;
  cameraMode: ViewportCameraMode;
  width: number;
  height: number;
  ipcState: IpcConnectionState;
  gizmoState: GizmoStatePayload;
  pieState: PieStatePayload;
  focusRequestToken?: number;
  physicsDebug?: boolean;
  assets?: AssetRecord[];
  vimFlyMode?: boolean;
  vimPanelFocused?: boolean;
  terrainBrushBanner?: string | null;
  onExitTerrainBrush?: () => void;
  onFocusPanel?: () => void;
  onRightButtonChange?: (down: boolean) => void;
  subscribeFrames: FrameSubscriber;
  onViewportInput: (event: ViewportInputEvent) => void;
  onToggleViewportMode: () => void;
  onTogglePhysicsDebug?: (enabled: boolean) => void;
  onChangeGizmoState: (next: GizmoStatePayload) => void;
  onDropAsset?: (asset: AssetRecord, viewportX: number, viewportY: number) => void;
}

function clampDim(value: number): number {
  return Math.max(64, Math.min(4096, Math.round(value)));
}

function extractModifiers(e: {
  shiftKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  metaKey: boolean;
}): InputModifiers {
  return {
    shift: e.shiftKey,
    ctrl: e.ctrlKey,
    alt: e.altKey,
    meta: e.metaKey,
  };
}

function mapPointerButton(button: number): PointerButtonCode | null {
  switch (button) {
    case 0:
      return "left";
    case 1:
      return "middle";
    case 2:
      return "right";
    default:
      return null;
  }
}

export const ViewportPanel = memo(function ViewportPanel({
  sceneName,
  projectName,
  hostState,
  brpClient,
  viewportMode,
  cameraMode,
  width,
  height,
  ipcState,
  gizmoState,
  pieState,
  focusRequestToken = 0,
  physicsDebug = false,
  assets,
  vimFlyMode = false,
  vimPanelFocused = false,
  terrainBrushBanner = null,
  onExitTerrainBrush,
  onFocusPanel,
  onRightButtonChange,
  subscribeFrames,
  onViewportInput,
  onToggleViewportMode,
  onTogglePhysicsDebug,
  onChangeGizmoState,
  onDropAsset,
}: ViewportPanelProps) {
  const pieActive = pieState.state !== "editing";
  const isPlaying = pieState.state === "playing";
  const isPaused = pieState.state === "paused";
  const containerRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const ctxCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const ctxRef = useRef<CanvasRenderingContext2D | null>(null);
  const frameRafRef = useRef<number | null>(null);
  const snapMenuRef = useRef<HTMLDivElement | null>(null);
  const lastPointerRef = useRef<{ x: number; y: number } | null>(null);
  const pendingMoveRef = useRef<{ x: number; y: number; dx: number; dy: number } | null>(null);
  const moveRafRef = useRef<number | null>(null);
  const pressedKeysRef = useRef<Set<string>>(new Set());
  const rmbDownRef = useRef(false);
  const latestFrameRef = useRef<DecodedViewportFrame | null>(null);
  const dirtyFrameRef = useRef(false);
  const receivedOnceRef = useRef(false);
  const lastResizeSentRef = useRef<{ width: number; height: number } | null>(null);

  const onViewportInputRef = useRef(onViewportInput);
  onViewportInputRef.current = onViewportInput;
  const onRightButtonChangeRef = useRef(onRightButtonChange);
  onRightButtonChangeRef.current = onRightButtonChange;

  function flushPendingPointerMove() {
    if (moveRafRef.current !== null) {
      window.cancelAnimationFrame(moveRafRef.current);
      moveRafRef.current = null;
    }
    const pending = pendingMoveRef.current;
    if (!pending) {
      return;
    }
    pendingMoveRef.current = null;
    if (pending.dx !== 0 || pending.dy !== 0) {
      onViewportInputRef.current({
        kind: "pointer_move",
        x: pending.x,
        y: pending.y,
        delta_x: pending.dx,
        delta_y: pending.dy,
      });
    }
  }

  // Ensure held canvas keys and RMB never stick if released outside the canvas or on window blur.
  useEffect(() => {
    const onWindowKeyUp = (event: KeyboardEvent) => {
      if (!pressedKeysRef.current.has(event.code)) {
        return;
      }
      pressedKeysRef.current.delete(event.code);
      onViewportInputRef.current({
        kind: "key",
        code: event.code,
        pressed: false,
        modifiers: extractModifiers(event),
      });
    };
    const onWindowPointerUp = (event: PointerEvent) => {
      if (!rmbDownRef.current || event.button !== 2 || event.target === canvasRef.current) {
        return;
      }
      rmbDownRef.current = false;
      onRightButtonChangeRef.current?.(false);
      onViewportInputRef.current({
        kind: "pointer_button",
        button: "right",
        pressed: false,
        x: lastPointerRef.current?.x ?? 0,
        y: lastPointerRef.current?.y ?? 0,
        modifiers: extractModifiers(event),
      });
    };
    const onWindowBlur = () => {
      if (moveRafRef.current !== null) {
        window.cancelAnimationFrame(moveRafRef.current);
        moveRafRef.current = null;
      }
      pendingMoveRef.current = null;
      lastPointerRef.current = null;
      const wasRmbDown = rmbDownRef.current;
      if (wasRmbDown) {
        rmbDownRef.current = false;
        onRightButtonChangeRef.current?.(false);
      }
      const hadKeys = pressedKeysRef.current.size > 0;
      if (hadKeys) {
        pressedKeysRef.current.clear();
      }
      if (wasRmbDown || hadKeys) {
        onViewportInputRef.current({ kind: "focus_changed", focused: false });
      }
    };
    window.addEventListener("keyup", onWindowKeyUp);
    window.addEventListener("pointerup", onWindowPointerUp);
    window.addEventListener("blur", onWindowBlur);
    return () => {
      window.removeEventListener("keyup", onWindowKeyUp);
      window.removeEventListener("pointerup", onWindowPointerUp);
      window.removeEventListener("blur", onWindowBlur);
      if (moveRafRef.current !== null) {
        window.cancelAnimationFrame(moveRafRef.current);
        moveRafRef.current = null;
      }
    };
  }, []);

  const [hasFrame, setHasFrame] = useState(false);
  const [snapPopoverOpen, setSnapPopoverOpen] = useState(false);
  const [assetDropActive, setAssetDropActive] = useState(false);
  const [canvasSize, setCanvasSize] = useState<{ width: number; height: number }>({
    width,
    height,
  });

  useEffect(() => {
    if (pieActive) {
      setSnapPopoverOpen(false);
    }
  }, [pieActive]);

  useEffect(() => {
    if (focusRequestToken <= 0 || viewportMode !== "offscreen") {
      return;
    }
    const rafId = window.requestAnimationFrame(() => {
      canvasRef.current?.focus({ preventScroll: true });
    });
    return () => {
      window.cancelAnimationFrame(rafId);
    };
  }, [focusRequestToken, viewportMode]);

  useEffect(() => {
    if (!snapPopoverOpen) {
      return;
    }
    function handleOutsidePointer(event: PointerEvent) {
      if (
        snapMenuRef.current &&
        event.target instanceof Node &&
        !snapMenuRef.current.contains(event.target)
      ) {
        setSnapPopoverOpen(false);
      }
    }
    window.addEventListener("pointerdown", handleOutsidePointer);
    return () => {
      window.removeEventListener("pointerdown", handleOutsidePointer);
    };
  }, [snapPopoverOpen]);

  function setGizmoMode(mode: GizmoMode) {
    onChangeGizmoState({ ...gizmoState, mode });
  }

  function toggleGizmoSpace() {
    onChangeGizmoState({
      ...gizmoState,
      space: gizmoState.space === "world" ? "local" : "world",
    });
  }

  function toggleSnapEnabled() {
    onChangeGizmoState({
      ...gizmoState,
      snap: {
        ...gizmoState.snap,
        enabled: !gizmoState.snap.enabled,
      },
    });
  }

  function updateSnapNumber(
    field: Exclude<keyof GizmoSnapConfig, "enabled">,
    rawValue: string,
  ) {
    const parsed = Number(rawValue);
    if (!Number.isFinite(parsed) || parsed <= 0) {
      return;
    }
    onChangeGizmoState({
      ...gizmoState,
      snap: {
        ...gizmoState.snap,
        [field]: parsed,
      },
    });
  }

  useEffect(() => {
    if (hostState === "starting" || hostState === "stopped" || hostState === "crashed") {
      receivedOnceRef.current = false;
      latestFrameRef.current = null;
      dirtyFrameRef.current = false;
      setHasFrame(false);
    }
  }, [hostState]);

  useEffect(() => {
    if (!receivedOnceRef.current) {
      setCanvasSize((prev) =>
        prev.width === width && prev.height === height ? prev : { width, height },
      );
    }
  }, [width, height]);

  // Subscribe to direct frame callbacks and paint via on-demand requestAnimationFrame.
  useEffect(() => {
    if (viewportMode !== "offscreen") {
      receivedOnceRef.current = false;
      ctxRef.current = null;
      ctxCanvasRef.current = null;
      setHasFrame(false);
      return;
    }

    const paintLatestFrame = () => {
      frameRafRef.current = null;
      if (!dirtyFrameRef.current || !latestFrameRef.current || !canvasRef.current) {
        return;
      }
      const frame = latestFrameRef.current;
      dirtyFrameRef.current = false;
      const canvas = canvasRef.current;
      if (
        canvas.width !== frame.header.width ||
        canvas.height !== frame.header.height
      ) {
        canvas.width = frame.header.width;
        canvas.height = frame.header.height;
        setCanvasSize({
          width: frame.header.width,
          height: frame.header.height,
        });
      }
      if (ctxCanvasRef.current !== canvas || !ctxRef.current) {
        ctxCanvasRef.current = canvas;
        ctxRef.current = canvas.getContext("2d", { alpha: false });
      }
      const ctx = ctxRef.current;
      if (ctx) {
        const imageData = new ImageData(
          frame.pixels,
          frame.header.width,
          frame.header.height,
        );
        ctx.putImageData(imageData, 0, 0);
      }
      if (!receivedOnceRef.current) {
        receivedOnceRef.current = true;
        setHasFrame(true);
      }
    };

    const unsubscribe = subscribeFrames((frame) => {
      latestFrameRef.current = frame;
      dirtyFrameRef.current = true;
      if (frameRafRef.current === null) {
        frameRafRef.current = window.requestAnimationFrame(paintLatestFrame);
      }
    });

    return () => {
      unsubscribe();
      if (frameRafRef.current !== null) {
        window.cancelAnimationFrame(frameRafRef.current);
        frameRafRef.current = null;
      }
    };
  }, [viewportMode, subscribeFrames]);

  // Observe container size with 80ms debounce and sync immediately when returning to offscreen/connected.
  useEffect(() => {
    const container = containerRef.current;
    if (!container || viewportMode !== "offscreen" || ipcState !== "connected") {
      lastResizeSentRef.current = null;
      return;
    }

    let debounceTimer: number | null = null;

    const sendContainerSize = () => {
      const rect = container.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) {
        return;
      }
      const nextW = clampDim(rect.width);
      const nextH = clampDim(rect.height);
      const prev = lastResizeSentRef.current;
      if (prev && prev.width === nextW && prev.height === nextH) {
        return;
      }
      lastResizeSentRef.current = { width: nextW, height: nextH };
      onViewportInputRef.current({
        kind: "resize",
        width: nextW,
        height: nextH,
        scale_factor: 1,
      });
    };

    sendContainerSize();

    const observer = new ResizeObserver(() => {
      if (debounceTimer !== null) {
        window.clearTimeout(debounceTimer);
      }
      debounceTimer = window.setTimeout(() => {
        debounceTimer = null;
        sendContainerSize();
      }, 80);
    });

    observer.observe(container);

    return () => {
      observer.disconnect();
      if (debounceTimer !== null) {
        window.clearTimeout(debounceTimer);
      }
    };
  }, [viewportMode, ipcState]);

  // Register non-passive wheel listener so canvas scroll zooms camera without scrolling page.
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || viewportMode !== "offscreen") {
      return;
    }

    function handleWheel(event: WheelEvent) {
      event.preventDefault();
      if (event.deltaY === 0) {
        return;
      }
      const normalizedY =
        -Math.sign(event.deltaY) * Math.min(Math.abs(event.deltaY) / 40, 3.0);
      if (normalizedY === 0) {
        return;
      }
      onViewportInputRef.current({
        kind: "wheel",
        delta_x: 0,
        delta_y: normalizedY,
        modifiers: extractModifiers(event),
      });
    }

    canvas.addEventListener("wheel", handleWheel, { passive: false });
    return () => {
      canvas.removeEventListener("wheel", handleWheel);
    };
  }, [viewportMode]);

  function getCanvasCoords(event: ReactPointerEvent<HTMLCanvasElement>): {
    x: number;
    y: number;
  } {
    const canvas = event.currentTarget;
    const rect = canvas.getBoundingClientRect();
    const scaleX = rect.width > 0 ? canvas.width / rect.width : 1;
    const scaleY = rect.height > 0 ? canvas.height / rect.height : 1;
    return {
      x: (event.clientX - rect.left) * scaleX,
      y: (event.clientY - rect.top) * scaleY,
    };
  }

  function handlePointerDown(event: ReactPointerEvent<HTMLCanvasElement>) {
    event.preventDefault();
    onFocusPanel?.();
    event.currentTarget.focus({ preventScroll: true });
    try {
      event.currentTarget.setPointerCapture(event.pointerId);
    } catch {
      // Ignore synthetic pointer events without active OS pointer capture.
    }

    flushPendingPointerMove();
    const pos = getCanvasCoords(event);
    lastPointerRef.current = pos;

    const button = mapPointerButton(event.button);
    if (!button) {
      return;
    }
    if (button === "right") {
      rmbDownRef.current = true;
      onRightButtonChange?.(true);
    }
    onViewportInput({
      kind: "pointer_button",
      button,
      pressed: true,
      x: pos.x,
      y: pos.y,
      modifiers: extractModifiers(event),
    });
  }

  function handlePointerMove(event: ReactPointerEvent<HTMLCanvasElement>) {
    const pos = getCanvasCoords(event);
    const prev = lastPointerRef.current;
    lastPointerRef.current = pos;

    const deltaX = prev ? pos.x - prev.x : 0;
    const deltaY = prev ? pos.y - prev.y : 0;
    if (deltaX === 0 && deltaY === 0) {
      return;
    }

    // Coalesce high-frequency mouse moves per animation frame to avoid flooding IPC.
    const existing = pendingMoveRef.current;
    if (existing) {
      existing.x = pos.x;
      existing.y = pos.y;
      existing.dx += deltaX;
      existing.dy += deltaY;
    } else {
      pendingMoveRef.current = { x: pos.x, y: pos.y, dx: deltaX, dy: deltaY };
    }
    if (moveRafRef.current === null) {
      moveRafRef.current = window.requestAnimationFrame(() => {
        moveRafRef.current = null;
        flushPendingPointerMove();
      });
    }
  }

  function handlePointerUp(event: ReactPointerEvent<HTMLCanvasElement>) {
    try {
      if (event.currentTarget.hasPointerCapture(event.pointerId)) {
        event.currentTarget.releasePointerCapture(event.pointerId);
      }
    } catch {
      // Ignore release errors.
    }

    flushPendingPointerMove();
    const pos = getCanvasCoords(event);
    lastPointerRef.current = pos;

    const button = mapPointerButton(event.button);
    if (!button) {
      return;
    }
    if (button === "right" && rmbDownRef.current) {
      rmbDownRef.current = false;
      onRightButtonChange?.(false);
    }
    onViewportInput({
      kind: "pointer_button",
      button,
      pressed: false,
      x: pos.x,
      y: pos.y,
      modifiers: extractModifiers(event),
    });
  }

  function handleKeyDown(event: ReactKeyboardEvent<HTMLCanvasElement>) {
    if (event.ctrlKey || event.metaKey) {
      return;
    }
    // Let global PIE transport shortcuts bubble cleanly without forwarding them as game keys.
    if (
      event.code === "F5" ||
      event.code === "F6" ||
      event.code === "F10" ||
      (pieActive && (event.code === "Escape" || event.key === "Escape"))
    ) {
      return;
    }
    // In keyboard-only Vim FLY mode (without PIE), App's global Vim nav handler drives smooth Nav* keys.
    if (vimFlyMode && !pieActive) {
      return;
    }

    // When editing and RMB is NOT held, only forward gizmo/modifier keys to Bevy so Vim shortcuts work cleanly.
    const isNavOrModifier =
      event.code === "KeyW" ||
      event.code === "KeyA" ||
      event.code === "KeyS" ||
      event.code === "KeyD" ||
      event.code === "KeyQ" ||
      event.code === "KeyE" ||
      event.code === "KeyR" ||
      event.code === "ShiftLeft" ||
      event.code === "ShiftRight" ||
      event.code === "AltLeft" ||
      event.code === "AltRight";
    if (!pieActive && !rmbDownRef.current && !isNavOrModifier) {
      return;
    }

    if (rmbDownRef.current && !pieActive) {
      event.preventDefault();
      event.stopPropagation();
    } else if (
      pieActive &&
      (event.code === "Space" || event.code.startsWith("Arrow"))
    ) {
      event.preventDefault();
    }
    if (event.repeat) {
      return;
    }
    pressedKeysRef.current.add(event.code);
    onViewportInput({
      kind: "key",
      code: event.code,
      pressed: true,
      modifiers: extractModifiers(event),
    });
  }

  function handleKeyUp(event: ReactKeyboardEvent<HTMLCanvasElement>) {
    if (
      event.code === "F5" ||
      event.code === "F6" ||
      event.code === "F10" ||
      (pieActive && (event.code === "Escape" || event.key === "Escape"))
    ) {
      return;
    }
    if (vimFlyMode && !pieActive && !pressedKeysRef.current.has(event.code)) {
      return;
    }
    if (!pieActive && !pressedKeysRef.current.has(event.code)) {
      return;
    }
    pressedKeysRef.current.delete(event.code);
    onViewportInput({
      kind: "key",
      code: event.code,
      pressed: false,
      modifiers: extractModifiers(event),
    });
  }

  function handleFocus(_event: ReactFocusEvent<HTMLCanvasElement>) {
    onFocusPanel?.();
    onViewportInput({ kind: "focus_changed", focused: true });
  }

  function handleBlur(_event: ReactFocusEvent<HTMLCanvasElement>) {
    flushPendingPointerMove();
    lastPointerRef.current = null;
    pressedKeysRef.current.clear();
    if (rmbDownRef.current) {
      rmbDownRef.current = false;
      onRightButtonChange?.(false);
    }
    if (!vimFlyMode) {
      onViewportInput({ kind: "focus_changed", focused: false });
    }
  }

  return (
    <div
      className={`panel viewport-panel ${isPlaying ? "pie-playing" : isPaused ? "pie-paused" : ""} ${
        vimFlyMode ? "vim-fly-active" : ""
      } ${vimPanelFocused ? "vim-panel-focused" : ""}`}
      onPointerDown={() => onFocusPanel?.()}
    >
      <div className="panel-header">
        <div className="panel-actions viewport-title-group">
          <span className="truncate">Viewport · {sceneName}</span>
          <span className="badge">{cameraMode.toUpperCase()}</span>
          <span className="muted viewport-res-label">
            {canvasSize.width}×{canvasSize.height}
          </span>
        </div>

        <div className="gizmo-bar">
          {!pieActive && (
            <>
              <div className="segmented" role="group" aria-label="Transform Gizmo Mode">
                <button
                  type="button"
                  className={gizmoState.mode === "translate" ? "seg-btn active" : "seg-btn"}
                  title="Move Gizmo (W)"
                  onClick={() => setGizmoMode("translate")}
                >
                  <Move size={12} /> Move
                </button>
                <button
                  type="button"
                  className={gizmoState.mode === "rotate" ? "seg-btn active" : "seg-btn"}
                  title="Rotate Gizmo (E)"
                  onClick={() => setGizmoMode("rotate")}
                >
                  <RotateCw size={12} /> Rotate
                </button>
                <button
                  type="button"
                  className={gizmoState.mode === "scale" ? "seg-btn active" : "seg-btn"}
                  title="Scale Gizmo (R)"
                  onClick={() => setGizmoMode("scale")}
                >
                  <Maximize2 size={12} /> Scale
                </button>
              </div>

              {cameraMode === "3d" && (
                <button
                  type="button"
                  className={gizmoState.space === "local" ? "primary" : ""}
                  title="Toggle World / Local transform space"
                  onClick={toggleGizmoSpace}
                >
                  {gizmoState.space === "local" ? "Local" : "World"}
                </button>
              )}

              <div ref={snapMenuRef} className="popover-anchor">
                <div className="segmented">
                  <button
                    type="button"
                    className={gizmoState.snap.enabled ? "seg-btn active" : "seg-btn"}
                    title="Toggle grid/angle/scale snapping (Ctrl holds temporary snap)"
                    onClick={toggleSnapEnabled}
                  >
                    <Magnet size={12} /> Snap
                  </button>
                  <button
                    type="button"
                    className={snapPopoverOpen ? "seg-btn active" : "seg-btn"}
                    title="Configure snap increments"
                    onClick={() => setSnapPopoverOpen((open) => !open)}
                  >
                    <ChevronDown size={12} />
                  </button>
                </div>

                {snapPopoverOpen && (
                  <div className="popover-card gizmo-snap-popover">
                    <div className="popover-title">Gizmo Snapping</div>
                    <label className="option-toggle">
                      <input
                        type="checkbox"
                        checked={gizmoState.snap.enabled}
                        onChange={toggleSnapEnabled}
                      />
                      <span>Enable Snap</span>
                    </label>
                    <label className="snap-row">
                      <span>Move 3D (m)</span>
                      <input
                        type="number"
                        min={0.01}
                        step={0.1}
                        value={gizmoState.snap.translate_step}
                        onChange={(e) =>
                          updateSnapNumber("translate_step", e.target.value)
                        }
                      />
                    </label>
                    <label className="snap-row">
                      <span>Move 2D (px)</span>
                      <input
                        type="number"
                        min={1}
                        step={1}
                        value={gizmoState.snap.translate_step_2d}
                        onChange={(e) =>
                          updateSnapNumber("translate_step_2d", e.target.value)
                        }
                      />
                    </label>
                    <label className="snap-row">
                      <span>Rotate (deg)</span>
                      <input
                        type="number"
                        min={1}
                        step={5}
                        value={gizmoState.snap.rotate_step_degrees}
                        onChange={(e) =>
                          updateSnapNumber("rotate_step_degrees", e.target.value)
                        }
                      />
                    </label>
                    <label className="snap-row">
                      <span>Scale</span>
                      <input
                        type="number"
                        min={0.01}
                        step={0.05}
                        value={gizmoState.snap.scale_step}
                        onChange={(e) =>
                          updateSnapNumber("scale_step", e.target.value)
                        }
                      />
                    </label>
                  </div>
                )}
              </div>
            </>
          )}

          {brpClient && <RenderViewportControls client={brpClient} is3d={cameraMode === "3d"} editing={!pieActive} />}
          {onTogglePhysicsDebug && (
            <button
              type="button"
              className={physicsDebug ? "primary" : ""}
              disabled={ipcState !== "connected"}
              title="Toggle physics collider wireframes in viewport"
              onClick={() => onTogglePhysicsDebug(!physicsDebug)}
            >
              <Box size={13} />
              Colliders
            </button>
          )}

          <button
            type="button"
            disabled={ipcState !== "connected"}
            title={
              viewportMode === "offscreen"
                ? "Detach viewport into a native Bevy OS window"
                : "Attach viewport back inside the editor canvas"
            }
            onClick={onToggleViewportMode}
          >
            {viewportMode === "offscreen" ? (
              <>
                <ExternalLink size={13} />
                Detach
              </>
            ) : (
              <>
                <Monitor size={13} />
                Attach
              </>
            )}
          </button>
        </div>
      </div>

      {pieActive && (
        <div
          className={`pie-status-strip ${isPlaying ? "playing" : "paused"}`}
          role="status"
          aria-live="polite"
        >
          <div className="pie-status-left">
            <span className="pie-status-indicator">
              <i className="pie-status-dot" />
              <strong>{isPlaying ? "PLAYING" : "PAUSED"}</strong>
            </span>
            <span
              className="pie-meta-pill"
              title="Simulated fixed physics steps and elapsed gameplay time"
            >
              Step {pieState.fixed_steps} · {pieState.elapsed_secs.toFixed(2)}s
            </span>
            <span
              className="pie-meta-pill"
              title={
                pieState.using_scene_camera
                  ? "Viewport driven by active SceneCamera"
                  : "No active SceneCamera in scene; using Editor Camera fallback"
              }
            >
              <Camera size={11} />
              {pieState.using_scene_camera ? "Game Camera" : "Editor Camera"}
            </span>
          </div>
          <span
            className="pie-status-note truncate"
            title="Live scene changes during Play-In-Editor are temporary and automatically revert when you press Stop (Esc or Shift+F5)."
          >
            Temporary PIE session — Esc / Shift+F5 to Stop
          </span>
        </div>
      )}

      <div
        ref={containerRef}
        className={`viewport-container ${assetDropActive ? "asset-drop-active" : ""}`}
        onDragOver={(e: ReactDragEvent<HTMLDivElement>) => {
          if (!onDropAsset || !isAssetDragActive(e)) {
            return;
          }
          e.preventDefault();
          e.dataTransfer.dropEffect = "copy";
          if (!assetDropActive) {
            setAssetDropActive(true);
          }
        }}
        onDragLeave={(e: ReactDragEvent<HTMLDivElement>) => {
          if (
            !e.currentTarget.contains(e.relatedTarget as Node | null) &&
            assetDropActive
          ) {
            setAssetDropActive(false);
          }
        }}
        onDrop={(e: ReactDragEvent<HTMLDivElement>) => {
          setAssetDropActive(false);
          if (!onDropAsset) {
            return;
          }
          const asset = readDraggedAssetFromEvent(e, assets);
          clearDraggedAsset();
          if (!asset) {
            return;
          }
          e.preventDefault();
          const rect = (canvasRef.current ?? containerRef.current)?.getBoundingClientRect();
          const vx = rect
            ? Math.max(0, Math.min(rect.width, e.clientX - rect.left))
            : width * 0.5;
          const vy = rect
            ? Math.max(0, Math.min(rect.height, e.clientY - rect.top))
            : height * 0.5;
          const scaledX =
            rect && rect.width > 0 ? (vx / rect.width) * width : width * 0.5;
          const scaledY =
            rect && rect.height > 0 ? (vy / rect.height) * height : height * 0.5;
          onDropAsset(asset, scaledX, scaledY);
        }}
      >
        {viewportMode === "offscreen" ? (
          <>
            <canvas
              ref={canvasRef}
              tabIndex={0}
              className="viewport-canvas"
              onContextMenu={(e) => e.preventDefault()}
              onPointerDown={handlePointerDown}
              onPointerMove={handlePointerMove}
              onPointerUp={handlePointerUp}
              onPointerCancel={handlePointerUp}
              onKeyDown={handleKeyDown}
              onKeyUp={handleKeyUp}
              onFocus={handleFocus}
              onBlur={handleBlur}
            />

            {assetDropActive && (
              <div className="viewport-drop-overlay">
                {pieActive
                  ? "Drop asset to spawn temporarily in PIE"
                  : "Drop asset to spawn in scene"}
              </div>
            )}

            {!pieActive && terrainBrushBanner && (
              <div className="viewport-brush-banner" role="status">
                <span>{terrainBrushBanner}</span>
                {onExitTerrainBrush && (
                  <button
                    type="button"
                    className="ghost-btn"
                    onClick={onExitTerrainBrush}
                  >
                    Exit Brush
                  </button>
                )}
              </div>
            )}

            {!hasFrame && (
              <div className="viewport-overlay-status" role="status">
                {(hostState === "starting" || ipcState === "connecting" || ipcState === "connected") && (
                  <span className="viewport-startup-dot" aria-hidden="true" />
                )}
                <span>
                  {hostState === "starting"
                    ? `Starting engine host${projectName ? ` for ${projectName}` : ""}…`
                    : ipcState === "connected"
                      ? "Waiting for first rendered offscreen frame..."
                      : ipcState === "connecting"
                        ? "Connecting to engine viewport..."
                        : `Engine IPC is ${ipcState}. Start Engine Host to stream frames.`}
                </span>
              </div>
            )}

            <div className="viewport-overlay-legend">
              {isPlaying
                ? "PIE Playing: Click viewport for game input · F6 Pause · F10 Step · Esc / Shift+F5 Stop"
                : isPaused
                  ? "PIE Paused: Inspect live entities · F5 Resume · F10 Step · Esc / Shift+F5 Stop"
                  : vimFlyMode
                    ? cameraMode === "3d"
                      ? "VIM FLY 3D: WASD/QE Move · HJKL/Arrows Look · Shift Fast · +/- Zoom · [/] Speed · f Focus · Esc Exit"
                      : "VIM FLY 2D: WASD/HJKL/Arrows Pan · Shift Fast · +/- Zoom · f Focus · Esc Exit"
                    : cameraMode === "3d"
                      ? "3D: LMB Select/Gizmo · W/E/R Gizmo · RMB+WASD Fly · Space f Vim Fly · MMB/Alt+LMB Pan · Wheel Zoom"
                      : "2D: LMB Select/Gizmo · W/E/R Gizmo · RMB/MMB Pan · Space f Vim Fly · Wheel Zoom"}
            </div>
          </>
        ) : (
          <div className="viewport-detached-card">
            <Monitor size={28} />
            <strong>Viewport Detached to Native Window</strong>
            <span className="muted">
              Navigate directly inside the Bevy OS window. Closing that window
              or clicking Attach returns rendering here.
            </span>
            <button
              type="button"
              className="primary"
              onClick={onToggleViewportMode}
            >
              Attach to Editor
            </button>
          </div>
        )}
      </div>
    </div>
  );
});
