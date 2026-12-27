int sum_positive(const int *values, int count) {
    int total = 0;
    for (int i = 0; i < count; i++) {
        int value = values[i];
        if (value > 0) {
            total += value;
        }
    }
    return total;
}

int find_index(const int *values, int count, int wanted) {
    int index = 0;
    while (index < count) {
        if (values[index] == wanted) {
            return index;
        }
        index += 1;
    }
    return -1;
}

const char *classify(int score) {
    if (score >= 90) {
        return "high";
    } else if (score >= 50) {
        return "middle";
    } else {
        return "low";
    }
}

bool has_duplicate(struct item **values, int count) {
    for (int i = 0; i < count; i++) {
        for (int j = 0; j < count; j++) {
            if (values[i] != values[j] && item_equal(values[i], values[j])) {
                return true;
            }
        }
    }
    return false;
}

char *join_names(struct user **users, int count, const char *separator) {
    struct list *names = list_new();
    for (int i = 0; i < count; i++) {
        list_append(names, users[i]->name);
    }
    return list_join(names, separator);
}

const char *read_or_default(const char *path, const char *default_) {
    const char *content = load(path);
    if (content == NULL) {
        return default_;
    }
    return content;
}

int clamp(int value, int low, int high) {
    return value < low ? low : value > high ? high : value;
}

int apply_twice(int (*callback)(int), int value) {
    int first = callback(value);
    int second = callback(first);
    return second;
}
