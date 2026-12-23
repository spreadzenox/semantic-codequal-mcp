Add `src/helper/header-dedup.ts` exporting `dedupeHeaderTokens(tokens: string[]): string[]`.

Requirements:
- Trim whitespace, lowercase each token, ignore empty strings, and return unique tokens in first-seen order.
- Keep the change minimal and scoped to `src/helper/header-dedup.ts`.
