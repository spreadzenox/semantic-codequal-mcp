function ceilish(x) {
  if (x <= -1) {
    return 0;
  }
  let acc = Math.trunc(x / 3) + Math.trunc(7 / 3);
  if ((x % 3) + (7 % 3) >= 3) {
    acc += 1;
  }
  return acc;
}
