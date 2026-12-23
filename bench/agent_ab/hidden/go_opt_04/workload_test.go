package groupkit_test

import (
	"encoding/json"
	"fmt"
	"os"
	"strconv"
	"runtime"
	"strings"
	"testing"
	"time"

	app "example.com/groupkit"
)

var hiddenSink any

func buildHiddenInput(n int) []app.Row {
	rows := make([]app.Row, n)
	for i := range rows {
		rows[i] = app.Row{Category: fmt.Sprintf("cat-%d", i)}
	}
	return rows
}

func runHiddenWorkload(data []app.Row) map[string]int {
	return app.CountByCategory(data, func(row app.Row) string { return row.Category })
}

func TestHiddenWorkload(t *testing.T) {
	raw := os.Getenv("HIDDEN_SIZES")
	if raw == "" {
		raw = "128,512,1536"
	}
	var sizes []int
	for _, part := range strings.Split(raw, ",") {
		part = strings.TrimSpace(part)
		if value, err := strconv.Atoi(part); err == nil && value > 0 {
			sizes = append(sizes, value)
		}
	}
	type sizeMetric struct {
		N       int                `json:"n"`
		Metrics map[string]float64 `json:"metrics"`
	}
	out := struct {
		Sizes []sizeMetric `json:"sizes"`
	}{}
	for _, n := range sizes {
		data := buildHiddenInput(n)
		hiddenSink = runHiddenWorkload(data)
		best := time.Duration(1 << 62)
		for repeat := 0; repeat < 4; repeat++ {
			runtime.GC()
			start := time.Now()
			result := runHiddenWorkload(data)
			elapsed := time.Since(start)
			hiddenSink = result
			if elapsed < best {
				best = elapsed
			}
		}
		out.Sizes = append(out.Sizes, sizeMetric{
			N:       n,
			Metrics: map[string]float64{"elapsed_ms": float64(best) / 1e6},
		})
	}
	payload, err := json.Marshal(out)
	if err != nil {
		t.Fatal(err)
	}
	fmt.Printf("HIDDEN_METRICS: %s\n", payload)
}
