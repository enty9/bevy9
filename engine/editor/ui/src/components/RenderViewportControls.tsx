import { useEffect, useState } from "react";
import { renderProfileLabel, renderProfiles, type RenderProfile } from "../lib/projectSettings";
import type { BrpClient } from "../protocol/brpClient";

const views = ["lit", "unlit", "wireframe", "normals", "depth"] as const;
type DebugView = (typeof views)[number];
type Settings = {
  project: RenderProfile;
  preview: RenderProfile | null;
  debug: DebugView;
  wireframe_supported: boolean;
};

export function RenderViewportControls({ client, is3d, editing }: {
  client: BrpClient;
  is3d: boolean;
  editing: boolean;
}) {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    setSettings(null);
    setError(null);
    setPending(false);
    void client.call<Settings>("engine.render.settings")
      .then(result => { if (active) setSettings(result); })
      .catch(reason => { if (active) setError(String(reason)); });
    return () => { active = false; };
  }, [client]);

  async function apply(params: { quality: RenderProfile | "project" } | { debug: DebugView }) {
    setPending(true);
    setError(null);
    try { setSettings(await client.call<Settings>("engine.render.settings", params)); }
    catch (reason) { setError(String(reason)); }
    finally { setPending(false); }
  }

  return <>
    <select aria-label="Preview graphics quality" title="Preview graphics quality for this host session"
      disabled={!settings || pending} value={settings?.preview ?? "project"}
      onChange={event => void apply({ quality: event.target.value as RenderProfile | "project" })}>
      <option value="project">{settings ? `Project (${renderProfileLabel(settings.project)})` : "Quality"}</option>
      {renderProfiles.map(profile => <option key={profile} value={profile}>{renderProfileLabel(profile)}</option>)}
    </select>
    <select aria-label="3D debug view" title="3D editor camera debug view"
      disabled={!settings || pending || !is3d || !editing} value={is3d && editing ? settings?.debug ?? "lit" : "lit"}
      onChange={event => void apply({ debug: event.target.value as DebugView })}>
      {views.map(view => <option key={view} value={view} disabled={view === "wireframe" && !settings?.wireframe_supported}>
        {view[0]!.toUpperCase() + view.slice(1)}
      </option>)}
    </select>
    {error && <span role="alert" title={error} className="muted">Graphics unavailable</span>}
  </>;
}
