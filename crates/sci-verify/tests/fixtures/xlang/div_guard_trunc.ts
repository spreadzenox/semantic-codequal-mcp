export function half(a: number): number {
  if (a >= 0) {
    return Math.trunc(a / 2);
  }
  return 0;
}
