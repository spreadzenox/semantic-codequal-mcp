<?php

function sum_positive($values)
{
    $total = 0;
    foreach ($values as $value) {
        if ($value > 0) {
            $total += $value;
        }
    }
    return $total;
}

function find_index($values, $wanted)
{
    $index = 0;
    while ($index < count($values)) {
        if ($values[$index] == $wanted) {
            return $index;
        }
        $index += 1;
    }
    return -1;
}

function classify($score)
{
    if ($score >= 90) {
        return "high";
    } elseif ($score >= 50) {
        return "middle";
    } else {
        return "low";
    }
}

function has_duplicate($values)
{
    foreach ($values as $left) {
        foreach ($values as $right) {
            if ($left !== $right && $left == $right) {
                return true;
            }
        }
    }
    return false;
}

function join_names($users, $separator)
{
    $names = [];
    foreach ($users as $user) {
        $names[] = $user->name;
    }
    return implode($separator, $names);
}

function read_or_default($path, $default)
{
    try {
        return load($path);
    } catch (IOException) {
        return $default;
    }
}

function clamp($value, $low, $high)
{
    return $value < $low ? $low : ($value > $high ? $high : $value);
}

function apply_twice($callback, $value)
{
    $first = $callback($value);
    $second = $callback($first);
    return $second;
}
