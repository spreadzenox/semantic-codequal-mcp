export function count(xs: number[], k: number): number {
  let n = 0;
  for (const x of xs) {
    if (x > k) {
      n += 1;
    }
  }
  return n;
}
