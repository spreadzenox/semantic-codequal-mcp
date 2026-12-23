Add `thumbnailFilename(assetId, width)` in `src/thumbnails.js`.

Sanitize `assetId` using the existing filename sanitization rules, validate that `width` is an integer between 16 and 4096 inclusive (otherwise throw `RangeError`), and return `<sanitized>.w<width>.webp`. Keep existing sanitizer behavior unchanged.
