class Item {
  constructor(n) { this.n = n; }
}
function load(path) {
  if (path === "" || path.startsWith("x")) {
    throw new Error(path);
  }
  return "<" + path + ">";
}

function sum_positive(values) {
  let total = 0;
  for (const value of values) {
    if (value > 0) {
      total += value;
    }
  }
  return total;
}

function find_index(values, wanted) {
  let index = 0;
  while (index < values.length) {
    if (values[index] === wanted) {
      return index;
    }
    index += 1;
  }
  return -1;
}

function classify(score) {
  if (score >= 90) {
    return "high";
  } else if (score >= 50) {
    return "middle";
  } else {
    return "low";
  }
}

function has_duplicate(values) {
  for (const left of values) {
    for (const right of values) {
      if (left !== right && left.equals(right)) {
        return true;
      }
    }
  }
  return false;
}

function has_duplicate_of(numbers) {
  return has_duplicate(numbers.map((n) => ({ n, equals: (other) => other.n === n })));
}

function join_names(users, separator) {
  const names = [];
  for (const user of users) {
    names.push(user.name);
  }
  return names.join(separator);
}

function join_names_of(names, separator) {
  return join_names(names.map((name) => ({ name })), separator);
}

function read_or_default(path, default_) {
  try {
    return load(path);
  } catch {
    return default_;
  }
}

function clamp(value, low, high) {
  return value < low ? low : value > high ? high : value;
}

function apply_twice(callback, value) {
  const first = callback(value);
  const second = callback(first);
  return second;
}

function twice_of(value) {
  return apply_twice((n) => n * 3 + 1, value);
}

function div_mod(a, b) {
  if (b === 0) {
    return -1;
  }
  return Math.trunc(a / b) * 1000 + (a % b);
}

function bits(a, b) {
  return (a ^ b) + (a & 7) * 2 - (b | 3) + (a >> 1) + (b << 2) + ~a;
}

function reverse_text(text) {
  let out = "";
  for (let i = text.length - 1; i >= 0; i--) {
    out += text[i];
  }
  return out;
}

function unique_sorted(values) {
  return [...new Set(values)].sort((a, b) => a - b).join(",");
}

function tally(words) {
  const counts = {};
  for (const word of words) {
    counts[word] = (counts[word] ?? 0) + 1;
  }
  return Object.keys(counts).sort().map((w) => `${w}:${counts[w]}`).join(",");
}

function collatz(n) {
  let steps = 0;
  while (true) {
    if (n <= 1 || steps > 50) break;
    n = n % 2 === 0 ? n / 2 : 3 * n + 1;
    steps++;
  }
  return steps;
}

function initials(words) {
  return words.filter((w) => w).map((w) => w[0].toUpperCase()).join("");
}

function around(text, sub) {
  const at = text.indexOf(sub);
  if (at < 0) {
    return "?";
  }
  return text.slice(0, at) + "|" + text.substring(at + sub.length).trim().toLowerCase();
}

function pair_sum(values, wanted) {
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

function counter(n) {
  let count = 0;
  const add = (by) => {
    count += by;
    return count;
  };
  for (let i = 0; i < n; i++) add(i);
  return add(1);
}

function last_three(values) {
  const tail = values.slice(-3);
  tail.reverse();
  return tail.join(";");
}

function grade(n) {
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
