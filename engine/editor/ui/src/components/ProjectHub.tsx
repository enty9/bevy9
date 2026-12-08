import { useState } from "react";
import { createProjectFromTemplate, pickProjectFolder, type ProjectSummary } from "../lib/tauriBridge";
import { forgetProject, readRecentProjects, rememberProject } from "../lib/recentProjects";
import type { WorldMode } from "../protocol/types";

interface Props {
  samples: ProjectSummary[];
  samplesLoading?: boolean;
  busy: boolean;
  error: string | null;
  onOpen: (dir: string, summary?: ProjectSummary) => Promise<void>;
  onBack?: () => void;
}

export function ProjectHub({
  samples,
  samplesLoading = false,
  busy,
  error,
  onOpen,
  onBack,
}: Props) {
  const [recent, setRecent] = useState(readRecentProjects);
  const [name, setName] = useState("");
  const [template, setTemplate] = useState<WorldMode>("3d");
  const [pending, setPending] = useState(false);
  const [localError, setLocalError] = useState<string | null>(null);
  const disabled = pending || busy;

  async function run(task: () => Promise<void>) {
    setPending(true);
    setLocalError(null);
    try {
      await task();
    } catch (err) {
      setLocalError(err instanceof Error ? err.message : String(err));
    } finally {
      setPending(false);
    }
  }

  async function create() {
    const parent = await pickProjectFolder("Choose a parent directory for the new project");
    if (!parent) return;
    const project = await createProjectFromTemplate(parent, name.trim(), template);
    // The files exist even if host startup fails; allow retry from Recent.
    setRecent(rememberProject(project));
    await onOpen(project.root_dir, project);
  }

  return (
    <main className="project-hub">
      <div className="hub-card">
        <header>
          <div><span className="muted">Bevy9 Editor</span><h1>Project Hub</h1></div>
          {onBack && <button disabled={disabled} onClick={onBack}>Back to editor</button>}
        </header>
        {(localError || error) && <p className="error-strip" role="alert">{localError || error}</p>}
        <section>
          <h2>Create a project</h2>
          <form onSubmit={(event) => { event.preventDefault(); void run(create); }}>
            <label>Project name<input className="text-input" placeholder="My Game" required
              disabled={disabled} value={name} onChange={(e) => setName(e.target.value)} /></label>
            <label>Template<select className="select-input" value={template} disabled={disabled}
              onChange={(e) => setTemplate(e.target.value as WorldMode)}>
              <option value="2d">2D</option><option value="3d">3D</option><option value="hybrid">Hybrid</option>
            </select></label>
            <button type="submit" className="primary" disabled={disabled || !name.trim()}>Create in folder…</button>
          </form>
          <p className="muted">A new subfolder with the project name will be created in the directory you choose.</p>
        </section>
        <section>
          <header><h2>Recent projects</h2><button disabled={disabled} onClick={() => void run(async () => {
            const folder = await pickProjectFolder();
            if (folder) await onOpen(folder);
          })}>Open existing folder…</button></header>
          {recent.length === 0 && <p className="muted">No recent projects yet.</p>}
          {recent.map((p) => <div className="hub-recent" key={p.root_dir}>
            <button disabled={disabled} title={p.root_dir} onClick={() => void run(() => onOpen(p.root_dir))}>
              <strong>{p.name}</strong><span className="muted truncate">{p.root_dir}</span>
            </button>
            <button disabled={disabled} aria-label={`Forget ${p.name}`} title="Remove from recent projects"
              onClick={() => setRecent(forgetProject(p.root_dir))}>×</button>
          </div>)}
        </section>
        {(samples.length > 0 || samplesLoading) && <section>
          <h2>Sample projects</h2>
          {samples.length > 0 ? (
            <div className="hub-samples">{samples.map((p) => <button key={p.root_dir} disabled={disabled}
              onClick={() => void run(() => onOpen(p.root_dir, p))}>{p.name}</button>)}</div>
          ) : (
            <p className="muted" role="status">Loading sample projects…</p>
          )}
        </section>}
        {busy && <p role="status">Loading project…</p>}
      </div>
    </main>
  );
}
