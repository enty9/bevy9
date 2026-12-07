import { useEffect, useRef, useState, type FormEvent } from "react";
import { createPortal } from "react-dom";
import {
  AudioWaveform,
  Box,
  FileCode2,
  FolderPlus,
  Sparkles,
  X,
} from "lucide-react";
import {
  buildCreatableObjectPath,
  CREATABLE_OBJECT_META,
  type CreatableObjectKind,
} from "../lib/objectNaming";
import { focusEditorWindow } from "../lib/tauriBridge";

export interface CreateObjectRequest {
  kind: CreatableObjectKind;
  folder: string;
  initialName?: string;
}

interface CreateObjectDialogProps {
  request: CreateObjectRequest | null;
  onCancel: () => void;
  onSubmit: (kind: CreatableObjectKind, relativePath: string) => Promise<void> | void;
}

function renderKindIcon(kind: CreatableObjectKind) {
  switch (kind) {
    case "model":
      return <Box size={16} className="cb-kind-icon kind-gltf" />;
    case "vfx":
      return <Sparkles size={16} className="cb-kind-icon kind-vfx" />;
    case "audio_graph":
      return <AudioWaveform size={16} className="cb-kind-icon kind-agraph" />;
    case "visual_script":
      return <FileCode2 size={16} className="cb-kind-icon kind-script" />;
    case "folder":
      return <FolderPlus size={16} className="cb-folder-glyph" />;
  }
}

export function CreateObjectDialog({
  request,
  onCancel,
  onSubmit,
}: CreateObjectDialogProps) {
  const inputRef = useRef<HTMLInputElement | null>(null);
  const userEditedRef = useRef(false);
  const busyRef = useRef(false);
  const onCancelRef = useRef(onCancel);
  onCancelRef.current = onCancel;
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  busyRef.current = busy;

  useEffect(() => {
    if (!request) {
      setError(null);
      setBusy(false);
      userEditedRef.current = false;
      return;
    }
    const meta = CREATABLE_OBJECT_META[request.kind];
    userEditedRef.current = false;
    setName(request.initialName ?? meta.defaultName);
    setError(null);
    setBusy(false);

    // Reclaim native OS/X11 keyboard focus from any embedded Blender window so
    // the user can immediately type the new object name without losing early keystrokes.
    focusEditorWindow();
    const rafId = window.requestAnimationFrame(() => {
      const el = inputRef.current;
      if (!el) return;
      el.focus({ preventScroll: true });
      if (!userEditedRef.current) {
        el.select();
      }
    });
    const timerId = window.setTimeout(() => {
      focusEditorWindow();
      const el = inputRef.current;
      if (!el) return;
      if (document.activeElement !== el) {
        el.focus({ preventScroll: true });
        if (!userEditedRef.current) {
          el.select();
        }
      }
    }, 55);

    const handleWindowKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !busyRef.current) {
        event.preventDefault();
        event.stopPropagation();
        onCancelRef.current();
      }
    };
    window.addEventListener("keydown", handleWindowKeyDown, true);

    return () => {
      window.cancelAnimationFrame(rafId);
      window.clearTimeout(timerId);
      window.removeEventListener("keydown", handleWindowKeyDown, true);
    };
  }, [request]);

  if (!request) {
    return null;
  }

  const meta = CREATABLE_OBJECT_META[request.kind];
  const folder = request.folder.trim().replace(/^\/+|\/+$/g, "");
  const effectiveFolder = folder || meta.defaultSubfolder;
  const preview = buildCreatableObjectPath(request.kind, name, request.folder);

  async function handleSubmit(event: FormEvent) {
    event.preventDefault();
    if (!request || busy) return;
    const built = buildCreatableObjectPath(request.kind, name, request.folder);
    if (!built.ok) {
      setError(built.error);
      inputRef.current?.focus();
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await onSubmit(request.kind, built.relativePath);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setBusy(false);
      focusEditorWindow();
      inputRef.current?.focus();
    }
  }

  return createPortal(
    <div
      className="modal-backdrop create-asset-modal"
      role="dialog"
      aria-modal="true"
      aria-labelledby="create-object-dialog-title"
      onPointerDown={(e) => {
        if (e.target === e.currentTarget && !busy) {
          onCancel();
        }
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape" && !busy) {
          e.preventDefault();
          e.stopPropagation();
          onCancel();
        }
      }}
    >
      <form className="modal-card create-object-card" onSubmit={(e) => void handleSubmit(e)}>
        <div className="modal-card-header">
          <div className="modal-card-title-row">
            {renderKindIcon(request.kind)}
            <h3 id="create-object-dialog-title">{meta.title}</h3>
          </div>
          <button
            type="button"
            className="ghost-btn icon-mini"
            disabled={busy}
            title="Cancel (Esc)"
            onClick={onCancel}
          >
            <X size={14} />
          </button>
        </div>

        <label className="create-object-label">
          <span>Object Name</span>
          <div className="create-object-input-row">
            {effectiveFolder && (
              <span className="create-object-prefix">assets/{effectiveFolder}/</span>
            )}
            {!effectiveFolder && <span className="create-object-prefix">assets/</span>}
            <input
              ref={inputRef}
              type="text"
              className="text-input create-object-input"
              aria-label={meta.title}
              placeholder={meta.placeholder}
              value={name}
              disabled={busy}
              onPointerDown={() => focusEditorWindow()}
              onFocus={() => focusEditorWindow()}
              onChange={(e) => {
                userEditedRef.current = true;
                setName(e.target.value);
                if (error) setError(null);
              }}
            />
            {meta.extension && (
              <span className="create-object-suffix">{meta.extension}</span>
            )}
          </div>
        </label>

        {preview.ok && (
          <div className="create-object-preview muted">
            Output: <code>assets/{preview.relativePath}</code>
          </div>
        )}

        {error && (
          <div className="create-object-error" role="alert">
            {error}
          </div>
        )}

        <div className="modal-card-actions">
          <button
            type="button"
            className="ghost-btn"
            disabled={busy}
            onClick={onCancel}
          >
            Cancel
          </button>
          <button type="submit" className="primary" disabled={busy}>
            {busy ? "Creating…" : meta.submitLabel}
          </button>
        </div>
      </form>
    </div>,
    document.body,
  );
}
