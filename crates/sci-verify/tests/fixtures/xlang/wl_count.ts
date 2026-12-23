export function count(xs: number[], k: number): number {
  let n = 0;
  let i = 0;
  while (i < xs.length) {
    if (xs[i] > k) {
      n += 1;
    }
    i += 1;
  }
  return n;
}
