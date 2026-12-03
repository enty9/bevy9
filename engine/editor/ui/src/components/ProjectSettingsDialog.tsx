import { useEffect, useRef, useState, type FormEvent } from "react";
import {
  audioBackendLabel,
  audioBackends,
  audioBuses,
  loadProjectSettings,
  renderProfileLabel,
  renderProfiles,
  saveProjectSettings,
  type AudioBackendKind,
  type ProjectSettings,
} from "../lib/projectSettings";
import type { ProjectSummary } from "../lib/tauriBridge";

interface Props {
  project: ProjectSummary;
  mappings: string[];
  onClose: () => void;
  onSaved: (startup: ProjectSettings["project"]) => void;
}

export function ProjectSettingsDialog({ project, mappings, onClose, onSaved }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [initial, setInitial] = useState<ProjectSettings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    const el = dialog.current!;
    el.showModal();
    let active = true;
    void loadProjectSettings(project.root_dir)
      .then((settings) => { if (active) setInitial(settings); })
      .catch((err) => { if (active) setError(String(err)); });
    return () => { active = false; el.close(); };
  }, [project.root_dir]);

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!initial || saving) return;
    const data = new FormData(event.currentTarget);
    const text = (key: string) => String(data.get(key) ?? "").trim();
    const backendValue = text("audio.backend");
    const backend: AudioBackendKind =
      backendValue === "firewheel" ? "firewheel" : "kira";
    const next: ProjectSettings = {
      project: {
        default_mode: text("mode") as ProjectSettings["project"]["default_mode"],
        startup_scene: text("scene"),
        input_mapping: text("mapping") || undefined,
      },
      render: { profile: text("profile") as ProjectSettings["render"]["profile"] },
      physics: { memberships: parseInt(text("memberships"), 16), filter: parseInt(text("filter"), 16) },
      audio: { ...initial.audio, backend },
    };
    for (const bus of audioBuses) {
      next.audio[bus] = {
        gain: Number(text(`${bus}.gain`)),
        low_pass_hz: Number(text(`${bus}.low_pass_hz`)),
        reverb: Number(text(`${bus}.reverb`)),
      };
    }
    setSaving(true);
    setError(null);
    try {
      await saveProjectSettings(project.root_dir, initial, next);
      onSaved(next.project);
    } catch (err) {
      setError(String(err));
      setSaving(false);
    }
  }

  return (
    <dialog ref={dialog} className="project-settings" aria-labelledby="settings-title"
      onCancel={(event) => { event.preventDefault(); if (!saving) onClose(); }}>
      <h2 id="settings-title">Project Settings — {project.name}</h2>
      <p className="muted">Saved to project.toml. Changes take effect the next time the engine host or game starts.</p>
      {error && <p className="error-strip" role="alert">{error}</p>}
      {!initial && !error && <p role="status">Loading settings…</p>}
      <form onSubmit={(event) => void save(event)}>
        {initial && <fieldset disabled={saving}>
          <label>Startup scene (project-relative)
            <input className="text-input" name="scene" list="settings-scenes" required defaultValue={initial.project.startup_scene} />
            <datalist id="settings-scenes">{project.scenes.map((s) => <option key={s.relative_path} value={s.relative_path} />)}</datalist>
          </label>
          <label>Default world mode
            <select className="select-input" name="mode" defaultValue={initial.project.default_mode}>
              <option value="2d">2D</option><option value="3d">3D</option><option value="hybrid">Hybrid</option>
            </select>
          </label>
          <label>Input mapping (relative to assets directory)
            <input className="text-input" name="mapping" list="settings-mappings" placeholder="None" defaultValue={initial.project.input_mapping} />
            <datalist id="settings-mappings">{mappings.map((path) => <option key={path} value={path} />)}</datalist>
          </label>
          <label>Render profile
            <select className="select-input" name="profile" defaultValue={initial.render.profile}>
              {renderProfiles.map(profile => <option key={profile} value={profile}>{renderProfileLabel(profile)}</option>)}
            </select>
          </label>
          <h3>Default physics layers</h3>
          <p className="muted">32-bit masks in hexadecimal (FFFFFFFF = all layers). Used by colliders without explicit layers.</p>
          {(["memberships", "filter"] as const).map((key) => <label key={key}>
            {key === "memberships" ? "Memberships" : "Collision filter"}
            <input className="text-input" name={key} required pattern="[0-9a-fA-F]{1,8}" title="1 to 8 hexadecimal digits"
              defaultValue={initial.physics[key].toString(16).toUpperCase()} />
          </label>)}
          <h3>Audio backend &amp; initial mixer</h3>
          <label>Audio backend
            <select className="select-input" name="audio.backend" defaultValue={initial.audio.backend ?? "kira"}>
              {audioBackends.map((backend) => (
                <option key={backend} value={backend}>
                  {backend === "firewheel" ? `${audioBackendLabel(backend)} (DSP Graph)` : audioBackendLabel(backend)}
                </option>
              ))}
            </select>
          </label>
          <table><thead><tr><th>Bus</th><th>Gain (0–1)</th><th>Low-pass (Hz)</th><th>Reverb (0–1)</th></tr></thead>
            <tbody>{audioBuses.map((bus) => <tr key={bus}><th scope="row">{bus}</th>
              {(["gain", "low_pass_hz", "reverb"] as const).map((key) => <td key={key}>
                <input className="text-input" type="number" required step="any" name={`${bus}.${key}`} aria-label={`${bus} ${key}`}
                  min={key === "low_pass_hz" ? 20 : 0} max={key === "low_pass_hz" ? 20000 : 1} defaultValue={initial.audio[bus][key]} />
              </td>)}
            </tr>)}</tbody>
          </table>
        </fieldset>}
        <footer>
          <button type="button" disabled={saving} onClick={onClose}>Cancel</button>
          <button type="submit" className="primary" disabled={!initial || saving}>{saving ? "Saving…" : "Save settings"}</button>
        </footer>
      </form>
    </dialog>
  );
}
