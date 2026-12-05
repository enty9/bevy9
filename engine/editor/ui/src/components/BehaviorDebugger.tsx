import { useEffect, useState } from "react";
import type { BrpClient } from "../protocol/brpClient";

const TREE_TRACE = "engine_navigation::behavior::BehaviorTrace";
const MOTION = "engine_navigation::agent::NavAgentState";

/** Poll only the selected agent while PIE is active (including manual steps).
 * Schedule the next BRP request after settlement so slow hosts never queue polls. */
export function BehaviorDebugger({ client, entity }: { client: BrpClient; entity: number }) {
  const [snapshot, setSnapshot] = useState<{ status: string; node?: string; motion?: string }>();
  useEffect(() => {
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const reply = await client.getComponents(entity, [TREE_TRACE, MOTION]);
        const components = reply.components ?? reply;
        const trace = components[TREE_TRACE] as { status: string; active_node: string } | undefined;
        const motion = components[MOTION] as { status: string } | undefined;
        if (active) setSnapshot(trace
          ? { status: trace.status, node: trace.active_node, motion: motion?.status }
          : { status: "Navigation unavailable — check Project Settings" });
      } catch (error) {
        if (active) setSnapshot({ status: String(error) });
      } finally {
        if (active) timer = setTimeout(() => void poll(), 200);
      }
    };
    void poll();
    return () => { active = false; clearTimeout(timer); };
  }, [client, entity]);
  return <section className="component-card" aria-label="Behavior debugger">
    <strong>Behavior debugger</strong>
    <div>Tree: {snapshot?.status ?? "Connecting…"}</div>
    {snapshot?.node && <div>Active node: <code>{snapshot.node}</code></div>}
    {snapshot?.motion && <div>Motion: {snapshot.motion}</div>}
  </section>;
}
