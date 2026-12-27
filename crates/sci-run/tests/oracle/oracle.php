<?php
function load($path) {
    if ($path === "" || str_starts_with($path, "x")) {
        throw new RuntimeException($path);
    }
    return "<" . $path . ">";
}

function sum_positive($values) {
    $total = 0;
    foreach ($values as $value) {
        if ($value > 0) {
            $total += $value;
        }
    }
    return $total;
}

function find_index($values, $wanted) {
    $index = 0;
    while ($index < count($values)) {
        if ($values[$index] === $wanted) {
            return $index;
        }
        $index += 1;
    }
    return -1;
}

function classify($score) {
    if ($score >= 90) {
        return "high";
    } elseif ($score >= 50) {
        return "middle";
    } else {
        return "low";
    }
}

function join_names($users, $separator) {
    $names = [];
    foreach ($users as $user) {
        $names[] = $user["name"];
    }
    return implode($separator, $names);
}

function join_names_of($names, $separator) {
    return join_names(array_map(fn($name) => ["name" => $name], $names), $separator);
}

function read_or_default($path, $default) {
    try {
        return load($path);
    } catch (RuntimeException $e) {
        return $default;
    }
}

function clamp($value, $low, $high) {
    return $value < $low ? $low : ($value > $high ? $high : $value);
}

function apply_twice($callback, $value) {
    $first = $callback($value);
    $second = $callback($first);
    return $second;
}

function twice_of($value) {
    return apply_twice(function ($n) { return $n * 3 + 1; }, $value);
}

function div_mod($a, $b) {
    if ($b === 0) {
        return -1;
    }
    return intdiv($a, $b) * 1000 + $a % $b;
}

function bits($a, $b) {
    return (($a ^ $b) + ($a & 7) * 2 - ($b | 3)) + ($a >> 1) + ($b << 2) + ~$a;
}

function reverse_text($text) {
    $out = "";
    for ($i = strlen($text) - 1; $i >= 0; $i--) {
        $out .= $text[$i];
    }
    return $out;
}

function unique_sorted($values) {
    $seen = array_values(array_unique($values));
    sort($seen);
    return implode(",", $seen);
}

function tally($words) {
    $counts = [];
    foreach ($words as $word) {
        $counts["k" . $word] = ($counts["k" . $word] ?? 0) + 1;
    }
    ksort($counts);
    $parts = [];
    foreach ($counts as $word => $n) {
        $parts[] = substr($word, 1) . ":$n";
    }
    return implode(",", $parts);
}

function collatz($n) {
    $steps = 0;
    while (true) {
        if ($n <= 1 || $steps > 50) {
            break;
        }
        $n = $n % 2 === 0 ? intdiv($n, 2) : 3 * $n + 1;
        $steps++;
    }
    return $steps;
}

function around($text, $sub) {
    $at = strpos($text, $sub);
    if ($at === false) {
        return "?";
    }
    return substr($text, 0, $at) . "|" . strtolower(trim(substr($text, $at + strlen($sub))));
}

function pair_sum($values, $wanted) {
    for ($i = 0; $i < count($values); $i++) {
        for ($j = $i + 1; $j < count($values); $j++) {
            if ($values[$i] < 0) {
                continue 2;
            }
            if ($values[$i] + $values[$j] === $wanted) {
                return $i * 10 + $j;
            }
        }
    }
    return -1;
}

function counter($n) {
    $count = 0;
    $add = function ($by) use (&$count) {
        $count += $by;
        return $count;
    };
    for ($i = 0; $i < $n; $i++) {
        $add($i);
    }
    return $add(1);
}

function grade($n) {
    $out = "";
    switch ($n) {
        case 1:
            $out .= "a";
        case 2:
            $out .= "b";
            break;
        case 3:
            return "c";
        default:
            $out .= "d";
    }
    return $out;
}
