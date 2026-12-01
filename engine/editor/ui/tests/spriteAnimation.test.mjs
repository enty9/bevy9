import test from "node:test";
import assert from "node:assert/strict";
import { parseFrames, removeClip } from "../src/lib/spriteAnimation.ts";

test("removing a clip preserves the start state and surviving links, including self-loops", () => {
  const draft = { initial: 2, clips: [{ next: 1 }, { next: null }, { next: 2 }] };
  assert.deepEqual(removeClip(draft, 1), { initial: 1, clips: [{ next: null }, { next: 1 }] });
  assert.deepEqual(removeClip(draft, 2), { initial: 0, clips: [{ next: 1 }, { next: null }] });
});

test("atlas frames allow repeats and reject malformed sequences and indices beyond the grid", () => {
  assert.deepEqual(parseFrames(" 0, 3 3, 1 ", 4), [0, 3, 3, 1]);
  for (const text of ["", "-1", "1.5", "1e2", "0,4", "9007199254740992"]) {
    assert.equal(parseFrames(text, 4), null, text);
  }
});
