export function total(xs: number[]): number {
  let acc = 0;
  for (let i = 0; i <= xs.length; i++) {
    acc += xs[i] * 2;
  }
  return acc;
}
