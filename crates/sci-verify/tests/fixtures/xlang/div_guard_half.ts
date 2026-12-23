export function half(a: number): number {
  if (a < 0) {
    return 0;
  }
  return Math.floor(a / 2);
}
