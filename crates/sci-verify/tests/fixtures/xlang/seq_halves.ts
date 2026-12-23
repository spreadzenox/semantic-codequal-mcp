export function halves(xs: number[]): number[] {
  const out: number[] = [];
  for (const x of xs) {
    if (x > 0) {
      out.push(Math.floor(x / 2));
    }
  }
  return out;
}
