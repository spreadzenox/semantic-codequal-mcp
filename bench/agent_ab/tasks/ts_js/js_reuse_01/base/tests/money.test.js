import test from "node:test";
import assert from "node:assert/strict";
import { formatMinorUnits } from "../src/money.js";
import { formatRefundMinorUnits } from "../src/refunds.js";

test("existing money formatter", () => {
  assert.equal(formatMinorUnits(123456, "USD"), "$1,234.56");
  assert.equal(formatMinorUnits(-50, "EUR"), "-€0.50");
  assert.throws(() => formatMinorUnits(1.5), TypeError);
});

test("refund formatter wraps abs amount", () => {
  assert.equal(formatRefundMinorUnits(-1234, "USD"), "($12.34)");
  assert.equal(formatRefundMinorUnits(1234, "GBP"), "(£12.34)");
  assert.equal(formatRefundMinorUnits(0, "USD"), "($0.00)");
  assert.throws(() => formatRefundMinorUnits(2.5), TypeError);
  assert.throws(() => formatRefundMinorUnits(10, "JPY"), RangeError);
});
