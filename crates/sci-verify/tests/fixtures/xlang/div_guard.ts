export function quot(a: number, b: number): number {
  if (a < 0 || b <= 0) {
    return -1;
  }
  return Math.floor(a / b);
}
