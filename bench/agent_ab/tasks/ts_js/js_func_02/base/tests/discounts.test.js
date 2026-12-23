import test from "node:test";
import assert from "node:assert/strict";
import { applyDiscounts } from "../src/discounts.js";

test("existing discount tiers", () => {
  assert.deepEqual(applyDiscounts([{ sku: "a", unitCents: 6000, quantity: 2 }]), {
    subtotalCents: 12000,
    discountCents: 600,
    totalCents: 11400,
  });
});

test("maxDiscountCents caps discount", () => {
  const cart = [{ sku: "a", unitCents: 10000, quantity: 3 }];
  assert.deepEqual(applyDiscounts(cart, { maxDiscountCents: 500 }), {
    subtotalCents: 30000,
    discountCents: 500,
    totalCents: 29500,
  });
  assert.deepEqual(applyDiscounts(cart, { maxDiscountCents: 5000 }), {
    subtotalCents: 30000,
    discountCents: 3000,
    totalCents: 27000,
  });
  assert.throws(() => applyDiscounts(cart, { maxDiscountCents: -1 }), RangeError);
});
