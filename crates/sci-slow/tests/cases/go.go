package cases

import (
	"regexp"
	"slices"
	"strings"
)

type User struct {
	ID   string
	Name string
}

type Order struct {
	UserID string
	Total  int
}

func YesUnique(names []string) []string {
	seen := []string{}
	for _, name := range names {
		if !slices.Contains(seen, name) {
			seen = append(seen, name)
		}
	}
	return seen
}

func YesText(rows []string) string {
	out := ""
	for _, row := range rows {
		out += row + "\n"
	}
	return out
}

func YesCompile(lines []string) int {
	n := 0
	for _, line := range lines {
		re := regexp.MustCompile(`^\d+$`)
		if re.MatchString(line) {
			n++
		}
	}
	return n
}

func YesJoin(users []User, orders []Order) map[string]int {
	out := map[string]int{}
	for _, user := range users {
		for _, order := range orders {
			if order.UserID == user.ID {
				out[user.ID] += order.Total
			}
		}
	}
	return out
}

// Three turns, always.
func NoFixed(line string) int {
	n := 0
	for i := 0; i < 3; i++ {
		re := regexp.MustCompile(`^\d+$`)
		if re.MatchString(line) {
			n++
		}
	}
	return n
}

// The text starts again at each turn.
func NoRestart(rows []string) []string {
	var all []string
	for _, row := range rows {
		s := ""
		s += row
		all = append(all, s)
	}
	return all
}

// A map answers directly.
func NoMap(names []string, known map[string]bool) int {
	n := 0
	for _, name := range names {
		if known[name] {
			n++
		}
	}
	return n
}

// Compiled for each line, by the function the loop calls.
func yesHoist(line string) bool {
	re := regexp.MustCompile(`^[a-z]+$`)
	return re.MatchString(line)
}

func countNames(lines []string) int {
	n := 0
	for _, line := range lines {
		if yesHoist(line) {
			n++
		}
	}
	return n
}

// Nobody calls it from a loop.
func noHoist(line string) bool {
	re := regexp.MustCompile(`^[0-9]+$`)
	return re.MatchString(line)
}

// The lines come from a file.
func job(text string) {
	lines := strings.Split(text, "\n")
	YesUnique(lines)
	YesText(lines)
	YesCompile(lines)
	YesJoin(load(lines), orders(lines))
	NoRestart(lines)
	NoMap(lines, nil)
	countNames(lines)
}

func load(lines []string) []User {
	var users []User
	for _, line := range lines {
		users = append(users, User{ID: line})
	}
	return users
}

func orders(lines []string) []Order {
	var orders []Order
	for _, line := range lines {
		orders = append(orders, Order{UserID: line})
	}
	return orders
}
