import test from "node:test";
import assert from "node:assert/strict";
import { commonCodes } from "../src/intersect.js";

function countIncludesScans(fn) {
  const original = Array.prototype.includes;
  let scans = 0;
  Array.prototype.includes = function patchedIncludes(...args) {
    scans += this.length;
    return original.apply(this, args);
  };
  try {
    return { value: fn(), scans };
  } finally {
    Array.prototype.includes = original;
  }
}

test("common codes correctness", () => {
  assert.deepEqual(commonCodes(["b", "a", "b", "c"], ["a", "c"]), ["a", "c"]);
  assert.deepEqual(commonCodes([], ["a"]), []);
});

test("common codes avoid linear includes scans", () => {
  const left = Array.from({ length: 300 }, (_, i) => i);
  const right = Array.from({ length: 300 }, (_, i) => i);
  const { value, scans } = countIncludesScans(() => commonCodes(left, right));
  assert.deepEqual(value, left);
  assert.ok(scans <= 4 * left.length, `expected hashed membership, saw ${scans} scans`);
});
