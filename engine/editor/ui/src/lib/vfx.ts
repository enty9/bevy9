/**
 * Pure TypeScript authoring model, presets, curve/gradient evaluators, and validation
 * for Stage 10.1 `.vfx.ron` GPU particle effects.
 */

export const VFX_EFFECT_VERSION = 1;
export const VFX_FILE_SUFFIX = ".vfx.ron";
export const MIN_VFX_CAPACITY = 64;
export const MAX_VFX_CAPACITY = 1_048_576;

export type VfxSpace = "3d" | "2d";
export type VfxSimSpace = "world" | "local";
export type VfxBlendMode = "alpha" | "additive" | "premultiplied";

export type VfxSpawnShape =
  | { kind: "point" }
  | { kind: "sphere"; radius: number; shell_only: boolean }
  | { kind: "box"; half_extents: [number, number, number] }
  | { kind: "cone"; angle_deg: number; radius: number }
  | { kind: "circle_2d"; radius: number; edge_only: boolean };

export interface FloatCurveKey {
  time: number;
  value: number;
}

export interface FloatCurve {
  keys: FloatCurveKey[];
}

export interface ColorGradientStop {
  time: number;
  color: [number, number, number, number];
}

export interface ColorGradient {
  stops: ColorGradientStop[];
}

export interface CollisionPlane {
  origin: [number, number, number];
  normal: [number, number, number];
}

export type VfxModuleSpec =
  | { kind: "gravity"; acceleration: [number, number, number] }
  | { kind: "drag"; coefficient: number }
  | { kind: "turbulence"; strength: number; frequency: number; scroll_speed: number }
  | { kind: "vortex"; axis: [number, number, number]; strength: number; pull: number }
  | { kind: "size_over_lifetime"; curve: FloatCurve }
  | { kind: "color_over_lifetime"; gradient: ColorGradient }
  | { kind: "velocity_over_lifetime"; curve: FloatCurve }
  | {
      kind: "collision";
      planes: CollisionPlane[];
      collide_scene: boolean;
      restitution: number;
      friction: number;
      kill_on_hit: boolean;
    };

export type VfxModuleKind = VfxModuleSpec["kind"];

export interface VfxEmitterSpec {
  id: string;
  name: string;
  enabled: boolean;
  capacity: number;
  spawn_rate: number;
  burst_count: number;
  burst_interval: number;
  lifetime_min: number;
  lifetime_max: number;
  shape: VfxSpawnShape;
  initial_speed_min: number;
  initial_speed_max: number;
  initial_direction: [number, number, number];
  initial_size_min: number;
  initial_size_max: number;
  initial_rotation_min_deg: number;
  initial_rotation_max_deg: number;
  angular_velocity_min_deg: number;
  angular_velocity_max_deg: number;
  blend_mode: VfxBlendMode;
  texture: string | null;
  modules: VfxModuleSpec[];
}

export interface VfxEffectSpec {
  schema_version: number;
  name: string;
  space: VfxSpace;
  sim_space: VfxSimSpace;
  emitters: VfxEmitterSpec[];
}

export interface VfxValidationError {
  emitter_id: string | null;
  module_index: number | null;
  message: string;
}

export interface VfxModuleCatalogItem {
  kind: VfxModuleKind;
  label: string;
  category: "Forces" | "Curves" | "Collision";
  summary: string;
}

export const VFX_MODULE_CATALOG: VfxModuleCatalogItem[] = [
  {
    kind: "gravity",
    label: "Gravity",
    category: "Forces",
    summary: "Constant directional acceleration in world/local space",
  },
  {
    kind: "drag",
    label: "Aerodynamic Drag",
    category: "Forces",
    summary: "Linear velocity damping over time",
  },
  {
    kind: "turbulence",
    label: "3D Curl Turbulence",
    category: "Forces",
    summary: "Procedural GPU curl noise force field",
  },
  {
    kind: "vortex",
    label: "Vortex Swirl",
    category: "Forces",
    summary: "Tangential swirl and radial pull around an axis",
  },
  {
    kind: "size_over_lifetime",
    label: "Size Over Lifetime",
    category: "Curves",
    summary: "64-sample GPU LUT scaling particle size by normalized age",
  },
  {
    kind: "color_over_lifetime",
    label: "Color Over Lifetime",
    category: "Curves",
    summary: "64-sample RGBA gradient over normalized particle age",
  },
  {
    kind: "velocity_over_lifetime",
    label: "Velocity Over Lifetime",
    category: "Curves",
    summary: "64-sample GPU LUT multiplying velocity across lifetime",
  },
  {
    kind: "collision",
    label: "GPU Collision",
    category: "Collision",
    summary: "Bounce, slide, or kill particles against planes and scene colliders",
  },
];

export function isVfxPath(path: string): boolean {
  return path.trim().toLowerCase().endsWith(VFX_FILE_SUFFIX);
}

export function normalizeVfxPath(raw: string): string | null {
  const cleaned = raw.trim().replace(/\\/g, "/");
  if (
    !cleaned ||
    cleaned.startsWith("/") ||
    cleaned.includes(":") ||
    cleaned.includes("#")
  ) {
    return null;
  }
  const parts = cleaned.split("/").filter((seg) => seg.length > 0 && seg !== ".");
  if (parts.length === 0) {
    return null;
  }
  for (const part of parts) {
    if (part === ".." || part.startsWith(".")) {
      return null;
    }
  }
  const joined = parts.join("/");
  if (
    !joined.toLowerCase().endsWith(VFX_FILE_SUFFIX) ||
    joined.length <= VFX_FILE_SUFFIX.length
  ) {
    return null;
  }
  return joined;
}

export function createDefaultModule(kind: VfxModuleKind): VfxModuleSpec {
  switch (kind) {
    case "gravity":
      return { kind: "gravity", acceleration: [0, -9.81, 0] };
    case "drag":
      return { kind: "drag", coefficient: 0.5 };
    case "turbulence":
      return { kind: "turbulence", strength: 1.5, frequency: 1.2, scroll_speed: 1.0 };
    case "vortex":
      return { kind: "vortex", axis: [0, 1, 0], strength: 2.0, pull: 0.4 };
    case "size_over_lifetime":
      return {
        kind: "size_over_lifetime",
        curve: {
          keys: [
            { time: 0.0, value: 0.4 },
            { time: 0.2, value: 1.0 },
            { time: 1.0, value: 0.0 },
          ],
        },
      };
    case "color_over_lifetime":
      return {
        kind: "color_over_lifetime",
        gradient: {
          stops: [
            { time: 0.0, color: [1.0, 0.92, 0.65, 1.0] },
            { time: 0.65, color: [1.0, 0.42, 0.12, 0.85] },
            { time: 1.0, color: [0.35, 0.1, 0.05, 0.0] },
          ],
        },
      };
    case "velocity_over_lifetime":
      return {
        kind: "velocity_over_lifetime",
        curve: {
          keys: [
            { time: 0.0, value: 1.0 },
            { time: 1.0, value: 0.3 },
          ],
        },
      };
    case "collision":
      return {
        kind: "collision",
        planes: [{ origin: [0, 0, 0], normal: [0, 1, 0] }],
        collide_scene: true,
        restitution: 0.55,
        friction: 0.2,
        kill_on_hit: false,
      };
  }
}

export function createStarterSparks3d(): VfxEffectSpec {
  return {
    schema_version: VFX_EFFECT_VERSION,
    name: "Sparks 3D",
    space: "3d",
    sim_space: "world",
    emitters: [
      {
        id: "sparks",
        name: "Sparks",
        enabled: true,
        capacity: 4096,
        spawn_rate: 180,
        burst_count: 64,
        burst_interval: 0,
        lifetime_min: 0.6,
        lifetime_max: 1.6,
        shape: { kind: "cone", angle_deg: 28, radius: 0.15 },
        initial_speed_min: 2.5,
        initial_speed_max: 5.5,
        initial_direction: [0, 1, 0],
        initial_size_min: 0.07,
        initial_size_max: 0.16,
        initial_rotation_min_deg: 0,
        initial_rotation_max_deg: 360,
        angular_velocity_min_deg: -180,
        angular_velocity_max_deg: 180,
        blend_mode: "additive",
        texture: null,
        modules: [
          createDefaultModule("gravity"),
          createDefaultModule("drag"),
          createDefaultModule("turbulence"),
          createDefaultModule("size_over_lifetime"),
          createDefaultModule("color_over_lifetime"),
          createDefaultModule("collision"),
        ],
      },
    ],
  };
}

export function createStarterFire3d(): VfxEffectSpec {
  return {
    schema_version: VFX_EFFECT_VERSION,
    name: "Campfire 3D",
    space: "3d",
    sim_space: "world",
    emitters: [
      {
        id: "flames",
        name: "Flames",
        enabled: true,
        capacity: 2048,
        spawn_rate: 120,
        burst_count: 0,
        burst_interval: 0,
        lifetime_min: 0.45,
        lifetime_max: 0.95,
        shape: { kind: "sphere", radius: 0.22, shell_only: false },
        initial_speed_min: 0.8,
        initial_speed_max: 1.9,
        initial_direction: [0, 1, 0],
        initial_size_min: 0.25,
        initial_size_max: 0.55,
        initial_rotation_min_deg: 0,
        initial_rotation_max_deg: 360,
        angular_velocity_min_deg: -60,
        angular_velocity_max_deg: 60,
        blend_mode: "additive",
        texture: null,
        modules: [
          { kind: "gravity", acceleration: [0, 2.2, 0] },
          { kind: "turbulence", strength: 1.8, frequency: 2.0, scroll_speed: 2.5 },
          { kind: "vortex", axis: [0, 1, 0], strength: 1.2, pull: 0.4 },
          createDefaultModule("size_over_lifetime"),
          createDefaultModule("color_over_lifetime"),
        ],
      },
      {
        id: "embers",
        name: "Embers",
        enabled: true,
        capacity: 1024,
        spawn_rate: 32,
        burst_count: 16,
        burst_interval: 0,
        lifetime_min: 1.0,
        lifetime_max: 2.4,
        shape: { kind: "sphere", radius: 0.35, shell_only: true },
        initial_speed_min: 1.2,
        initial_speed_max: 2.6,
        initial_direction: [0, 1, 0],
        initial_size_min: 0.04,
        initial_size_max: 0.09,
        initial_rotation_min_deg: 0,
        initial_rotation_max_deg: 0,
        angular_velocity_min_deg: 0,
        angular_velocity_max_deg: 0,
        blend_mode: "additive",
        texture: null,
        modules: [
          { kind: "gravity", acceleration: [0, 0.9, 0] },
          { kind: "turbulence", strength: 2.4, frequency: 1.6, scroll_speed: 1.5 },
          createDefaultModule("color_over_lifetime"),
        ],
      },
    ],
  };
}

export function createStarterSparks2d(): VfxEffectSpec {
  return {
    schema_version: VFX_EFFECT_VERSION,
    name: "Fireflies 2D",
    space: "2d",
    sim_space: "world",
    emitters: [
      {
        id: "fireflies",
        name: "Fireflies",
        enabled: true,
        capacity: 2048,
        spawn_rate: 60,
        burst_count: 24,
        burst_interval: 0,
        lifetime_min: 1.0,
        lifetime_max: 2.4,
        shape: { kind: "circle_2d", radius: 48, edge_only: false },
        initial_speed_min: 18,
        initial_speed_max: 64,
        initial_direction: [0, 1, 0],
        initial_size_min: 4,
        initial_size_max: 11,
        initial_rotation_min_deg: 0,
        initial_rotation_max_deg: 360,
        angular_velocity_min_deg: -90,
        angular_velocity_max_deg: 90,
        blend_mode: "additive",
        texture: null,
        modules: [
          { kind: "drag", coefficient: 0.6 },
          { kind: "turbulence", strength: 55, frequency: 0.02, scroll_speed: 1.2 },
          createDefaultModule("size_over_lifetime"),
          {
            kind: "color_over_lifetime",
            gradient: {
              stops: [
                { time: 0.0, color: [0.65, 1.0, 0.85, 0.0] },
                { time: 0.2, color: [0.85, 1.0, 0.55, 1.0] },
                { time: 0.8, color: [1.0, 0.78, 0.25, 0.9] },
                { time: 1.0, color: [1.0, 0.5, 0.1, 0.0] },
              ],
            },
          },
        ],
      },
    ],
  };
}

export function createUniqueEmitterId(existing: VfxEmitterSpec[], base = "emitter"): string {
  const taken = new Set(existing.map((e) => e.id));
  if (!taken.has(base)) {
    return base;
  }
  let n = 2;
  while (taken.has(`${base}_${n}`)) {
    n += 1;
  }
  return `${base}_${n}`;
}

export function createDefaultEmitter(
  existing: VfxEmitterSpec[],
  space: VfxSpace,
): VfxEmitterSpec {
  const starter =
    space === "2d" ? createStarterSparks2d().emitters[0]! : createStarterSparks3d().emitters[0]!;
  const id = createUniqueEmitterId(existing, "emitter");
  return {
    ...structuredClone(starter),
    id,
    name: `Emitter ${existing.length + 1}`,
  };
}

export function sampleFloatCurve(curve: FloatCurve, tIn: number): number {
  const t = Math.max(0, Math.min(1, tIn));
  if (curve.keys.length === 0) return 1;
  if (curve.keys.length === 1) return curve.keys[0]!.value;
  const sorted = [...curve.keys].sort((a, b) => a.time - b.time);
  if (t <= sorted[0]!.time) return sorted[0]!.value;
  const last = sorted[sorted.length - 1]!;
  if (t >= last.time) return last.value;
  for (let i = 0; i < sorted.length - 1; i += 1) {
    const k0 = sorted[i]!;
    const k1 = sorted[i + 1]!;
    if (t <= k1.time) {
      const span = Math.max(k1.time - k0.time, 1e-6);
      const a = (t - k0.time) / span;
      return k0.value + (k1.value - k0.value) * a;
    }
  }
  return last.value;
}

export function sampleColorGradient(
  gradient: ColorGradient,
  tIn: number,
): [number, number, number, number] {
  const t = Math.max(0, Math.min(1, tIn));
  if (gradient.stops.length === 0) return [1, 1, 1, 1];
  if (gradient.stops.length === 1) return [...gradient.stops[0]!.color];
  const sorted = [...gradient.stops].sort((a, b) => a.time - b.time);
  if (t <= sorted[0]!.time) return [...sorted[0]!.color];
  const last = sorted[sorted.length - 1]!;
  if (t >= last.time) return [...last.color];
  for (let i = 0; i < sorted.length - 1; i += 1) {
    const s0 = sorted[i]!;
    const s1 = sorted[i + 1]!;
    if (t <= s1.time) {
      const span = Math.max(s1.time - s0.time, 1e-6);
      const a = (t - s0.time) / span;
      return [
        s0.color[0] + (s1.color[0] - s0.color[0]) * a,
        s0.color[1] + (s1.color[1] - s0.color[1]) * a,
        s0.color[2] + (s1.color[2] - s0.color[2]) * a,
        s0.color[3] + (s1.color[3] - s0.color[3]) * a,
      ];
    }
  }
  return [...last.color];
}

export function rgbaToCss(color: [number, number, number, number]): string {
  const r = Math.round(Math.max(0, Math.min(1, color[0])) * 255);
  const g = Math.round(Math.max(0, Math.min(1, color[1])) * 255);
  const b = Math.round(Math.max(0, Math.min(1, color[2])) * 255);
  const a = Math.max(0, Math.min(1, color[3]));
  return `rgba(${r}, ${g}, ${b}, ${a.toFixed(3)})`;
}

export function rgbToHex(color: [number, number, number, number]): string {
  const toHex = (v: number) =>
    Math.round(Math.max(0, Math.min(1, v)) * 255)
      .toString(16)
      .padStart(2, "0");
  return `#${toHex(color[0])}${toHex(color[1])}${toHex(color[2])}`;
}

export function hexToRgb(hex: string): [number, number, number] {
  const m = /^#?([0-9a-f]{6})$/i.exec(hex.trim());
  if (!m) return [1, 1, 1];
  const n = parseInt(m[1]!, 16);
  return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
}

export function upsertCurveKey(curve: FloatCurve, key: FloatCurveKey): FloatCurve {
  const clamped: FloatCurveKey = {
    time: Math.max(0, Math.min(1, key.time)),
    value: Math.max(0, key.value),
  };
  const keys = [...curve.keys, clamped].sort((a, b) => a.time - b.time);
  return { keys };
}

export function removeCurveKey(curve: FloatCurve, index: number): FloatCurve {
  if (curve.keys.length <= 1) {
    return curve;
  }
  return { keys: curve.keys.filter((_, i) => i !== index) };
}

export function upsertGradientStop(
  gradient: ColorGradient,
  stop: ColorGradientStop,
): ColorGradient {
  const clamped: ColorGradientStop = {
    time: Math.max(0, Math.min(1, stop.time)),
    color: [
      Math.max(0, stop.color[0]),
      Math.max(0, stop.color[1]),
      Math.max(0, stop.color[2]),
      Math.max(0, Math.min(1, stop.color[3])),
    ],
  };
  const stops = [...gradient.stops, clamped].sort((a, b) => a.time - b.time);
  return { stops };
}

export function removeGradientStop(gradient: ColorGradient, index: number): ColorGradient {
  if (gradient.stops.length <= 1) {
    return gradient;
  }
  return { stops: gradient.stops.filter((_, i) => i !== index) };
}

function isSortedByTime(items: ReadonlyArray<{ time: number }>): boolean {
  for (let i = 1; i < items.length; i += 1) {
    if (items[i - 1]!.time > items[i]!.time) {
      return false;
    }
  }
  return true;
}

/**
 * Returns `curve` unchanged (same object reference) if its keys are already
 * non-decreasing by `time`; otherwise returns a new `FloatCurve` with sorted keys.
 */
export function sortCurveKeys(curve: FloatCurve): FloatCurve {
  if (isSortedByTime(curve.keys)) {
    return curve;
  }
  return { keys: [...curve.keys].sort((a, b) => a.time - b.time) };
}

/**
 * Returns `gradient` unchanged (same object reference) if its stops are already
 * non-decreasing by `time`; otherwise returns a new `ColorGradient` with sorted stops.
 */
export function sortGradientStops(gradient: ColorGradient): ColorGradient {
  if (isSortedByTime(gradient.stops)) {
    return gradient;
  }
  return { stops: [...gradient.stops].sort((a, b) => a.time - b.time) };
}

export function clampEmitterIndex(index: number, emitterCount: number): number {
  if (!Number.isFinite(index)) {
    return 0;
  }
  return Math.max(0, Math.min(Math.trunc(index), Math.max(0, emitterCount - 1)));
}

export function moveModule(
  modules: VfxModuleSpec[],
  index: number,
  delta: -1 | 1,
): VfxModuleSpec[] {
  const target = index + delta;
  if (target < 0 || target >= modules.length) {
    return modules;
  }
  const next = [...modules];
  const [item] = next.splice(index, 1);
  next.splice(target, 0, item!);
  return next;
}

export function validateVfxEffect(spec: VfxEffectSpec): VfxValidationError[] {
  const errors: VfxValidationError[] = [];
  if (spec.schema_version !== VFX_EFFECT_VERSION) {
    errors.push({
      emitter_id: null,
      module_index: null,
      message: `Unsupported schema_version ${spec.schema_version} (expected ${VFX_EFFECT_VERSION})`,
    });
  }
  if (!spec.name.trim()) {
    errors.push({
      emitter_id: null,
      module_index: null,
      message: "Effect name must not be empty",
    });
  }
  if (spec.emitters.length === 0) {
    errors.push({
      emitter_id: null,
      module_index: null,
      message: "Effect must contain at least one emitter",
    });
  }

  const seenIds = new Set<string>();
  for (const em of spec.emitters) {
    const pushEm = (message: string) =>
      errors.push({ emitter_id: em.id, module_index: null, message });

    if (!em.id.trim()) {
      pushEm("Emitter id must not be empty");
    } else if (seenIds.has(em.id)) {
      pushEm(`Duplicate emitter id '${em.id}'`);
    } else {
      seenIds.add(em.id);
    }

    if (!em.name.trim()) {
      pushEm("Emitter name must not be empty");
    }
    if (
      !Number.isInteger(em.capacity) ||
      em.capacity < MIN_VFX_CAPACITY ||
      em.capacity > MAX_VFX_CAPACITY
    ) {
      pushEm(`Capacity must be an integer between ${MIN_VFX_CAPACITY} and ${MAX_VFX_CAPACITY}`);
    }
    if (!Number.isFinite(em.spawn_rate) || em.spawn_rate < 0) {
      pushEm("spawn_rate must be finite and >= 0");
    }
    if (
      !Number.isFinite(em.lifetime_min) ||
      !Number.isFinite(em.lifetime_max) ||
      em.lifetime_min <= 0 ||
      em.lifetime_max < em.lifetime_min
    ) {
      pushEm("lifetime_min must be > 0 and <= lifetime_max");
    }
    if (
      !Number.isFinite(em.initial_size_min) ||
      !Number.isFinite(em.initial_size_max) ||
      em.initial_size_min <= 0 ||
      em.initial_size_max < em.initial_size_min
    ) {
      pushEm("initial_size_min must be > 0 and <= initial_size_max");
    }
    if (
      !Number.isFinite(em.initial_speed_min) ||
      !Number.isFinite(em.initial_speed_max) ||
      em.initial_speed_max < em.initial_speed_min
    ) {
      pushEm("initial_speed_min must be <= initial_speed_max");
    }

    em.modules.forEach((mod, idx) => {
      const pushMod = (message: string) =>
        errors.push({ emitter_id: em.id, module_index: idx, message });
      switch (mod.kind) {
        case "drag":
          if (!Number.isFinite(mod.coefficient) || mod.coefficient < 0) {
            pushMod("Drag coefficient must be >= 0");
          }
          break;
        case "turbulence":
          if (!Number.isFinite(mod.frequency) || mod.frequency < 0) {
            pushMod("Turbulence frequency must be >= 0");
          }
          break;
        case "vortex": {
          const lenSq =
            mod.axis[0] * mod.axis[0] + mod.axis[1] * mod.axis[1] + mod.axis[2] * mod.axis[2];
          if (lenSq <= 1e-8) {
            pushMod("Vortex axis must be non-zero");
          }
          break;
        }
        case "size_over_lifetime":
        case "velocity_over_lifetime":
          if (mod.curve.keys.length === 0) {
            pushMod("Curve must contain at least one key");
          }
          break;
        case "color_over_lifetime":
          if (mod.gradient.stops.length === 0) {
            pushMod("Color gradient must contain at least one stop");
          }
          break;
        case "collision":
          if (mod.restitution < 0 || mod.restitution > 1.5) {
            pushMod("Restitution must be within 0.0..=1.5");
          }
          if (mod.friction < 0 || mod.friction > 1.0) {
            pushMod("Friction must be within 0.0..=1.0");
          }
          for (const plane of mod.planes) {
            const n = plane.normal;
            if (n[0] * n[0] + n[1] * n[1] + n[2] * n[2] <= 1e-8) {
              pushMod("Collision plane normal must be non-zero");
              break;
            }
          }
          break;
        case "gravity":
          break;
      }
    });
  }

  return errors;
}
