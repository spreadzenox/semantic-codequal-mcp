import test from "node:test";
import assert from "node:assert/strict";
import { allocateStock } from "../src/allocation.js";

test("existing FIFO allocation", () => {
  const orders = [{ orderId: "a", qty: 3 }, { orderId: "b", qty: 4 }];
  assert.deepEqual(allocateStock(orders, 5), {
    allocations: { a: 3, b: 2 },
    shortfall: 2,
  });
});

test("minFill skips grants below threshold", () => {
  const orders = [
    { orderId: "a", qty: 3 },
    { orderId: "b", qty: 4 },
    { orderId: "c", qty: 2 },
  ];
  assert.deepEqual(allocateStock(orders, 5, { minFill: 3 }), {
    allocations: { a: 3, b: 0, c: 0 },
    shortfall: 6,
  });
  assert.deepEqual(allocateStock([{ orderId: "a", qty: 2 }], 2, { minFill: 2 }), {
    allocations: { a: 2 },
    shortfall: 0,
  });
  assert.throws(() => allocateStock(orders, 5, { minFill: 0 }), RangeError);
});
