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


def join_names(users, separator):
    names = []
    for user in users:
        names.append(user.name)
    return separator.join(names)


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
