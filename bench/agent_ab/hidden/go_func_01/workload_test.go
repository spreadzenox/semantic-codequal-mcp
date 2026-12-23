package ledgersummary_test

import (
	"encoding/json"
	"fmt"
	"os"
	"strconv"
	"runtime"
	"strings"
	"testing"
	"time"

	app "example.com/ledgersummary"
)

var hiddenSink any

func buildHiddenInput(n int) []app.Transaction {
	txns := make([]app.Transaction, n)
	for i := range txns {
		txns[i] = app.Transaction{ID: i, Currency: "USD", AmountCents: 100, Status: "posted"}
	}
	return txns
}

func runHiddenWorkload(data []app.Transaction) map[string]app.Summary {
	return app.Summarize(data)
}

func TestHiddenWorkload(t *testing.T) {
	raw := os.Getenv("HIDDEN_SIZES")
	if raw == "" {
		raw = "1024,4096,16384"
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
