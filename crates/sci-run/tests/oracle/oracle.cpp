#include <algorithm>
#include <functional>
#include <map>
#include <set>
#include <stdexcept>
#include <string>
#include <vector>

struct User {
    std::string name;
};

std::string load(const std::string &path) {
    if (path.empty() || path[0] == 'x') {
        throw std::runtime_error(path);
    }
    return "<" + path + ">";
}

std::string join(const std::vector<std::string> &names, const std::string &separator) {
    std::string out;
    for (size_t i = 0; i < names.size(); i++) {
        if (i > 0) {
            out += separator;
        }
        out += names[i];
    }
    return out;
}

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

std::string join_names(const std::vector<User> &users, const std::string &separator) {
    std::vector<std::string> names = {};
    for (const User &user : users) {
        names.push_back(user.name);
    }
    return join(names, separator);
}

std::string join_names_of(const std::vector<std::string> &names, const std::string &separator) {
    std::vector<User> users;
    for (const std::string &name : names) {
        users.push_back(User{name});
    }
    return join_names(users, separator);
}

std::string read_or_default(const std::string &path, const std::string &default_) {
    try {
        return load(path);
    } catch (const std::runtime_error &) {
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

int twice_of(int value) {
    return apply_twice([](int n) { return n * 3 + 1; }, value);
}

int div_mod(int a, int b) {
    if (b == 0) {
        return -1;
    }
    return a / b * 1000 + a % b;
}

int bits(int a, int b) {
    return ((a ^ b) + (a & 7) * 2 - (b | 3)) + (a >> 1) + b * 4 + ~a;
}

std::string reverse_text(const std::string &text) {
    std::string out;
    for (int i = (int)text.size() - 1; i >= 0; i--) {
        out += text[i];
    }
    return out;
}

std::string unique_sorted(const std::vector<int> &values) {
    std::set<int> seen;
    for (int value : values) {
        seen.insert(value);
    }
    std::vector<std::string> out;
    for (int value : seen) {
        out.push_back(std::to_string(value));
    }
    return join(out, ",");
}

int collatz(int n) {
    int steps = 0;
    while (true) {
        if (n <= 1 || steps > 50) {
            break;
        }
        n = n % 2 == 0 ? n / 2 : 3 * n + 1;
        ++steps;
    }
    return steps;
}

int pair_sum(const std::vector<int> &values, int wanted) {
    for (size_t i = 0; i < values.size(); i++) {
        for (size_t j = i + 1; j < values.size(); j++) {
            if (values[i] < 0) {
                break;
            }
            if (values[i] + values[j] == wanted) {
                return i * 10 + j;
            }
        }
    }
    return -1;
}

int counter(int n) {
    int count = 0;
    auto add = [&](int by) {
        count += by;
        return count;
    };
    for (int i = 0; i < n; i++) {
        add(i);
    }
    return add(1);
}
