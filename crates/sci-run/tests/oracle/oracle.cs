using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;

class User {
    public string name;
}

static class Oracle {
    static string load(string path) {
        if (path == "" || path.StartsWith("x")) {
            throw new IOException(path);
        }
        return "<" + path + ">";
    }

    static int sum_positive(int[] values) {
        int total = 0;
        foreach (int value in values) {
            if (value > 0) {
                total += value;
            }
        }
        return total;
    }

    static int find_index(int[] values, int wanted) {
        int index = 0;
        while (index < values.Length) {
            if (values[index] == wanted) {
                return index;
            }
            index += 1;
        }
        return -1;
    }

    static string classify(int score) {
        if (score >= 90) {
            return "high";
        } else if (score >= 50) {
            return "middle";
        } else {
            return "low";
        }
    }

    static string join_names(List<User> users, string separator) {
        var names = new List<string>();
        foreach (var user in users) {
            names.Add(user.name);
        }
        return string.Join(separator, names);
    }

    static string join_names_of(string[] names, string separator) {
        return join_names(names.Select(n => new User { name = n }).ToList(), separator);
    }

    static string read_or_default(string path, string default_) {
        try {
            return load(path);
        } catch (IOException) {
            return default_;
        }
    }

    static int clamp(int value, int low, int high) {
        return value < low ? low : value > high ? high : value;
    }

    static int apply_twice(Func<int, int> callback, int value) {
        int first = callback(value);
        int second = callback(first);
        return second;
    }

    static int twice_of(int value) {
        return apply_twice(n => n * 3 + 1, value);
    }

    static int div_mod(int a, int b) {
        if (b == 0) {
            return -1;
        }
        return a / b * 1000 + a % b;
    }

    static int bits(int a, int b) {
        return ((a ^ b) + (a & 7) * 2 - (b | 3)) + (a >> 1) + (b << 2) + ~a;
    }

    static string reverse_text(string text) {
        string result = "";
        for (int i = text.Length - 1; i >= 0; i--) {
            result += text[i];
        }
        return result;
    }

    static string unique_sorted(int[] values) {
        return string.Join(",", values.Distinct().OrderBy(v => v));
    }

    static string tally(string[] words) {
        var counts = new Dictionary<string, int>();
        foreach (var word in words) {
            if (!counts.ContainsKey(word)) {
                counts[word] = 0;
            }
            counts[word] += 1;
        }
        return string.Join(",", counts.Keys.OrderBy(w => w).Select(w => $"{w}:{counts[w]}"));
    }

    static int collatz(int n) {
        int steps = 0;
        while (true) {
            if (n <= 1 || steps > 50) {
                break;
            }
            n = n % 2 == 0 ? n / 2 : 3 * n + 1;
            steps++;
        }
        return steps;
    }

    static string around(string text, string sub) {
        int at = text.IndexOf(sub);
        if (at < 0) {
            return "?";
        }
        return text.Substring(0, at) + "|" + text.Substring(at + sub.Length).Trim().ToLower();
    }

    static int pair_sum(int[] values, int wanted) {
        for (int i = 0; i < values.Length; i++) {
            for (int j = i + 1; j < values.Length; j++) {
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

    static int counter(int n) {
        int count = 0;
        Func<int, int> add = by => {
            count += by;
            return count;
        };
        for (int i = 0; i < n; i++) {
            add(i);
        }
        return add(1);
    }

    static string grade(int n) {
        switch (n) {
            case 1:
                return "ab";
            case 2:
                return "b";
            case 3:
                return "c";
            default:
                return "d";
        }
    }
}
