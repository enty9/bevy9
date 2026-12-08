import { useEffect, useState } from "react";
import type { BrpClient } from "../protocol/brpClient";
import {
  clampConditioner,
  formatBandwidth,
  formatLossPercent,
  NET_CONDITIONER_PRESETS,
  validateNetConfig,
  type ConditionerConfig,
  type NetConfigAsset,
  type NetStatusPayload,
} from "../lib/networking";

interface Props {
  client: BrpClient;
  pieActive: boolean;
  netConfigUuid?: string | null;
  entityGuid?: string | null;
}

export function NetworkDebugger({
  client,
  pieActive,
  netConfigUuid,
  entityGuid,
}: Props) {
  const [status, setStatus] = useState<NetStatusPayload | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [rpcName, setRpcName] = useState("ping");
  const [rpcTarget, setRpcTarget] = useState("all");
  const [rpcArg, setRpcArg] = useState("hello");
  const [assetPath, setAssetPath] = useState<string | null>(null);
  const [assetConfig, setAssetConfig] = useState<NetConfigAsset | null>(null);
  const [assetMsg, setAssetMsg] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let active = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const poll = async () => {
      try {
        const next = await client.netStatus();
        if (active) {
          setStatus(next);
          setError(null);
        }
      } catch (err) {
        if (active) {
          setError(String(err));
        }
      } finally {
        if (active) {
          timer = setTimeout(() => void poll(), pieActive ? 250 : 900);
        }
      }
    };
    void poll();
    return () => {
      active = false;
      if (timer !== undefined) {
        clearTimeout(timer);
      }
    };
  }, [client, pieActive]);

  useEffect(() => {
    if (!netConfigUuid) {
      setAssetConfig(null);
      setAssetPath(null);
      return;
    }
    let active = true;
    void client
      .netAssetGet({ uuid: netConfigUuid })
      .then((res) => {
        if (active) {
          setAssetConfig(res.config);
          setAssetPath(res.path);
          setAssetMsg(null);
        }
      })
      .catch((err) => {
        if (active) {
          setAssetMsg(String(err));
        }
      });
    return () => {
      active = false;
    };
  }, [client, netConfigUuid]);

  async function applyConditioner(nextCond: ConditionerConfig) {
    setBusy(true);
    try {
      const updated = await client.netConfigure({
        conditioner: clampConditioner(nextCond),
      });
      setStatus(updated);
      setError(null);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function toggleDebug(patch: {
    draw_gizmos?: boolean;
    draw_relevancy?: boolean;
    draw_reconciliation?: boolean;
    pie_loopback_clients?: number;
  }) {
    setBusy(true);
    try {
      const updated = await client.netConfigure(patch);
      setStatus(updated);
      setError(null);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function sendTestRpc() {
    setBusy(true);
    try {
      await client.netSendRpc({
        name: rpcName.trim() || "ping",
        target: rpcTarget,
        entity_guid: entityGuid || undefined,
        payload: rpcArg.trim() ? [{ kind: "string", value: rpcArg.trim() }] : [],
      });
      const updated = await client.netStatus();
      setStatus(updated);
      setError(null);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function saveNetAsset() {
    if (!assetConfig || !netConfigUuid) return;
    const errs = validateNetConfig(assetConfig);
    if (errs.length > 0) {
      setAssetMsg(errs.join("; "));
      return;
    }
    setBusy(true);
    try {
      const saved = await client.netAssetSave({
        uuid: netConfigUuid,
        config: assetConfig,
      });
      setAssetConfig(saved.config);
      setAssetMsg(`Saved ${saved.path}`);
    } catch (err) {
      setAssetMsg(String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="component-card" aria-label="Networking debugger">
      <div className="component-card-header">
        <strong>Networking &amp; Replication</strong>
        <span className="badge">
          {!status
            ? "…"
            : !status.enabled
              ? "Disabled"
              : status.active
                ? `${status.role} · tick ${status.tick}`
                : "Standby"}
        </span>
      </div>

      <div className="component-card-body" style={{ display: "grid", gap: "8px" }}>
        {error && (
          <div className="badge crashed" role="alert">
            {error}
          </div>
        )}

        {status && !status.enabled && (
          <div className="muted">
            Enable <strong>Project Settings → Networking</strong> (<code>[networking]</code>) and restart host to activate live replication.
          </div>
        )}

        {status && (
          <>
            <div className="muted" style={{ fontSize: "11px" }}>
              Replicated: <strong>{status.replicated_count}</strong> · Snapshots:{" "}
              <strong>{status.snapshots_processed}</strong> · Reconciliations:{" "}
              <strong>{status.reconciliation_count}</strong> (last{" "}
              {status.last_reconciliation_error.toFixed(3)}m) · Rejected RPCs:{" "}
              <strong>{status.rejected_rpcs}</strong>
            </div>

            <div style={{ display: "flex", gap: "8px", flexWrap: "wrap", alignItems: "center" }}>
              <label className="checkbox-row" style={{ fontSize: "11px" }}>
                <input
                  type="checkbox"
                  checked={status.draw_gizmos}
                  disabled={busy}
                  onChange={(e) => void toggleDebug({ draw_gizmos: e.target.checked })}
                />
                <span>Gizmos</span>
              </label>
              <label className="checkbox-row" style={{ fontSize: "11px" }}>
                <input
                  type="checkbox"
                  checked={status.draw_relevancy}
                  disabled={busy}
                  onChange={(e) => void toggleDebug({ draw_relevancy: e.target.checked })}
                />
                <span>Relevancy</span>
              </label>
              <label style={{ fontSize: "11px", display: "flex", gap: "4px", alignItems: "center" }}>
                <span>PIE clients</span>
                <input
                  type="number"
                  className="text-input"
                  style={{ width: "48px" }}
                  min={0}
                  max={4}
                  value={status.pie_loopback_clients_override ?? assetConfig?.pie_loopback_clients ?? 1}
                  disabled={busy || pieActive}
                  onChange={(e) =>
                    void toggleDebug({
                      pie_loopback_clients: Math.max(0, Math.min(4, Number(e.target.value) || 0)),
                    })
                  }
                />
              </label>
            </div>

            <div>
              <div className="muted" style={{ fontSize: "11px", marginBottom: "4px" }}>
                Network Conditioner (live synthetic latency / loss)
              </div>
              <div style={{ display: "flex", gap: "4px", flexWrap: "wrap", marginBottom: "6px" }}>
                {NET_CONDITIONER_PRESETS.map((preset) => (
                  <button
                    key={preset.id}
                    type="button"
                    className="ghost-btn"
                    style={{ fontSize: "11px", padding: "2px 6px" }}
                    disabled={busy}
                    onClick={() =>
                      void applyConditioner({
                        ...preset.config,
                        seed: status.conditioner.seed,
                      })
                    }
                  >
                    {preset.label}
                  </button>
                ))}
              </div>
              <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "4px", fontSize: "11px" }}>
                <label>
                  Latency (ms): {status.conditioner.latency_ms.toFixed(0)}
                  <input
                    type="range"
                    min={0}
                    max={400}
                    step={5}
                    value={status.conditioner.latency_ms}
                    onChange={(e) =>
                      void applyConditioner({
                        ...status.conditioner,
                        enabled: true,
                        latency_ms: Number(e.target.value),
                      })
                    }
                  />
                </label>
                <label>
                  Loss: {formatLossPercent(status.conditioner.packet_loss)}
                  <input
                    type="range"
                    min={0}
                    max={0.5}
                    step={0.01}
                    value={status.conditioner.packet_loss}
                    onChange={(e) =>
                      void applyConditioner({
                        ...status.conditioner,
                        enabled: true,
                        packet_loss: Number(e.target.value),
                      })
                    }
                  />
                </label>
              </div>
            </div>

            {status.peers.length > 0 && (
              <div style={{ fontSize: "11px" }}>
                <div className="muted">Connected Peers ({status.peers.length})</div>
                {status.peers.map((peer) => (
                  <div
                    key={`${peer.client_id}-${peer.address}`}
                    style={{
                      display: "flex",
                      justifyContent: "space-between",
                      gap: "6px",
                      padding: "2px 0",
                      borderBottom: "1px solid var(--border-subtle, #2a2f3a)",
                    }}
                  >
                    <span>
                      <strong>{peer.name}</strong> {peer.simulated ? "(PIE)" : ""}
                    </span>
                    <span>
                      {peer.rtt_ms.toFixed(1)}ms · {formatLossPercent(peer.packet_loss)} ·{" "}
                      {formatBandwidth(peer.tx_bytes_per_sec)}
                    </span>
                  </div>
                ))}
              </div>
            )}

            {status.active && (
              <div style={{ display: "flex", gap: "4px", alignItems: "center", flexWrap: "wrap" }}>
                <input
                  className="text-input"
                  style={{ width: "80px" }}
                  value={rpcName}
                  onChange={(e) => setRpcName(e.target.value)}
                  placeholder="RPC name"
                />
                <select
                  className="select-input"
                  value={rpcTarget}
                  onChange={(e) => setRpcTarget(e.target.value)}
                >
                  <option value="all">All Clients</option>
                  <option value="server">Server</option>
                </select>
                <input
                  className="text-input"
                  style={{ flex: 1, minWidth: "60px" }}
                  value={rpcArg}
                  onChange={(e) => setRpcArg(e.target.value)}
                  placeholder="Arg"
                />
                <button
                  type="button"
                  className="primary"
                  disabled={busy}
                  onClick={() => void sendTestRpc()}
                >
                  Send RPC
                </button>
              </div>
            )}

            {status.recent_rpcs.length > 0 && (
              <div style={{ fontSize: "11px", maxHeight: "90px", overflowY: "auto" }}>
                <div className="muted">Recent RPCs</div>
                {status.recent_rpcs.slice(-6).reverse().map((entry, idx) => (
                  <div key={`${entry.tick}-${entry.name}-${idx}`}>
                    <code>[{entry.direction}]</code> t{entry.tick} <strong>{entry.name}</strong>{" "}
                    <span className="muted">{entry.summary}</span>
                  </div>
                ))}
              </div>
            )}
          </>
        )}

        {assetConfig && assetPath && (
          <div style={{ borderTop: "1px solid var(--border-subtle, #2a2f3a)", paddingTop: "6px", display: "grid", gap: "4px", fontSize: "11px" }}>
            <strong>Profile Asset: {assetPath}</strong>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "4px" }}>
              <label>
                Tick Hz
                <input
                  type="number"
                  className="text-input"
                  min={10}
                  max={128}
                  disabled={pieActive}
                  value={assetConfig.tick_rate}
                  onChange={(e) =>
                    setAssetConfig({ ...assetConfig, tick_rate: Number(e.target.value) || 60 })
                  }
                />
              </label>
              <label>
                Snapshot Hz
                <input
                  type="number"
                  className="text-input"
                  min={5}
                  max={128}
                  disabled={pieActive}
                  value={assetConfig.snapshot_rate}
                  onChange={(e) =>
                    setAssetConfig({ ...assetConfig, snapshot_rate: Number(e.target.value) || 20 })
                  }
                />
              </label>
              <label>
                Interp Delay (ms)
                <input
                  type="number"
                  className="text-input"
                  min={0}
                  max={1000}
                  disabled={pieActive}
                  value={assetConfig.prediction.interpolation_delay_ms}
                  onChange={(e) =>
                    setAssetConfig({
                      ...assetConfig,
                      prediction: {
                        ...assetConfig.prediction,
                        interpolation_delay_ms: Number(e.target.value) || 0,
                      },
                    })
                  }
                />
              </label>
              <label>
                Max Clients
                <input
                  type="number"
                  className="text-input"
                  min={1}
                  max={256}
                  disabled={pieActive}
                  value={assetConfig.max_clients}
                  onChange={(e) =>
                    setAssetConfig({ ...assetConfig, max_clients: Number(e.target.value) || 16 })
                  }
                />
              </label>
            </div>
            <div style={{ display: "flex", gap: "6px", alignItems: "center" }}>
              <button
                type="button"
                className="primary"
                disabled={busy || pieActive}
                onClick={() => void saveNetAsset()}
              >
                Save .net.ron
              </button>
              {assetMsg && <span className="muted">{assetMsg}</span>}
            </div>
          </div>
        )}
      </div>
    </section>
  );
}
