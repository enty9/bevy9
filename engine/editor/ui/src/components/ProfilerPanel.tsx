import { useEffect, useState } from "react";
import type { BrpClient } from "../protocol/brpClient";
import "./ProfilerPanel.css";

interface FrameSample {
  sequence: number;
  frame_interval_ms: number | null;
  main_cpu_ms: number | null;
  render_cpu_ms: number | null;
  tracked_draw_calls: number | null;
  entities: number;
  image_cpu_bytes: number;
  mesh_gpu_bytes: number | null;
}

interface Capture {
  frame: FrameSample;
  system_tracing: boolean;
  systems: { name: string; total_ms: number; max_ms: number; runs: number }[];
}

const ms = (value: number | null) => value === null ? "—" : `${value.toFixed(2)} ms`;
const mib = (bytes: number | null) => bytes === null ? "—" : `${(bytes / 1048576).toFixed(2)} MiB`;

export function ProfilerPanel({ client }: { client: BrpClient | null }) {
  const [capture, setCapture] = useState<Capture | null>(null);
  const [history, setHistory] = useState<FrameSample[]>([]);
  const [paused, setPaused] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!client || paused) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      try {
        const next = await client!.call<Capture>("engine.profiler.sample");
        if (!active) return;
        setCapture(next);
        setError(null);
        if (next.frame.sequence > 0) setHistory(old => {
          const previous = old.at(-1)?.sequence ?? 0;
          if (previous === next.frame.sequence) return old;
          return previous > next.frame.sequence ? [next.frame] : [...old.slice(-89), next.frame];
        });
      } catch (reason) {
        if (active) setError(reason instanceof Error ? reason.message : String(reason));
      } finally {
        if (active) timer = setTimeout(() => void poll(), 300);
      }
    }
    void poll();
    return () => { active = false; clearTimeout(timer); };
  }, [client, paused]);

  const frame = capture?.frame;
  const ready = frame && frame.sequence > 0;
  const scale = Math.max(1000 / 60, ...history.map(p => Math.max(p.main_cpu_ms ?? 0, p.render_cpu_ms ?? 0)));
  return <section className="profiler-panel" aria-label="Profiler">
    <header className="profiler-header">
      <strong>Frame profiler</strong>
      <button type="button" onClick={() => setPaused(!paused)}>{paused ? "Resume" : "Pause capture"}</button>
    </header>
    {!client && <p className="muted">Start the Engine Host to collect metrics.</p>}
    {error && <p role="alert">{error}</p>}
    {client && !error && !ready && <p className="muted">Waiting for a frame…</p>}
    {ready && <>
      <dl className="profiler-metrics">
        <div><dt>Frame interval</dt><dd>{ms(frame.frame_interval_ms)}</dd></div>
        <div><dt>Main CPU</dt><dd>{ms(frame.main_cpu_ms)}</dd></div>
        <div><dt>Render CPU</dt><dd>{ms(frame.render_cpu_ms)}</dd></div>
        <div title="Submissions through Bevy tracked render passes. Multi-draw is one submission."><dt>Tracked draws</dt><dd>{frame.tracked_draw_calls ?? "—"}</dd></div>
        <div><dt>World entities</dt><dd>{frame.entities}</dd></div>
        <div><dt>Image data (CPU)</dt><dd>{mib(frame.image_cpu_bytes)}</dd></div>
        <div><dt>Mesh buffers (GPU)</dt><dd>{mib(frame.mesh_gpu_bytes)}</dd></div>
      </dl>
      <div className="profiler-chart" aria-label={`Recent CPU samples, scale 0–${scale.toFixed(1)} ms`}>
        {history.map((point, i) => <div key={i} title={`Main ${ms(point.main_cpu_ms)} · Render ${ms(point.render_cpu_ms)}`}>
          <span style={{ height: `${100 * (point.main_cpu_ms ?? 0) / scale}%` }} />
          <span style={{ height: `${100 * (point.render_cpu_ms ?? 0) / scale}%` }} />
        </div>)}
      </div>
      <p className="muted">Main (blue) · Render (orange) · System timings are inclusive and can overlap.</p>
      {capture.system_tracing ? <table className="profiler-systems">
        <thead><tr><th>System (last sample)</th><th>Runs</th><th>Total</th><th>Peak</th></tr></thead>
        <tbody>{capture.systems.map(system => <tr key={system.name}>
          <td title={system.name}>{system.name}</td><td>{system.runs}</td>
          <td>{ms(system.total_ms)}</td><td>{ms(system.max_ms)}</td>
        </tr>)}</tbody>
      </table> : <p className="muted">System and draw tracing are unavailable in this host.</p>}
    </>}
  </section>;
}
