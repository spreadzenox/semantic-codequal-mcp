User = Struct.new(:name)

def load(path)
  raise IOError, path if path == "" || path.start_with?("x")
  "<" + path + ">"
end

def sum_positive(values)
  total = 0
  values.each do |value|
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
  return -1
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

def join_names(users, separator)
  names = []
  users.each do |user|
    names << user[:name]
  end
  names.join(separator)
end

def join_names_of(names, separator)
  join_names(names.map { |name| { name: name } }, separator)
end

def read_or_default(path, default)
  begin
    return load(path)
  rescue IOError
    return default
  end
end

def clamp(value, low, high)
  value < low ? low : value > high ? high : value
end

def apply_twice(callback, value)
  first = callback.call(value)
  second = callback.call(first)
  second
end

def twice_of(value)
  apply_twice(->(n) { n * 3 + 1 }, value)
end

def div_mod(a, b)
  return -1 if b == 0
  a / b * 1000 + a % b
end

def bits(a, b)
  ((a ^ b) + (a & 7) * 2 - (b | 3)) + (a >> 1) + (b << 2) + ~a
end

def reverse_text(text)
  out = ""
  (text.length - 1).downto(0) do |i|
    out += text[i]
  end
  out
end

def unique_sorted(values)
  values.uniq.sort.join(",")
end

def tally(words)
  counts = Hash.new(0)
  words.each { |word| counts[word] += 1 }
  counts.keys.sort.map { |w| "#{w}:#{counts[w]}" }.join(",")
end

def collatz(n)
  steps = 0
  loop do
    break if n <= 1 || steps > 50
    n = n.even? ? n / 2 : 3 * n + 1
    steps += 1
  end
  steps
end

def initials(words)
  words.reject(&:empty?).map { |w| w[0].upcase }.join
end

def around(text, sub)
  at = text.index(sub)
  return "?" if at.nil?
  text[0...at] + "|" + text[(at + sub.length)..].strip.downcase
end

def pair_sum(values, wanted)
  (0...values.length).each do |i|
    ((i + 1)...values.length).each do |j|
      break if values[i] < 0
      return i * 10 + j if values[i] + values[j] == wanted
    end
  end
  -1
end

def counter(n)
  count = 0
  add = lambda do |by|
    count += by
    count
  end
  n.times { |i| add.call(i) }
  add.call(1)
end
