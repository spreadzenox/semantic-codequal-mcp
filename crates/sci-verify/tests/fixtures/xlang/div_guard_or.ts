export function half(a: number): number {
  if (0 > a) {
    return 0;
  }
  return (a / 2) | 0;
}
