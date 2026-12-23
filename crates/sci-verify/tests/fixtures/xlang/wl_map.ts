export function scale(xs: number[]): number[] {
  const out: number[] = [];
  let i = 0;
  while (i < xs.length) {
    out.push(xs[i] * 3 - 1);
    i += 1;
  }
  return out;
}
