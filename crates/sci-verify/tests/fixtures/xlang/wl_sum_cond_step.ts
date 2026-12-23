export function total(xs: number[]): number {
  let acc = 0;
  let i = 0;
  while (i < xs.length) {
    acc += xs[i] * 2;
    if (xs[i] > 0) {
      i += 1;
    } else {
      i += 2;
    }
  }
  return acc;
}
