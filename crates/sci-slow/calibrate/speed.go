package main

import (
	"fmt"
	"regexp"
	"slices"
	"time"
)

func ns(units int, f func()) float64 {
	best := time.Hour
	for i := 0; i < 5; i++ {
		t := time.Now()
		f()
		best = min(best, time.Since(t))
	}
	return float64(best.Nanoseconds()) / float64(units)
}

type row struct{ ID, Name string }

func main() {
	const N = 20000
	xs := make([]string, N)
	rows := make([]row, N)
	for i := range xs {
		xs[i] = fmt.Sprintf("k%05d", i)
		rows[i] = row{xs[i], "n"}
	}
	sink := 0
	fmt.Println("step", ns(N*7, func() { for _, x := range xs { sink = sink + len(x)*2 } }),
		"scan", ns(50*N, func() { for i := 0; i < 50; i++ { if slices.Contains(xs, "k9999x") { sink++ } } }),
		"loop", ns(50*N, func() { for i := 0; i < 50; i++ { for _, r := range rows { if r.ID == "k9999x" { sink++ } } } }),
		"hash", ns(5*N, func() { for i := 0; i < 5; i++ { m := make(map[string]bool); for _, x := range xs { m[x] = true }; sink += len(m) } }),
		"byte", ns(5000*5000*15, func() { s := ""; for i := 0; i < 5000; i++ { s += "012345678901234567890123456789" }; sink += len(s) }),
		"compile", ns(100, func() { for i := 0; i < 100; i++ { regexp.MustCompile(`^(\w+)-(\d+)\.txt$`) } }), sink > 0)
}
