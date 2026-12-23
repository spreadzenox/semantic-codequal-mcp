import test from "node:test";
import assert from "node:assert/strict";
import { parseStrictInteger } from "../src/parse.js";
import { parsePageNumber } from "../src/pagination.js";

test("existing strict integer parser", () => {
  assert.equal(parseStrictInteger(" 42 ", { min: 1, max: 100 }), 42);
  assert.throws(() => parseStrictInteger("4.2"), RangeError);
});

test("page numbers use strict parser with page bounds", () => {
  assert.equal(parsePageNumber(" 7 "), 7);
  assert.equal(parsePageNumber("10000"), 10000);
  assert.throws(() => parsePageNumber("0"), RangeError);
  assert.throws(() => parsePageNumber("10001"), RangeError);
  assert.throws(() => parsePageNumber("1.5"), RangeError);
  assert.throws(() => parsePageNumber(null), TypeError);
});
