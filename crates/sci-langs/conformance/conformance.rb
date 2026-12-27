def sum_positive(values)
  total = 0
  for value in values
    if value > 0
      total += value
    end
  end
  total
end

def find_index(values, wanted)
  index = 0
  while index < values.length
    if values[index] == wanted
      return index
    end
    index += 1
  end
  -1
end

def classify(score)
  if score >= 90
    "high"
  elsif score >= 50
    "middle"
  else
    "low"
  end
end

def has_duplicate(values)
  for left in values
    for right in values
      if !left.equal?(right) && left == right
        return true
      end
    end
  end
  false
end

def join_names(users, separator)
  names = []
  for user in users
    names.append(user.name)
  end
  names.join(separator)
end

def read_or_default(path, default)
  begin
    load(path)
  rescue IOError
    default
  end
end

def clamp(value, low, high)
  value < low ? low : value > high ? high : value
end

def apply_twice(callback, value)
  first = callback.(value)
  second = callback.(first)
  second
end
