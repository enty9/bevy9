import { useEffect, useRef, useState } from "react";
import { exportGame, pickProjectFolder, type BuildProfile, type ProjectSummary } from "../lib/tauriBridge";

interface Props {
  project: ProjectSummary;
  sceneDirty: boolean;
  onClose: () => void;
}

export function BuildExportDialog({ project, sceneDirty, onClose }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const log = useRef<HTMLPreElement>(null);
  const [profile, setProfile] = useState<BuildProfile>("debug");
  const [output, setOutput] = useState("");
  const [busy, setBusy] = useState(false);
  const [lines, setLines] = useState<string[]>([]);
  const [status, setStatus] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    const el = dialog.current!;
    el.showModal();
    return () => el.close();
  }, []);

  useEffect(() => {
    if (log.current) log.current.scrollTop = log.current.scrollHeight;
  }, [lines]);

  async function browse() {
    try {
      const path = await pickProjectFolder("Select an empty game output directory");
      if (path) setOutput(path);
    } catch (err) {
      setError(String(err));
    }
  }

  async function build(run: boolean) {
    if (busy || !output.trim()) return;
    setBusy(true);
    setError("");
    setStatus(`Building ${profile} game…`);
    setLines([]);
    try {
      await exportGame(project.root_dir, output, profile, run, (line) => {
        setLines((prev) => [...prev.slice(-199), line]);
      });
      setStatus(`${run ? "Game launched from" : "Game exported to"} ${output}`);
    } catch (err) {
      setStatus("");
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <dialog ref={dialog} className="project-settings build-export" aria-labelledby="build-title"
      onCancel={(event) => { event.preventDefault(); if (!busy) onClose(); }}>
      <h2 id="build-title">Build &amp; Export — {project.name}</h2>
      <p>Startup scene: <code>{project.startup_scene}</code></p>
      <p className="muted">Builds for this computer from the saved project. Choose a new or empty folder.</p>
      {sceneDirty && <p role="note">The open scene has unsaved changes. Close this dialog and save to include them.</p>}
      <fieldset disabled={busy}>
        <label>Player profile
          <select className="select-input" value={profile} onChange={(e) => setProfile(e.target.value as BuildProfile)}>
            <option value="debug">Debug</option><option value="release">Release</option>
          </select>
        </label>
        <div className="build-output">
          <label>Output directory
            <input className="text-input" value={output} onChange={(e) => setOutput(e.target.value)} placeholder="Absolute path" />
          </label>
          <button type="button" onClick={() => void browse()}>Browse…</button>
        </div>
      </fieldset>
      {status && <p role="status">{status}</p>}
      {error && <p className="error-strip" role="alert">{error}</p>}
      {lines.length > 0 && <pre className="build-log" aria-label="Build log" tabIndex={0} ref={log}>{lines.join("\n")}</pre>}
      <footer>
        <button type="button" disabled={busy} onClick={onClose}>Close</button>
        <button type="button" disabled={busy || !output.trim()} onClick={() => void build(false)}>Build</button>
        <button type="button" className="primary" disabled={busy || !output.trim()} onClick={() => void build(true)}>Build &amp; Run</button>
      </footer>
    </dialog>
  );
}
