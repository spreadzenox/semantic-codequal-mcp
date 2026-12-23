export function keep(xs: number[]): number[] {
  const out: number[] = [];
  let i = 0;
  while (i < xs.length) {
    if (xs[i] % 2 === 0) {
      out.push(xs[i]);
    }
    i += 1;
  }
  return out;
}
