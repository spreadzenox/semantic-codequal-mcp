import test from "node:test";
import assert from "node:assert/strict";
import { summarizeTransactions } from "../src/summary.js";

const TXNS = [
  { id: 1, currency: "USD", amountCents: 1200, status: "posted" },
  { id: 2, currency: "USD", amountCents: 800, status: "declined" },
  { id: 3, currency: "EUR", amountCents: 500, status: "posted" },
];

test("existing transaction summary", () => {
  assert.deepEqual(summarizeTransactions(TXNS), {
    USD: { count: 2, totalCents: 2000 },
    EUR: { count: 1, totalCents: 500 },
  });
});

test("currency option filters transactions", () => {
  assert.deepEqual(summarizeTransactions(TXNS, { currency: "USD" }), {
    USD: { count: 2, totalCents: 2000 },
  });
});

test("includeDeclined false skips declined rows", () => {
  assert.deepEqual(summarizeTransactions(TXNS, { includeDeclined: false }), {
    USD: { count: 1, totalCents: 1200 },
    EUR: { count: 1, totalCents: 500 },
  });
});
