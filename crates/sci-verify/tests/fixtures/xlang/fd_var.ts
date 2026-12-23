export function ceilish(x: number, k: number, d: number): number {
  if (x < 0 || k < 0 || d <= 0) {
    return 0;
  }
  let acc = Math.floor(x / d) + Math.floor(k / d);
  if (x % d + k % d >= d) {
    acc += 1;
  }
  return acc;
}
