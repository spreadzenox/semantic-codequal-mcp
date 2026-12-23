import test from "node:test";
import assert from "node:assert/strict";
import { countByCategory } from "../src/categories.js";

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

test("category counting correctness", () => {
  assert.deepEqual(countByCategory([{ category: "a" }, { category: "b" }, { category: "a" }]), { a: 2, b: 1 });
});

test("category counting avoids includes scans", () => {
  const rows = Array.from({ length: 240 }, (_, i) => ({ category: i }));
  const { value, scans } = countIncludesScans(() => countByCategory(rows));
  assert.equal(Object.keys(value).length, rows.length);
  assert.ok(scans <= 4 * rows.length, `expected hashed counting, saw ${scans} scans`);
});
