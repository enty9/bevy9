export const NET_SESSION_TYPE = "engine_net::components::NetSession";
export const REPLICATED_TYPE = "engine_net::components::Replicated";
export const REPLICATED_STATE_TYPE = "engine_net::components::ReplicatedState";
export const PREDICTED_CONTROLLER_TYPE = "engine_net::components::PredictedController";
export const NETWORK_VIEW_TYPE = "engine_net::components::NetworkView";

/** Returns `true` when an entity carries any `engine_net` component. */
export function hasNetworkComponent(components: readonly string[]): boolean {
  return components.some(
    (c) =>
      c === NET_SESSION_TYPE ||
      c === REPLICATED_TYPE ||
      c === PREDICTED_CONTROLLER_TYPE ||
      c === NETWORK_VIEW_TYPE,
  );
}
