import test from "node:test";
import assert from "node:assert/strict";
import { newLayer, paint } from "../src/lib/tilemap.ts";

test("reverse rectangle, connected fill and erasing across skipped pointer cells", () => {
  const original = newLayer("floor", 4, 4, 0);
  const wall = paint(original, "Rectangle", [2, 3], [1, 0], 1);
  const filled = paint(wall, "Fill", [0, 2], [0, 2], 2);
  const cut = paint(filled, "Erase", [0, 1], [3, 1], 0);
  assert.deepEqual(original.tiles, Array(16).fill(null));
  assert.deepEqual(cut.tiles, [2,1,1,null, null,null,null,null, 2,1,1,null, 2,1,1,null]);
  assert.deepEqual(paint(original, "Brush", [3, 3], [0, 0], 0).tiles.filter(x => x === 0), [0,0,0,0]);
});
