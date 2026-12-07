import test from "node:test";
import assert from "node:assert/strict";
import {
  FLOATING_ORIGIN_STATE_TYPE,
  FLOATING_ORIGIN_TYPE,
  ORIGIN_PINNED_TYPE,
  formatOriginVec3,
  parseFloatingOriginTelemetry,
} from "../src/lib/floatingOrigin.ts";
import {
  buildDefaultValueForType,
  isHiddenEditorComponent,
} from "../src/lib/schemaDefaults.ts";

test("FloatingOrigin components have curated defaults and hide transient telemetry in editor", () => {
  assert.deepEqual(buildDefaultValueForType(FLOATING_ORIGIN_TYPE, null), {
    threshold: 512,
  });
  assert.deepEqual(buildDefaultValueForType(ORIGIN_PINNED_TYPE, null), {});
  assert.deepEqual(buildDefaultValueForType("glam::DVec3", null), [0, 0, 0]);
  assert.equal(isHiddenEditorComponent(FLOATING_ORIGIN_STATE_TYPE), true);
  assert.equal(isHiddenEditorComponent(FLOATING_ORIGIN_TYPE), false);
  assert.equal(isHiddenEditorComponent(ORIGIN_PINNED_TYPE), false);
});

test("parseFloatingOriginTelemetry validates BRP payloads and rejects malformed inputs", () => {
  const valid = parseFloatingOriginTelemetry({
    active: true,
    origin_offset: [1000, 0, -512],
    world_position: [1002.25, 1.5, -511.75],
    shift_count: 12,
  });
  assert.deepEqual(valid, {
    active: true,
    origin_offset: [1000, 0, -512],
    world_position: [1002.25, 1.5, -511.75],
    shift_count: 12,
  });
  assert.equal(formatOriginVec3(valid.world_position), "(1002.25, 1.50, -511.75)");

  for (const bad of [
    null,
    undefined,
    {},
    { active: "yes", origin_offset: [0, 0, 0], world_position: [0, 0, 0], shift_count: 0 },
    { active: true, origin_offset: [0, NaN, 0], world_position: [0, 0, 0], shift_count: 0 },
    { active: true, origin_offset: [0, 0], world_position: [0, 0, 0], shift_count: 0 },
    { active: true, origin_offset: [0, 0, 0], world_position: [0, 0, 0], shift_count: -1 },
  ]) {
    assert.equal(parseFloatingOriginTelemetry(bad), null);
  }
});
