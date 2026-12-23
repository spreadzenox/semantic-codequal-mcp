export function sanitizeFilename(name) {
  if (typeof name !== "string") {
    throw new TypeError("name must be a string");
  }
  const trimmed = name.trim().toLowerCase();
  if (trimmed.length === 0) {
    throw new RangeError("name is empty");
  }
  const normalized = trimmed.split(String.fromCharCode(92)).join("/");
  const segments = normalized.split("/");
  if (segments.includes("..")) {
    throw new RangeError("name must not contain parent segments");
  }
  const cleaned = segments
    .join("-")
    .replace(/[^a-z0-9._-]+/g, "-")
    .replace(/^[-.]+|[-.]+$/g, "");
  if (cleaned.length === 0) {
    throw new RangeError("name has no usable characters");
  }
  if (cleaned.includes("..")) {
    throw new RangeError("name must not contain parent segments");
  }
  return cleaned;
}
