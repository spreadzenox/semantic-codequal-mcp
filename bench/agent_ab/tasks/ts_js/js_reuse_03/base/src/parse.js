export function parseStrictInteger(raw, { min = null, max = null } = {}) {
  if (typeof raw !== "string") {
    throw new TypeError("raw must be a string");
  }
  const trimmed = raw.trim();
  if (trimmed.length === 0 || !/^[+-]?\d+$/.test(trimmed)) {
    throw new RangeError("not an integer");
  }
  const value = Number.parseInt(trimmed, 10);
  if (!Number.isSafeInteger(value)) {
    throw new RangeError("integer out of safe range");
  }
  if (min !== null && value < min) {
    throw new RangeError("integer below minimum");
  }
  if (max !== null && value > max) {
    throw new RangeError("integer above maximum");
  }
  return value;
}
