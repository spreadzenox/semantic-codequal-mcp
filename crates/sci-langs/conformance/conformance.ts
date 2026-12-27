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

function join_names(users: User[], separator: string): string {
  const names: string[] = [];
  for (const user of users) {
    names.push(user.name);
  }
  return names.join(separator);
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
