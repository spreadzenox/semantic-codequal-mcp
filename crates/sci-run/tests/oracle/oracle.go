package oracle

import (
	"errors"
	"fmt"
	"sort"
	"strconv"
	"strings"
)

type User struct {
	name string
}

func load(path string) (string, error) {
	if path == "" || strings.HasPrefix(path, "x") {
		return "", errors.New(path)
	}
	return "<" + path + ">", nil
}

func sum_positive(values []int) int {
	total := 0
	for _, value := range values {
		if value > 0 {
			total += value
		}
	}
	return total
}

func find_index(values []int, wanted int) int {
	index := 0
	for index < len(values) {
		if values[index] == wanted {
			return index
		}
		index += 1
	}
	return -1
}

func classify(score int) string {
	if score >= 90 {
		return "high"
	} else if score >= 50 {
		return "middle"
	} else {
		return "low"
	}
}

func join_names(users []User, separator string) string {
	names := []string{}
	for _, user := range users {
		names = append(names, user.name)
	}
	return strings.Join(names, separator)
}

func join_names_of(names []string, separator string) string {
	var users []User
	for _, name := range names {
		users = append(users, User{name: name})
	}
	return join_names(users, separator)
}

func read_or_default(path string, default_ string) string {
	value, err := load(path)
	if err != nil {
		return default_
	}
	return value
}

func clamp(value int, low int, high int) int {
	if value < low {
		return low
	}
	if value > high {
		return high
	}
	return value
}

func apply_twice(callback func(int) int, value int) int {
	first := callback(value)
	second := callback(first)
	return second
}

func twice_of(value int) int {
	return apply_twice(func(n int) int { return n*3 + 1 }, value)
}

func div_mod(a int, b int) int {
	if b == 0 {
		return -1
	}
	return a/b*1000 + a%b
}

func bits(a int, b int) int {
	return ((a ^ b) + (a&7)*2 - (b | 3)) + (a >> 1) + (b << 2) + ^a
}

func reverse_text(text string) string {
	runes := []rune(text)
	out := ""
	for i := len(runes) - 1; i >= 0; i-- {
		out += string(runes[i])
	}
	return out
}

func unique_sorted(values []int) string {
	seen := map[int]bool{}
	kept := []int{}
	for _, v := range values {
		if !seen[v] {
			seen[v] = true
			kept = append(kept, v)
		}
	}
	sort.Ints(kept)
	parts := make([]string, 0, len(kept))
	for _, v := range kept {
		parts = append(parts, strconv.Itoa(v))
	}
	return strings.Join(parts, ",")
}

func tally(words []string) string {
	counts := make(map[string]int)
	for _, word := range words {
		counts[word]++
	}
	keys := []string{}
	for key := range counts {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	parts := []string{}
	for _, key := range keys {
		parts = append(parts, fmt.Sprintf("%s:%d", key, counts[key]))
	}
	return strings.Join(parts, ",")
}

func collatz(n int) int {
	steps := 0
	for {
		if n <= 1 || steps > 50 {
			break
		}
		if n%2 == 0 {
			n = n / 2
		} else {
			n = 3*n + 1
		}
		steps++
	}
	return steps
}

func around(text string, sub string) string {
	at := strings.Index(text, sub)
	if at < 0 {
		return "?"
	}
	return text[:at] + "|" + strings.ToLower(strings.TrimSpace(text[at+len(sub):]))
}

func pair_sum(values []int, wanted int) int {
outer:
	for i := 0; i < len(values); i++ {
		for j := i + 1; j < len(values); j++ {
			if values[i] < 0 {
				continue outer
			}
			if values[i]+values[j] == wanted {
				return i*10 + j
			}
		}
	}
	return -1
}

func counter(n int) int {
	count := 0
	add := func(by int) int {
		count += by
		return count
	}
	for i := 0; i < n; i++ {
		add(i)
	}
	return add(1)
}

func grade(n int) string {
	out := ""
	switch n {
	case 1:
		out += "a"
		fallthrough
	case 2:
		out += "b"
	case 3:
		return "c"
	default:
		out += "d"
	}
	return out
}
