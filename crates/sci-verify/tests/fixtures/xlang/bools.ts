export function guard(a: number, b: number, flag: boolean): boolean {
  return !(a < b) && !(b === 3) || (flag && a !== b);
}
