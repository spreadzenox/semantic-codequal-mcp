function keep(xs) {
  const out = [];
  let i = 0;
  while (i < xs.length) {
    if (xs[i] % 2 === 0) {
      out.push(xs[i]);
    }
    i++;
  }
  return out;
}
