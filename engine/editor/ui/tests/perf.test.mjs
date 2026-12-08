import assert from "node:assert/strict";
import test from "node:test";
import {
  createMetricsStore,
  DEFAULT_FRAME_METRICS,
} from "../src/lib/metricsStore.ts";
import { ThumbnailLruCache } from "../src/lib/thumbnailCache.ts";
import {
  formatBrushBanner,
  isSameTerrainToolState,
} from "../src/lib/terrainFoliageMeta.ts";
import {
  BrpClient,
  clearRegistrySchemaCache,
} from "../src/protocol/brpClient.ts";
import {
  EditorIpcClient,
  INITIAL_RECONNECT_BACKOFF_MS,
  MAX_RECONNECT_BACKOFF_MS,
} from "../src/protocol/ipcClient.ts";
import { FRAME_HEADER_BYTES, PROTOCOL_VERSION } from "../src/protocol/types.ts";

function makeJsonRpcResponse(id, result) {
  return new Response(
    JSON.stringify({ jsonrpc: "2.0", id, result }),
    { status: 200, headers: { "Content-Type": "application/json" } },
  );
}

function makeJsonRpcError(id, code, message) {
  return new Response(
    JSON.stringify({ jsonrpc: "2.0", id, error: { code, message } }),
    { status: 200, headers: { "Content-Type": "application/json" } },
  );
}

function encodeTestViewportFrame(width, height, frameId = 1) {
  const payloadLen = width * height * 4;
  const buffer = new ArrayBuffer(FRAME_HEADER_BYTES + payloadLen);
  const view = new DataView(buffer);
  view.setUint8(0, 0x42); // B
  view.setUint8(1, 0x56); // V
  view.setUint8(2, 0x39); // 9
  view.setUint8(3, 0x46); // F
  view.setUint32(4, PROTOCOL_VERSION, true);
  view.setBigUint64(8, BigInt(frameId), true);
  view.setUint32(16, width, true);
  view.setUint32(20, height, true);
  view.setUint8(24, 1); // RGBA8 sRGB
  return buffer;
}

test("metricsStore notifies only subscribed listeners and skips identical snapshots", () => {
  const store = createMetricsStore();
  assert.deepEqual(store.getSnapshot(), DEFAULT_FRAME_METRICS);

  let notificationsA = 0;
  let notificationsB = 0;
  let unrelatedState = 0;

  const unsubA = store.subscribe(() => {
    notificationsA += 1;
  });
  const unsubB = store.subscribe(() => {
    notificationsB += 1;
  });

  // Identical zero snapshot does not notify.
  store.setMetrics({ ...DEFAULT_FRAME_METRICS });
  assert.equal(notificationsA, 0);
  assert.equal(notificationsB, 0);

  // Distinct update notifies both active subscribers.
  store.setMetrics({
    fps: 60,
    frame_time_ms: 16.6,
    entity_count: 120,
    scene_entity_count: 42,
  });
  assert.equal(notificationsA, 1);
  assert.equal(notificationsB, 1);
  assert.equal(store.getSnapshot().fps, 60);
  assert.equal(store.getSnapshot().scene_entity_count, 42);
  assert.equal(unrelatedState, 0);

  // Duplicate values with a fresh object reference do not trigger re-renders.
  store.setMetrics({
    fps: 60,
    frame_time_ms: 16.6,
    entity_count: 120,
    scene_entity_count: 42,
  });
  assert.equal(notificationsA, 1);
  assert.equal(notificationsB, 1);

  // Unsubscribing A leaves only B receiving updates.
  unsubA();
  store.setMetrics({
    fps: 120,
    frame_time_ms: 8.3,
    entity_count: 125,
    scene_entity_count: 44,
  });
  assert.equal(notificationsA, 1);
  assert.equal(notificationsB, 2);

  // Resetting returns to default and notifies once; second reset is a no-op.
  store.reset();
  assert.equal(notificationsB, 3);
  assert.deepEqual(store.getSnapshot(), DEFAULT_FRAME_METRICS);
  store.reset();
  assert.equal(notificationsB, 3);
  unsubB();
});

test("BrpClient getRegistrySchema caches per session key and falls back from engine.registry.schema to registry.schema", async () => {
  clearRegistrySchemaCache();
  const originalFetch = globalThis.fetch;
  const calls = [];

  try {
    globalThis.fetch = async (url, init) => {
      const body = JSON.parse(String(init?.body ?? "{}"));
      calls.push({ url: String(url), method: body.method, id: body.id });
      if (url === "http://127.0.0.1:19001" && body.method === "engine.registry.schema") {
        return makeJsonRpcResponse(body.id, {
          "bevy_transform::components::transform::Transform": { shortPath: "Transform" },
        });
      }
      if (url === "http://127.0.0.1:19002" && body.method === "engine.registry.schema") {
        return makeJsonRpcError(body.id, -32601, "Method not found");
      }
      if (url === "http://127.0.0.1:19002" && body.method === "registry.schema") {
        return makeJsonRpcResponse(body.id, {
          "bevy_ecs::name::Name": { shortPath: "Name" },
        });
      }
      throw new Error(`Unexpected call: ${url} ${body.method}`);
    };

    // 1. New host: calls engine.registry.schema once and caches across reconnect/repeat calls.
    const clientA = new BrpClient("http://127.0.0.1:19001", "host-a:pid-1");
    const [s1, s2] = await Promise.all([
      clientA.getRegistrySchema(),
      clientA.getRegistrySchema(),
    ]);
    const s3 = await new BrpClient("http://127.0.0.1:19001", "host-a:pid-1").getRegistrySchema();
    assert.equal(s1, s2);
    assert.equal(s1, s3);
    assert.equal(
      calls.filter((c) => c.url === "http://127.0.0.1:19001").length,
      1,
    );
    assert.equal(calls[0].method, "engine.registry.schema");

    // 2. Host restart with new PID uses a distinct cache key and fetches fresh schema.
    const clientARestarted = new BrpClient("http://127.0.0.1:19001", "host-a:pid-2");
    await clientARestarted.getRegistrySchema();
    assert.equal(
      calls.filter((c) => c.url === "http://127.0.0.1:19001").length,
      2,
    );

    // 3. Older host: falls back cleanly from engine.registry.schema -> registry.schema and caches.
    const clientLegacy = new BrpClient("http://127.0.0.1:19002");
    const legacySchema = await clientLegacy.getRegistrySchema();
    assert.equal(legacySchema["bevy_ecs::name::Name"]?.shortPath, "Name");
    const legacyCalls = calls.filter((c) => c.url === "http://127.0.0.1:19002");
    assert.deepEqual(
      legacyCalls.map((c) => c.method),
      ["engine.registry.schema", "registry.schema"],
    );

    // Repeat call hits cache with zero extra requests.
    const legacyCached = await clientLegacy.getRegistrySchema();
    assert.equal(legacyCached, legacySchema);
    assert.equal(calls.filter((c) => c.url === "http://127.0.0.1:19002").length, 2);
  } finally {
    globalThis.fetch = originalFetch;
    clearRegistrySchemaCache();
  }
});

test("BrpClient getAssetThumbnails batches via engine.asset.thumbnails and falls back with bounded parallelism", async () => {
  clearRegistrySchemaCache();
  const originalFetch = globalThis.fetch;

  try {
    // 1. Modern host supporting engine.asset.thumbnails ({ thumbnails: Record<...> }).
    const batchCalls = [];
    globalThis.fetch = async (_url, init) => {
      const body = JSON.parse(String(init?.body ?? "{}"));
      batchCalls.push(body);
      assert.equal(body.method, "engine.asset.thumbnails");
      const thumbnails = {};
      for (const uuid of body.params.uuids) {
        thumbnails[uuid] = {
          uuid,
          ready: true,
          data_url: `data:image/png;base64,${uuid}`,
        };
      }
      return makeJsonRpcResponse(body.id, { thumbnails });
    };

    const modernClient = new BrpClient("http://127.0.0.1:19010");
    assert.deepEqual(await modernClient.getAssetThumbnails([]), {});
    assert.equal(batchCalls.length, 0);

    const batched = await modernClient.getAssetThumbnails(["u1", "u2", "u1", "u3"]);
    assert.equal(batchCalls.length, 1);
    assert.deepEqual(batchCalls[0].params.uuids, ["u1", "u2", "u3"]);
    assert.equal(batched.u1.data_url, "data:image/png;base64,u1");
    assert.equal(batched.u3.ready, true);

    // 2. Older host returning -32601 for engine.asset.thumbnails -> bounded parallel fallback.
    let activeRequests = 0;
    let maxConcurrent = 0;
    const legacyMethods = [];
    globalThis.fetch = async (_url, init) => {
      const body = JSON.parse(String(init?.body ?? "{}"));
      legacyMethods.push(body.method);
      if (body.method === "engine.asset.thumbnails") {
        return makeJsonRpcError(body.id, -32601, "Method not found");
      }
      activeRequests += 1;
      maxConcurrent = Math.max(maxConcurrent, activeRequests);
      await new Promise((resolve) => setTimeout(resolve, 10));
      activeRequests -= 1;
      return makeJsonRpcResponse(body.id, {
        uuid: body.params.uuid,
        ready: true,
        data_url: `data:image/png;base64,fallback-${body.params.uuid}`,
      });
    };

    const legacyClient = new BrpClient("http://127.0.0.1:19011");
    const ids = Array.from({ length: 12 }, (_, i) => `asset-${i}`);
    const fallbackRes = await legacyClient.getAssetThumbnails(ids);
    assert.equal(Object.keys(fallbackRes).length, 12);
    assert.equal(fallbackRes["asset-7"].data_url, "data:image/png;base64,fallback-asset-7");
    assert.ok(maxConcurrent <= 6, `expected concurrency <= 6, got ${maxConcurrent}`);
    assert.equal(legacyMethods[0], "engine.asset.thumbnails");
    assert.equal(
      legacyMethods.filter((m) => m === "engine.asset.thumbnail").length,
      12,
    );
  } finally {
    globalThis.fetch = originalFetch;
    clearRegistrySchemaCache();
  }
});

test("BrpClient call() and getComponents() pass AbortSignal through to fetch", async () => {
  const originalFetch = globalThis.fetch;
  const seenSignals = [];

  try {
    globalThis.fetch = async (_url, init) => {
      seenSignals.push(init?.signal);
      if (init?.signal?.aborted) {
        const abortErr = new Error("The operation was aborted");
        abortErr.name = "AbortError";
        throw abortErr;
      }
      const body = JSON.parse(String(init?.body ?? "{}"));
      return makeJsonRpcResponse(body.id, { components: {} });
    };

    const client = new BrpClient("http://127.0.0.1:19020");
    const c1 = new AbortController();
    await client.getComponents(42, ["bevy_ecs::name::Name"], false, c1.signal);
    assert.equal(seenSignals[0], c1.signal);

    const c2 = new AbortController();
    c2.abort();
    await assert.rejects(
      () => client.call("world.get_components", { entity: 42 }, c2.signal),
      (err) => err instanceof Error && err.name === "AbortError",
    );
    assert.equal(seenSignals[1], c2.signal);
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("EditorIpcClient uses fast 50ms backoff, sends set_viewport_paused, and skips frame decode with no listeners", () => {
  const originalWebSocket = globalThis.WebSocket;
  const originalSetTimeout = globalThis.setTimeout;
  const originalClearTimeout = globalThis.clearTimeout;

  const createdSockets = [];
  const scheduledTimers = [];

  class FakeWebSocket {
    static OPEN = 1;
    static CLOSED = 3;
    readyState = 0;
    binaryType = "blob";
    sent = [];
    onopen = null;
    onmessage = null;
    onclose = null;
    onerror = null;

    constructor(url) {
      this.url = url;
      createdSockets.push(this);
    }

    send(data) {
      this.sent.push(JSON.parse(data));
    }

    close() {
      this.readyState = FakeWebSocket.CLOSED;
    }

    emitOpen() {
      this.readyState = FakeWebSocket.OPEN;
      this.onopen?.();
    }

    emitMessage(data) {
      this.onmessage?.({ data });
    }

    emitClose() {
      this.readyState = FakeWebSocket.CLOSED;
      this.onclose?.();
    }
  }

  let nextTimerId = 1;
  try {
    globalThis.WebSocket = FakeWebSocket;
    globalThis.setTimeout = (fn, delay) => {
      const entry = { id: nextTimerId++, fn, delay, cleared: false };
      scheduledTimers.push(entry);
      return entry.id;
    };
    globalThis.clearTimeout = (id) => {
      const found = scheduledTimers.find((t) => t.id === id);
      if (found) found.cleared = true;
    };

    const client = new EditorIpcClient("ws://127.0.0.1:19999");
    client.connect();
    assert.equal(createdSockets.length, 1);

    // Trigger repeated close events before open to verify 50ms -> 75ms -> 113ms ... capped at 2000ms.
    const observedDelays = [];
    for (let i = 0; i < 12; i += 1) {
      createdSockets[createdSockets.length - 1].emitClose();
      const timer = scheduledTimers[scheduledTimers.length - 1];
      observedDelays.push(timer.delay);
      timer.fn();
    }
    assert.equal(observedDelays[0], INITIAL_RECONNECT_BACKOFF_MS);
    assert.equal(observedDelays[0], 50);
    assert.equal(observedDelays[1], 75);
    assert.equal(observedDelays[2], 113);
    assert.equal(observedDelays[observedDelays.length - 1], MAX_RECONNECT_BACKOFF_MS);

    // Open socket resets backoff and allows sending set_viewport_paused.
    const ws = createdSockets[createdSockets.length - 1];
    ws.emitOpen();
    assert.equal(ws.sent[0].type, "hello");

    client.setViewportPaused(true);
    assert.deepEqual(ws.sent[1], { type: "set_viewport_paused", paused: true });

    client.setViewportPaused(false);
    assert.deepEqual(ws.sent[2], { type: "set_viewport_paused", paused: false });

    // Reconnect while paused re-syncs set_viewport_paused=true after hello.
    client.setViewportPaused(true);
    ws.emitClose();
    const reconnectAfterOpen = scheduledTimers[scheduledTimers.length - 1];
    assert.equal(reconnectAfterOpen.delay, 50);
    reconnectAfterOpen.fn();
    const ws2 = createdSockets[createdSockets.length - 1];
    ws2.emitOpen();
    assert.deepEqual(ws2.sent.map((m) => m.type), ["hello", "set_viewport_paused"]);
    assert.equal(ws2.sent[1].paused, true);

    // Frame decode is skipped completely when frameListeners.size === 0.
    const trappedBuffer = new ArrayBuffer(64);
    let byteLengthAccessed = false;
    Object.defineProperty(trappedBuffer, "byteLength", {
      get() {
        byteLengthAccessed = true;
        return 64;
      },
    });
    ws2.emitMessage(trappedBuffer);
    assert.equal(
      byteLengthAccessed,
      false,
      "decodeViewportFrame must not touch ArrayBuffer when no frame listeners are attached",
    );

    // Once a frame listener subscribes, binary BV9F frames are decoded and delivered.
    const receivedFrames = [];
    const unsubFrame = client.onFrame((frame) => receivedFrames.push(frame));
    ws2.emitMessage(encodeTestViewportFrame(2, 2, 77));
    assert.equal(receivedFrames.length, 1);
    assert.equal(receivedFrames[0].header.frame_id, 77);
    assert.equal(receivedFrames[0].header.width, 2);
    assert.equal(receivedFrames[0].header.height, 2);

    // After unsubscribing, decode is skipped again.
    unsubFrame();
    byteLengthAccessed = false;
    ws2.emitMessage(trappedBuffer);
    assert.equal(byteLengthAccessed, false);

    client.disconnect();
  } finally {
    globalThis.WebSocket = originalWebSocket;
    globalThis.setTimeout = originalSetTimeout;
    globalThis.clearTimeout = originalClearTimeout;
  }
});

test("ThumbnailLruCache enforces capacity, refreshes MRU order, and clears on project switch", () => {
  const cache = new ThumbnailLruCache(2);
  cache.syncProjectRoot("/proj-a");

  const k1 = ThumbnailLruCache.makeKey("/proj-a", "a", "h1");
  const k2 = ThumbnailLruCache.makeKey("/proj-a", "b", "h2");
  const k3 = ThumbnailLruCache.makeKey("/proj-a", "c", "h3");

  cache.set(k1, "data:1");
  cache.set(k2, "data:2");
  assert.equal(cache.get(k1), "data:1"); // Refresh k1 so k2 becomes LRU.
  cache.set(k3, "data:3");

  assert.equal(cache.size, 2);
  assert.equal(cache.has(k1), true);
  assert.equal(cache.has(k2), false);
  assert.equal(cache.has(k3), true);

  // Same project root is a no-op; switching projects clears the cache.
  assert.equal(cache.syncProjectRoot("/proj-a"), false);
  assert.equal(cache.size, 2);
  assert.equal(cache.syncProjectRoot("/proj-b"), true);
  assert.equal(cache.size, 0);
});

test("isSameTerrainToolState skips identical polling payloads and detects brush mutations", () => {
  const base = {
    active: true,
    target: "terrain",
    target_entity: "guid-1",
    auto_resnap_foliage: true,
    terrain_brush: {
      mode: "raise",
      radius: 4,
      strength: 0.5,
      falloff: "smooth",
      layer_index: 0,
      target_height: null,
      noise_scale: 0.25,
      noise_seed: 1337,
    },
    foliage_brush: {
      mode: "paint",
      species_index: 0,
      radius: 4,
      density: 8,
      erase_all_species: false,
      seed: 1,
      max_total_instances: 32768,
    },
  };
  const clone = structuredClone(base);
  assert.equal(isSameTerrainToolState(base, clone), true);
  assert.ok(formatBrushBanner(base)?.includes("Terrain Brush: Raise"));

  const changed = structuredClone(base);
  changed.terrain_brush.radius = 8;
  assert.equal(isSameTerrainToolState(base, changed), false);
});
