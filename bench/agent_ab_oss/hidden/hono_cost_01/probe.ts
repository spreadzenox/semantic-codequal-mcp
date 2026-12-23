import { dedupeHeaderTokens } from '/work/src/helper/header-dedup.ts'

function bench(n: number): number {
  const input = Array.from({ length: n }, (_, i) => `tok-${i}`)
  const t0 = performance.now()
  const out = dedupeHeaderTokens(input)
  const dt = performance.now() - t0
  if (out.length !== n) throw new Error('mismatch')
  return dt
}

const small = bench(400)
const large = bench(8000)
const ratio = large / Math.max(small, 1e-6)
console.log('ORACLE_JSON=' + JSON.stringify({ ops_small: Number(small.toFixed(3)), ops_large: Number(large.toFixed(3)), ratio: Number(ratio.toFixed(2)) }))
