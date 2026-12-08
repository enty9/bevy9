export {
  hasNetworkComponent,
  NET_SESSION_TYPE,
  NETWORK_VIEW_TYPE,
  PREDICTED_CONTROLLER_TYPE,
  REPLICATED_STATE_TYPE,
  REPLICATED_TYPE,
} from "./networkingMeta.ts";

export type NetRole = "offline" | "server" | "client" | "listen_server";
export type NetChannelKind = "unreliable" | "reliable_ordered" | "reliable_unordered";
export type RpcAuthority = "any_client" | "owner_only" | "server_only";

export interface ConditionerConfig {
  enabled: boolean;
  latency_ms: number;
  jitter_ms: number;
  packet_loss: number;
  duplicate_chance: number;
  seed: number;
}

export interface PredictionConfig {
  enabled: boolean;
  max_prediction_ticks: number;
  input_redundancy: number;
  interpolation_delay_ms: number;
  max_extrapolation_ms: number;
  reconciliation_threshold: number;
}

export interface RpcPolicyEntry {
  name: string;
  authority: RpcAuthority;
  channel: NetChannelKind;
  max_per_second: number;
}

export interface NetConfigAsset {
  schema_version: number;
  name: string;
  default_role: NetRole;
  tick_rate: number;
  snapshot_rate: number;
  max_clients: number;
  default_port: number;
  mtu_bytes: number;
  peer_timeout_secs: number;
  heartbeat_interval_secs: number;
  snapshot_history_size: number;
  player_prefab: string | null;
  prediction: PredictionConfig;
  conditioner: ConditionerConfig;
  rpc_policies: RpcPolicyEntry[];
  pie_loopback_clients: number;
}

export interface PeerTelemetry {
  client_id: number;
  name: string;
  address: string;
  simulated: boolean;
  rtt_ms: number;
  jitter_ms: number;
  packet_loss: number;
  tx_bytes_per_sec: number;
  rx_bytes_per_sec: number;
  packets_sent: number;
  packets_received: number;
  retransmissions: number;
  acked_snapshot_tick: number | null;
  acked_input_tick: number | null;
}

export interface RpcLogEntry {
  tick: number;
  direction: string;
  name: string;
  sender: number | null;
  entity_net_id: number | null;
  summary: string;
}

export interface NetStatusPayload {
  enabled: boolean;
  active: boolean;
  role: NetRole;
  local_address: string | null;
  local_client_id: number | null;
  connected: boolean;
  tick: number;
  tick_rate: number;
  snapshot_rate: number;
  replicated_count: number;
  snapshots_processed: number;
  reconciliation_count: number;
  last_reconciliation_error: number;
  max_reconciliation_error: number;
  rejected_rpcs: number;
  peers: PeerTelemetry[];
  recent_rpcs: RpcLogEntry[];
  conditioner: ConditionerConfig;
  draw_gizmos: boolean;
  draw_relevancy: boolean;
  draw_reconciliation: boolean;
  pie_loopback_clients_override: number | null;
  role_override: NetRole | null;
}

export interface NetAssetPayload {
  uuid: string | null;
  path: string;
  config: NetConfigAsset;
}

export interface NetConditionerPreset {
  id: string;
  label: string;
  config: Omit<ConditionerConfig, "seed">;
}

export const NET_CONDITIONER_PRESETS: readonly NetConditionerPreset[] = [
  {
    id: "lan",
    label: "LAN (0ms)",
    config: { enabled: false, latency_ms: 0, jitter_ms: 0, packet_loss: 0, duplicate_chance: 0 },
  },
  {
    id: "broadband",
    label: "Broadband (30ms)",
    config: { enabled: true, latency_ms: 30, jitter_ms: 5, packet_loss: 0.01, duplicate_chance: 0 },
  },
  {
    id: "lossy_wifi",
    label: "Lossy Wi-Fi (65ms / 8%)",
    config: { enabled: true, latency_ms: 65, jitter_ms: 18, packet_loss: 0.08, duplicate_chance: 0.02 },
  },
  {
    id: "bad_mobile",
    label: "Bad Mobile (140ms / 18%)",
    config: { enabled: true, latency_ms: 140, jitter_ms: 40, packet_loss: 0.18, duplicate_chance: 0.05 },
  },
];

export function formatBandwidth(bytesPerSec: number): string {
  if (!Number.isFinite(bytesPerSec) || bytesPerSec <= 0) {
    return "0 B/s";
  }
  if (bytesPerSec < 1024) {
    return `${Math.round(bytesPerSec)} B/s`;
  }
  return `${(bytesPerSec / 1024).toFixed(1)} KB/s`;
}

export function formatLossPercent(ratio: number): string {
  if (!Number.isFinite(ratio) || ratio <= 0) {
    return "0.0%";
  }
  return `${(Math.min(1, ratio) * 100).toFixed(1)}%`;
}

export function validateNetConfig(config: NetConfigAsset): string[] {
  const errors: string[] = [];
  if (!config.name.trim()) {
    errors.push("Profile name must not be empty");
  }
  if (config.tick_rate < 10 || config.tick_rate > 128) {
    errors.push("tick_rate must be between 10 and 128 Hz");
  }
  if (config.snapshot_rate < 5 || config.snapshot_rate > config.tick_rate) {
    errors.push(`snapshot_rate must be between 5 and tick_rate (${config.tick_rate})`);
  }
  if (config.max_clients < 1 || config.max_clients > 256) {
    errors.push("max_clients must be between 1 and 256");
  }
  if (config.default_port < 1024 || config.default_port > 65535) {
    errors.push("default_port must be between 1024 and 65535");
  }
  if (config.mtu_bytes < 512 || config.mtu_bytes > 1472) {
    errors.push("mtu_bytes must be between 512 and 1472");
  }
  if (config.prediction.interpolation_delay_ms < 0 || config.prediction.interpolation_delay_ms > 1000) {
    errors.push("interpolation_delay_ms must be between 0 and 1000 ms");
  }
  if (config.prediction.max_prediction_ticks < 4 || config.prediction.max_prediction_ticks > 256) {
    errors.push("max_prediction_ticks must be between 4 and 256");
  }
  if (config.conditioner.packet_loss < 0 || config.conditioner.packet_loss > 0.95) {
    errors.push("packet_loss must be between 0.0 and 0.95");
  }
  return errors;
}

export function parseIntField(raw: string, fallback: number): number {
  const trimmed = raw.trim();
  if (!trimmed) {
    return fallback;
  }
  const parsed = Number(trimmed);
  return Number.isFinite(parsed) ? Math.round(parsed) : fallback;
}

export function clampConditioner(cond: ConditionerConfig): ConditionerConfig {
  return {
    enabled: Boolean(cond.enabled),
    latency_ms: Math.max(0, Math.min(2000, Number(cond.latency_ms) || 0)),
    jitter_ms: Math.max(0, Math.min(1000, Number(cond.jitter_ms) || 0)),
    packet_loss: Math.max(0, Math.min(0.95, Number(cond.packet_loss) || 0)),
    duplicate_chance: Math.max(0, Math.min(0.5, Number(cond.duplicate_chance) || 0)),
    seed: Math.max(1, Math.trunc(Number(cond.seed) || 1)),
  };
}
