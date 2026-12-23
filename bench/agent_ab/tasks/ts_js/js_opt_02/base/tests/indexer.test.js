import test from "node:test";
import assert from "node:assert/strict";
import { indexById } from "../src/indexer.js";

function countFindScans(fn) {
  const original = Array.prototype.find;
  let scans = 0;
  Array.prototype.find = function patchedFind(...args) {
    scans += this.length;
    return original.apply(this, args);
  };
  try {
    return { value: fn(), scans };
  } finally {
    Array.prototype.find = original;
  }
}

test("index correctness keeps last row", () => {
  const rows = [{ id: "a", n: 1 }, { id: "b", n: 2 }, { id: "a", n: 3 }];
  const indexed = indexById(rows);
  assert.equal(indexed.a.n, 3);
  assert.equal(indexed.b.n, 2);
});

test("index avoids repeated find scans", () => {
  const rows = Array.from({ length: 300 }, (_, i) => ({ id: `id-${i}`, n: i }));
  const { value, scans } = countFindScans(() => indexById(rows));
  assert.equal(Object.keys(value).length, rows.length);
  assert.ok(scans <= 4 * rows.length, `expected single pass, saw ${scans} find scans`);
});
