export function positives(xs: number[]): number[] {
  const out: number[] = [];
  for (const x of xs) {
    x <= 0 || out.push(x);
  }
  return out;
}
