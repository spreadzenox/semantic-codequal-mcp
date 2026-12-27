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

function join_names(users, separator) {
  const names = [];
  for (const user of users) {
    names.push(user.name);
  }
  return names.join(separator);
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
