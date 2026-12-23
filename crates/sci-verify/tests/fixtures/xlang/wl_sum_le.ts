export function total(xs: number[]): number {
  let acc = 0;
  let i = 0;
  while (i <= xs.length - 1) {
    acc += xs[i] * 2;
    i += 1;
  }
  return acc;
}
