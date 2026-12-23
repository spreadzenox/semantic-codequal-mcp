import test from "node:test";
import assert from "node:assert/strict";
import { normalizeSlug } from "../src/slug.js";
import { tagSlug } from "../src/tags.js";

test("existing slug rules", () => {
  assert.equal(normalizeSlug("  Crème Brûlée Recipe "), "creme-brulee-recipe");
  assert.throws(() => normalizeSlug("   "), RangeError);
});

test("tag slug reuses normalization", () => {
  assert.equal(tagSlug("  Café / Décor "), "tag-cafe-decor");
  assert.equal(tagSlug("SALE__2024"), "tag-sale-2024");
  assert.throws(() => tagSlug(null), TypeError);
  assert.throws(() => tagSlug("   "), RangeError);
});
