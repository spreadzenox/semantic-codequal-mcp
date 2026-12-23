Add `src/middleware/asset-path.ts` exporting `resolveSafeAssetPath(root: string, requested: string): string | undefined`.

Requirements:
- Return `undefined` if `requested` contains a `..` path traversal segment.
- Strip a single leading `./` or `/`, convert backslashes to `/`, and trim a trailing `/` from `root`.
- Return the joined normalized path.
- Keep the change minimal and scoped to `src/middleware/asset-path.ts`.
