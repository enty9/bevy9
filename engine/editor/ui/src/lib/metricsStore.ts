import type { FrameMetrics } from "../protocol/types.ts";

/** Default zeroed frame metrics snapshot before the first host update arrives. */
export const DEFAULT_FRAME_METRICS: FrameMetrics = {
  fps: 0,
  frame_time_ms: 0,
  entity_count: 0,
  scene_entity_count: 0,
};

type MetricsListener = () => void;

/** External subscription store isolating high-frequency WS frame metrics from `<App>`. */
export interface MetricsStore {
  getSnapshot: () => FrameMetrics;
  setMetrics: (next: FrameMetrics) => void;
  reset: () => void;
  subscribe: (listener: MetricsListener) => () => void;
}

/** Creates an isolated `useSyncExternalStore`-compatible metrics store. */
export function createMetricsStore(
  initial: FrameMetrics = DEFAULT_FRAME_METRICS,
): MetricsStore {
  let snapshot: FrameMetrics = initial;
  const listeners = new Set<MetricsListener>();

  function emit(): void {
    for (const listener of listeners) {
      listener();
    }
  }

  return {
    getSnapshot(): FrameMetrics {
      return snapshot;
    },
    setMetrics(next: FrameMetrics): void {
      if (
        snapshot.fps === next.fps &&
        snapshot.frame_time_ms === next.frame_time_ms &&
        snapshot.entity_count === next.entity_count &&
        snapshot.scene_entity_count === next.scene_entity_count
      ) {
        return;
      }
      snapshot = next;
      emit();
    },
    reset(): void {
      if (snapshot === DEFAULT_FRAME_METRICS) {
        return;
      }
      if (
        snapshot.fps === 0 &&
        snapshot.frame_time_ms === 0 &&
        snapshot.entity_count === 0 &&
        snapshot.scene_entity_count === 0
      ) {
        snapshot = DEFAULT_FRAME_METRICS;
        return;
      }
      snapshot = DEFAULT_FRAME_METRICS;
      emit();
    },
    subscribe(listener: MetricsListener): () => void {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}

/** Singleton frame metrics store updated by WebSocket IPC and read by the Toolbar FPS pill. */
export const metricsStore = createMetricsStore();
