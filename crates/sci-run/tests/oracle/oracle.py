class User:
    def __init__(self, name):
        self.name = name


def load(path):
    if path == "" or path.startswith("x"):
        raise IOError(path)
    return "<" + path + ">"


def sum_positive(values):
    total = 0
    for value in values:
        if value > 0:
            total += value
    return total


def find_index(values, wanted):
    index = 0
    while index < len(values):
        if values[index] == wanted:
            return index
        index += 1
    return -1


def classify(score):
    if score >= 90:
        return "high"
    elif score >= 50:
        return "middle"
    else:
        return "low"


def has_duplicate(values):
    for left in values:
        for right in values:
            if left is not right and left == right:
                return True
    return False


def has_duplicate_of(numbers):
    return has_duplicate([[n] for n in numbers])


def join_names(users, separator):
    names = []
    for user in users:
        names.append(user.name)
    return separator.join(names)


def join_names_of(names, separator):
    return join_names([User(n) for n in names], separator)


def read_or_default(path, default):
    try:
        return load(path)
    except IOError:
        return default


def clamp(value, low, high):
    return low if value < low else high if value > high else value


def apply_twice(callback, value):
    first = callback(value)
    second = callback(first)
    return second


def twice_of(value):
    return apply_twice(lambda n: n * 3 + 1, value)


def div_mod(a, b):
    if b == 0:
        return -1
    return a // b * 1000 + a % b


def bits(a, b):
    return ((a ^ b) + (a & 7) * 2 - (b | 3)) + (a >> 1) + (b << 2) + ~a


def reverse_text(text):
    out = ""
    for i in range(len(text) - 1, -1, -1):
        out += text[i]
    return out


def unique_sorted(values):
    return ",".join(str(v) for v in sorted(set(values)))


def tally(words):
    counts = {}
    for word in words:
        counts[word] = counts.get(word, 0) + 1
    return ",".join(f"{w}:{counts[w]}" for w in sorted(counts))


def collatz(n):
    steps = 0
    while True:
        if n <= 1 or steps > 50:
            break
        n = n // 2 if n % 2 == 0 else 3 * n + 1
        steps += 1
    return steps


def initials(words):
    return "".join(w[0].upper() for w in words if w)


def around(text, sub):
    at = text.find(sub)
    if at < 0:
        return "?"
    return text[:at] + "|" + text[at + len(sub):].strip().lower()


def pair_sum(values, wanted):
    for i in range(len(values)):
        for j in range(i + 1, len(values)):
            if values[i] < 0:
                break
            if values[i] + values[j] == wanted:
                return i * 10 + j
    return -1


def counter(n):
    count = 0

    def add(by):
        nonlocal count
        count += by
        return count

    for i in range(n):
        add(i)
    return add(1)


def last_three(values):
    tail = values[-3:]
    tail.reverse()
    return ";".join(map(str, tail))
