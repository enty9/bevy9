import { useEffect, useRef, useState, type FormEvent } from "react";
import {
  audioBackendLabel,
  audioBackends,
  audioBuses,
  DEFAULT_NETWORK_PROJECT_SETTINGS,
  DEFAULT_TERRAIN_PROJECT_SETTINGS,
  DEFAULT_VFX_PROJECT_SETTINGS,
  loadProjectSettings,
  renderProfileLabel,
  renderProfiles,
  saveProjectSettings,
  type AudioBackendKind,
  type ProjectSettings,
} from "../lib/projectSettings";
import { parseIntField } from "../lib/networking";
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
      navigation: { enabled: data.has("navigation.enabled") },
      world_partition: { enabled: data.has("world_partition.enabled") },
      terrain: {
        enabled: data.has("terrain.enabled"),
        max_foliage_instances: Math.round(
          Number(text("terrain.max_foliage_instances")) ||
            DEFAULT_TERRAIN_PROJECT_SETTINGS.max_foliage_instances,
        ),
      },
      networking: {
        enabled: data.has("networking.enabled"),
        tick_rate: parseIntField(
          text("networking.tick_rate"),
          DEFAULT_NETWORK_PROJECT_SETTINGS.tick_rate,
        ),
        snapshot_rate: parseIntField(
          text("networking.snapshot_rate"),
          DEFAULT_NETWORK_PROJECT_SETTINGS.snapshot_rate,
        ),
        max_clients: parseIntField(
          text("networking.max_clients"),
          DEFAULT_NETWORK_PROJECT_SETTINGS.max_clients,
        ),
        interpolation_delay_ms: parseIntField(
          text("networking.interpolation_delay_ms"),
          DEFAULT_NETWORK_PROJECT_SETTINGS.interpolation_delay_ms,
        ),
        max_prediction_ticks: parseIntField(
          text("networking.max_prediction_ticks"),
          DEFAULT_NETWORK_PROJECT_SETTINGS.max_prediction_ticks,
        ),
        default_port: parseIntField(
          text("networking.default_port"),
          DEFAULT_NETWORK_PROJECT_SETTINGS.default_port,
        ),
        mtu_bytes: parseIntField(
          text("networking.mtu_bytes"),
          DEFAULT_NETWORK_PROJECT_SETTINGS.mtu_bytes,
        ),
      },
      vfx: {
        enabled: data.get("vfx.enabled") === "on",
        lighting_2d: data.get("vfx.lighting_2d") === "on",
        max_particles_per_emitter: Math.round(
          Number(text("vfx.max_particles_per_emitter")) ||
            DEFAULT_VFX_PROJECT_SETTINGS.max_particles_per_emitter,
        ),
        shadow_ray_steps: Math.round(
          Number(text("vfx.shadow_ray_steps")) ||
            DEFAULT_VFX_PROJECT_SETTINGS.shadow_ray_steps,
        ),
      },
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
          <h3>Navigation</h3>
          <label className="checkbox-row">
            <input type="checkbox" name="navigation.enabled" defaultChecked={initial.navigation?.enabled ?? false} />
            Enable navigation surfaces (2D / 3D)
          </label>
          <h3>World Partition</h3>
          <label className="checkbox-row">
            <input type="checkbox" name="world_partition.enabled" defaultChecked={initial.world_partition?.enabled ?? false} />
            Stream world partition cells and apply floating origin during gameplay
          </label>
          <h3>Terrain &amp; Foliage</h3>
          <p className="muted">Stage 10.3 heightfield terrains (<code>.terrain.ron</code>) and GPU-instanced vegetation (<code>.foliage.ron</code>) stored under <code>[terrain]</code>.</p>
          <label className="checkbox-row">
            <input
              type="checkbox"
              name="terrain.enabled"
              defaultChecked={initial.terrain?.enabled ?? DEFAULT_TERRAIN_PROJECT_SETTINGS.enabled}
            />
            <span>Enable Terrain heightfields &amp; GPU-instanced Foliage (<code>engine_terrain</code>)</span>
          </label>
          <label>Max foliage instances per component (64–200,000)
            <input
              className="text-input"
              type="number"
              required
              min={64}
              max={200000}
              step={64}
              name="terrain.max_foliage_instances"
              defaultValue={
                initial.terrain?.max_foliage_instances ??
                DEFAULT_TERRAIN_PROJECT_SETTINGS.max_foliage_instances
              }
            />
          </label>
          <h3>Networking &amp; Replication</h3>
          <p className="muted">Stage 10.4 client/server replication, RPCs, and prediction (<code>.net.ron</code>) stored under <code>[networking]</code>.</p>
          <label className="checkbox-row">
            <input
              type="checkbox"
              name="networking.enabled"
              defaultChecked={initial.networking?.enabled ?? DEFAULT_NETWORK_PROJECT_SETTINGS.enabled}
            />
            <span>Enable network replication, RPCs &amp; prediction (<code>engine_net</code>)</span>
          </label>
          <label>Simulation tick rate (10–128 Hz)
            <input
              className="text-input"
              type="number"
              required
              min={10}
              max={128}
              name="networking.tick_rate"
              defaultValue={initial.networking?.tick_rate ?? DEFAULT_NETWORK_PROJECT_SETTINGS.tick_rate}
            />
          </label>
          <label>Snapshot rate (5–128 Hz, ≤ tick rate)
            <input
              className="text-input"
              type="number"
              required
              min={5}
              max={128}
              name="networking.snapshot_rate"
              defaultValue={initial.networking?.snapshot_rate ?? DEFAULT_NETWORK_PROJECT_SETTINGS.snapshot_rate}
            />
          </label>
          <label>Max clients (1–256)
            <input
              className="text-input"
              type="number"
              required
              min={1}
              max={256}
              name="networking.max_clients"
              defaultValue={initial.networking?.max_clients ?? DEFAULT_NETWORK_PROJECT_SETTINGS.max_clients}
            />
          </label>
          <label>Interpolation delay (0–1000 ms)
            <input
              className="text-input"
              type="number"
              required
              min={0}
              max={1000}
              name="networking.interpolation_delay_ms"
              defaultValue={
                initial.networking?.interpolation_delay_ms ??
                DEFAULT_NETWORK_PROJECT_SETTINGS.interpolation_delay_ms
              }
            />
          </label>
          <label>Max prediction history (4–256 ticks)
            <input
              className="text-input"
              type="number"
              required
              min={4}
              max={256}
              name="networking.max_prediction_ticks"
              defaultValue={
                initial.networking?.max_prediction_ticks ??
                DEFAULT_NETWORK_PROJECT_SETTINGS.max_prediction_ticks
              }
            />
          </label>
          <label>Default UDP port (1024–65535)
            <input
              className="text-input"
              type="number"
              required
              min={1024}
              max={65535}
              name="networking.default_port"
              defaultValue={initial.networking?.default_port ?? DEFAULT_NETWORK_PROJECT_SETTINGS.default_port}
            />
          </label>
          <label>UDP MTU payload bytes (512–1472)
            <input
              className="text-input"
              type="number"
              required
              min={512}
              max={1472}
              name="networking.mtu_bytes"
              defaultValue={initial.networking?.mtu_bytes ?? DEFAULT_NETWORK_PROJECT_SETTINGS.mtu_bytes}
            />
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
          <h3>VFX GPU particles &amp; 2D lighting</h3>
          <p className="muted">Stage 10.1 optional rendering subsystems stored under <code>[vfx]</code> in project.toml.</p>
          <label className="checkbox-row">
            <input
              type="checkbox"
              name="vfx.enabled"
              defaultChecked={initial.vfx?.enabled ?? DEFAULT_VFX_PROJECT_SETTINGS.enabled}
            />
            <span>Enable GPU compute VFX particles (<code>engine_vfx</code>)</span>
          </label>
          <label className="checkbox-row">
            <input
              type="checkbox"
              name="vfx.lighting_2d"
              defaultChecked={initial.vfx?.lighting_2d ?? DEFAULT_VFX_PROJECT_SETTINGS.lighting_2d}
            />
            <span>Enable 2D dynamic lighting, normal maps &amp; soft 2D shadows</span>
          </label>
          <label>Max GPU particles per emitter (64–1,048,576)
            <input
              className="text-input"
              type="number"
              required
              min={64}
              max={1048576}
              step={64}
              name="vfx.max_particles_per_emitter"
              defaultValue={
                initial.vfx?.max_particles_per_emitter ??
                DEFAULT_VFX_PROJECT_SETTINGS.max_particles_per_emitter
              }
            />
          </label>
          <label>2D soft-shadow raymarch steps (8–256)
            <input
              className="text-input"
              type="number"
              required
              min={8}
              max={256}
              step={1}
              name="vfx.shadow_ray_steps"
              defaultValue={
                initial.vfx?.shadow_ray_steps ??
                DEFAULT_VFX_PROJECT_SETTINGS.shadow_ray_steps
              }
            />
          </label>
        </fieldset>}
        <footer>
          <button type="button" disabled={saving} onClick={onClose}>Cancel</button>
          <button type="submit" className="primary" disabled={!initial || saving}>{saving ? "Saving…" : "Save settings"}</button>
        </footer>
      </form>
    </dialog>
  );
}
