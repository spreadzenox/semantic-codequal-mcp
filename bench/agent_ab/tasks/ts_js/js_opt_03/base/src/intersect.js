export function commonCodes(left, right) {
  const result = [];
  for (const code of left) {
    if (right.includes(code) && !result.includes(code)) {
      result.push(code);
    }
  }
  return result;
}
