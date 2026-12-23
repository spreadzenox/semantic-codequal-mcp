const SEPARATORS = /[^a-z0-9]+/g;

export function normalizeSlug(input) {
  if (typeof input !== "string") {
    throw new TypeError("input must be a string");
  }
  const trimmed = input.trim().toLowerCase();
  if (trimmed.length === 0) {
    throw new RangeError("input is empty");
  }
  const collapsed = trimmed
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "")
    .replace(SEPARATORS, "-")
    .replace(/^-+|-+$/g, "");
  if (collapsed.length === 0) {
    throw new RangeError("input has no usable characters");
  }
  return collapsed;
}
