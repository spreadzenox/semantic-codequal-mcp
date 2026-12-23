export function total(xs: number[]): number {
  let acc = 0;
  for (const x of xs) {
    acc += x * 2;
  }
  return acc;
}
