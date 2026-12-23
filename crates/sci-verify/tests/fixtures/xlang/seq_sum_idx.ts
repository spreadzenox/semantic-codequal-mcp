export function total(xs: number[]): number {
  let acc = 0;
  for (let i = 0; i < xs.length; i++) {
    acc = acc + 2 * xs[i];
  }
  return acc;
}
