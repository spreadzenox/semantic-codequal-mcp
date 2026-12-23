export function divides(a: number, d: number): boolean {
  if (d <= 0) {
    return false;
  }
  return a % d === 0;
}
