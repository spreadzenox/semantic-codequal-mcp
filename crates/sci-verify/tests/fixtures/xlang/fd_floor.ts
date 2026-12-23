export function ceilish(x: number): number {
  if (x < 0) {
    return 0;
  }
  let acc = Math.floor(x / 3) + Math.floor(7 / 3);
  if ((x % 3) + (7 % 3) >= 3) {
    acc += 1;
  }
  return acc;
}
