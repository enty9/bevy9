import { useEffect, useState } from "react";
import type { BrpClient } from "../protocol/brpClient";
import {
  FLOATING_ORIGIN_STATE_TYPE,
  formatOriginVec3,
  parseFloatingOriginTelemetry,
  type FloatingOriginTelemetry,
} from "../lib/floatingOrigin";

/** Poll only the selected FloatingOrigin entity while PIE is active (including manual steps).
 * Schedule the next BRP request after settlement so slow hosts never queue polls. */
export function FloatingOriginDebugger({
  client,
  entity,
}: {
  client: BrpClient;
  entity: number;
}) {
  const [telemetry, setTelemetry] = useState<FloatingOriginTelemetry | null>(null);
  const [unavailable, setUnavailable] = useState(false);
  const [statusError, setStatusError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const poll = async () => {
      try {
        const reply = await client.getComponents(entity, [FLOATING_ORIGIN_STATE_TYPE]);
        const components = reply.components ?? reply;
        const parsed = parseFloatingOriginTelemetry(
          components[FLOATING_ORIGIN_STATE_TYPE],
        );
        if (active) {
          setTelemetry(parsed);
          setUnavailable(parsed === null);
          setStatusError(null);
        }
      } catch (error) {
        if (active) {
          setStatusError(String(error));
        }
      } finally {
        if (active) {
          timer = setTimeout(() => void poll(), 200);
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
  }, [client, entity]);

  return (
    <section className="component-card" aria-label="Floating origin telemetry">
      <strong>Floating origin</strong>
      {statusError ? (
        <div>{statusError}</div>
      ) : unavailable ? (
        <div>Floating origin telemetry unavailable — check Project Settings</div>
      ) : !telemetry ? (
        <div>Connecting…</div>
      ) : (
        <>
          {!telemetry.active && (
            <div>
              Inactive — not driving shifts (check World Partition in Project Settings, threshold
              &gt; 0, OriginPinned, or another active FloatingOrigin)
            </div>
          )}
          <div>
            Origin offset: <code>{formatOriginVec3(telemetry.origin_offset)}</code>
          </div>
          <div>
            World position: <code>{formatOriginVec3(telemetry.world_position)}</code>
          </div>
          <div>Shifts: {telemetry.shift_count}</div>
        </>
      )}
    </section>
  );
}
