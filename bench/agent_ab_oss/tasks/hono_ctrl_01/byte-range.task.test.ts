import test from 'node:test'
import assert from 'node:assert/strict'
import { parseByteRangeHeader } from './byte-range.ts'

test('parse byte range', () => {
  assert.deepEqual(parseByteRangeHeader('bytes=0-9', 20), { start: 0, end: 9 })
  assert.equal(parseByteRangeHeader('bytes=5-25', 20), undefined)
  assert.equal(parseByteRangeHeader('items=0-5', 20), undefined)
})
