import test from "node:test";
import assert from "node:assert/strict";
import { sanitizeFilename } from "../src/filename.js";
import { thumbnailFilename } from "../src/thumbnails.js";

test("existing filename sanitizer", () => {
  assert.equal(sanitizeFilename("  Hero/Banner.png "), "hero-banner.png");
  assert.throws(() => sanitizeFilename("../secret"), RangeError);
});

test("thumbnail names reuse filename sanitization", () => {
  assert.equal(thumbnailFilename(" Product Photo/01.JPG ", 512), "product-photo-01.jpg.w512.webp");
  assert.equal(thumbnailFilename("logo", 16), "logo.w16.webp");
  assert.throws(() => thumbnailFilename("logo", 8), RangeError);
  assert.throws(() => thumbnailFilename("..", 512), RangeError);
  assert.throws(() => thumbnailFilename(12, 512), TypeError);
});
