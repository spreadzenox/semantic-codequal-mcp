int sum_positive(const std::vector<int> &values) {
    int total = 0;
    for (int value : values) {
        if (value > 0) {
            total += value;
        }
    }
    return total;
}

int find_index(const std::vector<int> &values, int wanted) {
    int index = 0;
    while (index < values.size()) {
        if (values[index] == wanted) {
            return index;
        }
        index += 1;
    }
    return -1;
}

std::string classify(int score) {
    if (score >= 90) {
        return "high";
    } else if (score >= 50) {
        return "middle";
    } else {
        return "low";
    }
}

bool has_duplicate(const std::vector<Item *> &values) {
    for (Item *left : values) {
        for (Item *right : values) {
            if (left != right && *left == *right) {
                return true;
            }
        }
    }
    return false;
}

std::string join_names(const std::vector<User> &users, const std::string &separator) {
    std::vector<std::string> names = {};
    for (const User &user : users) {
        names.push_back(user.name);
    }
    return join(names, separator);
}

std::string read_or_default(const std::string &path, const std::string &default_) {
    try {
        return load(path);
    } catch (const std::ios_base::failure &) {
        return default_;
    }
}

int clamp(int value, int low, int high) {
    return value < low ? low : value > high ? high : value;
}

int apply_twice(std::function<int(int)> callback, int value) {
    int first = callback(value);
    int second = callback(first);
    return second;
}
