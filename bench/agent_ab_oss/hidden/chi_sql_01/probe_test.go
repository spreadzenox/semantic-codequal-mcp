package middleware

import (
	"fmt"
	"strings"
	"testing"
)

type countingQuerier struct {
	tenants []map[string]any
	items   []map[string]any
	calls   int
}

func (c *countingQuerier) Query(q string, args ...any) ([]map[string]any, error) {
	c.calls++
	u := strings.ToUpper(q)
	if strings.Contains(u, "JOIN") || strings.Contains(u, "GROUP BY") {
		counts := map[int64]int64{}
		for _, it := range c.items {
			counts[it["tenant_id"].(int64)]++
		}
		out := make([]map[string]any, 0, len(c.tenants))
		for _, tn := range c.tenants {
			id := tn["id"].(int64)
			out = append(out, map[string]any{"id": id, "name": tn["name"], "count": counts[id]})
		}
		return out, nil
	}
	if strings.Contains(u, "FROM TENANTS") {
		return c.tenants, nil
	}
	if strings.Contains(u, "FROM ITEMS") && len(args) == 1 {
		tid := args[0].(int64)
		var cnt int64
		for _, it := range c.items {
			if it["tenant_id"].(int64) == tid {
				cnt++
			}
		}
		return []map[string]any{{"count": cnt}}, nil
	}
	return nil, fmt.Errorf("unsupported query: %s", q)
}

func runCount(n int) (int, error) {
	q := &countingQuerier{}
	for i := 1; i <= n; i++ {
		q.tenants = append(q.tenants, map[string]any{"id": int64(i), "name": fmt.Sprintf("t%d", i)})
		q.items = append(q.items, map[string]any{"id": int64(i), "tenant_id": int64(i)})
	}
	res, err := LoadTenantItemCounts(q)
	if err != nil {
		return 0, err
	}
	if len(res) != n {
		return 0, fmt.Errorf("len=%d want=%d", len(res), n)
	}
	return q.calls, nil
}

func TestOracleProbe(t *testing.T) {
	q20, err := runCount(20)
	if err != nil {
		t.Fatal(err)
	}
	q200, err := runCount(200)
	if err != nil {
		t.Fatal(err)
	}
	t.Logf("queries_20=%d queries_200=%d", q20, q200)
	fmt.Printf("ORACLE_JSON={\"queries_20\":%d,\"queries_200\":%d}\n", q20, q200)
}
