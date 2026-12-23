export function total(xs: number[]): number {
  let acc = 0;
  for (const x of xs) {
    if (x < 0) {
      break;
    }
    acc += x * 2;
  }
  return acc;
}
