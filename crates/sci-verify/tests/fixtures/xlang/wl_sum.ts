export function total(xs: number[]): number {
  let acc = 0;
  let i = 0;
  while (i < xs.length) {
    acc += xs[i] * 2;
    i++;
  }
  return acc;
}
