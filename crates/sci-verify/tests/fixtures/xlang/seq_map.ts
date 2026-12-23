export function magnitudes(xs: number[]): number[] {
  const out: number[] = [];
  for (const x of xs) {
    out.push(Math.abs(x) * 3 - 1);
  }
  return out;
}
