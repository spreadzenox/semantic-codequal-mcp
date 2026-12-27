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

int clamp(int value, int low, int high) {
    return value < low ? low : value > high ? high : value;
}

int apply_twice(int (*callback)(int), int value) {
    int first = callback(value);
    int second = callback(first);
    return second;
}

int triple_plus_one(int n) {
    return n * 3 + 1;
}

int twice_of(int value) {
    return apply_twice(triple_plus_one, value);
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

int collatz(int n) {
    int steps = 0;
    for (;;) {
        if (n <= 1 || steps > 50) {
            break;
        }
        n = n % 2 == 0 ? n / 2 : 3 * n + 1;
        steps++;
    }
    return steps;
}

int pair_sum(const int *values, int count, int wanted) {
    for (int i = 0; i < count; i++) {
        for (int j = i + 1; j < count; j++) {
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

int count_letter(const char *text, const char *wanted) {
    int n = 0;
    for (const char *p = text; *p != '\0'; p++) {
        if (*p == wanted[0]) {
            n++;
        }
    }
    return n;
}

int text_length(const char *text) {
    int n = 0;
    while (text[n]) {
        n++;
    }
    return n;
}

const char *grade(int n) {
    int score = 0;
    switch (n) {
    case 1:
        score += 1;
    case 2:
        score += 2;
        break;
    case 3:
        return "c";
    default:
        score = 9;
    }
    return score == 3 ? "ab" : score == 2 ? "b" : "d";
}

int digits(int n) {
    int count = 0;
    do {
        n /= 10;
        count++;
    } while (n != 0);
    return count;
}
