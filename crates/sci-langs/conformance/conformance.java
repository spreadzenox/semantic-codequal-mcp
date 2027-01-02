static int sum_positive(List<Integer> values) {
    var total = 0;
    for (var value : values) {
        if (value > 0) {
            total += value;
        }
    }
    return total;
}

static int find_index(List<Integer> values, int wanted) {
    var index = 0;
    while (index < values.size()) {
        if (values.get(index) == wanted) {
            return index;
        }
        index += 1;
    }
    return -1;
}

static String classify(int score) {
    if (score >= 90) {
        return "high";
    } else if (score >= 50) {
        return "middle";
    } else {
        return "low";
    }
}

static boolean has_duplicate(List<Item> values) {
    for (var left : values) {
        for (var right : values) {
            if (left != right && left.equals(right)) {
                return true;
            }
        }
    }
    return false;
}

static String join_names(List<User> users, String separator) {
    var names = new ArrayList<String>();
    for (var user : users) {
        names.add(user.name);
    }
    return String.join(separator, names);
}

static String read_or_default(String path, String fallback) {
    try {
        return load(path);
    } catch (IOException e) {
        return fallback;
    }
}

static int clamp(int value, int low, int high) {
    return value < low ? low : value > high ? high : value;
}

static int apply_twice(IntUnaryOperator callback, int value) {
    var first = callback.applyAsInt(value);
    var second = callback.applyAsInt(first);
    return second;
}
