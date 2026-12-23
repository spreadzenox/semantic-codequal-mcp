import test from "node:test";
import assert from "node:assert/strict";
import { uniquePreserveOrder } from "../src/dedupe.js";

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

test("dedupe correctness", () => {
  assert.deepEqual(uniquePreserveOrder([3, 1, 2, 1, 3]), [3, 1, 2]);
  assert.deepEqual(uniquePreserveOrder([]), []);
});

test("dedupe avoids linear includes scans", () => {
  const input = Array.from({ length: 400 }, (_, i) => i);
  const { value, scans } = countIncludesScans(() => uniquePreserveOrder(input));
  assert.deepEqual(value, input);
  assert.ok(scans <= 4 * input.length, `expected hashed lookup, saw ${scans} scans`);
});
