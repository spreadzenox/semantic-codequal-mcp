import test from 'node:test'
import assert from 'node:assert/strict'
import { dedupeHeaderTokens } from './header-dedup.ts'

test('dedupe tokens', () => {
  assert.deepEqual(dedupeHeaderTokens([' Accept ', '', 'gzip', 'ACCEPT', 'br']), ['accept', 'gzip', 'br'])
})
