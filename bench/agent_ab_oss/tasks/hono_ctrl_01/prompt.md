Add `src/helper/byte-range.ts` exporting `parseByteRangeHeader(header: string, total: number): { start: number; end: number } | undefined`.

Requirements:
- Support `bytes=start-end` (inclusive) where `0 <= start <= end < total`.
- Return `undefined` for malformed or out-of-bounds headers.
- Keep the change minimal and scoped to `src/helper/byte-range.ts`.
