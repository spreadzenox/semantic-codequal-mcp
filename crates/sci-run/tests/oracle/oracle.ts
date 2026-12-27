interface Item { n: number; equals(other: Item): boolean }
interface User { name: string }
function load(path: string): string {
  if (path === "" || path.startsWith("x")) {
    throw new Error(path);
  }
  return "<" + path + ">";
}

function sum_positive(values: number[]): number {
  let total = 0;
  for (const value of values) {
    if (value > 0) {
      total += value;
    }
  }
  return total;
}

function find_index(values: number[], wanted: number): number {
  let index = 0;
  while (index < values.length) {
    if (values[index] === wanted) {
      return index;
    }
    index += 1;
  }
  return -1;
}

function classify(score: number): string {
  if (score >= 90) {
    return "high";
  } else if (score >= 50) {
    return "middle";
  } else {
    return "low";
  }
}

function has_duplicate(values: Item[]): boolean {
  for (const left of values) {
    for (const right of values) {
      if (left !== right && left.equals(right)) {
        return true;
      }
    }
  }
  return false;
}

function has_duplicate_of(numbers: number[]): boolean {
  return has_duplicate(numbers.map((n) => ({ n, equals: (other) => other.n === n })));
}

function join_names(users: User[], separator: string): string {
  const names = [];
  for (const user of users) {
    names.push(user.name);
  }
  return names.join(separator);
}

function join_names_of(names: string[], separator: string): string {
  return join_names(names.map((name) => ({ name })), separator);
}

function read_or_default(path: string, default_: string): string {
  try {
    return load(path);
  } catch {
    return default_;
  }
}

function clamp(value: number, low: number, high: number): number {
  return value < low ? low : value > high ? high : value;
}

function apply_twice(callback: (value: number) => number, value: number): number {
  const first = callback(value);
  const second = callback(first);
  return second;
}

function twice_of(value: number): number {
  return apply_twice((n) => n * 3 + 1, value);
}

function div_mod(a: number, b: number): number {
  if (b === 0) {
    return -1;
  }
  return Math.trunc(a / b) * 1000 + (a % b);
}

function bits(a: number, b: number): number {
  return (a ^ b) + (a & 7) * 2 - (b | 3) + (a >> 1) + (b << 2) + ~a;
}

function reverse_text(text: string): string {
  let out = "";
  for (let i = text.length - 1; i >= 0; i--) {
    out += text[i];
  }
  return out;
}

function unique_sorted(values: number[]): string {
  return [...new Set(values)].sort((a, b) => a - b).join(",");
}

function tally(words: string[]): string {
  const counts: Record<string, number> = {};
  for (const word of words) {
    counts[word] = (counts[word] ?? 0) + 1;
  }
  return Object.keys(counts).sort().map((w) => `${w}:${counts[w]}`).join(",");
}

function collatz(n: number): number {
  let steps = 0;
  while (true) {
    if (n <= 1 || steps > 50) break;
    n = n % 2 === 0 ? n / 2 : 3 * n + 1;
    steps++;
  }
  return steps;
}

function initials(words: string[]): string {
  return words.filter((w) => w).map((w) => w[0].toUpperCase()).join("");
}

function around(text: string, sub: string): string {
  const at = text.indexOf(sub);
  if (at < 0) {
    return "?";
  }
  return text.slice(0, at) + "|" + text.substring(at + sub.length).trim().toLowerCase();
}

function pair_sum(values: number[], wanted: number): number {
  outer: for (let i = 0; i < values.length; i++) {
    for (let j = i + 1; j < values.length; j++) {
      if (values[i] < 0) continue outer;
      if (values[i] + values[j] === wanted) {
        return i * 10 + j;
      }
    }
  }
  return -1;
}

function counter(n: number): number {
  let count = 0;
  const add = (by: number): number => {
    count += by;
    return count;
  };
  for (let i = 0; i < n; i++) add(i);
  return add(1);
}

function last_three(values: number[]): string {
  const tail = values.slice(-3);
  tail.reverse();
  return tail.join(";");
}

function grade(n: number): string {
  let out = "";
  switch (n) {
    case 1:
      out += "a";
    case 2:
      out += "b";
      break;
    case 3:
      return "c";
    default:
      out += "d";
  }
  return out;
}
