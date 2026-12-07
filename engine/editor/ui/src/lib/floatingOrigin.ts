export const FLOATING_ORIGIN_TYPE = "engine_world::origin::FloatingOrigin";
export const FLOATING_ORIGIN_STATE_TYPE = "engine_world::origin::FloatingOriginState";
export const ORIGIN_PINNED_TYPE = "engine_world::origin::OriginPinned";

export interface FloatingOriginTelemetry {
  active: boolean;
  origin_offset: [number, number, number];
  world_position: [number, number, number];
  shift_count: number;
}

function parseTuple3(raw: unknown): [number, number, number] | null {
  if (
    Array.isArray(raw) &&
    raw.length === 3 &&
    raw.every((v) => typeof v === "number" && Number.isFinite(v))
  ) {
    return [raw[0] as number, raw[1] as number, raw[2] as number];
  }
  return null;
}

export function parseFloatingOriginTelemetry(
  raw: unknown,
): FloatingOriginTelemetry | null {
  if (!raw || typeof raw !== "object") {
    return null;
  }
  const obj = raw as Record<string, unknown>;
  const origin_offset = parseTuple3(obj.origin_offset);
  const world_position = parseTuple3(obj.world_position);
  if (
    typeof obj.active !== "boolean" ||
    !origin_offset ||
    !world_position ||
    typeof obj.shift_count !== "number" ||
    !Number.isFinite(obj.shift_count) ||
    obj.shift_count < 0
  ) {
    return null;
  }
  return {
    active: obj.active,
    origin_offset,
    world_position,
    shift_count: Math.trunc(obj.shift_count),
  };
}

export function formatOriginVec3(vec: [number, number, number]): string {
  return `(${vec[0].toFixed(2)}, ${vec[1].toFixed(2)}, ${vec[2].toFixed(2)})`;
}
