import test from 'node:test'
import assert from 'node:assert/strict'
import { resolveSafeAssetPath } from './asset-path.ts'

test('safe paths', () => {
  assert.equal(resolveSafeAssetPath('assets/', '/img\\logo.png'), 'assets/img/logo.png')
  assert.equal(resolveSafeAssetPath('assets', '../secret'), undefined)
  assert.equal(resolveSafeAssetPath('', './img/logo.png'), 'img/logo.png')
  assert.equal(resolveSafeAssetPath('assets', 'sub/../secret'), undefined)
})
