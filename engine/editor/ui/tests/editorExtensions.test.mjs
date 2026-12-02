import assert from "node:assert/strict";
import test from "node:test";
import { tableRows, isProjectQuery } from "../src/lib/editorExtensions.ts";

test("extension tables display declared columns in schema order and diagnose mismatched replies", () => {
  const tab = { schema: { items: { properties: { label: { type: "string" }, energy: { type: "number" } } } } };
  assert.deepEqual(tableRows(tab, [{ energy: 0, hidden: true, label: "Cell" }, { label: "Spare" }]), [["Cell", "0"], ["Spare", "—"]]);
  assert.throws(() => tableRows(tab, [{ energy: { value: 10 } }]), /row 1, field 'energy'/);
  assert.throws(() => tableRows(tab, [null]), /row 1/);
  assert.equal(isProjectQuery("game.demo.gauges"), true);
  assert.equal(isProjectQuery("engine.scene.new"), false);
});
