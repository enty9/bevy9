import test from "node:test";
import assert from "node:assert/strict";

import {
  clampConditioner,
  formatBandwidth,
  formatLossPercent,
  hasNetworkComponent,
  NET_CONDITIONER_PRESETS,
  NET_SESSION_TYPE,
  NETWORK_VIEW_TYPE,
  parseIntField,
  PREDICTED_CONTROLLER_TYPE,
  REPLICATED_STATE_TYPE,
  REPLICATED_TYPE,
  validateNetConfig,
} from "../src/lib/networking.ts";
import {
  buildDefaultValueForType,
  isHiddenEditorComponent,
} from "../src/lib/schemaDefaults.ts";

test("detects networking components for inspector debugger mounting", () => {
  assert.equal(hasNetworkComponent(["bevy_transform::components::transform::Transform"]), false);
  assert.equal(hasNetworkComponent([NET_SESSION_TYPE]), true);
  assert.equal(hasNetworkComponent([REPLICATED_TYPE]), true);
});

test("formats bandwidth and packet loss safely including edge values", () => {
  assert.equal(formatBandwidth(0), "0 B/s");
  assert.equal(formatBandwidth(-5), "0 B/s");
  assert.equal(formatBandwidth(512), "512 B/s");
  assert.equal(formatBandwidth(2560), "2.5 KB/s");
  assert.equal(formatLossPercent(0), "0.0%");
  assert.equal(formatLossPercent(0.125), "12.5%");
  assert.equal(formatLossPercent(2.0), "100.0%");
});

test("validates .net.ron profile bounds and clamps conditioner presets", () => {
  const valid = {
    schema_version: 1,
    name: "Arena",
    default_role: "listen_server",
    tick_rate: 60,
    snapshot_rate: 20,
    max_clients: 16,
    default_port: 7777,
    mtu_bytes: 1200,
    peer_timeout_secs: 10,
    heartbeat_interval_secs: 1,
    snapshot_history_size: 64,
    player_prefab: null,
    prediction: {
      enabled: true,
      max_prediction_ticks: 64,
      input_redundancy: 4,
      interpolation_delay_ms: 80,
      max_extrapolation_ms: 100,
      reconciliation_threshold: 0.02,
    },
    conditioner: {
      enabled: false,
      latency_ms: 0,
      jitter_ms: 0,
      packet_loss: 0,
      duplicate_chance: 0,
      seed: 1,
    },
    rpc_policies: [],
    pie_loopback_clients: 1,
  };
  assert.deepEqual(validateNetConfig(valid), []);

  const invalid = {
    ...valid,
    name: "   ",
    tick_rate: 30,
    snapshot_rate: 60,
    default_port: 80,
    mtu_bytes: 200,
    conditioner: { ...valid.conditioner, packet_loss: 0.99 },
  };
  const errs = validateNetConfig(invalid);
  assert.ok(errs.length >= 5, `expected >= 5 validation errors, got ${errs.length}`);

  const clamped = clampConditioner({
    enabled: true,
    latency_ms: 9999,
    jitter_ms: -50,
    packet_loss: 1.5,
    duplicate_chance: 0.9,
    seed: 0,
  });
  assert.equal(clamped.latency_ms, 2000);
  assert.equal(clamped.jitter_ms, 0);
  assert.equal(clamped.packet_loss, 0.95);
  assert.equal(clamped.duplicate_chance, 0.5);
  assert.equal(clamped.seed, 1);

  assert.ok(NET_CONDITIONER_PRESETS.length >= 4);
});

test("parseIntField preserves explicit zero and schemaDefaults configures engine_net components", () => {
  assert.equal(parseIntField("0", 100), 0);
  assert.equal(parseIntField(" 0 ", 100), 0);
  assert.equal(parseIntField("", 100), 100);
  assert.equal(parseIntField("not-a-num", 100), 100);
  assert.equal(parseIntField("42.6", 100), 43);

  assert.equal(isHiddenEditorComponent("engine_net::prediction::PredictedKinematics"), true);
  assert.equal(isHiddenEditorComponent(NET_SESSION_TYPE), false);
  for (const typePath of [
    NET_SESSION_TYPE,
    REPLICATED_TYPE,
    REPLICATED_STATE_TYPE,
    PREDICTED_CONTROLLER_TYPE,
    NETWORK_VIEW_TYPE,
  ]) {
    const def = buildDefaultValueForType(typePath, null);
    assert.ok(
      def && typeof def === "object",
      `expected curated object default for ${typePath}`,
    );
  }
});
