import java.io.IOException;
import java.util.*;
import java.util.function.IntUnaryOperator;
import java.util.stream.Collectors;

class User {
    final String name;

    User(String name) {
        this.name = name;
    }
}

final class Oracle {
    static String load(String path) throws IOException {
        if (path.equals("") || path.startsWith("x")) {
            throw new IOException(path);
        }
        return "<" + path + ">";
    }

    static int sum_positive(int[] values) {
        int total = 0;
        for (int value : values) {
            if (value > 0) {
                total += value;
            }
        }
        return total;
    }

    static int find_index(int[] values, int wanted) {
        int index = 0;
        while (index < values.length) {
            if (values[index] == wanted) {
                return index;
            }
            index++;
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

    static String join_names_of(String[] names, String separator) {
        List<String> all = new ArrayList<>();
        for (String name : names) {
            all.add(name);
        }
        return String.join(separator, all);
    }

    static String read_or_default(String path, String other) {
        try {
            return load(path);
        } catch (IOException e) {
            return other;
        }
    }

    static int clamp(int value, int low, int high) {
        return value < low ? low : value > high ? high : value;
    }

    static int apply_twice(IntUnaryOperator callback, int value) {
        return callback.applyAsInt(callback.applyAsInt(value));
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

    static String reverse_text(String text) {
        StringBuilder result = new StringBuilder();
        for (int i = text.length() - 1; i >= 0; i--) {
            result.append(text.charAt(i));
        }
        return result.toString();
    }

    static String unique_sorted(int[] values) {
        return Arrays.stream(values).distinct().sorted().mapToObj(v -> String.valueOf(v)).collect(Collectors.joining(","));
    }

    static String tally(String[] words) {
        Map<String, Integer> counts = new HashMap<>();
        for (String word : words) {
            counts.merge(word, 1, Integer::sum);
        }
        return counts.entrySet().stream()
            .sorted(Comparator.comparing(e -> e.getKey()))
            .map(e -> e.getKey() + ":" + e.getValue())
            .collect(Collectors.joining(","));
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

    static String around(String text, String sub) {
        int at = text.indexOf(sub);
        if (at < 0) {
            return "?";
        }
        return text.substring(0, at) + "|" + text.substring(at + sub.length()).trim().toLowerCase();
    }

    static int pair_sum(int[] values, int wanted) {
        for (int i = 0; i < values.length; i++) {
            for (int j = i + 1; j < values.length; j++) {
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
        int[] count = {0};
        Runnable tick = () -> {
            count[0] += 1;
        };
        for (int i = 0; i < n; i++) {
            count[0] += i;
        }
        tick.run();
        return count[0];
    }

    static String grade(int n) {
        return switch (n) {
            case 1 -> "ab";
            case 2 -> {
                String b = "b";
                yield b;
            }
            case 3 -> "c";
            default -> "d";
        };
    }

    static int count_letter(String text, String letter) {
        int count = 0;
        for (char c : text.toCharArray()) {
            if (letter.length() > 0 && c == letter.charAt(0)) {
                count++;
            }
        }
        return count;
    }
}
