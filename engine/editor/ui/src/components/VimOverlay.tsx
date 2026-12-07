import { useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { Command, HelpCircle, Navigation, Terminal, X } from "lucide-react";
import {
  filterVimCommands,
  normalizeVimKey,
  parseVimCommand,
  resolveLeaderChord,
  resolvePaletteSubmission,
  type EditorPanelId,
  type ParsedVimCommand,
  type VimCommandSpec,
  type VimMode,
} from "../lib/vimMode";
import { focusEditorWindow } from "../lib/tauriBridge";

interface VimOverlayProps {
  mode: VimMode;
  activePanel: EditorPanelId;
  pieActive: boolean;
  cameraMode: "2d" | "3d";
  canSwitchCameraMode?: boolean;
  pendingKeys: string[];
  statusMessage: string | null;
  commandOpen: boolean;
  initialCommandText: string;
  helpOpen: boolean;
  onEnterFly: () => void;
  onExitToNormal: () => void;
  onOpenCommand: (initialText?: string) => void;
  onCloseCommand: () => void;
  onExecuteCommand: (command: ParsedVimCommand) => void;
  onAdvancePendingKey?: (key: string) => void;
  onCancelPendingKeys?: () => void;
  onToggleHelp: () => void;
  onSelectPanel: (panel: EditorPanelId) => void;
}

const PANEL_LABELS: Record<EditorPanelId, string> = {
  outliner: "[1] Outliner",
  viewport: "[2] Viewport",
  inspector: "[3] Inspector",
  content: "[4] Content",
  console: "[5] Console",
  profiler: "[6] Profiler",
};

function getPanelHint(mode: VimMode, panel: EditorPanelId, cameraMode: "2d" | "3d"): string {
  if (mode === "fly") {
    return cameraMode === "3d"
      ? "WASD/QE Fly · HJKL/Arrows Look · Shift Fast · +/- Zoom · [/] Speed · f Focus · 0 Reset · Esc Normal"
      : "WASD/HJKL/Arrows Pan · Shift Fast · +/- Zoom · f Focus · 0 Reset · Esc Normal";
  }
  switch (panel) {
    case "outliner":
      return "j/k Move · h/l Fold · a Add · r Rename · dd Delete · za Vis · f Focus · / Search · Space Leader · : Cmd";
    case "content":
      return "hjkl Move · Enter Open · - Up · a Create · s Spawn · r Rename · dd Delete · / Search · Space Leader · : Cmd";
    case "inspector":
      return "j/k Fields · Enter Edit · a Add Component · 1-6 Panels · Space Leader · : Cmd";
    case "viewport":
      return "v/Space f Fly · w/e/r Gizmo · x Space · f Focus · u Undo · Ctrl+r Redo · Space c Create · : Cmd";
    case "console":
    case "profiler":
      return "1-6 Panels · Space f Fly · Space c Create · : Cmd · ? Help";
  }
}

export function VimOverlay({
  mode,
  activePanel,
  pieActive,
  cameraMode,
  canSwitchCameraMode = true,
  pendingKeys,
  statusMessage,
  commandOpen,
  initialCommandText,
  helpOpen,
  onEnterFly,
  onExitToNormal,
  onOpenCommand,
  onCloseCommand,
  onExecuteCommand,
  onAdvancePendingKey,
  onCancelPendingKeys,
  onToggleHelp,
  onSelectPanel,
}: VimOverlayProps) {
  const inputRef = useRef<HTMLInputElement | null>(null);
  const paletteListRef = useRef<HTMLDivElement | null>(null);
  const whichKeyRef = useRef<HTMLDivElement | null>(null);
  const userNavigatedListRef = useRef(false);
  const onToggleHelpRef = useRef(onToggleHelp);
  onToggleHelpRef.current = onToggleHelp;
  const onCloseCommandRef = useRef(onCloseCommand);
  onCloseCommandRef.current = onCloseCommand;
  const onCancelPendingKeysRef = useRef(onCancelPendingKeys);
  onCancelPendingKeysRef.current = onCancelPendingKeys;
  const [commandInput, setCommandInput] = useState("");
  const [selectedIdx, setSelectedIdx] = useState(0);

  useEffect(() => {
    if (!commandOpen) {
      setCommandInput("");
      setSelectedIdx(0);
      userNavigatedListRef.current = false;
      return;
    }
    userNavigatedListRef.current = false;
    setCommandInput(initialCommandText);
    setSelectedIdx(0);
    focusEditorWindow();
    const rafId = window.requestAnimationFrame(() => {
      const el = inputRef.current;
      if (!el) return;
      el.focus({ preventScroll: true });
      el.setSelectionRange(el.value.length, el.value.length);
    });
    const timerId = window.setTimeout(() => {
      focusEditorWindow();
      const el = inputRef.current;
      if (el && document.activeElement !== el) {
        el.focus({ preventScroll: true });
      }
    }, 55);
    const onWindowKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        onCloseCommandRef.current();
      }
    };
    window.addEventListener("keydown", onWindowKeyDown, true);
    return () => {
      window.cancelAnimationFrame(rafId);
      window.clearTimeout(timerId);
      window.removeEventListener("keydown", onWindowKeyDown, true);
    };
  }, [commandOpen, initialCommandText]);

  // Ensure the Vim Help modal can always be closed with Escape or '?' without touching the mouse.
  useEffect(() => {
    if (!helpOpen) return;
    focusEditorWindow();
    const onHelpKeyDown = (event: KeyboardEvent) => {
      const normalized = normalizeVimKey(event);
      if (normalized === "Escape" || normalized === "?") {
        event.preventDefault();
        event.stopPropagation();
        onToggleHelpRef.current();
      }
    };
    window.addEventListener("keydown", onHelpKeyDown, true);
    return () => {
      window.removeEventListener("keydown", onHelpKeyDown, true);
    };
  }, [helpOpen]);

  const filteredCommands = useMemo(() => {
    const matches = filterVimCommands(commandInput);
    return canSwitchCameraMode
      ? matches
      : matches.filter((spec) => spec.id !== "camera_2d" && spec.id !== "camera_3d");
  }, [commandInput, canSwitchCameraMode]);

  useEffect(() => {
    setSelectedIdx((prev) =>
      filteredCommands.length === 0
        ? 0
        : Math.max(0, Math.min(prev, filteredCommands.length - 1)),
    );
  }, [filteredCommands.length]);

  useEffect(() => {
    if (!commandOpen) return;
    const activeItem = paletteListRef.current?.querySelector<HTMLElement>(
      ".vim-palette-item.active",
    );
    activeItem?.scrollIntoView({ block: "nearest" });
  }, [commandOpen, selectedIdx]);

  const leaderPopup = useMemo(() => {
    if (pendingKeys.length === 0 || pendingKeys[0] !== "Space") {
      return null;
    }
    const resolved = resolveLeaderChord(pendingKeys.slice(1));
    if (resolved.kind !== "prefix") {
      return null;
    }
    const options = canSwitchCameraMode
      ? resolved.options
      : resolved.options.filter((opt) => opt.command?.kind !== "camera_mode");
    return {
      prefix: pendingKeys.join(" "),
      options,
    };
  }, [pendingKeys, canSwitchCameraMode]);

  // Dismiss Which-Key popup if user clicks outside it.
  useEffect(() => {
    if (!leaderPopup) return;
    const onOutsidePointerDown = (event: PointerEvent) => {
      if (
        whichKeyRef.current &&
        event.target instanceof Node &&
        !whichKeyRef.current.contains(event.target)
      ) {
        onCancelPendingKeysRef.current?.();
      }
    };
    window.addEventListener("pointerdown", onOutsidePointerDown, true);
    return () => {
      window.removeEventListener("pointerdown", onOutsidePointerDown, true);
    };
  }, [leaderPopup]);

  function runSpec(spec: VimCommandSpec) {
    const parsed = parseVimCommand(spec.runCommand);
    onCloseCommand();
    if (parsed) {
      onExecuteCommand(parsed);
    }
  }

  function submitCommandInput() {
    const resolved = resolvePaletteSubmission(
      commandInput,
      filteredCommands,
      selectedIdx,
      userNavigatedListRef.current,
    );
    onCloseCommand();
    if (resolved) {
      onExecuteCommand(resolved);
    }
  }

  function handleCommandKeyDown(event: ReactKeyboardEvent<HTMLInputElement>) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onCloseCommand();
      return;
    }
    if (event.key === "ArrowDown" || (event.ctrlKey && event.code === "KeyN")) {
      event.preventDefault();
      if (filteredCommands.length > 0) {
        userNavigatedListRef.current = true;
        setSelectedIdx((i) => (i + 1) % filteredCommands.length);
      }
      return;
    }
    if (event.key === "ArrowUp" || (event.ctrlKey && event.code === "KeyP")) {
      event.preventDefault();
      if (filteredCommands.length > 0) {
        userNavigatedListRef.current = true;
        setSelectedIdx((i) => (i - 1 + filteredCommands.length) % filteredCommands.length);
      }
      return;
    }
    if (event.key === "Tab" && filteredCommands.length > 0) {
      event.preventDefault();
      const target = filteredCommands[selectedIdx] ?? filteredCommands[0];
      userNavigatedListRef.current = false;
      setCommandInput(`${target.command} `);
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      submitCommandInput();
    }
  }

  const displayMode = pieActive ? "PIE" : mode.toUpperCase();
  const modeClass = pieActive ? "pie" : mode;

  return (
    <>
      <footer className="vim-statusline" aria-label="Keyboard Vim Status Bar">
        <div className="vim-status-left">
          <button
            type="button"
            className={`vim-mode-pill mode-${modeClass}`}
            title={
              mode === "fly"
                ? "Click or press Esc to return to NORMAL mode"
                : "Click or press Space f to enter keyboard FLY mode"
            }
            onClick={() => (mode === "fly" ? onExitToNormal() : onEnterFly())}
          >
            {mode === "fly" && <Navigation size={11} />}
            {displayMode}
          </button>

          <button
            type="button"
            className="vim-panel-pill"
            title="Active panel (press 1-6 or Ctrl+w w to switch)"
            onClick={() => {
              const order: EditorPanelId[] = [
                "outliner",
                "viewport",
                "inspector",
                "content",
                "console",
                "profiler",
              ];
              const next = order[(order.indexOf(activePanel) + 1) % order.length];
              onSelectPanel(next);
            }}
          >
            {PANEL_LABELS[activePanel]}
          </button>

          {pendingKeys.length > 0 && (
            <span className="vim-pending-pill">{pendingKeys.join(" ")}</span>
          )}

          {statusMessage ? (
            <span className="vim-status-toast truncate">{statusMessage}</span>
          ) : (
            <span className="vim-status-hint truncate">
              {getPanelHint(mode, activePanel, cameraMode)}
            </span>
          )}
        </div>

        <div className="vim-status-right">
          <button
            type="button"
            className="vim-mini-btn"
            title="Open Vim Command Palette ( : or Space Space )"
            onClick={() => onOpenCommand("")}
          >
            <Terminal size={11} /> :Cmd
          </button>
          <button
            type="button"
            className="vim-mini-btn"
            title="Show Vim Keyboard Cheat Sheet ( ? )"
            onClick={onToggleHelp}
          >
            <HelpCircle size={11} /> ?
          </button>
        </div>
      </footer>

      {leaderPopup &&
        createPortal(
          <div
            ref={whichKeyRef}
            className="vim-whichkey popover-card"
            role="menu"
            aria-label="Leader key chords"
          >
            <div className="vim-whichkey-header">
              <span>
                <Command size={12} /> Leader: <strong>{leaderPopup.prefix}</strong>
              </span>
              <span className="muted">Press key or Esc to cancel</span>
            </div>
            <div className="vim-whichkey-grid">
              {leaderPopup.options.map((opt) => (
                <button
                  key={opt.key}
                  type="button"
                  className="ghost-btn vim-whichkey-item"
                  onClick={() => {
                    if (opt.command) {
                      onExecuteCommand(opt.command);
                    } else if (opt.children) {
                      onAdvancePendingKey?.(opt.key);
                    }
                  }}
                >
                  <kbd className="vim-kbd">{opt.key}</kbd>
                  <span className={opt.group ? "vim-whichkey-group" : ""}>
                    {opt.label}
                  </span>
                </button>
              ))}
              {pendingKeys.length === 1 && (
                <button
                  type="button"
                  className="ghost-btn vim-whichkey-item"
                  onClick={() => onOpenCommand("")}
                >
                  <kbd className="vim-kbd">Space</kbd>
                  <span>Command Palette</span>
                </button>
              )}
            </div>
          </div>,
          document.body,
        )}

      {commandOpen &&
        createPortal(
          <div
            className="modal-backdrop vim-palette-backdrop"
            role="dialog"
            aria-modal="true"
            aria-label="Vim Command Palette"
            onPointerDown={(e) => {
              if (e.target === e.currentTarget) {
                onCloseCommand();
              }
            }}
          >
            <div className="vim-palette-card">
              <div className="vim-palette-input-row">
                <span className="vim-colon">:</span>
                <input
                  ref={inputRef}
                  type="text"
                  className="vim-palette-input"
                  value={commandInput}
                  placeholder="Type a command (e.g. model hero, vfx sparks, audio synth, spawn point_light, fly, w)..."
                  onPointerDown={() => focusEditorWindow()}
                  onFocus={() => focusEditorWindow()}
                  onChange={(e) => {
                    userNavigatedListRef.current = false;
                    setCommandInput(e.target.value);
                    setSelectedIdx(0);
                  }}
                  onKeyDown={handleCommandKeyDown}
                />
                <span className="muted vim-palette-tip">Tab complete · Enter run · Esc close</span>
              </div>

              <div ref={paletteListRef} className="vim-palette-list">
                {filteredCommands.map((spec, idx) => (
                  <button
                    key={spec.id}
                    type="button"
                    className={`vim-palette-item ${idx === selectedIdx ? "active" : ""}`}
                    onMouseEnter={() => {
                      userNavigatedListRef.current = true;
                      setSelectedIdx(idx);
                    }}
                    onClick={() => runSpec(spec)}
                  >
                    <div className="vim-palette-item-main">
                      <span className="vim-palette-cat">{spec.category}</span>
                      <strong>{spec.label}</strong>
                      <code className="vim-palette-cmd">:{spec.usage ? spec.usage.replace(/^:/, "") : spec.command}</code>
                    </div>
                    <div className="vim-palette-item-right">
                      {spec.shortcut && <kbd className="vim-kbd">{spec.shortcut}</kbd>}
                    </div>
                  </button>
                ))}
                {filteredCommands.length === 0 && (
                  <div className="vim-palette-empty muted">
                    Press Enter to run <code>:{commandInput}</code>
                  </div>
                )}
              </div>
            </div>
          </div>,
          document.body,
        )}

      {helpOpen &&
        createPortal(
          <div
            className="modal-backdrop vim-palette-backdrop"
            role="dialog"
            aria-modal="true"
            aria-label="Vim Keyboard Reference"
            onPointerDown={(e) => {
              if (e.target === e.currentTarget) {
                onToggleHelp();
              }
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape" || e.key === "?") {
                e.preventDefault();
                e.stopPropagation();
                onToggleHelp();
              }
            }}
          >
            <div className="modal-card vim-help-card">
              <div className="modal-card-header">
                <div className="modal-card-title-row">
                  <Terminal size={16} />
                  <h3>Keyboard-Only Vim Workflow</h3>
                </div>
                <button type="button" className="ghost-btn icon-mini" onClick={onToggleHelp}>
                  <X size={14} />
                </button>
              </div>

              <div className="vim-help-grid">
                <div className="vim-help-section">
                  <h4>Global & Leader Chords (Space)</h4>
                  <dl className="vim-help-dl">
                    <dt><kbd>:</kbd> / <kbd>Space Space</kbd></dt><dd>Command bar & fuzzy palette</dd>
                    <dt><kbd>Space c m</kbd></dt><dd>Create 3D Model (Blender .glb)</dd>
                    <dt><kbd>Space c v</kbd></dt><dd>Create VFX Particle Effect</dd>
                    <dt><kbd>Space c a</kbd></dt><dd>Create Audio DSP Graph</dd>
                    <dt><kbd>Space c s</kbd></dt><dd>Create Visual Script (.rhai)</dd>
                    <dt><kbd>Space c t</kbd> / <kbd>f</kbd></dt><dd>Create Tilemap / Folder</dd>
                    <dt><kbd>Space c e/l/d/k/p</kbd></dt><dd>Spawn Entity / Light / Cam / VFX</dd>
                    <dt><kbd>Space w</kbd> / <kbd>:w</kbd></dt><dd>Save Scene</dd>
                    <dt><kbd>Space p</kbd> / <kbd>F5</kbd></dt><dd>Toggle Play-In-Editor</dd>
                    <dt><kbd>u</kbd> / <kbd>Ctrl+r</kbd></dt><dd>Undo / Redo</dd>
                  </dl>
                </div>

                <div className="vim-help-section">
                  <h4>Mouse-Free Scene Navigation (FLY)</h4>
                  <dl className="vim-help-dl">
                    <dt><kbd>Space f</kbd> / <kbd>v</kbd></dt><dd>Enter smooth FLY mode</dd>
                    <dt><kbd>W A S D</kbd></dt><dd>Smooth move forward / strafe</dd>
                    <dt><kbd>E</kbd> / <kbd>Q</kbd></dt><dd>Smooth fly up / down</dd>
                    <dt><kbd>H J K L</kbd> / <kbd>Arrows</kbd></dt><dd>Smooth look (3D) or pan (2D)</dd>
                    <dt><kbd>Shift</kbd></dt><dd>2.5× flight boost</dd>
                    <dt><kbd>+</kbd> / <kbd>-</kbd></dt><dd>Smooth zoom in / out</dd>
                    <dt><kbd>[</kbd> / <kbd>]</kbd></dt><dd>Adjust fly speed</dd>
                    <dt><kbd>f</kbd> / <kbd>0</kbd></dt><dd>Focus selected entity / Reset cam</dd>
                    <dt><kbd>Esc</kbd></dt><dd>Exit FLY back to NORMAL</dd>
                  </dl>
                </div>

                <div className="vim-help-section">
                  <h4>Panels & Tabs</h4>
                  <dl className="vim-help-dl">
                    <dt><kbd>1</kbd> <kbd>2</kbd> <kbd>3</kbd> <kbd>4</kbd> <kbd>5</kbd> <kbd>6</kbd></dt><dd>Focus Outliner / Viewport / Inspector / Content / Console / Profiler</dd>
                    <dt><kbd>Ctrl+w h/j/k/l/w</kbd></dt><dd>Vim directional / cycle panel focus</dd>
                    <dt><kbd>gt</kbd> / <kbd>gT</kbd></dt><dd>Next / previous workspace tab</dd>
                    <dt><kbd>Ctrl+w c</kbd> / <kbd>:bd</kbd></dt><dd>Close active asset tab</dd>
                    <dt><kbd>Space z</kbd></dt><dd>Toggle Zen (maximize viewport)</dd>
                  </dl>
                </div>

                <div className="vim-help-section">
                  <h4>Outliner, Content & Ex-Commands</h4>
                  <dl className="vim-help-dl">
                    <dt><kbd>j/k</kbd> <kbd>gg/G</kbd></dt><dd>Navigate Outliner / Content items</dd>
                    <dt><kbd>h/l</kbd> / <kbd>Enter</kbd></dt><dd>Fold / expand / open folder or asset</dd>
                    <dt><kbd>a</kbd> / <kbd>r</kbd> / <kbd>dd</kbd></dt><dd>Add menu / Rename / Delete</dd>
                    <dt><kbd>za</kbd> / <kbd>s</kbd> / <kbd>-</kbd></dt><dd>Toggle vis / Spawn asset / Parent dir</dd>
                    <dt><kbd>:model hero</kbd></dt><dd>Create named model immediately</dd>
                    <dt><kbd>:vfx fire</kbd> / <kbd>:audio sfx</kbd></dt><dd>Create named VFX / Audio Graph</dd>
                    <dt><kbd>:spawn point_light Key</kbd></dt><dd>Spawn named entity preset</dd>
                  </dl>
                </div>
              </div>
            </div>
          </div>,
          document.body,
        )}
    </>
  );
}
