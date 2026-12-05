import test from "node:test";
import assert from "node:assert/strict";
import {
  clampEmitterIndex,
  createDefaultEmitter,
  createDefaultModule,
  createStarterFire3d,
  createStarterSparks2d,
  createStarterSparks3d,
  isVfxPath,
  moveModule,
  normalizeVfxPath,
  removeCurveKey,
  removeGradientStop,
  rgbToHex,
  hexToRgb,
  sampleColorGradient,
  sampleFloatCurve,
  sortCurveKeys,
  sortGradientStops,
  upsertCurveKey,
  upsertGradientStop,
  validateVfxEffect,
  VFX_MODULE_CATALOG,
} from "../src/lib/vfx.ts";
import { matchesShortcutKey } from "../src/lib/visualScript.ts";
import {
  buildDefaultValueForType,
  buildDefaultValueForVariant,
  getComponentBadgeCategory,
} from "../src/lib/schemaDefaults.ts";

test("VFX module catalog covers all 8 Niagara-style GPU modules with valid defaults", () => {
  assert.equal(VFX_MODULE_CATALOG.length, 8);
  const kinds = new Set(VFX_MODULE_CATALOG.map((m) => m.kind));
  assert.deepEqual(
    [...kinds].sort(),
    [
      "collision",
      "color_over_lifetime",
      "drag",
      "gravity",
      "size_over_lifetime",
      "turbulence",
      "velocity_over_lifetime",
      "vortex",
    ],
  );
  for (const item of VFX_MODULE_CATALOG) {
    const mod = createDefaultModule(item.kind);
    assert.equal(mod.kind, item.kind);
  }
});

test("starter VFX presets validate cleanly and normalizeVfxPath rejects traversal", () => {
  for (const preset of [
    createStarterSparks3d(),
    createStarterFire3d(),
    createStarterSparks2d(),
  ]) {
    assert.deepEqual(validateVfxEffect(preset), []);
  }
  assert.equal(isVfxPath("vfx/sparks.vfx.ron"), true);
  assert.equal(isVfxPath("vfx/sparks.ron"), false);
  assert.equal(normalizeVfxPath("vfx\\nested\\fire.vfx.ron"), "vfx/nested/fire.vfx.ron");
  assert.equal(normalizeVfxPath("../escape.vfx.ron"), null);
  assert.equal(normalizeVfxPath("/abs/fire.vfx.ron"), null);
  assert.equal(normalizeVfxPath("vfx/fire.vfx.ron#sub"), null);
  assert.equal(normalizeVfxPath(".vfx.ron"), null);
});

test("float curve and color gradient editors interpolate and maintain sorted keys/stops", () => {
  let curve = {
    keys: [
      { time: 0, value: 0.2 },
      { time: 1, value: 1.2 },
    ],
  };
  assert.ok(Math.abs(sampleFloatCurve(curve, 0.5) - 0.7) < 1e-6);
  curve = upsertCurveKey(curve, { time: 0.5, value: 2.0 });
  assert.equal(curve.keys.length, 3);
  assert.ok(Math.abs(sampleFloatCurve(curve, 0.5) - 2.0) < 1e-6);
  curve = removeCurveKey(curve, 1);
  assert.equal(curve.keys.length, 2);

  let gradient = {
    stops: [
      { time: 0, color: [1, 0, 0, 1] },
      { time: 1, color: [0, 0, 1, 0] },
    ],
  };
  const mid = sampleColorGradient(gradient, 0.5);
  assert.ok(Math.abs(mid[0] - 0.5) < 1e-6 && Math.abs(mid[2] - 0.5) < 1e-6 && Math.abs(mid[3] - 0.5) < 1e-6);
  gradient = upsertGradientStop(gradient, { time: 0.4, color: [0, 1, 0, 1] });
  assert.equal(gradient.stops.length, 3);
  assert.equal(gradient.stops[1].time, 0.4);
  gradient = removeGradientStop(gradient, 1);
  assert.equal(gradient.stops.length, 2);

  const hex = rgbToHex([1, 0.5, 0, 1]);
  assert.equal(hex, "#ff8000");
  const rgb = hexToRgb(hex);
  assert.ok(Math.abs(rgb[0] - 1) < 0.01 && Math.abs(rgb[1] - 0.5) < 0.01 && rgb[2] === 0);
});

test("validation detects duplicate emitter ids, bad capacities, bad lifetimes, and zero collision normals", () => {
  const spec = createStarterSparks3d();
  const extra = createDefaultEmitter(spec.emitters, "3d");
  extra.id = spec.emitters[0].id;
  extra.capacity = 8;
  extra.lifetime_min = 2.0;
  extra.lifetime_max = 0.5;
  extra.modules = moveModule(extra.modules, 1, -1);
  extra.modules.push({
    kind: "collision",
    planes: [{ origin: [0, 0, 0], normal: [0, 0, 0] }],
    collide_scene: true,
    restitution: 2.5,
    friction: 1.5,
    kill_on_hit: false,
  });
  spec.emitters.push(extra);

  const errors = validateVfxEffect(spec);
  assert.ok(errors.length >= 5, `expected >=5 validation errors, got ${JSON.stringify(errors)}`);
});

test("engine_vfx components have VFX badge category and curated Inspector defaults", () => {
  for (const path of [
    "engine_vfx::components::VfxEmitter",
    "engine_vfx::components::Lighting2dSettings",
    "engine_vfx::components::PointLight2d",
    "engine_vfx::components::SpotLight2d",
    "engine_vfx::components::DirectionalLight2d",
    "engine_vfx::components::ShadowCaster2d",
    "engine_vfx::components::NormalMap2d",
  ]) {
    assert.equal(getComponentBadgeCategory(path), "VFX");
    const def = buildDefaultValueForType(path, null);
    assert.equal(typeof def, "object");
    assert.notEqual(def, null);
  }
  assert.deepEqual(
    buildDefaultValueForVariant(
      { shortPath: "Circle" },
      null,
      0,
      "engine_vfx::components::ShadowCaster2dShape",
    ),
    { Circle: { radius: 32.0 } },
  );
  assert.deepEqual(
    buildDefaultValueForVariant(
      { shortPath: "Segment" },
      null,
      0,
      "engine_vfx::components::ShadowCaster2dShape",
    ),
    { Segment: { start: [-32.0, 0.0], end: [32.0, 0.0] } },
  );
});

test("sortCurveKeys and sortGradientStops are identity no-ops when already sorted and sort when out of order", () => {
  const emptyCurve = { keys: [] };
  assert.equal(sortCurveKeys(emptyCurve), emptyCurve);

  const singleCurve = { keys: [{ time: 0.4, value: 1.0 }] };
  assert.equal(sortCurveKeys(singleCurve), singleCurve);

  const sortedCurve = {
    keys: [
      { time: 0.0, value: 0.2 },
      { time: 0.5, value: 1.0 },
      { time: 0.5, value: 0.8 },
      { time: 1.0, value: 0.0 },
    ],
  };
  assert.equal(sortCurveKeys(sortedCurve), sortedCurve);

  const unsortedCurve = {
    keys: [
      { time: 0.0, value: 0.2 },
      { time: 0.8, value: 0.4 },
      { time: 0.2, value: 1.0 },
    ],
  };
  const nextCurve = sortCurveKeys(unsortedCurve);
  assert.notEqual(nextCurve, unsortedCurve);
  assert.deepEqual(
    nextCurve.keys.map((k) => k.time),
    [0.0, 0.2, 0.8],
  );
  // Second pass must be an identity no-op.
  assert.equal(sortCurveKeys(nextCurve), nextCurve);

  const emptyGrad = { stops: [] };
  assert.equal(sortGradientStops(emptyGrad), emptyGrad);

  const sortedGrad = {
    stops: [
      { time: 0.0, color: [1, 1, 1, 1] },
      { time: 0.5, color: [1, 0.5, 0, 1] },
      { time: 0.5, color: [0.5, 0.5, 0, 0.5] },
      { time: 1.0, color: [0, 0, 0, 0] },
    ],
  };
  assert.equal(sortGradientStops(sortedGrad), sortedGrad);

  const unsortedGrad = {
    stops: [
      { time: 0.9, color: [0, 0, 1, 0] },
      { time: 0.1, color: [1, 0, 0, 1] },
      { time: 0.5, color: [0, 1, 0, 1] },
    ],
  };
  const nextGrad = sortGradientStops(unsortedGrad);
  assert.notEqual(nextGrad, unsortedGrad);
  assert.deepEqual(
    nextGrad.stops.map((s) => s.time),
    [0.1, 0.5, 0.9],
  );
  assert.equal(sortGradientStops(nextGrad), nextGrad);
});

test("clampEmitterIndex and Ctrl+S layout-independent shortcut matching handle boundary inputs", () => {
  assert.equal(clampEmitterIndex(0, 0), 0);
  assert.equal(clampEmitterIndex(3, 0), 0);
  assert.equal(clampEmitterIndex(-2, 3), 0);
  assert.equal(clampEmitterIndex(Number.NaN, 3), 0);
  assert.equal(clampEmitterIndex(1, 3), 1);
  assert.equal(clampEmitterIndex(5, 2), 1);

  assert.equal(matchesShortcutKey("s", "KeyS", "s", "KeyS"), true);
  assert.equal(matchesShortcutKey("S", "KeyS", "s", "KeyS"), true);
  assert.equal(matchesShortcutKey("ы", "KeyS", "s", "KeyS"), true);
  assert.equal(matchesShortcutKey("s", "KeyO", "s", "KeyS"), true);
  assert.equal(matchesShortcutKey("o", "KeyS", "s", "KeyS"), false);
});
